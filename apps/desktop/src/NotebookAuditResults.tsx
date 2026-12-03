import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { ArrowLeft, ArrowUpRight, Maximize2, RefreshCw } from 'lucide-react';
import { Button, IconButton } from './components/ui/button';
import { Select } from './components/ui/select';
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
function summary(finding: AuditFinding) {
  const item = finding.observation;
  switch (finding.rule) {
    case 'missing_values': return count(item.null_values, 'null values');
    case 'duplicate_records': return count(item.duplicate_rows, 'duplicate rows');
    case 'candidate_key': return [count(item.duplicate_keys, 'duplicate keys'), count(item.null_keys, 'null keys')].filter(Boolean).join(' · ');
    case 'data_types': return count(item.mismatches, 'type mismatches');
    case 'row_count': return count(item.saved_rows, 'saved rows');
    case 'execution_status': return typeof item.status === 'string' ? words(item.status) : 'No recorded execution';
    case 'output_truncation': return item.partial === true ? 'Only partial output was retained' : '';
    default: return '';
  }
}

function Fields({ values }: { values: Record<string, unknown> }) {
  const entries = Object.entries(values);
  if (!entries.length) return <p>None recorded.</p>;
  return <dl className="audit-fields">{entries.map(([key, value]) => <div key={key}>
    <dt>{words(key)}</dt>
    <dd>{value == null ? 'Unavailable' : typeof value === 'object' ? <pre>{JSON.stringify(value, null, 2)}</pre> : String(value)}</dd>
  </div>)}</dl>;
}

