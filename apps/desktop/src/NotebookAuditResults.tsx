import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { ArrowLeft, ArrowUpRight, CircleAlert, Maximize2, RefreshCw } from 'lucide-react';
import { Button, IconButton } from './components/ui/button';
import { Badge } from './components/ui/badge';
import { SelectRoot, SelectContent, SelectItem, SelectTrigger, SelectValue } from './components/ui/select';
import { Tabs, TabsContent, TabsList, TabsTrigger } from './components/ui/tabs';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from './components/ui/table';
import { groupAuditFindings } from './notebookAudit';
import type { AuditBlock, AuditFinding, AuditOutcome, AuditPackage, AuditReport, AuditRun, AuditStatus } from './notebookAudit';

const statusLabel: Record<AuditStatus, string> = {
  draft: 'Draft', ready: 'Ready', running: 'Running', cancel_requested: 'Cancelling',
  completed: 'Completed', failed: 'Run failed', cancelled: 'Cancelled', interrupted: 'Interrupted',
};
const outcomeLabel: Record<AuditOutcome, string> = { failed: 'Failed', inconclusive: 'Inconclusive', passed: 'Passed' };
const ruleLabel: Record<string, string> = {
  missing_values: 'Missing values', duplicate_records: 'Duplicate records', candidate_key: 'Candidate key',
  output_schema: 'Output schema', data_types: 'Data types', pinned_source_schema: 'Pinned source schema',
  row_count: 'Row count', output_truncation: 'Output truncation', execution_status: 'Execution status',
  source_freshness: 'Source freshness at confirmation', provenance: 'Provenance', evidence_availability: 'Evidence availability',
};

function errorText(failure: unknown) {
  if (failure && typeof failure === 'object' && 'message' in failure && typeof failure.message === 'string') return failure.message;
  return typeof failure === 'string' ? failure : 'The audit request failed.';
}

function words(value: string) { return value.replaceAll('_', ' '); }
function count(value: unknown, text: string) { return typeof value === 'number' ? `${value} ${text}` : ''; }
function findingTitle(finding: AuditFinding) {
  if (finding.rule === 'provenance' && finding.outcome === 'inconclusive') return 'Incomplete lineage';
  return ruleLabel[finding.rule] ?? words(finding.rule);
}

function summary(finding: AuditFinding) {
  const item = finding.observation;
  if (finding.rule === 'provenance' && finding.limitations.includes('python_lineage_incomplete')) {
    return 'Recorded inputs cannot establish the full Python dependency chain.';
  }
  if (finding.outcome === 'inconclusive') return 'The retained material is insufficient to decide this check.';
  switch (finding.rule) {
    case 'missing_values': return count(item.null_values, 'null values');
    case 'duplicate_records': return count(item.duplicate_rows, 'duplicate rows');
    case 'candidate_key': return [count(item.duplicate_keys, 'duplicate keys'), count(item.null_keys, 'null keys')].filter(Boolean).join(' · ');
    case 'data_types': return count(item.mismatches, 'type mismatches');
    case 'row_count': return count(item.saved_rows, 'saved rows');
    case 'execution_status': return typeof item.status === 'string' ? words(item.status) : 'No recorded execution';
    case 'output_truncation': return item.partial === true ? 'Only partial output was retained.' : '';
    default: return '';
  }
}

function Observations({ values }: { values: Record<string, unknown> }) {
  const rows = Object.entries(values).filter(([, value]) => value != null);
  if (!rows.length) return <p>No observations were recorded.</p>;
  return <Table className="audit-observations">
    <TableHeader><TableRow><TableHead>Measure</TableHead><TableHead>Observation</TableHead></TableRow></TableHeader>
    <TableBody>{rows.map(([key, value]) => <TableRow key={key}>
      <TableCell>{words(key)}</TableCell>
      <TableCell>{typeof value === 'boolean' ? (value ? 'Yes' : 'No') :
        Array.isArray(value) ? (value.length ? value.map(item => typeof item === 'string' ? words(item) : String(item)).join(', ') : 'None') :
        typeof value === 'object' ? JSON.stringify(value) : String(value)}</TableCell>
    </TableRow>)}</TableBody>
  </Table>;
}

