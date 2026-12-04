import { useEffect, useId, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { ArrowLeft, ArrowUpRight, ChevronDown, History, RefreshCw } from 'lucide-react';
import { Button, IconButton } from './components/ui/button';
import { Badge } from './components/ui/badge';
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from './components/ui/accordion';
import { Combobox, ComboboxContent, ComboboxEmpty, ComboboxInput, ComboboxItem, ComboboxList, ComboboxTrigger } from './components/ui/combobox';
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
function count(value: unknown, singular: string, plural = `${singular}s`) {
  return typeof value === 'number' && value > 0 ? `${value.toLocaleString()} ${value === 1 ? singular : plural}` : '';
}
const limitationRules = new Set(['output_truncation', 'provenance', 'evidence_availability']);
function limitationText(value: string) {
  switch (value) {
    case 'python_lineage_incomplete': return 'The recorded inputs cannot establish which upstream data Python used.';
    case 'output_truncated_by_package_limit':
    case 'saved_output_partial': return 'Only part of the output was retained.';
    case 'source_missing': return 'A recorded source is missing.';
    case 'source_stale': return 'A source had changed by the time the scope was confirmed.';
    default: return value.includes(' ') ? value : `${words(value).replace(/^./, char => char.toUpperCase())}.`;
  }
}
function findingTitle(finding: AuditFinding) {
  if (finding.rule === 'candidate_key' && Array.isArray(finding.parameters.columns) && finding.parameters.columns.length) {
    return `Candidate key · ${finding.parameters.columns.join(', ')}`;
  }
  if (finding.rule === 'provenance' && finding.limitations.includes('python_lineage_incomplete')) return 'Incomplete Python lineage';
  return ruleLabel[finding.rule] ?? words(finding.rule);
}

function summary(finding: AuditFinding) {
  const item = finding.observation;
  if (finding.outcome === 'inconclusive') {
    if (finding.rule === 'provenance' && finding.limitations.includes('python_lineage_incomplete')) return limitationText('python_lineage_incomplete');
    if (item.reason === 'no_candidate_columns') return 'No candidate key columns were identified.';
    if (item.columns_found === false) return 'The saved output does not contain the candidate key columns.';
    if (finding.rule === 'execution_status') return 'No conclusive execution status was recorded.';
    if (finding.rule === 'source_freshness') return 'Source freshness could not be verified at confirmation.';
    if (finding.rule === 'evidence_availability') return 'The recorded evidence does not establish availability.';
    if (finding.rule === 'provenance') return 'The recorded inputs do not establish full provenance.';
    if (finding.rule === 'output_truncation') return 'The audit could not verify that the retained output was complete.';
    return '';
  }
  if (finding.outcome === 'passed') return '';
  switch (finding.rule) {
    case 'missing_values': return `Saved output contains ${count(item.null_values, 'null value')}.`;
    case 'duplicate_records': return `Saved output contains ${count(item.duplicate_rows, 'duplicate row')}.`;
    case 'candidate_key': return `Saved output contains ${[count(item.duplicate_keys, 'duplicate key'), count(item.null_keys, 'null key')].filter(Boolean).join(' and ')}.`;
    case 'data_types': return `${count(item.mismatches, 'saved value does', 'saved values do')} not match the declared column types.`;
    case 'row_count': {
      const actual = item.output_total_rows ?? item.execution_rows;
      const expected = finding.parameters.expected_rows;
      return typeof expected === 'number' && typeof actual === 'number' && expected !== actual
        ? `Recorded ${actual.toLocaleString()} rows, expected ${expected.toLocaleString()}.`
        : 'Row totals disagree across the saved output and execution record.';
    }
    case 'output_schema': return `Saved output contains ${[count(item.invalid_columns, 'invalid column'), count(item.malformed_rows, 'malformed row')].filter(Boolean).join(' and ')}.`;
    case 'pinned_source_schema': return item.conflicting_schema ? 'The same pinned source has conflicting schemas.' : 'The pinned source contains an invalid schema.';
    case 'execution_status': return `The recorded execution ${words(String(item.status))}.`;
    case 'source_freshness': return 'A source was missing or had changed at scope confirmation.';
    case 'output_truncation': return 'Only part of the output was retained.';
    case 'evidence_availability': return 'Recorded evidence or its source was unavailable at confirmation.';
    default: return '';
  }
}

function Observations({ values }: { values: Record<string, unknown> }) {
  const rows = Object.entries(values);
  if (!rows.length) return <p>No observations were recorded.</p>;
  return <Table className="audit-observations">
    <TableHeader><TableRow><TableHead>Measure</TableHead><TableHead>Observation</TableHead></TableRow></TableHeader>
    <TableBody>{rows.map(([key, value]) => <TableRow key={key}>
      <TableCell>{words(key)}</TableCell>
      <TableCell>{value == null ? 'Unavailable' : typeof value === 'boolean' ? (value ? 'Yes' : 'No') :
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

function AuditSection({ title, children }: { title: string; children: React.ReactNode }) {
  const id = useId();
  return <AccordionItem value={id} className="audit-fold">
    <AccordionTrigger>{title}</AccordionTrigger>
    <AccordionContent>{children}</AccordionContent>
  </AccordionItem>;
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
  function cellLink(id: string, compact = false) {
    const name = cellName(id);
    return blocks.some(block => block.id === id) ? <Button size="xs" variant="ghost" title={name} aria-label={`Go to ${name}`} onClick={() => onCell(id)}>{compact ? 'Go to cell' : name}<ArrowUpRight aria-hidden="true"/></Button>
      : <span>{name}</span>;
  }

  function historyControl() {
    const options = history.map(run => ({
      id: run.id,
      title: run.objective,
      meta: `${new Date(run.confirmed_at ?? run.created_at).toLocaleString()}${run.freshness === 'outdated' ? ' · Outdated' : ''}`,
    }));
    return <Combobox items={options} value={options.find(option => option.id === currentId) ?? null}
      isItemEqualToValue={(option, selected) => option.id === selected.id}
      itemToStringLabel={option => `${option.title} ${option.meta}`}
      onValueChange={option => { if (option) { setSelectedId(option.id); setActionError(''); } }}>
      <ComboboxTrigger aria-label="Audit history" render={<Button variant="ghost" size="xs"/>}>
        <History aria-hidden="true"/> History<ChevronDown aria-hidden="true"/>
      </ComboboxTrigger>
      <ComboboxContent className="audit-history-popup">
        <div className="audit-history-search">
          <ComboboxInput aria-label="Search audit history" placeholder="Search audits"/>
          <IconButton label="Refresh audit history" onClick={() => setRefresh(value => value + 1)}><RefreshCw aria-hidden="true"/></IconButton>
        </div>
        <ComboboxEmpty className="audit-history-empty">{!loaded ? 'Loading audits…' : options.length ? 'No matching audits' : 'No saved audits'}</ComboboxEmpty>
        <ComboboxList className="audit-history-list">{(option: typeof options[number]) =>
          <ComboboxItem key={option.id} value={option} className="audit-history-option">
            <span><strong>{option.title}</strong><span className="audit-option-meta">{option.meta}</span></span>
          </ComboboxItem>
        }</ComboboxList>
      </ComboboxContent>
    </Combobox>;
  }

  function runInfo(run: AuditRun) {
    return <>
      <div className="audit-actions" role="status">
        <Badge variant={run.status === 'failed' ? 'missing' : run.status === 'completed' ? 'ready' : 'outline'}>{statusLabel[run.status]}</Badge>
        {pending === run.id && run.status === 'ready' && <span>Starting…</span>}
        {run.freshness === 'outdated' && <Badge variant="changed">Outdated</Badge>}
      </div>
      {run.status === 'ready' && <Button size="xs" variant="primary" disabled={!!pending || live} onClick={() => void act(false, run)}>Run checks</Button>}
      {(run.status === 'running' || run.status === 'cancel_requested') && <Button size="xs" variant="secondary"
        disabled={run.status === 'cancel_requested' || cancelling === run.id} onClick={() => void act(true, run)}>Cancel audit</Button>}
    </>;
  }

  const reportFindings = report?.value?.findings ?? [];
  const concerns = groups.failed.filter(finding => !limitationRules.has(finding.rule));
  const limitationChecks = [...groups.failed, ...groups.inconclusive].filter(finding => limitationRules.has(finding.rule));
  const inconclusive = groups.inconclusive.filter(finding => !limitationRules.has(finding.rule));
  const limitations = [...new Set([
    ...reportFindings.flatMap(finding => finding.limitations),
    ...(scope?.value?.cells.flatMap(cell => cell.limitations) ?? []),
  ].map(limitationText))];
  const limitationNotes = limitations.filter(limit => !limitationChecks.some(check => summary(check) === limit));
  const reportMessage = status !== 'completed' ? 'Findings appear when validation completes.'
    : !report ? 'Loading findings…' : !report.value ? 'No validation report was saved for this audit.' : null;

  function outcomeCounts() {
    if (!report?.value) return null;
    return <p className="audit-counts" aria-label="Check outcomes">
      {(Object.keys(outcomeLabel) as AuditOutcome[]).map(outcome =>
        <span key={outcome} className={`audit-outcome-${outcome}`}>{groups[outcome].length} {outcomeLabel[outcome].toLowerCase()}</span>)}
    </p>;
  }

  function checkDetails(finding: AuditFinding) {
    return <>
      <p>{outcomeLabel[finding.outcome]} · Rule version {finding.rule_version}</p>
      <Observations values={finding.observation}/>
      <h4>Parameters</h4><Fields values={finding.parameters}/>
      <h4>Evidence references</h4><Fields values={finding.evidence}/>
      {!!finding.limitations.length && <><h4>Recorded limitations</h4><ul>{finding.limitations.map((limit, i) => <li key={i}>{limit}</li>)}</ul></>}
    </>;
  }

  function checkGroup(findings: AuditFinding[]) {
    const byRule = new Map<string, AuditFinding[]>();
    for (const finding of findings) {
      const label = finding.rule === 'candidate_key' ? ruleLabel.candidate_key : findingTitle(finding);
      const key = `${finding.outcome}: ${label}`;
      const entries = byRule.get(key) ?? [];
      entries.push(finding);
      byRule.set(key, entries);
    }
    return [...byRule].map(([key, entries]) => {
      const first = entries[0];
      const label = first.rule === 'candidate_key' && entries.length > 1 ? ruleLabel.candidate_key : findingTitle(first);
      const descriptions = [...new Set(entries.map(summary).filter(Boolean))];
      const cells = [...new Set(entries.flatMap(finding => finding.evidence.cell_id ? [finding.evidence.cell_id] : []))];
      return <div className="audit-check-group" key={key}>
        <strong>{label}{entries.length > 1 && ` · ${entries.length} checks`}</strong>
        {limitationRules.has(first.rule) && <span className={`audit-outcome-${first.outcome}`}>{outcomeLabel[first.outcome]}</span>}
        {descriptions.map(description => <p key={description}>{description}</p>)}
        {!!cells.length && <div className="audit-actions">{cells.map(id => <span key={id}>{cellLink(id)}</span>)}</div>}
        <Accordion className="audit-check-details">
          <AuditSection title="Check details">{entries.length === 1 ? checkDetails(entries[0]) :
            <Accordion multiple>{entries.map((finding, i) => <AuditSection key={i} title={`${findingTitle(finding)} · ${finding.evidence.cell_id ? cellName(finding.evidence.cell_id) : `Check ${i + 1}`}`}>{checkDetails(finding)}</AuditSection>)}</Accordion>}
          </AuditSection>
        </Accordion>
      </div>;
    });
  }

  const empty = !current && !historyError && <p role="status">{loaded ? 'Confirm an audit scope to begin.' : 'Loading audits…'}</p>;
  const errors = <>{historyError && <p className="inline-error" role="alert">{historyError}</p>}{actionError && <p className="inline-error" role="alert">{actionError}</p>}</>;
  return <>
    {inspectorTarget && (!reportOpen || !active) && createPortal(<div className="audit-sidebar-content">
      <header className="audit-sidebar-heading"><h2>Audit results</h2>{historyControl()}</header>
      {errors}{empty}
      {current && <>
        <div className="audit-sidebar-overview"><h3>{current.objective}</h3>{runInfo(current)}{outcomeCounts()}</div>
        {report?.error && <p role="alert">{report.error}</p>}
        {!report?.error && reportMessage && status === 'completed' && <p role="status">{reportMessage}</p>}
        {concerns.slice(0, 3).map((finding, index) => <div className="audit-finding-summary" key={index}>
          <strong>{findingTitle(finding)}</strong>
          {summary(finding) && <p>{summary(finding)}</p>}
          {finding.evidence.cell_id && cellLink(finding.evidence.cell_id, true)}
        </div>)}
        {report?.value && !concerns.length && <p>{reportFindings.length ? 'No analytical concerns were detected by the recorded checks.' : 'No checks were recorded.'}</p>}
        {!!(limitationChecks.length || limitations.length || inconclusive.length) && <div className="audit-finding-summary">
          <strong>Audit limitations</strong>
          <p>{limitationChecks.some(check => check.rule === 'output_truncation' && check.outcome === 'failed') ? 'Only part of the output was retained.' :
            limitations.includes(limitationText('python_lineage_incomplete')) ? 'Python lineage is incomplete.' : 'Some checks have limits. See the full report.'}</p>
        </div>}
        <Button className="audit-open-report" size="small" variant="secondary" onClick={onExpand}>Open full report</Button>
      </>}
    </div>, inspectorTarget)}
    {reportOpen && <section className="audit-report" aria-labelledby="audit-report-heading">
      <header className="audit-report-header">
        <div className="audit-report-nav">
          <Button size="xs" variant="ghost" onClick={onBack}><ArrowLeft aria-hidden="true"/>Back to Notebook</Button>
          {historyControl()}
        </div>
        <h1 id="audit-report-heading" tabIndex={-1} ref={heading}>{current?.objective ?? 'Audit report'}</h1>
        {current && <p>{current.cells.filter(cell => cell.role === 'target').length} target · {current.cells.filter(cell => cell.role === 'context').length} supporting · Local deterministic audit</p>}
        {errors}{empty}
        {current && runInfo(current)}
        {outcomeCounts()}
      </header>
      {current && <div className="audit-report-body" key={current.id}>
        <section className="audit-report-section">
          <h2>Analytical concerns</h2>
          {report?.error ? <p role="alert">{report.error}</p> : reportMessage ? <p role="status">{reportMessage}</p> :
            concerns.length ? checkGroup(concerns) : <p>{reportFindings.length ? 'No analytical concerns were detected by the recorded checks.' : 'No checks were recorded.'}</p>}
        </section>
        <section className="audit-report-section">
          <h2>Audit limitations</h2>
          {current.freshness === 'outdated' && <>
            <h3>Changes since confirmation</h3>
            <ul>{current.freshness_reasons.map(reason => {
              const [label, id] = reason.split(':');
              return <li key={reason}>{words(label)} {id && (blocks.some(block => block.id === id) ? cellLink(id) : id)}</li>;
            })}</ul>
          </>}
          {scope?.error && <p role="alert">{scope.error}</p>}
          {!!limitationNotes.length && <ul>{limitationNotes.map(limit => <li key={limit}>{limit}</li>)}</ul>}
          {!limitations.length && !limitationChecks.length && <p>{report?.value && scope?.value ? 'No limitations were recorded.' : 'Limitations appear as scope and findings become available.'}</p>}
          {checkGroup(limitationChecks)}
        </section>
        <Accordion multiple>
          {!!inconclusive.length && <AuditSection title={`Inconclusive checks · ${inconclusive.length}`}>
            <p>These checks could not be decided from the retained material.</p>
            {checkGroup(inconclusive)}
          </AuditSection>}
          {!!groups.passed.length && <AuditSection title={`Passed checks · ${groups.passed.length}`}>{checkGroup(groups.passed)}</AuditSection>}
          <AuditSection title="Reviewed scope">
            {scope?.error && <p>{scope.error}</p>}
            {current.confirmed_at && !scope && <p role="status">Loading pinned scope…</p>}
            <Accordion multiple>
              {current.cells.map(cell => {
                const pinned = scope?.value?.cells.find(item => item.cell_id === cell.cell_id);
                return <AuditSection key={cell.cell_id} title={`${cell.role === 'target' ? 'Target' : 'Supporting context'} · ${cellName(cell.cell_id)}`}>
                  {cellLink(cell.cell_id)}{cell.reason && <p>{cell.reason}</p>}
                  {pinned && <><Fields values={{ cell_id: pinned.cell_id, notebook_id: pinned.notebook_id, execution_id: pinned.execution_id,
                    revision_hash: pinned.content_hash, language: pinned.language, limitations: pinned.limitations }}/>
                    {pinned.saved_revision != null && <><h4>Saved revision</h4><pre>{pinned.saved_revision}</pre></>}
                    {(pinned.execution || pinned.sources.length > 0) && <Accordion multiple>
                      {pinned.execution && <AuditSection title="Pinned execution"><Fields values={pinned.execution}/></AuditSection>}
                      {pinned.sources.map((source, i) => <AuditSection key={i} title={`Pinned source ${i + 1}`}><Fields values={source}/></AuditSection>)}
                    </Accordion>}
                  </>}
                </AuditSection>;
              })}
              {!!scope?.value?.excluded_cell_ids.length && <AuditSection title="Excluded supporting cells"><ul>{scope.value.excluded_cell_ids.map(id => <li key={id}>{cellName(id)} · {id}</li>)}</ul></AuditSection>}
            </Accordion>
          </AuditSection>
          <AuditSection title="Evidence">
            {scope?.error && <p role="alert">{scope.error}</p>}
            {!!scope?.value?.evidence.length && scope.value.evidence.map((item, i) => <Fields key={i} values={item}/>)}
            {!scope?.value?.evidence.length && <p>No pinned evidence entries are available.</p>}
            {!!reportFindings.length && <p>Each check lists its own evidence references in its details.</p>}
          </AuditSection>
          <AuditSection title="Validation details">
            {report?.value && <Fields values={{ completed_at: new Date(report.value.finished_at).toLocaleString(),
              report_version: report.value.version, package_version: report.value.package_version, package_hash: report.value.package_hash }}/>}
            {!report?.value && <p>Validation details are unavailable.</p>}
          </AuditSection>
        </Accordion>
      </div>}
    </section>}
  </>;
}
