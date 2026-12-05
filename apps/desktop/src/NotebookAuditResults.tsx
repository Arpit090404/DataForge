import { useEffect, useId, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Channel, invoke } from '@tauri-apps/api/core';
import { ArrowLeft, ArrowUpRight, ChevronDown, ClipboardCheck, FileSearch, History, ListChecks, RefreshCw, Settings2, ShieldAlert, Sparkles, TriangleAlert, type LucideIcon } from 'lucide-react';
import { Button, IconButton } from './components/ui/button';
import { Badge } from './components/ui/badge';
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from './components/ui/accordion';
import { Combobox, ComboboxContent, ComboboxEmpty, ComboboxInput, ComboboxItem, ComboboxList, ComboboxTrigger } from './components/ui/combobox';
import { SearchInputGroup } from './components/ui/input-group';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from './components/ui/table';
import { auditTitle, presentAdvisory, presentAudit, resolveAdvisoryEvidence } from './auditPresentation';
import { advisoryError } from './aiProvidersStatus';
import { NotebookAdvisoryDialog } from './NotebookAdvisoryDialog';
import type { AdvisoryAttempt, AdvisoryProgress, AuditBlock, AuditFinding, AuditOutcome, AuditPackage, AuditReport, AuditRun, AuditStatus } from './notebookAudit';

const statusLabel: Record<AuditStatus, string> = {
  draft: 'Draft', ready: 'Ready', running: 'Running', cancel_requested: 'Cancelling',
  completed: 'Completed', failed: 'Run failed', cancelled: 'Cancelled', interrupted: 'Interrupted',
};
const outcomeLabel: Record<AuditOutcome, string> = { failed: 'Failed', inconclusive: 'Inconclusive', passed: 'Passed' };
const advisoryProgressText: Record<AdvisoryProgress, string> = {
  preflight: 'Rechecking Codex account and subscription safeguards…',
  claimed: 'Starting the approved Codex review…',
  connected: 'Connected to the Codex harness.',
  reviewing: 'Codex is reviewing the approved context.',
  response_received: 'Response received. Waiting for the review to finish.',
  finishing: 'Validating the response and its evidence…',
};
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
function findingTitle(finding: AuditFinding) {
  if (finding.rule === 'candidate_key' && Array.isArray(finding.parameters.columns) && finding.parameters.columns.length) {
    return `Candidate key · ${finding.parameters.columns.join(', ')}`;
  }
  if (finding.rule === 'provenance' && finding.limitations.includes('python_lineage_incomplete')) return 'Incomplete Python lineage';
  return ruleLabel[finding.rule] ?? words(finding.rule);
}