function Fields({ values }: { values: Record<string, unknown> }) {
  const entries = Object.entries(values);
  if (!entries.length) return <p>None recorded.</p>;
  return <dl className="audit-fields">{entries.map(([key, value]) => <div key={key}>
    <dt>{words(key)}</dt>
    <dd>{value == null ? 'Unavailable' : typeof value === 'object' ? <pre>{JSON.stringify(value, null, 2)}</pre> : String(value)}</dd>
  </div>)}</dl>;
}

function Fold({ title, children, initiallyOpen = false }: { title: string; children: React.ReactNode; initiallyOpen?: boolean }) {
  const [open, setOpen] = useState(initiallyOpen);
  return <details className="audit-fold" open={open} onToggle={event => setOpen(event.currentTarget.open)}>
    <summary>{title}</summary>{open && <div className="audit-fold-body">{children}</div>}
  </details>;
}

export function NotebookAuditResults({ notebookId, blocks, active, inspectorTarget, reportOpen, confirmed, onExpand, onBack, onCell }: {
  notebookId: string; blocks: AuditBlock[]; active: boolean; inspectorTarget?: HTMLElement | null;
  reportOpen: boolean; confirmed: AuditRun | null; onExpand: () => void; onBack: () => void; onCell: (id: string) => void;
}) {
  const [history, setHistory] = useState<AuditRun[]>([]);
  const [selectedId, setSelectedId] = useState('');
  const [loaded, setLoaded] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [pending, setPending] = useState('');
  const [cancelling, setCancelling] = useState('');
  const [historyError, setHistoryError] = useState('');
  const [actionError, setActionError] = useState('');
  const [reportState, setReportState] = useState<{ id: string; value?: AuditReport | null; error?: string }>();
  const [scopeState, setScopeState] = useState<{ id: string; value?: AuditPackage; error?: string }>();
  const heading = useRef<HTMLHeadingElement>(null);
  const visible = !!inspectorTarget || (active && reportOpen);
  const current = history.find(run => run.id === selectedId) ?? history[0];
  const currentId = current?.id;
  const status = current?.status;
  const live = !!pending || history.some(run => run.status === 'running' || run.status === 'cancel_requested');

  useEffect(() => {
    if (!confirmed?.cells.some(cell => cell.notebook_id === notebookId)) return;
    setHistory(previous => [confirmed, ...previous.filter(item => item.id !== confirmed.id)]);
    setSelectedId(confirmed.id);
    setActionError('');
    setRefresh(value => value + 1);
  }, [confirmed, notebookId]);

  useEffect(() => {
    if (!visible && !pending) return;
    let current = true;
    let timer: number;
    async function read() {
      try {
        const audits = await invoke<AuditRun[]>('list_audits_for_notebook_v1', { notebookId });
        if (!current) return;
        const saved = audits.filter(run => run.status !== 'draft');
        setHistory(saved);
        setSelectedId(id => saved.some(run => run.id === id) ? id : saved[0]?.id ?? '');
        setLoaded(true);
        setHistoryError('');
      } catch (failure) {
        if (current) setHistoryError(errorText(failure));
      } finally {
        if (current && live) timer = window.setTimeout(read, 400);
      }
    }
    void read();
    return () => { current = false; window.clearTimeout(timer); };
  }, [visible, pending, live, notebookId, refresh, blocks]);

  useEffect(() => {
    if (!visible || !currentId || status !== 'completed') return;
    let current = true;
    invoke<AuditReport | null>('get_audit_validation_v1', { id: currentId })
      .then(value => { if (current) setReportState({ id: currentId, value }); })
      .catch(failure => { if (current) setReportState({ id: currentId, error: errorText(failure) }); });
    return () => { current = false; };
  }, [visible, currentId, status, refresh]);

  useEffect(() => {
    if (!reportOpen || !active || !currentId || !current?.confirmed_at) return;
    let currentRequest = true;
    invoke<AuditPackage>('get_audit_context_v1', { id: currentId })
      .then(value => { if (currentRequest) setScopeState({ id: currentId, value }); })
      .catch(failure => { if (currentRequest) setScopeState({ id: currentId, error: errorText(failure) }); });
    return () => { currentRequest = false; };
  }, [reportOpen, active, currentId, current?.confirmed_at, refresh]);

  useEffect(() => { if (reportOpen && active) heading.current?.focus(); }, [reportOpen, active]);

  async function act(cancel: boolean, run: AuditRun) {
    setActionError('');
    if (cancel) setCancelling(run.id);
    else setPending(run.id);
    try {
      if (cancel) {
        const next = await invoke<AuditRun>('cancel_audit_v1', { id: run.id });
        setHistory(previous => previous.map(item => item.id === next.id ? next : item));
      } else {
        const next = await invoke<AuditStatus>('run_audit_validation_v1', { id: run.id, input: {} });
        setHistory(previous => previous.map(item => item.id === run.id ? { ...item, status: next } : item));
      }
    } catch (failure) {
      setActionError(errorText(failure));
    } finally {
      if (cancel) setCancelling('');
      else setPending('');
      setRefresh(value => value + 1);
    }
  }

  const report = currentId === reportState?.id ? reportState : undefined;
  const scope = currentId === scopeState?.id ? scopeState : undefined;
  const groups = groupAuditFindings(report?.value?.findings ?? []);

  function cellName(id: string) {
    const index = blocks.findIndex(block => block.id === id);
    if (index < 0) return 'Cell unavailable in this notebook';
    const kind = blocks[index].kind;
    return `${kind === 'markdown' ? 'Text' : kind === 'code' ? 'Code' : 'Result'} cell ${index + 1}`;
  }
  function cellLink(id: string) {
    return blocks.some(block => block.id === id) ? <Button size="small" variant="ghost" title={cellName(id)} aria-label={`Go to ${cellName(id)}`} onClick={() => onCell(id)}>Go to cell<ArrowUpRight aria-hidden="true"/></Button>
      : <span>{cellName(id)}</span>;
  }

  const historyItems = history.map(run => ({
    value: run.id,
    label: `${run.objective} · ${new Date(run.confirmed_at ?? run.created_at).toLocaleString()}${run.freshness === 'outdated' ? ' · Outdated' : ''}`,
  }));
  const historyControls = <div className="audit-history">
    <div className="audit-history-field">
      <span>Audit history</span>
      <SelectRoot items={historyItems} value={currentId ?? null} disabled={!history.length} onValueChange={id => {
        if (id) { setSelectedId(id); setActionError(''); }
      }}>
        <SelectTrigger aria-label="Audit history"><SelectValue placeholder="No saved audits"/></SelectTrigger>
        <SelectContent>{history.map(run => <SelectItem key={run.id} value={run.id}>
          <span>{run.objective}</span>
          <span className="audit-option-meta">{new Date(run.confirmed_at ?? run.created_at).toLocaleString()}{run.freshness === 'outdated' ? ' · Outdated' : ''}</span>
        </SelectItem>)}</SelectContent>
      </SelectRoot>
    </div>
    <IconButton label="Refresh audit history" onClick={() => setRefresh(value => value + 1)}><RefreshCw aria-hidden="true"/></IconButton>
  </div>;

  function runInfo(run: AuditRun) {
    return <>
      <div className="audit-actions" role="status">
        <Badge variant={run.status === 'failed' ? 'missing' : run.status === 'completed' ? 'ready' : 'outline'}>{statusLabel[run.status]}</Badge>
        {pending === run.id && run.status === 'ready' && <span>Starting…</span>}
        {run.freshness === 'outdated' && <Badge variant="changed">Outdated</Badge>}
      </div>
      <div className="audit-actions">
        {run.status === 'ready' && <Button size="small" variant="primary" disabled={!!pending || live} onClick={() => void act(false, run)}>Run checks</Button>}
        {(run.status === 'running' || run.status === 'cancel_requested') && <Button size="small" variant="secondary"
          disabled={run.status === 'cancel_requested' || cancelling === run.id} onClick={() => void act(true, run)}>Cancel audit</Button>}
      </div>
    </>;
  }

  const outcomes = Object.keys(outcomeLabel) as AuditOutcome[];
  const firstOutcome = outcomes.find(outcome => groups[outcome].length > 0);
  const highlights = groups.inconclusive.length && groups.failed.length
    ? [...groups.failed.slice(0, 2), ...groups.inconclusive.slice(0, 1)]
    : [...groups.failed, ...groups.inconclusive].slice(0, 3);
  const reportFindings = report?.value?.findings ?? [];
  const limitations = [...new Set([
    ...reportFindings.flatMap(finding => finding.limitations),
    ...(scope?.value?.cells.flatMap(cell => cell.limitations) ?? []),
  ])];
  const reportMessage = status !== 'completed' ? 'Findings appear when validation completes.'
    : !report ? 'Loading findings…' : !report.value ? 'No validation report was saved for this audit.' : null;

  function outcomeCounts(compact = false) {
    if (!report?.value) return null;
    return <dl className={`audit-counts${compact ? ' audit-counts-compact' : ''}`}>{outcomes.map(outcome =>
      <div key={outcome} className={`audit-outcome-${outcome}`}><dt>{outcomeLabel[outcome]}</dt><dd>{groups[outcome].length}</dd></div>)}</dl>;
  }

  function fullFindings() {
    if (report?.error) return <p role="alert">{report.error}</p>;
    if (reportMessage) return <p role="status">{reportMessage}</p>;
    if (!firstOutcome) return <p>No checks were recorded.</p>;
    return outcomes.filter(outcome => groups[outcome].length).map(outcome => <section className="audit-finding-group" key={outcome}>
      <h3 className={`audit-outcome-${outcome}`}>{outcomeLabel[outcome]} <span>{groups[outcome].length}</span></h3>
      {groups[outcome].map((finding, index) => <Fold key={index} title={findingTitle(finding)} initiallyOpen={outcome === firstOutcome && index === 0}>
        {summary(finding) && <p>{summary(finding)}</p>}
        {finding.evidence.cell_id && cellLink(finding.evidence.cell_id)}
        <Observations values={finding.observation}/>
        {Object.keys(finding.parameters).length > 0 && <Fold title={`Rule parameters · version ${finding.rule_version}`}><Fields values={finding.parameters}/></Fold>}
      </Fold>)}
    </section>);
  }

  const empty = !current && !historyError && <p role="status">{loaded ? 'Confirm an audit scope to begin.' : 'Loading audits…'}</p>;
  const errors = <>{historyError && <p className="inline-error" role="alert">{historyError}</p>}{actionError && <p className="inline-error" role="alert">{actionError}</p>}</>;
  return <>
    {inspectorTarget && createPortal(<div className="audit-sidebar-content">
      <header className="audit-sidebar-heading"><h2>Audit results</h2>
        {current && (!reportOpen || !active) && <IconButton label="Expand audit report" onClick={onExpand}><Maximize2 aria-hidden="true"/></IconButton>}
      </header>
      {historyControls}{errors}{empty}
      {current && <>
        <div className="audit-sidebar-overview"><h3>{current.objective}</h3>{runInfo(current)}{outcomeCounts(true)}</div>
        {report?.error && <p role="alert">{report.error}</p>}
        {!report?.error && reportMessage && status === 'completed' && <p role="status">{reportMessage}</p>}
        {highlights.map((finding, index) => <div className="audit-finding-summary" key={index}>
          <CircleAlert className={`audit-outcome-${finding.outcome}`} aria-label={outcomeLabel[finding.outcome]}/>
          <div><strong>{findingTitle(finding)}</strong>
            {summary(finding) && <p>{summary(finding)}</p>}
            {finding.evidence.cell_id && cellLink(finding.evidence.cell_id)}
          </div>
        </div>)}
        {report?.value && !highlights.length && <p>{groups.passed.length ? 'All recorded checks passed.' : 'No checks were recorded.'}</p>}
        {(!reportOpen || !active) && <Button className="audit-open-report" size="small" variant="secondary" onClick={onExpand}>Open full report</Button>}
      </>}
    </div>, inspectorTarget)}
    {reportOpen && <section className="audit-report" aria-labelledby="audit-report-heading">
      <header className="audit-report-header">
        <Button size="small" variant="ghost" onClick={onBack}><ArrowLeft aria-hidden="true"/>Back to Notebook</Button>
        <h1 id="audit-report-heading" tabIndex={-1} ref={heading}>{current ? `${current.objective} — Audit report` : 'Audit report'}</h1>
        {current && <p>{current.cells.filter(cell => cell.role === 'target').length} target cells · {current.cells.filter(cell => cell.role === 'context').length} supporting cells · Local deterministic review</p>}
        {historyControls}{errors}{empty}
        {current && runInfo(current)}
        {outcomeCounts()}
      </header>
      {current && <Tabs className="audit-report-body" key={current.id} defaultValue="findings">
        <TabsList className="audit-report-tabs" aria-label="Audit report sections">
          <TabsTrigger value="findings">Findings</TabsTrigger>
          <TabsTrigger value="scope">Reviewed scope</TabsTrigger>
          <TabsTrigger value="evidence">Evidence</TabsTrigger>
          <TabsTrigger value="limitations">Limitations</TabsTrigger>
        </TabsList>
        <TabsContent value="findings" className="audit-report-panel">{fullFindings()}</TabsContent>
        <TabsContent value="scope" className="audit-report-panel">
          {scope?.error && <p>{scope.error}</p>}
          {current.confirmed_at && !scope && <p role="status">Loading pinned scope…</p>}
          {current.cells.map(cell => {
            const pinned = scope?.value?.cells.find(item => item.cell_id === cell.cell_id);
            return <Fold key={cell.cell_id} title={`${cell.role === 'target' ? 'Target' : 'Supporting context'} · ${cellName(cell.cell_id)}`}>
              {cellLink(cell.cell_id)}{cell.reason && <p>{cell.reason}</p>}
              {pinned && <><Fields values={{ cell_id: pinned.cell_id, notebook_id: pinned.notebook_id, execution_id: pinned.execution_id,
                revision_hash: pinned.content_hash, language: pinned.language }}/>
                {pinned.saved_revision != null && <><h4>Saved revision</h4><pre>{pinned.saved_revision}</pre></>}
                {pinned.execution && <Fold title="Pinned execution"><Fields values={pinned.execution}/></Fold>}
                {pinned.sources.map((source, i) => <Fold key={i} title={`Pinned source ${i + 1}`}><Fields values={source}/></Fold>)}
              </>}
            </Fold>;
          })}
          {!!scope?.value?.excluded_cell_ids.length && <Fold title="Excluded supporting cells"><ul>{scope.value.excluded_cell_ids.map(id => <li key={id}>{cellName(id)} · {id}</li>)}</ul></Fold>}
        </TabsContent>
        <TabsContent value="evidence" className="audit-report-panel">
          {scope?.error && <p>{scope.error}</p>}
          {!!scope?.value?.evidence.length && <Fold title="Pinned evidence">{scope.value.evidence.map((item, i) => <Fields key={i} values={item}/>)}</Fold>}
          {reportFindings.map((finding, i) => <Fold key={i} title={findingTitle(finding)}>
            {finding.evidence.cell_id && cellLink(finding.evidence.cell_id)}
            <Fields values={finding.evidence}/>
          </Fold>)}
          {!reportFindings.length && !scope?.value?.evidence.length && <p>No evidence references to show.</p>}
          {report?.value && <Fold title="Report details"><Fields values={{ completed_at: new Date(report.value.finished_at).toLocaleString(),
            report_version: report.value.version, package_version: report.value.package_version, package_hash: report.value.package_hash }}/></Fold>}
        </TabsContent>
        <TabsContent value="limitations" className="audit-report-panel">
          {current.freshness === 'outdated' && <>
            <h3>Changes since confirmation</h3>
            <ul>{current.freshness_reasons.map(reason => {
              const [label, id] = reason.split(':');
              return <li key={reason}>{words(label)} {id && (blocks.some(block => block.id === id) ? cellLink(id) : id)}</li>;
            })}</ul>
          </>}
          {limitations.length ? <ul>{limitations.map(limit => <li key={limit}>{words(limit)}</li>)}</ul> :
            <p>{report?.value ? 'No limitations were recorded.' : 'Limitations appear as scope and findings become available.'}</p>}
        </TabsContent>
      </Tabs>}
    </section>}
  </>;
}