function Fold({ title, children }: { title: string; children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  return <details className="audit-fold" onToggle={event => setOpen(event.currentTarget.open)}>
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
  const visible = active && !!(inspectorTarget || reportOpen);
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
    return blocks.some(block => block.id === id) ? <Button size="small" variant="ghost" onClick={() => onCell(id)}>{cellName(id)}<ArrowUpRight aria-hidden="true"/></Button>
      : <span>{cellName(id)}</span>;
  }

  const historyControls = <div className="audit-history">
    <label>Audit history<Select value={currentId ?? ''} disabled={!history.length} onChange={event => {
      setSelectedId(event.target.value); setActionError('');
    }}>
      {!history.length && <option value="">No saved audits</option>}
      {history.map(run => <option key={run.id} value={run.id}>{run.objective} · {new Date(run.confirmed_at ?? run.created_at).toLocaleString()}{run.freshness === 'outdated' ? ' · Outdated' : ''}</option>)}
    </Select></label>
    <IconButton label="Refresh audit history" onClick={() => setRefresh(value => value + 1)}><RefreshCw aria-hidden="true"/></IconButton>
  </div>;

  function runInfo(run: AuditRun, expanded: boolean) {
    return <>
      <div className="audit-actions" role="status">
        <strong>{statusLabel[run.status]}</strong>
        {pending === run.id && run.status === 'ready' && <span>Starting…</span>}
        {run.freshness === 'outdated' && <strong className="audit-outdated">Outdated</strong>}
      </div>
      {expanded && run.freshness === 'outdated' && <ul>{run.freshness_reasons.map(reason => {
        const [label, id] = reason.split(':');
        return <li key={reason}>{words(label)} {id && blocks.some(block => block.id === id) ? cellLink(id) : id}</li>;
      })}</ul>}
      <div className="audit-actions">
        {run.status === 'ready' && <Button size="small" variant="primary" disabled={!!pending || live} onClick={() => void act(false, run)}>Run checks</Button>}
        {(run.status === 'running' || run.status === 'cancel_requested') && <Button size="small" variant="secondary"
          disabled={run.status === 'cancel_requested' || cancelling === run.id} onClick={() => void act(true, run)}>Cancel audit</Button>}
        {!expanded && !reportOpen && <Button size="small" variant="secondary" onClick={onExpand}><Maximize2 aria-hidden="true"/>Open full report</Button>}
      </div>
    </>;
  }

  function findings(expanded: boolean) {
    if (status !== 'completed') return null;
    if (report?.error) return <p role="alert">{report.error}</p>;
    if (!report) return <p role="status">Loading findings…</p>;
    if (!report.value) return <p>No validation report was saved for this audit.</p>;
    return (Object.keys(outcomeLabel) as AuditOutcome[]).map(outcome => <section className="audit-finding-group" key={outcome}>
      <h3 className={`audit-outcome-${outcome}`}>{outcomeLabel[outcome]} <span>{groups[outcome].length}</span></h3>
      {groups[outcome].length === 0 && <p>No checks in this group.</p>}
      {groups[outcome].slice(0, expanded ? undefined : 3).map((finding, index) => {
        const label = ruleLabel[finding.rule] ?? words(finding.rule);
        const id = finding.evidence.cell_id;
        return expanded ? <Fold key={index} title={label}>
          {id && cellLink(id)}
          <h4>Observations</h4><Fields values={finding.observation}/>
          <h4>Evidence references</h4><Fields values={finding.evidence}/>
          <h4>Rule parameters · version {finding.rule_version}</h4><Fields values={finding.parameters}/>
          {!!finding.limitations.length && <><h4>Limitations</h4><ul>{finding.limitations.map((limit, i) => <li key={i}>{words(limit)}</li>)}</ul></>}
        </Fold> : <div className="audit-finding-summary" key={index}>
          <strong>{label}</strong>
          {summary(finding) && <span>{summary(finding)}</span>}
          {id && cellLink(id)}
        </div>;
      })}
      {!expanded && groups[outcome].length > 3 && <p>{groups[outcome].length - 3} more in the full report</p>}
    </section>);
  }

  const empty = !current && !historyError && <p role="status">{loaded ? 'Confirm an audit scope to begin.' : 'Loading audits…'}</p>;
  const errors = <>{historyError && <p className="inline-error" role="alert">{historyError}</p>}{actionError && <p className="inline-error" role="alert">{actionError}</p>}</>;
  return <>
    {inspectorTarget && active && createPortal(<div className="audit-sidebar-content">
      {historyControls}{errors}{empty}
      {current && <><h2>{current.objective}</h2>{runInfo(current, false)}{findings(false)}</>}
    </div>, inspectorTarget)}
    {reportOpen && <section className="audit-report" aria-labelledby="audit-report-heading">
      <header className="audit-report-header">
        <Button size="small" variant="ghost" onClick={onBack}><ArrowLeft aria-hidden="true"/>Back to Notebook</Button>
        <h1 id="audit-report-heading" tabIndex={-1} ref={heading}>Analytical Audit</h1>
        {historyControls}{errors}{empty}
      </header>
      {current && <div className="audit-report-body" key={current.id}>
        <h2>{current.objective}</h2>{runInfo(current, true)}
        <section className="audit-finding-group">
          <h3>Reviewed scope</h3>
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
                {!!pinned.limitations.length && <><h4>Limitations</h4><ul>{pinned.limitations.map((limit, i) => <li key={i}>{words(limit)}</li>)}</ul></>}
              </>}
            </Fold>;
          })}
          {!!scope?.value?.excluded_cell_ids.length && <Fold title="Excluded supporting cells"><ul>{scope.value.excluded_cell_ids.map(id => <li key={id}>{cellName(id)} · {id}</li>)}</ul></Fold>}
          {!!scope?.value?.evidence.length && <Fold title="Pinned evidence">{scope.value.evidence.map((item, i) => <Fields key={i} values={item}/>)}</Fold>}
        </section>
        {findings(true)}
        {report?.value && <Fold title="Report details"><Fields values={{ completed_at: new Date(report.value.finished_at).toLocaleString(),
          report_version: report.value.version, package_version: report.value.package_version, package_hash: report.value.package_hash }}/></Fold>}
      </div>}
    </section>}
  </>;
}