function Observations({ values }: { values: Record<string, unknown> }) {
  const rows = Object.entries(values);
  if (!rows.length) return <p>No observations were recorded.</p>;
  return <Table className="audit-observations">
    <TableHeader><TableRow><TableHead>Measure</TableHead><TableHead>Observation</TableHead></TableRow></TableHeader>
    <TableBody>{rows.map(([key, value]) => <TableRow key={key}>
      <TableCell>{words(key)}</TableCell>
      <TableCell>{value == null ? 'Unavailable' : typeof value === 'boolean' ? (value ? 'Yes' : 'No') :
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

function ReviewStatus({ status, children }: { status: string; children: React.ReactNode }) {
  const variant = status === 'completed' ? 'ready' : status === 'failed' || status === 'unavailable' ? 'missing'
    : ['outdated', 'interrupted', 'cancel_requested'].includes(status) ? 'changed'
    : status === 'running' || status === 'loading' ? 'active' : 'outline';
  return <Badge variant={variant} marker className="audit-status-badge">{children}</Badge>;
}

function AuditSection({ title, icon: Icon, children }: { title: string; icon?: LucideIcon; children: React.ReactNode }) {
  const id = useId();
  return <AccordionItem value={id} className="audit-fold">
    <AccordionTrigger>{Icon ? <span className="audit-section-label"><Icon aria-hidden="true"/>{title}</span> : title}</AccordionTrigger>
    <AccordionContent>{children}</AccordionContent>
  </AccordionItem>;
}

export function NotebookAuditResults({ notebookId, blocks, active, inspectorTarget, reportOpen, confirmed, onExpand, onBack, onCell }: {
  notebookId: string; blocks: AuditBlock[]; active: boolean; inspectorTarget?: HTMLElement | null;
  reportOpen: boolean; confirmed: AuditRun | null; onExpand: () => void; onBack: () => void; onCell: (id: string, notebookId?: string) => void | Promise<void>;
}) {
  const [history, setHistory] = useState<AuditRun[]>([]);
  const [selectedId, setSelectedId] = useState('');
  const [loaded, setLoaded] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [pending, setPending] = useState('');
  const [cancelling, setCancelling] = useState('');
  const [historyError, setHistoryError] = useState('');
  const [actionError, setActionError] = useState('');
  const [openingCell, setOpeningCell] = useState('');
  const [reportState, setReportState] = useState<{ id: string; value?: AuditReport | null; error?: string }>();
  const [scopeState, setScopeState] = useState<{ id: string; value?: AuditPackage; error?: string }>();
  const [advisoryState, setAdvisoryState] = useState<{ id: string; value?: AdvisoryAttempt | null; error?: true }>();
  const [disclosingId, setDisclosingId] = useState('');
  const [advisoryProgress, setAdvisoryProgress] = useState<{ id: string; phase: AdvisoryProgress }>();
  const [advisoryIssue, setAdvisoryIssue] = useState<{ id: string; message: string }>();
  const [advisoryCancelId, setAdvisoryCancelId] = useState('');
  const submittingAdvisory = useRef('');
  const heading = useRef<HTMLHeadingElement>(null);
  const visible = !!inspectorTarget || (active && reportOpen);
  const current = history.find(run => run.id === selectedId) ?? history[0];
  const currentId = current?.id;
  const status = current?.status;
  const submittingId = advisoryProgress?.id;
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
    if (!visible || !currentId || status !== 'completed') return;
    const id = currentId;
    let currentRequest = true;
    let timer: number;
    async function read() {
      try {
        const value = await invoke<AdvisoryAttempt | null>('get_audit_advisory_v1', { id });
        if (!currentRequest) return;
        setAdvisoryState({ id, value });
        if (value?.status === 'running' || value?.status === 'cancel_requested') timer = window.setTimeout(read, 800);
      } catch {
        if (currentRequest) setAdvisoryState({ id, error: true });
      }
    }
    void read();
    return () => { currentRequest = false; window.clearTimeout(timer); };
  }, [visible, currentId, status, current?.freshness, refresh]);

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

  async function startAdvisory(id: string, consentId: string, reloadOff: boolean) {
    if (submittingAdvisory.current) return;
    submittingAdvisory.current = id;
    setDisclosingId('');
    setAdvisoryIssue(undefined);
    setAdvisoryProgress({ id, phase: 'preflight' });
    try {
      const progress = new Channel<AdvisoryProgress>(phase => {
        if (submittingAdvisory.current === id) setAdvisoryProgress({ id, phase });
      });
      const value = await invoke<AdvisoryAttempt>('run_audit_advisory_v1', {
        id, consentId, automaticReloadDisabledConfirmed: reloadOff, progress,
      });
      if (selectedAudit.current === id) setAdvisoryState({ id, value });
    } catch (failure) {
      setAdvisoryIssue({ id, message: advisoryError(failure) });
    } finally {
      submittingAdvisory.current = '';
      setAdvisoryProgress(undefined);
      setRefresh(value => value + 1);
    }
  }

  async function cancelAdvisory(id: string) {
    if (advisoryCancelId) return;
    setAdvisoryCancelId(id);
    setAdvisoryIssue(undefined);
    try {
      await invoke<AdvisoryAttempt | null>('cancel_audit_advisory_v1', { id });
    } catch (failure) {
      setAdvisoryIssue({ id, message: advisoryError(failure) });
    } finally {
      setAdvisoryCancelId('');
      setRefresh(value => value + 1);
    }
  }

  const report = currentId === reportState?.id ? reportState : undefined;
  const scope = currentId === scopeState?.id ? scopeState : undefined;
  const advisoryRead = currentId === advisoryState?.id ? advisoryState : undefined;
  const attempt = advisoryRead?.value ?? null;
  const livePhase = advisoryProgress?.id === currentId ? advisoryProgress?.phase : undefined;
  const selectedAudit = useRef(currentId);
  selectedAudit.current = currentId;
  const advisory = presentAdvisory(attempt);
  const publication = attempt?.publication;
  const technical = publication?.technical;
  const advisoryLoading = status === 'completed' && !advisoryRead;

  function cellName(id: string) {
    const index = blocks.findIndex(block => block.id === id);
    if (index < 0) return current?.cells.some(cell => cell.cell_id === id && cell.notebook_id !== notebookId)
      ? 'Cell in another notebook' : 'Cell unavailable';
    const kind = blocks[index].kind;
    return `${kind === 'markdown' ? 'Text' : kind === 'code' ? 'Code' : 'Result'} cell ${index + 1}`;
  }
  function cellLink(id: string, label?: string, quiet = false) {
    const name = cellName(id);
    const targetNotebook = current?.cells.find(cell => cell.cell_id === id)?.notebook_id;
    return (blocks.some(block => block.id === id) || (targetNotebook && targetNotebook !== notebookId))
      ? <Button size="xs" variant={label && !quiet ? 'secondary' : 'ghost'} title={name} aria-label={`Inspect ${name}`}
        disabled={!!openingCell} loading={openingCell === id} onClick={() => {
          setActionError('');
          if (!targetNotebook || targetNotebook === notebookId) { void onCell(id, targetNotebook); return; }
          setOpeningCell(id);
          void Promise.resolve(onCell(id, targetNotebook))
            .catch(failure => setActionError(errorText(failure)))
            .finally(() => setOpeningCell(''));
        }}>{label ?? name}<ArrowUpRight aria-hidden="true"/></Button>
      : <span>{name}</span>;
  }

  function historyControl() {
    const options = history.map(run => ({
      id: run.id,
      title: auditTitle(run.objective),
      meta: `${new Date(run.confirmed_at ?? run.created_at).toLocaleString()}${run.freshness === 'outdated' ? ' · Outdated' : ''}`,
    }));
    return <Combobox items={options} value={options.find(option => option.id === currentId) ?? null}
      isItemEqualToValue={(option, selected) => option.id === selected.id}
      itemToStringLabel={option => `${option.title} ${option.meta}`}
      onValueChange={option => { if (option) { setDisclosingId(''); setSelectedId(option.id); setActionError(''); } }}>
      <ComboboxTrigger aria-label="Audit history" render={<Button variant="ghost" size="xs"/>}>
        <History aria-hidden="true"/> History<ChevronDown aria-hidden="true"/>
      </ComboboxTrigger>
      <ComboboxContent className="audit-history-popup">
        <div className="audit-history-search">
          <SearchInputGroup borderless>
            <ComboboxInput aria-label="Search audit history" placeholder="Search audits"/>
          </SearchInputGroup>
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

  function runActions(run: AuditRun) {
    return <>
      {run.status === 'ready' && <Button size="xs" variant="primary" loading={pending === run.id} disabled={live} onClick={() => void act(false, run)}>{pending === run.id ? 'Starting…' : 'Run checks'}</Button>}
      {(run.status === 'running' || run.status === 'cancel_requested') && <Button size="xs" variant="secondary"
        disabled={run.status === 'cancel_requested' || cancelling === run.id} onClick={() => void act(true, run)}>Cancel audit</Button>}
    </>;
  }

  const reportFindings = report?.value?.findings ?? [];
  const { concerns, outcomes, coverage, coverageChecks, limits, headline } = presentAudit(reportFindings, scope?.value?.cells.flatMap(cell => cell.limitations));
  const list = new Intl.ListFormat('en');
  const summaryTopics = concerns.slice(0, 3).map(concern => concern.title.toLowerCase());
  const summaryText = concerns.length
    ? `The recorded checks flagged ${list.format(concerns.length > summaryTopics.length ? [...summaryTopics, 'other issues'] : summaryTopics)}.`
    : 'This review covers the recorded checks and the evidence available to them.';
  const inconclusiveCount = outcomes.inconclusive.length;
  const reportMessage = status !== 'completed' ? 'Findings appear when validation completes.'
    : !report ? 'Loading findings…' : !report.value ? 'No validation report was saved for this audit.' : null;
  const advisoryStatus = attempt?.status === 'cancel_requested' ? 'cancel_requested' : livePhase ? 'running'
    : advisoryLoading ? 'loading' : advisoryRead?.error ? 'unavailable' : advisory.status;
  const advisoryLabel = advisoryStatus === 'loading' ? 'Loading…' : advisoryStatus === 'unavailable' ? 'Unavailable'
    : livePhase && advisoryStatus === 'running' ? 'Running' : advisory.label;
  const phaseText = livePhase && advisoryStatus === 'running' ? advisoryProgressText[livePhase] : undefined;
  const failedText = attempt?.status === 'failed' && attempt.failure_code ? advisoryError({ code: attempt.failure_code }) : undefined;
  const issue = advisoryIssue?.id === currentId ? advisoryIssue?.message : undefined;

  function advisoryActions() {
    if (!currentId) return null;
    if ((attempt?.status === 'running' || (livePhase && livePhase !== 'preflight')) && attempt?.status !== 'cancel_requested') {
      return <Button size="xs" variant="secondary" loading={advisoryCancelId === currentId}
        onClick={() => void cancelAdvisory(currentId)}>Cancel AI review</Button>;
    }
    if (!submittingId && status === 'completed' && current?.freshness === 'current' && advisoryRead?.value === null) {
      return <Button size="xs" variant="secondary" onClick={() => { setAdvisoryIssue(undefined); setDisclosingId(currentId); }}>
        <Sparkles aria-hidden="true"/>Run AI review
      </Button>;
    }
    return null;
  }
  const advisoryControls = advisoryActions();

  function localStatus(run: AuditRun) {
    return run.freshness === 'outdated' ? <ReviewStatus status="outdated">Outdated · {statusLabel[run.status]}</ReviewStatus>
      : <ReviewStatus status={run.status}>{statusLabel[run.status]}</ReviewStatus>;
  }

  function evidenceLinks(ids: string[]) {
    return ids.length > 0 && <div className="audit-actions">{ids.map(id => <span key={id}>
      {cellLink(id, ids.length === 1 ? 'Inspect cell' : `Inspect ${cellName(id).toLowerCase()}`)}
    </span>)}</div>;
  }

  function checkDetails(finding: AuditFinding) {
    return <>
      <p>{outcomeLabel[finding.outcome]} · Rule version {finding.rule_version}</p>
      <Fields values={{ rule: finding.rule }}/>
      {finding.evidence.cell_id && cellLink(finding.evidence.cell_id)}
      <Observations values={finding.observation}/>
      <h4>Parameters</h4><Fields values={finding.parameters}/>
      <h4>Evidence references</h4><Fields values={finding.evidence}/>
      {!!finding.limitations.length && <><h4>Recorded limitations</h4><ul>{finding.limitations.map((limit, i) => <li key={i}>{limit}</li>)}</ul></>}
    </>;
  }

  function checkGroup(findings: AuditFinding[]) {
    return <Accordion multiple>{findings.map((finding, i) =>
      <AuditSection key={i} title={`${findingTitle(finding)} · ${finding.evidence.cell_id ? cellName(finding.evidence.cell_id) : `Check ${i + 1}`}`}>
        {checkDetails(finding)}
      </AuditSection>)}</Accordion>;
  }

  const coverageDetails = <>
    {current?.freshness === 'outdated' && <p>This audit is outdated. Findings refer to the scope and evidence recorded at confirmation.</p>}
    {scope?.error && <p role="alert">{scope.error}</p>}
    {coverage.length > 0 ? <ul className="audit-coverage-notes">{coverage.map(note => <li key={note.topic}>{note.text}</li>)}</ul> :
      current?.freshness !== 'outdated' && <p>{inconclusiveCount > 0 ? 'Some checks lacked enough evidence to reach a conclusion.' :
        report?.value && scope?.value ? 'No coverage limitations were recorded.' : 'Coverage is shown when the recorded scope and checks are available.'}</p>}
    {(limits.length > 0 || coverageChecks.length > 0 || current?.freshness === 'outdated') && <Accordion className="audit-coverage-details"><AuditSection title="View limitations">
      {current?.freshness === 'outdated' && <>
        <h4>Changes since confirmation</h4>
        <ul>{current.freshness_reasons.map(reason => {
          const [label, id] = reason.split(':');
          return <li key={reason}>{words(label)} {id && (blocks.some(block => block.id === id) ? cellLink(id) : id)}</li>;
        })}</ul>
      </>}
      {limits.length > 0 && <ul>{limits.map(limit => <li key={limit}>{words(limit)}</li>)}</ul>}
      {coverageChecks.length > 0 && <p>See the recorded outcomes and evidence of checks with limited coverage.</p>}
    </AuditSection></Accordion>}
  </>;

  const empty = !current && !historyError && <p role="status">{loaded ? 'Confirm an audit scope to begin.' : 'Loading audits…'}</p>;
  const errors = <>{historyError && <p className="inline-error" role="alert">{historyError}</p>}{actionError && <p className="inline-error" role="alert">{actionError}</p>}</>;
  return <>
    {inspectorTarget && (!reportOpen || !active) && createPortal(<div className="audit-sidebar-content">
      <header className="audit-sidebar-heading"><h2 className="audit-section-label"><ClipboardCheck aria-hidden="true"/>Audit results</h2>{historyControl()}</header>
      {errors}{empty}
      {current && <>
        <div className="audit-sidebar-overview">
          <h3>{auditTitle(current.objective)}</h3>
          <div>{localStatus(current)}</div>
          {runActions(current)}
          {report?.value && <><strong>{headline === 'The review was inconclusive' ? 'Local checks were inconclusive' : headline}</strong>
            <p>{inconclusiveCount} inconclusive · {outcomes.passed.length} passed</p></>}
        </div>
        {report?.error && <p role="alert">{report.error}</p>}
        {!report?.error && reportMessage && status === 'completed' && <p role="status">{reportMessage}</p>}
        {concerns.slice(0, 3).map(concern => <div className="audit-finding-summary" key={concern.rule}>
          <strong>{concern.title}</strong>
          <p>{concern.entries.length > 1 ? `${concern.entries.length} related checks · ${concern.measurements[0]}` : concern.measurements[0]}</p>
          {evidenceLinks(concern.cellIds.slice(0, 2))}
        </div>)}
        {(coverage.length > 0 || inconclusiveCount > 0) && <div className="audit-finding-summary">
          <strong>Limited audit coverage</strong>
          <p>{coverage.slice(0, 2).map(note => note.text).join(' ') || 'Some checks lacked enough evidence to reach a conclusion.'}</p>
        </div>}
        <div className="audit-finding-summary" role="status">
          <div className="audit-advisory-heading">
            <strong className="audit-section-label"><Sparkles aria-hidden="true"/>AI review</strong>
            <ReviewStatus status={advisoryStatus}>{advisoryLabel}</ReviewStatus>
          </div>
          {(!advisoryLoading || phaseText) && <p>{!phaseText && advisoryRead?.error ? 'Refresh audit history to try again.' :
            phaseText ?? failedText ?? (advisory.status === 'outdated' && publication ? `${advisory.headline} from an earlier scope.` : advisory.message)}</p>}
          {issue && <p className="inline-error" role="alert">{issue}</p>}
          {advisoryControls}
        </div>
        <Button className="audit-open-report" size="small" variant="secondary" onClick={onExpand}>Open full report</Button>
      </>}
    </div>, inspectorTarget)}
    {reportOpen && <section className="audit-report" aria-labelledby="audit-report-heading">
      <header className="audit-report-header">
        <div className="audit-report-nav">
          <Button size="xs" variant="ghost" onClick={onBack}><ArrowLeft aria-hidden="true"/>Back to Notebook</Button>
          {historyControl()}
        </div>
        <h1 id="audit-report-heading" tabIndex={-1} ref={heading}>{current ? auditTitle(current.objective) : 'Audit report'}</h1>
        {current && <div className="audit-report-meta"><span>
          {current.cells.length} {current.cells.length === 1 ? 'cell' : 'cells'} in scope · {advisory.status === 'completed' ? 'Local audit and AI review' : 'Local deterministic audit'}
          {' · '}{new Date(report?.value?.finished_at ?? current.confirmed_at ?? current.created_at).toLocaleString()}
        </span>{localStatus(current)}</div>}
        {errors}{empty}
        {current && runActions(current)}
      </header>
      {current && <div className="audit-report-body" key={current.id}>
        <section className="audit-report-section audit-executive">
          <h2 className="audit-section-label"><ClipboardCheck aria-hidden="true"/>{advisory.findings.length ? advisory.headline : report?.value ? headline : 'Executive summary'}</h2>
          {advisory.findings.length > 0 && <p>The AI review identified potential issues in the saved audit scope.</p>}
          {report?.error ? <p role="alert">{report.error}</p> : reportMessage ? <p role="status">{reportMessage}</p> :
            <div className={publication ? 'audit-observation-summary' : 'audit-local-summary'}>
              {publication && <h3 className="audit-section-label"><ListChecks aria-hidden="true"/>Deterministic observations</h3>}
              {(!publication || concerns.length > 0 || coverage.length > 0) && <p>
                {(!publication || concerns.length > 0) && summaryText}
                {!publication && inconclusiveCount > 0 && ` ${inconclusiveCount} ${inconclusiveCount === 1 ? 'check' : 'checks'} could not reach a conclusion.`}
                {coverage.length > 0 && ` Coverage was limited by ${list.format(coverage.slice(0, 3).map(note => note.topic))}.`}
              </p>}
              <dl className="audit-executive-counts" aria-label="Review summary">
                <div><dt>Analytical {concerns.length === 1 ? 'concern' : 'concerns'}</dt><dd data-tone={concerns.length ? 'error' : undefined}>{concerns.length}</dd></div>
                <div><dt>Inconclusive checks</dt><dd data-tone={inconclusiveCount ? 'warning' : undefined}>{inconclusiveCount}</dd></div>
                <div><dt>Passed checks</dt><dd data-tone={outcomes.passed.length ? 'success' : undefined}>{outcomes.passed.length}</dd></div>
              </dl>
            </div>}
        </section>
        {report?.value && (!publication || concerns.length > 0) && <section className="audit-report-section">
          <h2 className="audit-section-label audit-attention"><TriangleAlert aria-hidden="true"/>Requires attention</h2>
          {concerns.length ? concerns.map(concern => <article className="audit-concern" key={concern.rule}>
            <div className="audit-concern-heading">
              <h3>{concern.title}</h3>
              <span>{concern.cellIds.length === 1 ? cellName(concern.cellIds[0]) :
                concern.cellIds.length > 1 ? `${concern.cellIds.length} cited cells` : 'Recorded evidence'}</span>
            </div>
            <p className="audit-concern-measure">{concern.measurements[0]}{concern.entries.length > 1 && <span> · {concern.entries.length} related checks</span>}</p>
            <p>{concern.guidance}</p>
            <div className="audit-concern-controls">
              {evidenceLinks(concern.cellIds)}
              <Accordion className="audit-concern-evidence"><AuditSection title="View evidence">
                {concern.entries.map((finding, i) => <div key={i} className="audit-finding-evidence">
                  <h4>{finding.evidence.cell_id ? cellName(finding.evidence.cell_id) : `Evidence ${i + 1}`}</h4>
                  <Observations values={finding.observation}/>
                  <Fields values={finding.evidence}/>
                </div>)}
              </AuditSection></Accordion>
            </div>
          </article>) : <p>{inconclusiveCount ? 'Review the evidence gaps below before drawing conclusions.' : 'There are no analytical findings to inspect.'}</p>}
        </section>}
        <section className="audit-report-section audit-advisory-section" aria-label="AI advisory review">
          <div className="audit-advisory-heading">
            <h2 className="audit-section-label"><Sparkles aria-hidden="true"/>{advisory.findings.length ? 'AI advisory findings' : 'AI review'}</h2>
            <ReviewStatus status={advisoryStatus}>{advisoryLabel}</ReviewStatus>
          </div>
          {phaseText ? <p role="status">{phaseText}</p> : advisoryLoading ? <p role="status">Loading AI review…</p> :
            advisoryRead?.error ? <p role="status">The saved AI review could not be loaded. Refresh audit history to try again.</p> :
            (advisory.status !== 'completed' || !advisory.findings.length) &&
              <p role="status">{failedText ?? advisory.message}</p>}
          {issue && <p className="inline-error" role="alert">{issue}</p>}
          {advisoryControls && <div className="audit-actions">{advisoryControls}</div>}
          {publication && advisory.findings.map((finding, i) => {
            const references = resolveAdvisoryEvidence(publication, finding.evidence_ids, scope?.value, report?.value);
            const destinations = [...new Set(references.flatMap(reference => reference.cellIds))];
            const primary = destinations.find(id => blocks.some(block => block.id === id)) ?? destinations[0];
            return <article key={i} className="audit-advisory-finding">
              <h3>{finding.statement}</h3>
              <p>{finding.explanation}</p>
              {finding.suggested_correction && <p className="audit-advisory-recommendation"><strong>Recommendation</strong> {finding.suggested_correction}</p>}
              <div className="audit-concern-controls">
                {primary && cellLink(primary, 'Inspect cell', true)}
                <Accordion className="audit-concern-evidence"><AuditSection title="View supporting evidence" icon={FileSearch}>
                  {references.map(({ id, reference, check, record, cellIds }) => {
                    const pinned = reference.kind === 'cell' ? scope?.value?.cells.find(cell => cell.cell_id === reference.cell_id) : undefined;
                    return <div className="audit-advisory-citation" key={id}>
                      <h4>{reference.kind === 'cell' ? cellName(reference.cell_id) :
                        reference.kind === 'check' ? (check ? findingTitle(check) : 'Recorded check') : 'Pinned evidence record'}</h4>
                      {cellIds.map(cell => <span key={cell}>{cellLink(cell)}</span>)}
                      {pinned?.saved_revision != null && <pre>{pinned.saved_revision}</pre>}
                      {check && <Observations values={check.observation}/>}
                      {record && <Fields values={{ operation: record.operation_type, result: record.result_id,
                        source_status: record.source_status, output_status: record.output_status }}/>}
                      {reference.kind === 'record' && !record && <p>{scope ? 'Record details unavailable.' : 'Waiting for pinned scope.'}</p>}
                      {reference.kind === 'check' && !check && <p>{report ? 'Check details unavailable.' : 'Waiting for recorded checks.'}</p>}
                      <small className="audit-citation-id">{id}</small>
                    </div>;
                  })}
                  {finding.limitations.length > 0 && <><h4>Advisory limitations</h4>
                    <ul>{finding.limitations.map((limit, j) => <li key={j}>{limit}</li>)}</ul></>}
                </AuditSection></Accordion>
              </div>
            </article>;
          })}
        </section>
        {!publication && <section className="audit-report-section">
          <h2 className="audit-section-label"><ShieldAlert aria-hidden="true"/>Audit coverage and limitations</h2>
          {coverageDetails}
        </section>}
        <Accordion className="audit-technical"><AuditSection icon={Settings2} title={report?.value ? `Technical report · ${reportFindings.length} ${reportFindings.length === 1 ? 'check' : 'checks'}` : 'Technical report'}>
          {publication && <>
            <h3>AI review details</h3>
            {technical ? <Fields values={{ provider: 'Codex', model: technical.model,
              execution_duration: `${(technical.duration_ms / 1000).toLocaleString(undefined, { maximumFractionDigits: 2 })} s`,
              input_tokens: technical.token_usage.input_tokens.toLocaleString(),
              output_tokens: technical.token_usage.output_tokens.toLocaleString(),
              cached_input_tokens: technical.token_usage.cached_input_tokens.toLocaleString(),
              cache_write_input_tokens: technical.token_usage.cache_write_input_tokens?.toLocaleString(),
              reasoning_output_tokens: technical.token_usage.reasoning_output_tokens.toLocaleString() }}/>
              : <p>Provider, model, duration, and token usage were not recorded for this saved review.</p>}
          </>}
          <Accordion multiple>
            {publication && <AuditSection icon={ShieldAlert} title="Audit coverage and limitations">{coverageDetails}</AuditSection>}
            {(Object.keys(outcomeLabel) as AuditOutcome[]).map(outcome => outcomes[outcome].length > 0 &&
              <AuditSection key={outcome} title={`${outcomeLabel[outcome]} checks · ${outcomes[outcome].length}`}>{checkGroup(outcomes[outcome])}</AuditSection>)}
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
        </AuditSection></Accordion>
        {publication && <p className="audit-advisory-note">AI findings are advisory interpretations. Verify them against the evidence.</p>}
      </div>}
    </section>}
    {visible && current?.freshness === 'current' && current.id === disclosingId &&
      <NotebookAdvisoryDialog key={current.id} auditId={current.id} onClose={() => setDisclosingId('')}
        onAuthorize={(consentId, reloadOff) => void startAdvisory(current.id, consentId, reloadOff)}/>}
  </>;
}
