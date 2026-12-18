import { Table, TableHeader, TableBody, TableRow, TableHead, TableCell, TableEmpty } from './components/ui/table';
import { Fragment, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import type { KeyboardEvent, MouseEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { Button, IconButton } from './components/ui/button';
import { ButtonGroup } from './components/ui/button-group';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger } from './components/ui/context-menu';
import { Combobox, ComboboxContent, ComboboxItem, ComboboxList, ComboboxTrigger } from './components/ui/combobox';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { ConfirmationDialog } from './components/ui/dialog';
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from './components/ui/empty';
import { Input } from './components/ui/input';
import { InputGroupInput, SearchInputGroup } from './components/ui/input-group';
import { Breadcrumb, BreadcrumbItem, BreadcrumbLink, BreadcrumbList, BreadcrumbPage, BreadcrumbSeparator } from './components/ui/breadcrumb';
import { Popover, PopoverContent, PopoverTitle } from './components/ui/popover';
import { ChoiceSelect, Select } from './components/ui/select';
import { Textarea } from './components/ui/textarea';
import { CodeEditor, CodePreview } from './components/CodeEditor';
import type { CodeEditorHandle } from './components/CodeEditor';
import { Tooltip, TooltipContent, TooltipTrigger } from './components/ui/tooltip';
import { Markdown } from './Markdown';
import { NotebookAuditResults } from './NotebookAuditResults';
import { NotebookAuditDialog } from './NotebookAuditDialog';
import { orderedAuditTargets, toggleAuditMark } from './notebookAudit';
import type { AuditContext, AuditRun } from './notebookAudit';
import { decideDeletePress, decideNotebookKey } from './notebookKeys';
import { createNotebookSqlCompletion } from './notebookSqlCompletion';
import { createNotebookPythonCompletion, createNotebookPythonHelp, staticPythonCompletion } from './notebookPythonCompletion';
import { runCodeSequence, selectedCodeRange } from './notebookRun';
import type { CodeRunStatus } from './notebookRun';
import { filterNotebooks, sortNotebooks } from './notebookHome';
import { describeNotebookExecution, notebookExecutionLabel, registeredSourceName } from './notebookProvenance';
import { NotebookChartBlock } from './NotebookChartBlock';
import { NotebookSummary } from './NotebookSummary';
import { NotebookKernelControl, type KernelRuntimeStatus } from './NotebookKernelControl';
import { NotebookAnalysisForm } from './NotebookAnalysisForm';
import { buildNotebookRequest, configurationFromExecution, defaultConfiguration } from './notebookAnalysis';
import type { Column, Configuration } from './notebookAnalysis';
import { nextResultPage, previousResultPage, resultRowRange, savedResultPage } from './notebookResultPage';
import type { ResultPage } from './notebookResultPage';
import { BookOpen, BookmarkCheck, Check, ChevronDown, CircleX, Clock3, Code2, Ellipsis, LoaderCircle, Play, Plus, Square, Type } from 'lucide-react';

type Execution = { id: string; dataset_id: string; operation_type: string; parameters: string; started_at: string; completed_at: string | null; status: string; result_row_count: number | null; error_summary: string | null; duckdb_version: string | null; source_fingerprint: string };
type Result = { execution: Execution; columns: { name: string; data_type: string }[]; rows: (string | null)[][]; total_rows: number | null; has_more: boolean; restored?: boolean };
type Block = { id: string; notebook_id: string; position: number; kind: 'markdown' | 'code' | 'result' | 'chart'; content: string; language: 'python' | 'sql' | null; execution_id: string | null; created_at: string; updated_at: string };
type Notebook = { id: string; title: string; created_at: string; updated_at: string; blocks: Block[] };
type Summary = { id: string; title: string; updated_at: string; block_count: number };
type ImportReport = { notebook_id: string; imported_cells: number; omissions: string[] };
type ExportReport = { exported_cells: number; omissions: string[] };
const eagerCodePreviewLimit = 64 * 1024;
type Source = { id: string; name: string; status: string };
type PythonEnvironment = { path: string; version: string };
type PythonRuntime = { status: KernelRuntimeStatus; python: string | null; environment: string | null; generation?: string | null; notebookId?: string };
type PythonOutput = { kind: string; text: string; mime?: string; data?: string; columns?: string[]; rows?: string[][]; truncated?: boolean };
type PythonResult = { execution_id: string; status: string; count: number | null; outputs: PythonOutput[]; duration_ms: number; python: string; restored?: boolean; recorded_code?: string };
type SavedCodeOutput = { block_id: string; execution_id: string; kind: 'sql' | 'python'; code: string; status: string; value: unknown };
type OutputUsage = { total_bytes: number; reclaimable_bytes: number; reclaimable_blobs: number };
const numericColumnType = /^(?:integer|decimal)$/;

export function codeExecutionForBlock(executions: Execution[], blockId: string): Execution | undefined {
  return executions.find(execution => {
    if (execution.operation_type !== 'sql') return false;
    try { return JSON.parse(execution.parameters).code_block_id === blockId; } catch { return false; }
  });
}

export function SqlCodePanel({ sqlText, sources, result, execution, error, running, disabled, canCancel, resultName, onResultNameChange, onRun, onCancel }: {
  sqlText: string; sources: Source[];
  result?: Result; execution?: Execution; error?: string; running: boolean; disabled: boolean; canCancel: boolean;
  resultName?: string; onResultNameChange?: (name: string) => void;
  onRun: () => void; onCancel: () => void;
}) {
  const recorded = (() => { try { return JSON.parse(execution?.parameters ?? '{}') as { version?: number; sql?: string; result_name?: string; inputs?: { dataset_id: string; source_fingerprint: string; representation_id?: string }[]; result_inputs?: { result_id: string; execution_id: string }[] }; } catch { return {}; } })();
  const recordedSql = recorded.sql;
  const boundInputs = Array.isArray(recorded.inputs) ? recorded.inputs : [];
  const duration = execution?.completed_at ? Date.parse(execution.completed_at) - Date.parse(execution.started_at) : NaN;
  return <div className="notebook-sql-panel">
    <div className="notebook-sql-controls"><label>Result name <Input value={resultName ?? ''} placeholder="Auto: stable cell name" disabled={running || disabled} onChange={event => onResultNameChange?.(event.target.value)}/></label></div>
    <div className="notebook-sql-controls"><Button type="button" variant="secondary" size="small" loading={running} disabled={disabled || !sqlText.trim()} onClick={onRun}>{running ? 'Running…' : 'Run SQL'}</Button>{running && <Button type="button" variant="ghost" size="small" disabled={!canCancel} onClick={onCancel}>Cancel</Button>}</div>
    <details className="notebook-sql-disclosure"><summary>SQL access and trust</summary><p>Runs locally with your account's privileges. DuckDB read-only settings are not an OS sandbox. Registered datasets and published results are available by name. Complete results within the 8 MiB analytical budget are published; display previews stay bounded.</p></details>
    {running && <p role="status">Running SQL…</p>}
    {error && <p className="inline-error" role="alert">{error}</p>}
    {execution && <p className="notebook-muted">Latest run: {execution.status} · {Number.isFinite(duration) && duration >= 0 ? `${duration} ms` : 'duration unavailable'} · {boundInputs.length > 1 ? boundInputs.length + ' datasets' : sources.find(source => source.id === execution.dataset_id)?.name ?? 'Source unavailable'}{recordedSql !== sqlText ? ' · Code changed since run' : ''}</p>}
    {result && (recorded.version === 4 || !result.has_more) && recorded.result_name && <p className="notebook-muted">Published as <code>{recorded.result_name}</code>.</p>}
    {result && <><div className="table-scroll"><Table><TableHeader><TableRow>{result.columns.map((column, index) => <TableHead key={index} className={numericColumnType.test(column.data_type) ? 'notebook-number' : undefined}>{column.name}</TableHead>)}</TableRow></TableHeader><TableBody>{result.rows.map((row, index) => <TableRow key={index}>{row.map((value, column) => <TableCell key={column} className={numericColumnType.test(result.columns[column]?.data_type ?? '') ? 'notebook-number' : undefined}>{value ?? <span className="null-value">null</span>}</TableCell>)}</TableRow>)}</TableBody></Table>{!result.rows.length && <TableEmpty>No rows in the display preview.</TableEmpty>}</div><p className="notebook-muted">{result.rows.length} of {result.total_rows ?? result.rows.length} rows shown{result.has_more ? recorded.version === 4 ? ' | bounded display preview; complete named result was published separately' : ' | truncated legacy output; not a complete result' : ' | complete query output'}. {result.restored ? 'Stored output from an earlier execution; no query was run.' : 'Output saved with this execution.'}</p></>}
    {execution && <details><summary>SQL execution details</summary><small>Execution ID: {execution.id}<br/>DuckDB: {execution.duckdb_version ?? 'Unavailable'}</small>{boundInputs.length ? boundInputs.map(input => <div key={input.dataset_id}><small>Dataset ID: {input.dataset_id}<br/>Source fingerprint: {input.source_fingerprint}<br/>Representation ID: {input.representation_id ?? 'Unavailable'}</small></div>) : <small><br/>Source fingerprint: {execution.source_fingerprint}</small>}<pre>{recordedSql}</pre></details>}
  </div>;
}

export function PythonCodePanel({ selected, result, error, running, code }: {
  selected: string;
  result?: PythonResult; error?: string; running: boolean; code: string;
}) {
  return <div className="notebook-sql-panel notebook-python-panel">
    <details className="notebook-sql-disclosure"><summary>Python access and trust</summary><p>Use <code>dataforge.dataset(name)</code> or <code>dataforge.result(name)</code> with a name or stable handle. Publish a complete DataFrame with <code>dataforge.publish("name", frame)</code>. Inputs above the 8 MiB per-table or 16 MiB combined budget fail explicitly. DataFrames carry provenance in <code>df.attrs["dataforge"]</code>.</p><p>For native file reads, <code>pd.read_csv("name.csv")</code> works when registered files share a folder. For different folders or duplicate filenames, use <code>pd.read_csv(dataforge.file(name))</code> with a unique name or stable handle. Direct file reads are not bounded transfers; only <code>dataforge.file()</code> requests are recorded as source references.</p><p>Trusted Python runs locally with your account's full file and network privileges. Variables persist until kernel restart. Tables, PNG/JPEG images, and plain text are shown; executable HTML is never rendered.</p></details>
    {!selected && !error && <p className="notebook-muted">No compatible Python was found automatically. Open Notebook options, then Python environment, then Choose executable, or install ipykernel and jupyter_client in a Python on PATH.</p>}
    {running && <p role="status">Running Python…</p>}{error && <p className="inline-error" role="alert">{error}</p>}
    {result && <><p className="notebook-muted">{result.status} · In [{result.count ?? ' '}] · {result.duration_ms} ms · Python {result.python}{result.recorded_code !== undefined && result.recorded_code !== code ? ' · Code changed since run' : ''}{result.restored ? ' · Stored output; kernel state was not restored' : ''}</p>{result.outputs.map((output,index) => <PythonOutputView key={index} output={output}/>)}</>}
  </div>;
}

export function PythonOutputView({ output }: { output: PythonOutput }) {
  if (output.kind === 'table' && output.columns?.length && output.rows) return <div className="notebook-python-rich"><div className="table-scroll"><Table><TableHeader><TableRow>{output.columns.map((name,index) => <TableHead key={index}>{name}</TableHead>)}</TableRow></TableHeader><TableBody>{output.rows.map((row,index) => <TableRow key={index}>{row.map((cell,column) => <TableCell key={column} title={cell}>{cell}</TableCell>)}</TableRow>)}</TableBody></Table>{!output.rows.length && <TableEmpty>Empty DataFrame</TableEmpty>}</div>{output.truncated && <p className="notebook-muted">Showing the first 200 rows and 64 columns.</p>}{output.text && <details><summary>Plain text</summary><pre className="notebook-python-output">{output.text}</pre></details>}</div>;
  if (output.kind === 'image' && (output.mime === 'image/png' || output.mime === 'image/jpeg') && output.data && /^[A-Za-z0-9+/=]+$/.test(output.data)) return <div className="notebook-python-rich"><img className="notebook-python-image" src={`data:${output.mime};base64,${output.data}`} alt={output.text || 'Python image output'}/>{output.text && <details><summary>Plain text</summary><pre className="notebook-python-output">{output.text}</pre></details>}</div>;
  return <pre className={`notebook-python-output notebook-python-${output.kind}`}>{output.text}</pre>;
}

function InsertionSlot({ disabled, insert, location }: { disabled: boolean; insert: (kind: 'code' | 'markdown') => void; location: string }) {
  return <div className="notebook-insertion"><div className="notebook-insertion-actions"><Button variant="secondary" size="small" className="notebook-insert-button" type="button" aria-label={`Insert Code ${location}`} title={`Insert Code ${location}`} disabled={disabled} onClick={() => insert('code')}><Code2 aria-hidden="true"/></Button><Button variant="secondary" size="small" className="notebook-insert-button" type="button" aria-label={`Insert Text ${location}`} title={`Insert Text ${location}`} disabled={disabled} onClick={() => insert('markdown')}><Type aria-hidden="true"/></Button></div></div>;
}

export function CodeGutter({ number, state, marked = false, disabled, onRun, onStop }: { number: number; state?: CodeRunStatus; marked?: boolean; disabled: boolean; onRun: () => void; onStop: () => void }) {
  const running = state === 'running';
  const StatusIcon = state === 'completed' ? Check : state === 'failed' || state === 'cancelled' ? CircleX : state === 'queued' ? Clock3 : running ? LoaderCircle : null;
  return <div className="notebook-code-gutter">
    <IconButton label={`${running ? 'Stop' : 'Run'} code cell ${number}`} disabled={disabled && !running} onClick={event => { event.stopPropagation(); if (running) onStop(); else onRun(); }}>{running ? <Square aria-hidden="true"/> : <Play aria-hidden="true"/>}</IconButton>
    <span className="notebook-gutter-status" role="status">{StatusIcon && <Tooltip><TooltipTrigger render={<span tabIndex={0} aria-label={`Code cell ${number} ${state}`} className={`notebook-gutter-icon status-${state}`} />}><StatusIcon aria-hidden="true" className={running ? 'motion-safe:animate-spin' : undefined}/></TooltipTrigger><TooltipContent>{state}</TooltipContent></Tooltip>}</span>
    {marked && <span className="notebook-audit-gutter-mark" role="img" aria-label="Marked for audit"><BookmarkCheck aria-hidden="true"/></span>}
  </div>;
}

const isEditableCell = (block: Block) => block.kind === 'code' || block.kind === 'markdown';

function message(error: unknown) {
  if (error && typeof error === 'object' && 'message' in error && typeof error.message === 'string') return error.message;
  if (typeof error === 'string') { try { return message(JSON.parse(error)); } catch { return error; } }
  return 'The notebook operation could not be completed.';
}

function hasErrorCode(error: unknown, code: string): boolean {
  if (typeof error === 'string') {
    try { return hasErrorCode(JSON.parse(error), code); } catch { return false; }
  }
  return !!error && typeof error === 'object' && 'code' in error && error.code === code;
}

function ResultBlock({ executionId, execution: historyExecution, sources, initialResult }: { executionId: string; execution?: Execution; sources: Source[]; initialResult?: Result }) {
  const [result, setResult] = useState<Result | null>(initialResult ?? null);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(false);
  const [loaded, setLoaded] = useState(!!initialResult);
  const [page, setPage] = useState<ResultPage | null>(initialResult ? savedResultPage(initialResult.execution.parameters) : null);
  const [retryPage, setRetryPage] = useState<ResultPage | null>(null);
  const requestSerial = useRef(0);
  const pending = useRef(false);
  useEffect(() => {
    setResult(initialResult ?? null); setError(''); setLoading(false); setLoaded(!!initialResult);
    setPage(initialResult ? savedResultPage(initialResult.execution.parameters) : null); setRetryPage(null);
    return () => { requestSerial.current++; pending.current = false; };
  }, [executionId]);
  async function loadPage(target?: ResultPage) {
    if (pending.current) return;
    pending.current = true;
    const serial = ++requestSerial.current;
    setLoading(true); setError(''); setRetryPage(target ?? null);
    try {
      const value = await invoke<Result>('get_execution_result', { executionId, ...(target ? { page: target } : {}) });
      if (serial !== requestSerial.current) return;
      setResult(value); setPage(target ?? savedResultPage(value.execution.parameters)); setLoaded(true); setRetryPage(null);
    } catch (failure) {
      if (serial === requestSerial.current) setError(message(failure));
    } finally {
      if (serial === requestSerial.current) { pending.current = false; setLoading(false); }
    }
  }
  const execution = result?.execution ?? historyExecution;
  const description = execution && describeNotebookExecution(execution);
  const shownPage = page ?? savedResultPage(execution?.parameters ?? '{}');
  const previous = result && previousResultPage(shownPage);
  const next = result && nextResultPage(shownPage, result.has_more);
  const pageSizes = [25, 50, 100, 200].includes(shownPage.limit) ? [25, 50, 100, 200] : [shownPage.limit, 25, 50, 100, 200].sort((a, b) => a - b);
  return <div className="notebook-output">
    <div className="notebook-result-meta"><div className="notebook-result-identity"><strong>{description?.operation ?? 'Saved execution'}</strong><span>{execution ? `Registered source: ${registeredSourceName(execution, sources)}` : 'Source unavailable'}</span></div>{description && <span className="notebook-result-summary">{description.summary}</span>}<small>{execution?.result_row_count ?? '—'} recorded rows{execution && <> · {new Date(execution.started_at).toLocaleString()}</>}</small></div>
    {!loaded && !loading && !error && <div className="notebook-unavailable"><p>Load replays the saved operation against its pinned representation.</p><Button variant="secondary" size="small" onClick={() => void loadPage()}>Load result</Button></div>}
    {loading && <p className="notebook-muted" role="status">{result ? 'Loading another page… Previous page remains visible.' : 'Replaying saved execution…'}</p>}
    {result && <>
      <div className="table-scroll"><Table><TableHeader><TableRow>{result.columns.map((column, i) => <TableHead key={i} className={numericColumnType.test(column.data_type) ? 'notebook-number' : undefined} title={column.name}><span>{column.name}</span><small>{column.data_type}</small></TableHead>)}</TableRow></TableHeader><TableBody>{result.rows.map((row, i) => <TableRow key={i}>{row.map((value, j) => <TableCell key={j} className={numericColumnType.test(result.columns[j]?.data_type ?? '') ? 'notebook-number' : undefined} title={value ?? undefined}>{value ?? <span className="null-value">null</span>}</TableCell>)}</TableRow>)}</TableBody></Table>{!result.rows.length && <TableEmpty>{shownPage.offset ? 'No rows at this offset.' : 'No rows matched this operation.'}</TableEmpty>}</div>
      <div className="notebook-result-page"><span role="status">{resultRowRange(shownPage, result.rows.length, result.has_more)}</span><div className="notebook-result-page-actions"><label>Page size <Select value={shownPage.limit} disabled={loading} onChange={event => void loadPage({ offset: 0, limit: Number(event.target.value) })}>{pageSizes.map(size => <option key={size} value={size}>{size}</option>)}</Select></label><Button variant="secondary" size="small" disabled={loading || !previous} onClick={() => previous && void loadPage(previous)}>Previous</Button><Button variant="secondary" size="small" disabled={loading || !next} onClick={() => next && void loadPage(next)}>Next</Button></div></div>
      <p className="notebook-muted">{result === initialResult ? 'From the latest execution. Reopening this notebook loads the result by replay.' : 'Replayed from the pinned representation, not a saved snapshot.'} Without a saved sort, row order may vary between pages.</p>
    </>}
    {error && <div className="notebook-unavailable"><p role="alert">{result ? 'Could not load the requested page. The previous page remains visible.' : 'Result unavailable.'} {error}</p><Button variant="secondary" size="small" onClick={() => void loadPage(retryPage ?? undefined)}>Retry result</Button></div>}
    <details><summary>Execution details</summary><small>Execution ID: {executionId}{execution && <><br/>Dataset ID: {execution.dataset_id}<br/>Source fingerprint: {execution.source_fingerprint}<br/>Recorded status: {execution.status}<br/>Engine: {execution.duckdb_version ? `DuckDB ${execution.duckdb_version}` : 'Unavailable'}</>}</small>{execution && <><div>Original parameters</div><pre>{execution.parameters}</pre></>}</details>
  </div>;
}

export default function NotebookWorkspace({ active, onDirtyChange, onResultsChange, projectId, projectName, sources, catalogRevision = 0, citationTarget, auditInspectorTarget, auditReportOpen, setAuditReportOpen, onShowAudit, onShowNotebook }: { active: boolean; onDirtyChange: (dirty: boolean) => void; onResultsChange: () => void; projectId: string; projectName?: string; sources: Source[]; catalogRevision?: number; citationTarget?: { serial: number; notebookId: string; cellId: string } | null; auditInspectorTarget?: HTMLElement | null; auditReportOpen: boolean; setAuditReportOpen: (open: boolean) => void; onShowAudit?: () => boolean; onShowNotebook?: () => void }) {
  const pythonPreferenceKey = `dataforge.notebook.python:${projectId}`;
  const [notebooks, setNotebooks] = useState<Summary[]>([]);
  const [listStatus, setListStatus] = useState<'loading' | 'retrying' | 'ready' | 'error'>('loading');
  const [listError, setListError] = useState('');
  const [notebook, setNotebook] = useState<Notebook | null>(null);
  const [interchangeNotice, setInterchangeNotice] = useState<{ notebookId: string | null; text: string; omissions: string[] } | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [languages, setLanguages] = useState<Record<string, 'python' | 'sql'>>({});
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<'modified' | 'name'>('modified');
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameTitle, setRenameTitle] = useState('');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [auditMarkedIds, setAuditMarkedIds] = useState<string[]>([]);
  const [auditDraft, setAuditDraft] = useState<AuditRun | null>(null);
  const [auditObjective, setAuditObjective] = useState('');
  const [auditContext, setAuditContext] = useState<AuditContext[]>([]);
  const [auditDialogOpen, setAuditDialogOpen] = useState(false);
  const [auditBusy, setAuditBusy] = useState(false);
  const [auditError, setAuditError] = useState('');
  const [auditNotice, setAuditNotice] = useState('');
  const [confirmedAudit, setConfirmedAudit] = useState<AuditRun | null>(null);
  const notebookViewport = useRef<HTMLDivElement>(null);
  const notebookOverflowButton = useRef<HTMLButtonElement>(null);
  const openSettingsAfterMenu = useRef(false);
  const [notebookSettingsOpen, setNotebookSettingsOpen] = useState(false);
  const notebookScroll = useRef(0);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [executions, setExecutions] = useState<Execution[]>([]);
  const [executionId, setExecutionId] = useState('');
  const [analysisSourceId, setAnalysisSourceId] = useState('');
  const [columns, setColumns] = useState<Column[]>([]);
  const [schemaLoading, setSchemaLoading] = useState(false);
  const [schemaError, setSchemaError] = useState('');
  const [configuration, setConfiguration] = useState<Configuration>(defaultConfiguration);
  const [targetResultId, setTargetResultId] = useState<string | null>(null);
  const [analysisRunId, setAnalysisRunId] = useState<string | null>(null);
  const pendingAnalysis = useRef<string | null>(null);
  const [analysisCanCancel, setAnalysisCanCancel] = useState(false);
  const [analysisNotice, setAnalysisNotice] = useState('');
  const [analysisError, setAnalysisError] = useState('');
  const [analysisResult, setAnalysisResult] = useState<Result | null>(null);
  const [chartOutputRevision, setChartOutputRevision] = useState(0);
  const [chartFailure, setChartFailure] = useState<{ blockId: string; executionId: string; message: string } | null>(null);
  const [sqlExecutions, setSqlExecutions] = useState<Execution[]>([]);
  const [sqlResults, setSqlResults] = useState<Record<string, Result>>({});
  const [sqlResultNames, setSqlResultNames] = useState<Record<string, string>>({});
  const [sqlErrors, setSqlErrors] = useState<Record<string, string>>({});
  const [sqlRunId, setSqlRunId] = useState<string | null>(null);
  const [sqlRunningBlock, setSqlRunningBlock] = useState<string | null>(null);
  const [sqlCanCancel, setSqlCanCancel] = useState(false);
  const pendingSql = useRef<string | null>(null);
  const [pythonEnvironments, setPythonEnvironments] = useState<PythonEnvironment[]>([]);
  const [pythonPath, setPythonPath] = useState('');
  const readyPythonPath = pythonEnvironments.some(environment => environment.path === pythonPath) ? pythonPath : '';
  const [pythonResults, setPythonResults] = useState<Record<string, PythonResult>>({});
  const [pythonErrors, setPythonErrors] = useState<Record<string, string>>({});
  const [pythonRunningBlock, setPythonRunningBlock] = useState<string | null>(null);
  const [pythonRuntime, setPythonRuntime] = useState<PythonRuntime>({ status: 'stopped', python: null, environment: null });
  const [pythonRestarting, setPythonRestarting] = useState(false);
  const [kernelFailure, setKernelFailure] = useState<{ scope: string; detail: string } | null>(null);
  const [summaryExecutionRevision, setSummaryExecutionRevision] = useState(0);
  const [cellRuns, setCellRuns] = useState<Record<string, CodeRunStatus>>({});
  const [outputUsage, setOutputUsage] = useState<OutputUsage | null>(null);
  const [pendingOutputAction, setPendingOutputAction] = useState<'clear-all' | 'cleanup' | null>(null);
  const [runAllProgress, setRunAllProgress] = useState<{ current: number; total: number } | null>(null);
  const executionLock = useRef(false);
  const stopRunAllRequested = useRef(false);
  const pendingPython = useRef(false);
  const pythonInvokeStarted = useRef(false);
  const [title, setTitle] = useState('');
  const [busy, setBusy] = useState(false);
  const [savingNotebook, setSavingNotebook] = useState(false);
  const [error, setError] = useState('');
  const [deleteArmed, setDeleteArmed] = useState<string | null>(null);
  const [pendingDelete, setPendingDelete] = useState<{ kind: 'notebook' | 'cell'; id: string; title?: string } | null>(null);
  const deleteTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const listRequest = useRef(0);
  const listPending = useRef(false);
  const cellRefs = useRef<Record<string, HTMLElement | null>>({});
  const textEditorRef = useRef<HTMLTextAreaElement | null>(null);
  const codeEditorRef = useRef<CodeEditorHandle | null>(null);
  const sqlCompletion = useMemo(
    () => createNotebookSqlCompletion(projectId),
    [projectId, sources, catalogRevision],
  );
  const editingBlock = notebook?.blocks.find(block => block.id === editingId);
  const editingLanguage = active && !auditReportOpen && editingBlock?.kind === 'code'
    ? languages[editingBlock.id] ?? editingBlock.language ?? 'python'
    : null;
  const editingSql = editingLanguage === 'sql';
  const notebookId = notebook?.id;
  const kernelScopeKey = JSON.stringify([projectId, notebookId, pythonPath]);
  const kernelGeneration = !busy && !pythonRestarting && pythonRuntime.status === 'idle'
    && pythonRuntime.notebookId === notebookId && pythonRuntime.environment === readyPythonPath ? pythonRuntime.generation : null;
  const pythonScope = useMemo(
    () => notebookId && kernelGeneration
      ? { projectId, notebookId, python: readyPythonPath, generation: kernelGeneration }
      : null,
    [projectId, notebookId, readyPythonPath, kernelGeneration],
  );
  const pythonCompletion = useMemo(() => pythonScope
    ? createNotebookPythonCompletion(pythonScope) : staticPythonCompletion, [pythonScope]);
  const pythonHelp = useMemo(() => pythonScope ? createNotebookPythonHelp(pythonScope) : undefined, [pythonScope]);
  const summaryRuntime = pythonRuntime.notebookId === notebookId ? pythonRuntime : null;
  const summaryKernelStatus = pythonRestarting ? 'restarting' : pythonRunningBlock ? 'running'
    : summaryRuntime?.environment && summaryRuntime.environment !== readyPythonPath ? 'other environment'
      : summaryRuntime?.status ?? 'stopped';
  useEffect(() => {
    if (editingSql) void sqlCompletion.prefetch();
  }, [editingSql, sqlCompletion]);
  const renameInputRef = useRef<HTMLInputElement | null>(null);
  const cursor = useRef<Record<string, [number, number]>>({});
  const failedAutoSave = useRef(false);
  const dirty = Object.keys(drafts).length > 0 || Object.keys(languages).length > 0 || (!!notebook && title !== notebook.title) || (!!renamingId && renameTitle !== notebooks.find(item => item.id === renamingId)?.title);

  useEffect(() => { onDirtyChange(dirty); }, [dirty, onDirtyChange]);
  useEffect(() => { if (!active) void invoke('close_notebook_python').catch(() => {}); }, [active]);
  useEffect(() => {
    if (!active || !notebook) { setPythonRuntime({ status: 'stopped', python: null, environment: null }); return; }
    let current = true;
    let pending = false;
    const poll = () => {
      if (pending) return;
      pending = true;
      void invoke<PythonRuntime>('notebook_python_status', { notebookId: notebook.id })
        .then(status => { if (current) setPythonRuntime({ ...status, notebookId: notebook.id }); })
        .catch(() => { if (current) setPythonRuntime({ status: 'unavailable', python: null, environment: null, notebookId: notebook.id }); })
        .finally(() => { pending = false; });
    };
    poll(); const timer = window.setInterval(poll, 1000);
    return () => { current = false; window.clearInterval(timer); };
  }, [active, notebook?.id]);
  useEffect(() => { if (active && notebook) void refreshOutputUsage(); else setOutputUsage(null); }, [active, notebook?.id]);
  async function refreshOutputUsage() {
    try { setOutputUsage(await invoke<OutputUsage>('notebook_output_usage')); }
    catch (failure) { setOutputUsage(null); setError(message(failure)); }
  }
  useEffect(() => {
    if (!active || !editingId) return;
    const selection = cursor.current[editingId] ?? [0, 0];
    if (codeEditorRef.current) codeEditorRef.current.focus(selection);
    else {
      textEditorRef.current?.focus();
      textEditorRef.current?.setSelectionRange(...selection);
    }
  }, [active, editingId]);
  useEffect(() => { if (renamingId) requestAnimationFrame(() => renameInputRef.current?.focus()); }, [renamingId]);
  useEffect(() => () => { if (deleteTimer.current) clearTimeout(deleteTimer.current); }, []);
  async function refresh() {
    const request = ++listRequest.current;
    listPending.current = false;
    const notes = await invoke<Summary[]>('list_notebooks');
    if (request === listRequest.current) { setNotebooks(notes); setListStatus('ready'); setListError(''); }
  }
  async function loadList(mode: 'initial' | 'retry' | 'refresh') {
    if (listPending.current) return;
    listPending.current = true;
    const request = ++listRequest.current;
    if (mode !== 'refresh') setListStatus(mode === 'retry' ? 'retrying' : 'loading');
    try {
      const notes = await invoke<Summary[]>('list_notebooks');
      if (request !== listRequest.current) return;
      setNotebooks(notes); setListStatus('ready'); setListError('');
    } catch (e) {
      if (request !== listRequest.current) return;
      if (mode === 'refresh') setError(message(e));
      else { setListError(message(e)); setListStatus('error'); }
    } finally { if (request === listRequest.current) listPending.current = false; }
  }
  async function saveHomeRename() {
    if (!renamingId) return;
    if (renameTitle !== notebooks.find(item => item.id === renamingId)?.title) {
      await invoke('rename_notebook', { id: renamingId, title: renameTitle });
      await refresh();
    }
    setRenamingId(null);
  }
  useEffect(() => {
    if (!active) return;
    let current = true;
    void loadList(listStatus === 'ready' ? 'refresh' : listStatus === 'error' ? 'retry' : 'initial');
    invoke<Execution[]>('list_executions').then(runs => { if (current) { setExecutions(runs.filter(run => run.status === 'succeeded' && run.operation_type !== 'sql' && run.operation_type !== 'python')); setSqlExecutions(runs.filter(run => run.operation_type === 'sql')); } }).catch(e => { if (current) setError(message(e)); });
    void (async () => {
      const remembered = localStorage.getItem(pythonPreferenceKey);
      let saved: PythonEnvironment | null = null;
      if (remembered) {
        try { saved = await invoke<PythonEnvironment>('inspect_python_environment', { path: remembered }); }
        catch { /* Keep the project choice so it can be restored if the environment returns. */ }
      }
      const items = await invoke<PythonEnvironment[]>('python_environments').catch(() => []);
      if (!current) return;
      setPythonEnvironments(saved && !items.some(item => item.path === saved.path) ? [saved, ...items] : items);
      const resolved = saved?.path ?? remembered ?? items[0]?.path ?? '';
      setPythonPath(existing => existing || resolved);
      if (resolved && !localStorage.getItem(pythonPreferenceKey)) localStorage.setItem(pythonPreferenceKey, resolved);
    })();
    return () => { current = false; listRequest.current++; listPending.current = false; };
  }, [active, pythonPreferenceKey]);
  async function action(work: () => Promise<void>) {
    setBusy(true); setError('');
    try { await work(); } catch (e) { setError(message(e)); } finally { setBusy(false); }
  }
  useEffect(() => {
    if (!analysisRunId) return;
    let current = true;
    async function poll() {
      try {
        const id = await invoke<string | null>('active_execution');
        if (current) setAnalysisCanCancel(id === analysisRunId);
      } catch { /* The run reports its own error. */ }
    }
    void poll();
    const timer = window.setInterval(() => void poll(), 250);
    return () => { current = false; window.clearInterval(timer); };
  }, [analysisRunId]);
  useEffect(() => {
    if (!sqlRunId) return;
    let current = true;
    async function poll() { try { const id = await invoke<string | null>('active_execution'); if (current) setSqlCanCancel(id === sqlRunId); } catch { /* Run reports errors. */ } }
    void poll(); const timer = window.setInterval(() => void poll(), 250);
    return () => { current = false; window.clearInterval(timer); };
  }, [sqlRunId]);
  useEffect(() => {
    if (!analysisSourceId || !sources.some(source => source.id === analysisSourceId && source.status === 'ready')) {
      setColumns([]); setSchemaError(''); setSchemaLoading(false); return;
    }
    let current = true;
    setColumns([]); setSchemaError(''); setSchemaLoading(true);
    invoke<{ columns: Column[] }>('inspect_csv', { datasetId: analysisSourceId, limit: 1 })
      .then(value => { if (current) setColumns(value.columns); })
      .catch(error => { if (current) setSchemaError(message(error)); })
      .finally(() => { if (current) setSchemaLoading(false); });
    return () => { current = false; };
  }, [analysisSourceId, sources]);

  function editResult(block: Block, execution: Execution) {
    const saved = configurationFromExecution(execution.parameters);
    if (!saved) { setAnalysisError('This saved configuration cannot be edited here. Its result remains available.'); return; }
    setTargetResultId(block.id);
    setAnalysisSourceId(execution.dataset_id);
    setConfiguration(saved);
    setAnalysisError(''); setAnalysisNotice('Editing this result cell. Run to replace its execution reference.');
    requestAnimationFrame(() => document.getElementById('notebook-analysis')?.scrollIntoView({ block: 'nearest' }));
  }

  async function runAnalysis() {
    if (executionLock.current || pendingAnalysis.current || busy) return;
    let request: ReturnType<typeof buildNotebookRequest>;
    try { request = buildNotebookRequest(configuration, columns); }
    catch (error) { setAnalysisError(message(error)); return; }
    const id = crypto.randomUUID();
    executionLock.current = true;
    pendingAnalysis.current = id;
    setAnalysisRunId(id);
    setAnalysisCanCancel(false);
    setAnalysisNotice('');
    setAnalysisError('');
    setExecutionId('');
    try {
      const result = await invoke<Result>('run_analytics', {
        datasetId: analysisSourceId,
        executionId: id,
        request,
      });
      setAnalysisResult(result);
      setExecutions(current => [result.execution, ...current.filter(item => item.id !== result.execution.id)]);
      setExecutionId(result.execution.id);
      if (targetResultId) {
        await invoke('update_result_block', { id: targetResultId, executionId: result.execution.id });
        await reload(); setSelectedId(targetResultId);
        setAnalysisNotice('Result cell updated. Earlier execution remains in project history.');
      } else if (notebook) {
        const block = await invoke<Block>('add_block', { notebookId: notebook.id, kind: 'result', content: '', executionId: result.execution.id });
        await reload(); setSelectedId(block.id); setTargetResultId(block.id);
        setAnalysisNotice('Result added. Edit the parameters and run again to update this cell.');
      }
    } catch (error) {
      if (hasErrorCode(error, 'cancelled')) setAnalysisNotice('Operation cancelled.');
      else {
        setAnalysisNotice('');
        setAnalysisError(message(error));
      }
    } finally {
      executionLock.current = false;
      pendingAnalysis.current = null;
      setSummaryExecutionRevision(revision => revision + 1);
      setAnalysisRunId(null);
      setAnalysisCanCancel(false);
    }
  }

  async function cancelAnalysis() {
    if (!analysisRunId || pendingAnalysis.current !== analysisRunId || !analysisCanCancel) return;
    setAnalysisNotice('Cancellation requested.');
    try { await invoke('cancel_execution', { executionId: analysisRunId }); }
    catch (error) {
      if (pendingAnalysis.current !== analysisRunId || hasErrorCode(error, 'execution_missing')) return;
      setAnalysisNotice('');
      setAnalysisError(message(error));
    }
  }
  async function runSql(block: Block): Promise<'completed' | 'failed' | 'cancelled'> {
    if (pendingSql.current || !notebook) return 'failed';
    const sql = drafts[block.id] ?? block.content;
    const id = crypto.randomUUID();
    pendingSql.current = id; setSqlRunId(id); setSqlRunningBlock(block.id); setSqlCanCancel(false);
    setSqlErrors(current => ({ ...current, [block.id]: '' }));
    setSqlResults(current => { const next = { ...current }; delete next[block.id]; return next; });
    try {
      await saveCell(block.id);
      if (stopRunAllRequested.current) return 'cancelled';
      const result = await invoke<Result>('run_notebook_sql', { datasetId: '', blockId: block.id, sql, executionId: id, resultName: sqlResultNames[block.id]?.trim() || null });
      setSqlResults(current => ({ ...current, [block.id]: result }));
      try { setSqlResultNames(current => ({ ...current, [block.id]: JSON.parse(result.execution.parameters).result_name ?? '' })); } catch { /* Execution still succeeded. */ }
      setSqlExecutions(current => [result.execution, ...current.filter(item => item.id !== id)]);
      onResultsChange();
      return 'completed';
    } catch (failure) {
      setSqlErrors(current => ({ ...current, [block.id]: hasErrorCode(failure, 'cancelled') ? 'Query cancelled.' : message(failure) }));
      try { setSqlExecutions((await invoke<Execution[]>('list_executions')).filter(item => item.operation_type === 'sql')); } catch { /* Original error remains visible. */ }
      return hasErrorCode(failure, 'cancelled') ? 'cancelled' : 'failed';
    } finally {
      pendingSql.current = null; setSqlRunId(null); setSqlRunningBlock(null); setSqlCanCancel(false);
      setSummaryExecutionRevision(revision => revision + 1);
    }
  }
  async function cancelSql() {
    if (!sqlRunId) return;
    setSqlCanCancel(false);
    try { await invoke('cancel_execution', { executionId: sqlRunId }); }
    catch (failure) { if (!hasErrorCode(failure, 'execution_missing') && sqlRunningBlock) setSqlErrors(current => ({ ...current, [sqlRunningBlock]: message(failure) })); }
  }
  async function browsePython() {
    try { const path = await open({ multiple: false, title: 'Choose an existing Python executable' });
      if (typeof path !== 'string') return;
      const environment = await invoke<PythonEnvironment>('inspect_python_environment', { path });
      setPythonEnvironments(current => current.some(item => item.path === environment.path) ? current : [...current, environment]);
      setPythonPath(environment.path);
      localStorage.setItem(pythonPreferenceKey, environment.path);
    } catch (failure) { setError(message(failure)); }
  }
  async function runPython(block: Block): Promise<'completed' | 'failed' | 'cancelled'> {
    if (!notebook || pendingPython.current) return 'failed';
    if (!readyPythonPath) {
      const detail = pythonPath ? 'The saved Python executable is unavailable or lacks ipykernel and jupyter_client. Change it in Notebook options.'
        : 'No compatible Python was found automatically. Use the Python environment chooser in Notebook options.';
      setKernelFailure({ scope: kernelScopeKey, detail });
      setPythonErrors(current => ({ ...current, [block.id]: detail }));
      return 'failed';
    }
    const code = drafts[block.id] ?? block.content; const id = crypto.randomUUID();
    setKernelFailure(null);
    pendingPython.current = true; setPythonRunningBlock(block.id);
    setPythonRuntime(current => ({ ...current, generation: null }));
    setPythonErrors(current => ({ ...current, [block.id]: '' }));
    try { await saveCell(block.id);
      if (stopRunAllRequested.current) return 'cancelled';
      pythonInvokeStarted.current = true;
      const result = await invoke<PythonResult>('run_notebook_python', { notebookId: notebook.id, blockId: block.id, code, python: readyPythonPath, executionId: id,
        datasetId: null, sqlExecutionId: null });
      setPythonResults(current => ({ ...current, [block.id]: { ...result, recorded_code: code } }));
      if (result.status === 'succeeded') onResultsChange();
      return result.status === 'succeeded' ? 'completed' : result.status === 'interrupted' ? 'cancelled' : 'failed';
    } catch (failure) {
      const detail = message(failure);
      if (hasErrorCode(failure, 'python_kernel_error') || hasErrorCode(failure, 'invalid_python')) {
        setKernelFailure({ scope: kernelScopeKey, detail });
      }
      setPythonErrors(current => ({ ...current, [block.id]: detail }));
      return 'failed';
    }
    finally {
      pythonInvokeStarted.current = false;
      pendingPython.current = false;
      setPythonRunningBlock(null);
      setSummaryExecutionRevision(revision => revision + 1);
    }
  }
  async function interruptPython() { if (!notebook) return; try { await invoke('interrupt_notebook_python', { notebookId: notebook.id }); } catch (failure) { setError(message(failure)); } }
  async function restartPython() {
    if (!notebook || pythonRestarting) return;
    setKernelFailure(null);
    setPythonRestarting(true);
    setPythonRuntime(current => ({ ...current, generation: null }));
    try {
      await invoke('restart_notebook_python', { notebookId: notebook.id });
      setPythonResults(current => Object.fromEntries(Object.entries(current).map(([id, result]) => [id, { ...result, restored: true }])));
      setPythonErrors({});
    } catch (failure) {
      const detail = message(failure);
      setKernelFailure({ scope: kernelScopeKey, detail });
      setError(detail);
    } finally {
      setPythonRestarting(false);
    }
  }
  function updateCellRun(id: string, status: CodeRunStatus | null) {
    setCellRuns(current => { const next = { ...current }; if (status) next[id] = status; else delete next[id]; return next; });
  }
  async function executeCells(cells: Block[], all = false) {
    if (!cells.length || executionLock.current || busy) return;
    executionLock.current = true;
    stopRunAllRequested.current = false;
    setBusy(true);
    setError('');
    if (all) setRunAllProgress({ current: 0, total: cells.length });
    let current = 0;
    try {
      await runCodeSequence(cells, async cell => {
        current++;
        if (all) setRunAllProgress({ current, total: cells.length });
        return (languages[cell.id] ?? cell.language) === 'sql' ? runSql(cell) : runPython(cell);
      }, () => stopRunAllRequested.current, updateCellRun);
    } finally {
      executionLock.current = false;
      stopRunAllRequested.current = false;
      setBusy(false);
      setRunAllProgress(null);
      void refreshOutputUsage();
    }
  }
  async function clearOutputs(blockId?: string) {
    if (!notebook || executionLock.current) return;
    await invoke('clear_notebook_code_outputs', { id: notebook.id, blockId: blockId ?? null });
    setChartOutputRevision(revision => revision + 1);
    const keep = <T,>(current: Record<string, T>) => blockId ? Object.fromEntries(Object.entries(current).filter(([id]) => id !== blockId)) : {};
    setSqlResults(keep); setSqlErrors(keep); setPythonResults(keep); setPythonErrors(keep); setCellRuns(keep);
    await refreshOutputUsage();
  }
  async function cleanupOutputs() {
    if (executionLock.current) return;
    await invoke('cleanup_notebook_outputs');
    await refreshOutputUsage();
  }
  async function stopExecution() {
    stopRunAllRequested.current = true;
    if (pendingSql.current) await cancelSql();
    else if (pythonInvokeStarted.current) await interruptPython();
  }
  async function load(id: string, cellId?: string) {
    if (notebook?.id !== id) await invoke('close_notebook_python');
    const [next, saved, runs, audits] = await Promise.all([
      invoke<Notebook>('get_notebook', { id }),
      invoke<SavedCodeOutput[]>('get_notebook_code_outputs', { id }).catch(failure => { setError(`Saved Code output could not be loaded: ${message(failure)}`); return []; }),
      invoke<Execution[]>('list_executions'),
      invoke<AuditRun[]>('list_audits_for_notebook_v1', { notebookId: id }),
    ]);
    if (cellId && !next.blocks.some(block => block.id === cellId)) throw new Error('The cited cell is no longer available.');
    const draft = audits.find(item => item.status === 'draft' && item.cells.every(cell => cell.notebook_id === id)) ?? null;
    setAuditDraft(draft);
    setAuditMarkedIds(draft?.cells.filter(cell => cell.role === 'target' && next.blocks.some(block => block.id === cell.cell_id)).map(cell => cell.cell_id) ?? []);
    setAuditContext(draft?.cells.filter(cell => cell.role === 'context' && next.blocks.some(block => block.id === cell.cell_id)).map(cell => ({ cell_id: cell.cell_id, reason: cell.reason ?? '' })) ?? []);
    setAuditObjective(draft?.objective ?? '');
    setAuditDialogOpen(false); setAuditError(''); setAuditNotice('');
    const sql: Record<string, Result> = {}, sqlErrors: Record<string, string> = {}, python: Record<string, PythonResult> = {};
    const restoredNames: Record<string, string> = {};
    for (const item of saved) {
      const block = next.blocks.find(cell => cell.id === item.block_id && cell.language === item.kind);
      if (!block) continue;
      if (item.kind === 'python') {
        const value = item.value as PythonResult;
        if (Array.isArray(value.outputs)) python[item.block_id] = { ...value, restored: true, recorded_code: item.code };
      } else {
        const execution = runs.find(run => run.id === item.execution_id);
        if (!execution) continue;
        try { restoredNames[item.block_id] = JSON.parse(execution.parameters).result_name ?? ''; } catch { /* Saved output remains readable. */ }
        const value = item.value as Partial<Result> & { error?: string };
        if (value.error) sqlErrors[item.block_id] = value.error;
        else if (Array.isArray(value.columns) && Array.isArray(value.rows)) sql[item.block_id] = { execution, columns: value.columns, rows: value.rows, total_rows: value.total_rows ?? null, has_more: !!value.has_more, restored: true };
      }
    }
    setSqlResultNames(restoredNames);
    setNotebook(next); setTitle(next.title); setSelectedId(cellId ?? next.blocks[0]?.id ?? null); setEditingId(null);
    setTargetResultId(null); setAnalysisResult(null); setAnalysisSourceId(''); setConfiguration(defaultConfiguration());
    setAnalysisNotice(''); setAnalysisError(''); setSqlExecutions(runs.filter(run => run.operation_type === 'sql'));
    setSqlResults(sql); setSqlErrors(sqlErrors); setPythonResults(python); setPythonErrors({});
    setCellRuns({});
    if (!cellId && next.blocks[0]) focusCell(next.blocks[0].id);
  }
  async function reload(id = notebook?.id) { if (id) { setNotebook(await invoke<Notebook>('get_notebook', { id })); await refresh(); } }
  useEffect(() => {
    if (!active || !citationTarget) return;
    if (busy || executionLock.current) { setError('Wait for the current Notebook operation to finish, then open the cited cell again.'); return; }
    void (async () => {
      try {
        setBusy(true);
        if (dirty) await saveNotebook();
        setAuditReportOpen(false);
        await load(citationTarget.notebookId, citationTarget.cellId);
        requestAnimationFrame(() => {
          cellRefs.current[citationTarget.cellId]?.scrollIntoView({ block: 'center' });
          cellRefs.current[citationTarget.cellId]?.focus({ preventScroll: true });
        });
      } catch (failure) { setError(message(failure)); }
      finally { setBusy(false); }
    })();
  }, [active, citationTarget?.serial]);
  function select(id: string) { setSelectedId(id); if (editingId && editingId !== id) setEditingId(null); clearDelete(); }
  function focusCell(id: string) {
    requestAnimationFrame(() => {
      const cell = cellRefs.current[id];
      if (cell && !cell.contains(textEditorRef.current) && !cell.querySelector('[data-code-editor]')) cell.focus();
    });
  }
  function rememberEditorSelection() {
    if (!editingId) return;
    if (codeEditorRef.current) cursor.current[editingId] = codeEditorRef.current.getSelection();
    else if (textEditorRef.current) {
      cursor.current[editingId] = [textEditorRef.current.selectionStart, textEditorRef.current.selectionEnd];
    }
  }
  function commandMode() {
    rememberEditorSelection();
    setEditingId(null);
    if (selectedId) focusCell(selectedId);
  }
  function updateCellDraft(block: Block, value: string) {
    setDrafts(current => {
      const next = { ...current };
      if (value === block.content) delete next[block.id];
      else next[block.id] = value;
      return next;
    });
  }
  function clearDelete() { if (deleteTimer.current) clearTimeout(deleteTimer.current); deleteTimer.current = null; setDeleteArmed(null); }
  async function saveCell(id: string) {
    const block = notebook?.blocks.find(item => item.id === id);
    if (!block || !isEditableCell(block)) return;
    const draft = drafts[id] ?? block.content;
    const language = block.kind === 'code' ? languages[id] ?? block.language : null;
    if (draft === block.content && language === block.language) return;
    await invoke('update_block', { id, content: draft, language });
    await reload();
    setDrafts(current => { const next = { ...current }; if (next[id] === draft) delete next[id]; return next; });
    setLanguages(current => { const next = { ...current }; if (next[id] === language) delete next[id]; return next; });
  }
  async function saveNotebook() {
    if (!notebook) return;
    setSavingNotebook(true);
    try {
      for (const block of notebook.blocks) await saveCell(block.id);
      if (title !== notebook.title) {
        const next = await invoke<Notebook>('rename_notebook', { id: notebook.id, title });
        setNotebook(next);
        setTitle(current => current === title ? next.title : current);
        await refresh();
      }
    } finally {
      setSavingNotebook(false);
    }
  }
  useEffect(() => { failedAutoSave.current = false; }, [notebook?.id, title, drafts, languages]);
  useEffect(() => {
    if (!notebook || !dirty || busy || failedAutoSave.current) return;
    function autosave() {
      // A save briefly makes the editor read-only, which closes CodeMirror's menu.
      if (codeEditorRef.current?.hasCompletion()) {
        timer = setTimeout(autosave, 200);
        return;
      }
      void action(async () => { try { await saveNotebook(); } catch (e) { failedAutoSave.current = true; throw e; } });
    }
    let timer = setTimeout(autosave, 1200);
    return () => clearTimeout(timer);
  }, [notebook?.id, dirty, title, drafts, languages, busy]);
  async function insert(kind: 'markdown' | 'code', relativeTo?: string, placement?: 'before' | 'after') {
    if (!notebook) return;
    const block = await invoke<Block>('add_block', { notebookId: notebook.id, kind, content: '', language: kind === 'code' ? 'python' : null, executionId: null, relativeTo, placement });
    await reload(); setSelectedId(block.id); setEditingId(block.id);
  }
  async function remove(id: string) {
    const index = notebook?.blocks.findIndex(block => block.id === id) ?? -1;
    const nextId = notebook?.blocks[index + 1]?.id ?? notebook?.blocks[index - 1]?.id ?? null;
    await invoke('delete_block', { id });
    setAuditMarkedIds(current => current.filter(item => item !== id));
    setAuditContext(current => current.filter(item => item.cell_id !== id));
    if (targetResultId === id) setTargetResultId(null);
    setDrafts(current => { const next = { ...current }; delete next[id]; return next; });
    setLanguages(current => { const next = { ...current }; delete next[id]; return next; });
    setSelectedId(nextId); setEditingId(null); clearDelete(); await reload(); if (nextId) focusCell(nextId);
  }
  async function move(id: string, direction: 'up' | 'down') { await invoke('move_block', { id, direction }); await reload(); setSelectedId(id); focusCell(id); }
  function toggleAuditCell(id: string) {
    setAuditMarkedIds(current => toggleAuditMark(current, id));
    setAuditContext(current => current.filter(item => item.cell_id !== id));
    setAuditNotice('');
  }
  async function saveAudit(confirmScope: boolean, excluded: string[] = []) {
    if (!notebook || auditBusy) return;
    const targets = orderedAuditTargets(notebook.blocks, auditMarkedIds);
    if (!auditObjective.trim() || !targets.length || targets.length + auditContext.length > 40 || auditContext.some(item => !item.reason.trim())) {
      setAuditError('Enter an objective, mark 1–40 target/context cells, and explain each supporting cell.'); return;
    }
    setAuditBusy(true); setAuditError('');
    try {
      await saveNotebook();
      let run: AuditRun;
      if (auditDraft) {
        run = await invoke<AuditRun>('update_audit_draft_v1', { id: auditDraft.id, input: { objective: auditObjective, targets, context: auditContext } });
      } else {

        run = await invoke<AuditRun>('create_audit_v1', { input: { investigation_id: '', objective: auditObjective, targets, context: auditContext, evidence_ids: [] }, investigationTitle: title });
      }
      setAuditDraft(run);
      if (confirmScope) {
        setConfirmedAudit(await invoke<AuditRun>('confirm_audit_scope_v1', { id: run.id, excluded }));
        showAudits();
        setAuditDraft(null); setAuditMarkedIds([]); setAuditContext([]); setAuditObjective('');
        setAuditNotice('Audit scope confirmed.');
      } else setAuditNotice('Audit draft saved.');
      setAuditDialogOpen(false);
    } catch (failure) { setAuditError(message(failure)); }
    finally { setAuditBusy(false); }
  }
  function armDelete(id: string, repeat: boolean) {
    const decision = decideDeletePress(deleteArmed, id, repeat);
    if (decision === 'ignore') return;
    if (decision === 'delete') { clearDelete(); void action(() => remove(id)); return; }
    clearDelete(); setDeleteArmed(id); deleteTimer.current = setTimeout(() => setDeleteArmed(null), 1500);
  }
  function confirmDelete() {
    const target = pendingDelete;
    setPendingDelete(null);
    if (!target) return;
    if (target.kind === 'cell') void action(() => remove(target.id));
    else void action(async () => { await saveHomeRename(); await invoke('delete_notebook', { id: target.id }); await refresh(); });
  }
  function openAuditReport() {
    onShowNotebook?.();
    if (auditReportOpen) return;
    if (active) notebookScroll.current = notebookViewport.current?.scrollTop ?? 0;
    setAuditReportOpen(true);
  }
  function showAudits() {
    if (!onShowAudit?.()) openAuditReport();
  }
  function closeAuditReport(cellId?: string) {
    setAuditReportOpen(false);
    requestAnimationFrame(() => {
      if (cellId) {
        cellRefs.current[cellId]?.scrollIntoView({ block: 'center' });
        cellRefs.current[cellId]?.focus({ preventScroll: true });
      } else {
        if (notebookViewport.current) notebookViewport.current.scrollTop = notebookScroll.current;
        notebookOverflowButton.current?.focus({ preventScroll: true });
      }
    });
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!active || !notebook || busy || executionLock.current || event.defaultPrevented || event.nativeEvent.isComposing || event.key === 'Process') return;
    const target = event.target as HTMLElement;
    if (target.id === 'notebook-title' && event.ctrlKey && event.key.toLowerCase() === 's') { event.preventDefault(); void action(saveNotebook); return; }
    const editing = target === textEditorRef.current || !!target.closest('[data-code-editor] .cm-content');
    const interactive = editing || !!target.closest('button,input,select,textarea,summary,a,[data-code-editor],[contenteditable="true"]');
    const command = decideNotebookKey(event, editing, interactive);
    if (!command) return;
    event.preventDefault();
    if (command !== 'delete') clearDelete();
    const index = notebook.blocks.findIndex(block => block.id === selectedId);
    const selected = notebook.blocks[index];
    if (command === 'command') { commandMode(); return; }
    if (command === 'save-notebook') { void action(saveNotebook); return; }
    if (command === 'save') { if (selectedId) void action(() => saveCell(selectedId)); return; }
    if (command === 'save-next') {
      rememberEditorSelection();
      function advance() {
        setEditingId(null);
        const next = notebook?.blocks[index + 1]?.id;
        if (next) { setSelectedId(next); focusCell(next); }
        else if (selectedId) focusCell(selectedId);
      }
      if (selected?.kind === 'code') void executeCells([selected]).then(advance);
      else void action(async () => { if (selectedId) await saveCell(selectedId); advance(); });
      return;
    }
    if (!selected) return;
    if (command === 'edit') { if (isEditableCell(selected)) setEditingId(selected.id); return; }
    if (command === 'prev' || command === 'next') { const next = notebook.blocks[index + (command === 'prev' ? -1 : 1)]; if (next) { select(next.id); focusCell(next.id); } return; }
    if (command === 'above' || command === 'below') { void action(() => insert('markdown', selected.id, command === 'above' ? 'before' : 'after')); return; }
    if (command === 'delete') armDelete(selected.id, event.repeat);
  }
  function onCellClick(event: MouseEvent<HTMLElement>, id: string) {
    select(id);
    const target = event.target as HTMLElement;
    if (target.closest('button,input,select,textarea,summary,a,label,[data-code-editor],.recharts-wrapper')) return;
    const preview = target.closest('.notebook-code-preview');
    if (preview) {
      const selection = window.getSelection();
      if (selection && !selection.isCollapsed && preview.contains(selection.anchorNode) && preview.contains(selection.focusNode)) return;
      setEditingId(id);
      return;
    }
    setEditingId(null);
    focusCell(id);
  }
  const succeeded = executions.find(item => item.id === executionId);
  const visibleNotebooks = sortNotebooks(filterNotebooks(notebooks, search), sort);
  const saveStatus = savingNotebook ? 'Saving…' : dirty ? 'Unsaved' : 'Saved';
  const selectedCode = notebook?.blocks.find(cell => cell.id === selectedId && cell.kind === 'code');
  const runDisabled = busy || !!analysisRunId;
  const codeLength = notebook?.blocks.reduce((total, block) =>
    block.kind === 'code' ? total + (drafts[block.id] ?? block.content).length : total, 0) ?? 0;
  const deferCodeHighlight = codeLength > eagerCodePreviewLimit;
  const chartSourceRevision = notebook?.blocks.filter(block => block.kind !== 'chart')
    .map(block => block.id + ':' + block.updated_at).join('|') + ':' + (sqlExecutions[0]?.id ?? '') + ':' + chartOutputRevision;

  async function importIpynb() {
    if (dirty) return;
    const report = await invoke<ImportReport | null>('import_notebook_ipynb_v1', { projectId });
    if (!report) return;
    try {
      await load(report.notebook_id);
    } catch (failure) {
      throw new Error('The notebook was imported. Open it from Notebook Home. ' + message(failure));
    }
    setInterchangeNotice({
      notebookId: report.notebook_id,
      text: `Imported ${report.imported_cells} source ${report.imported_cells === 1 ? 'cell' : 'cells'} into a new Notebook.`,
      omissions: report.omissions,
    });
  }

  async function exportIpynb(id: string) {
    if (notebook?.id === id && dirty) await saveNotebook();
    const report = await invoke<ExportReport | null>('export_notebook_ipynb_v1', { projectId, notebookId: id });
    if (!report) return;
    setInterchangeNotice({
      notebookId: notebook?.id ?? null,
      text: `Exported ${report.exported_cells} source ${report.exported_cells === 1 ? 'cell' : 'cells'}.`,
      omissions: report.omissions,
    });
  }

  const interchangeStatus = interchangeNotice && interchangeNotice.notebookId === (notebook?.id ?? null)
    ? <div className="notebook-interchange-report" role="status" aria-label="Jupyter interchange report">
      <strong>{interchangeNotice.text}</strong>
      {interchangeNotice.omissions.length > 0 && <ul>{interchangeNotice.omissions.map((omission, index) =>
        <li key={index}>{omission}</li>)}</ul>}
    </div> : null;

  async function addChart(sourceBlockId: string, pinExecutionId: string) {
    if (!notebook) return;
    setChartFailure(null);
    let block: Block;
    try {
      block = await invoke<Block>('add_notebook_chart_v1', { notebookId: notebook.id, sourceBlockId, executionId: pinExecutionId });
    } catch (failure) {
      setChartFailure({ blockId: sourceBlockId, executionId: pinExecutionId, message: message(failure) });
      return;
    }
    await reload(notebook.id);
    select(block.id);
    focusCell(block.id);
  }
  return <><div ref={notebook ? undefined : notebookViewport} hidden={auditReportOpen} className={`notebook-workspace ${notebook ? 'notebook-editor' : 'notebook-home'}`} onKeyDown={onKeyDown}>
    {!notebook ? <>
      <div className="notebook-heading"><span className="eyebrow">{projectName ?? 'Current project'}</span><div className="notebook-heading-title"><h1>Notebooks</h1><ButtonGroup aria-label="Create notebook"><Button variant="secondary" size="small" disabled={busy || listStatus !== 'ready'} onClick={() => void action(async () => { await saveHomeRename(); const next = await invoke<Notebook>('create_notebook', { title: 'Untitled Notebook' }); setNotebook(next); setTitle(next.title); setSelectedId(null); setEditingId(null); setAuditDraft(null); setAuditMarkedIds([]); setAuditContext([]); setAuditObjective(''); setTargetResultId(null); setAnalysisSourceId(''); setAnalysisResult(null); setConfiguration(defaultConfiguration()); await refresh(); })}><Plus size={16}/> New Notebook</Button>
        <DropdownMenu>
          <DropdownMenuTrigger disabled={busy || listStatus !== 'ready' || !!renamingId}
            render={<Button variant="secondary" size="small" className="notebook-home-new-more" aria-label="More notebook creation options"/>}>
            <ChevronDown aria-hidden="true"/>
          </DropdownMenuTrigger>
          <DropdownMenuContent>
            <DropdownMenuItem onClick={() => void action(importIpynb)}>Import Jupyter notebook…</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </ButtonGroup></div><p>Keep notes, code, and saved analytical results together.</p></div>
      {error && <div className="inline-error" role="alert">{error}</div>}
      {interchangeStatus}
      <div className="notebook-home-controls">
        <SearchInputGroup className="notebook-search">
          <InputGroupInput aria-label="Search notebooks" disabled={listStatus !== 'ready'} value={search}
            onChange={event => setSearch(event.target.value)} onKeyDown={event => { if (event.key === 'Escape') setSearch(''); }}
            placeholder="Search notebooks"/>
        </SearchInputGroup>
        <ChoiceSelect className="notebook-sort" aria-label="Sort notebooks" size="small" disabled={listStatus !== 'ready'} value={sort}
          items={[{ value: 'modified', label: 'Last modified' }, { value: 'name', label: 'Name' }]}
          onValueChange={value => setSort(value as 'modified' | 'name')}/>
      </div>
      <div className="notebook-home-list">{listStatus === 'loading' ? <div className="notebook-home-loading" role="status">Loading notebooks…</div>
        : listStatus === 'error' || listStatus === 'retrying' ? <Empty className="notebook-home-empty" role={listStatus === 'error' ? 'alert' : 'status'}><EmptyHeader><EmptyTitle role="heading" aria-level={2}>Could not load notebooks</EmptyTitle><EmptyDescription>{listError || 'Try again.'}</EmptyDescription></EmptyHeader><EmptyContent><Button loading={listStatus === 'retrying'} onClick={() => void loadList('retry')}>{listStatus === 'retrying' ? 'Retrying…' : 'Retry'}</Button></EmptyContent></Empty>
          : <>{visibleNotebooks.length > 0 && <div className="notebook-home-columns"><span>Name</span><span className="notebook-home-date-heading">Modified</span><span className="notebook-home-count-heading">Cells</span><span className="sr-only">Actions</span></div>}{visibleNotebooks.map(item => {
        const openNotebook = () => void action(async () => { await saveHomeRename(); await load(item.id); });
        const renameNotebook = () => void action(async () => { await saveHomeRename(); setRenamingId(item.id); setRenameTitle(item.title); });
        const deleteNotebook = () => setPendingDelete({ kind: 'notebook', id: item.id, title: item.title });
        return <ContextMenu key={item.id}><ContextMenuTrigger className="notebook-home-row">
        {renamingId === item.id ? <form onSubmit={event => { event.preventDefault(); void action(saveHomeRename); }}><Input ref={renameInputRef} aria-label="Notebook title" maxLength={120} autoFocus value={renameTitle} onChange={event => setRenameTitle(event.target.value)}/><Button size="small" disabled={busy}>Save</Button><Button variant="ghost" size="small" type="button" disabled={busy} onClick={() => setRenamingId(null)}>Cancel</Button></form>
          : <><Button variant="ghost" className="notebook-home-open" title={item.title} disabled={busy} onClick={openNotebook}><BookOpen size={16}/><strong>{item.title}</strong></Button><span className="notebook-home-meta"><span className="notebook-home-date">{new Date(item.updated_at).toLocaleString()}</span><span className="notebook-home-count"><span className="sr-only">Cells: </span>{item.block_count}<span className="notebook-home-count-unit" aria-hidden="true"> cells</span></span></span></>}
        <DropdownMenu><DropdownMenuTrigger render={<Button variant="icon" className="notebook-home-actions" aria-label={`Actions for ${item.title}`} title="Notebook actions" disabled={busy} />}><Ellipsis size={16}/></DropdownMenuTrigger><DropdownMenuContent>
          <DropdownMenuItem disabled={busy || renamingId === item.id} onClick={renameNotebook}>Rename</DropdownMenuItem>
          <DropdownMenuItem disabled={busy || renamingId === item.id} onClick={() => void action(() => exportIpynb(item.id))}>Export Jupyter source…</DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem destructive disabled={busy} onClick={deleteNotebook}>Delete</DropdownMenuItem>
        </DropdownMenuContent></DropdownMenu>
        </ContextMenuTrigger><ContextMenuContent>
          <ContextMenuItem disabled={busy} onClick={openNotebook}>Open notebook</ContextMenuItem>
          <ContextMenuItem disabled={busy || renamingId === item.id} onClick={renameNotebook}>Rename</ContextMenuItem>
          <ContextMenuItem disabled={busy || renamingId === item.id} onClick={() => void action(() => exportIpynb(item.id))}>Export Jupyter source…</ContextMenuItem>
          <ContextMenuSeparator/>
          <ContextMenuItem destructive disabled={busy} onClick={deleteNotebook}>Delete</ContextMenuItem>
        </ContextMenuContent></ContextMenu>;
      })}{!visibleNotebooks.length && <Empty className="notebook-home-empty"><EmptyHeader><EmptyMedia variant="icon"><BookOpen aria-hidden="true"/></EmptyMedia><EmptyTitle role="heading" aria-level={2}>{notebooks.length ? 'No matching notebooks' : 'Your notebooks start here'}</EmptyTitle><EmptyDescription>{notebooks.length ? 'Try a different search.' : 'Write text and code, then add saved analytical results as your investigation grows.'}</EmptyDescription></EmptyHeader></Empty>}</>}</div>
    </> : <>
      <header className="notebook-editor-toolbar" aria-label="Notebook controls">
        <div className="notebook-toolbar-inner">
          <Breadcrumb className="notebook-toolbar-identity"><BreadcrumbList>
            <BreadcrumbItem><BreadcrumbLink disabled={busy || !!analysisRunId} onClick={() => void action(async () => {
              await saveNotebook();
              setAnalysisResult(null);
              setAnalysisNotice('');
              setAnalysisError('');
              setTargetResultId(null);
              await invoke('close_notebook_python');
              setNotebook(null);
              setAuditDraft(null); setAuditMarkedIds([]); setAuditContext([]); setAuditObjective(''); setAuditDialogOpen(false);
              setSelectedId(null);
              setEditingId(null);
              await refresh();
            })}>Notebooks</BreadcrumbLink></BreadcrumbItem>
            <BreadcrumbSeparator>/</BreadcrumbSeparator>
            <BreadcrumbItem><BreadcrumbPage className="notebook-title">
              <label htmlFor="notebook-title" className="sr-only">Notebook title</label>
              <Input id="notebook-title" maxLength={120} disabled={busy} value={title} onChange={event => setTitle(event.target.value)}/>
            </BreadcrumbPage></BreadcrumbItem>
          </BreadcrumbList></Breadcrumb>
          <div className="notebook-toolbar-actions" role="group" aria-label="Notebook controls">
            <div className="notebook-toolbar-group">
              <ButtonGroup aria-label="Run Notebook code">
                <Button variant="secondary" size="small" aria-label="Run all code cells"
                  disabled={runDisabled || !notebook.blocks.some(cell => cell.kind === 'code')}
                  onClick={() => void executeCells(notebook.blocks.filter(cell => cell.kind === 'code'), true)}>
                  <Play aria-hidden="true"/> Run all
                </Button>
                <DropdownMenu>
                  <DropdownMenuTrigger disabled={runDisabled || !selectedCode}
                    render={<Button variant="secondary" size="small" className="notebook-run-more" aria-label="More run options" title="More run options"/>}>
                    <ChevronDown aria-hidden="true"/>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start" className="notebook-toolbar-menu">
                    <DropdownMenuItem disabled={runDisabled || !selectedCode} onClick={() => { if (selectedCode) void executeCells([selectedCode]); }}>Run selected cell</DropdownMenuItem>
                    <DropdownMenuItem disabled={runDisabled || !selectedCode} onClick={() => void executeCells(selectedCodeRange(notebook.blocks, selectedId, 'below'), true)}>Run selected and below</DropdownMenuItem>
                    <DropdownMenuItem disabled={runDisabled || !selectedCode} onClick={() => void executeCells(selectedCodeRange(notebook.blocks, selectedId, 'above'), true)}>Run selected and above</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </ButtonGroup>
              {runAllProgress && <Button variant="secondary" size="small" aria-label="Stop running cells" onClick={() => void stopExecution()}><Square aria-hidden="true"/> Stop</Button>}
              <DropdownMenu>
                <DropdownMenuTrigger disabled={busy} render={<Button variant="ghost" size="small"/>}>
                  <Plus aria-hidden="true"/> Add cell <ChevronDown aria-hidden="true"/>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="notebook-toolbar-menu">
                  <DropdownMenuItem disabled={busy} onClick={() => void action(() => insert('code'))}>Add Code cell</DropdownMenuItem>
                  <DropdownMenuItem disabled={busy} onClick={() => void action(() => insert('markdown'))}>Add Text cell</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
            <div className="notebook-toolbar-group">
              <Button variant="ghost" size="small" aria-label={auditMarkedIds.length ? `Configure audit, ${auditMarkedIds.length} marked cells` : 'Configure audit'}
                disabled={busy || auditBusy || (!auditMarkedIds.length && !auditDraft)}
                onClick={() => { setAuditError(''); setAuditDialogOpen(true); }}>
                <BookmarkCheck aria-hidden="true"/> Audit{auditMarkedIds.length > 0 && ' ' + auditMarkedIds.length}
              </Button>
              {active && !auditReportOpen && <NotebookSummary key={projectId + ':' + notebook.id}
                blocks={notebook.blocks}
                outputCellCount={notebook.blocks.filter(block => block.kind === 'code' &&
                  (sqlResults[block.id] || pythonResults[block.id]?.outputs.length)).length}
                kernelStatus={summaryKernelStatus} pythonVersion={summaryRuntime?.python ?? null}
                scope={summaryKernelStatus === 'idle' ? pythonScope : null}
                executionRevision={summaryExecutionRevision}/>}
            </div>
            <div className="notebook-toolbar-group">
              <span className="notebook-toolbar-save-status" role="status" data-dirty={dirty || undefined}>{saveStatus}</span>
              <Tooltip>
                <DropdownMenu onOpenChangeComplete={open => {
                  if (!open && openSettingsAfterMenu.current) {
                    openSettingsAfterMenu.current = false;
                    setNotebookSettingsOpen(true);
                  }
                }}>
                  <DropdownMenuTrigger ref={notebookOverflowButton} render={
                    <TooltipTrigger render={<Button variant="ghost" size="small" className="notebook-toolbar-overflow" aria-label="More notebook options"/>}/>
                  }><Ellipsis aria-hidden="true"/></DropdownMenuTrigger>
                  <DropdownMenuContent className="notebook-toolbar-menu">
                    <DropdownMenuItem disabled={busy || !dirty} onClick={() => void action(saveNotebook)}>Save notebook</DropdownMenuItem>
                    <DropdownMenuItem onClick={showAudits}>Audit history</DropdownMenuItem>
                    <DropdownMenuSeparator/>
                    <DropdownMenuItem disabled={busy || dirty || !!analysisRunId} onClick={() => void action(importIpynb)}>Import Jupyter notebook…</DropdownMenuItem>
                    <DropdownMenuItem disabled={busy || !!analysisRunId} onClick={() => void action(() => exportIpynb(notebook.id))}>Export Jupyter source…</DropdownMenuItem>
                    <DropdownMenuSeparator/>
                    <DropdownMenuItem onClick={() => { openSettingsAfterMenu.current = true; }}>Notebook shortcuts and settings</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
                <TooltipContent>More notebook options</TooltipContent>
              </Tooltip>
              <Popover open={notebookSettingsOpen} onOpenChange={setNotebookSettingsOpen}>
                <PopoverContent anchor={notebookOverflowButton} finalFocus={notebookOverflowButton}>
                <PopoverTitle className="sr-only">Notebook shortcuts and information</PopoverTitle>
                <div className="notebook-shortcuts">
                  <section><h3>Command mode</h3><dl><div><dt>↑ / ↓</dt><dd>Select cell</dd></div><div><dt>Enter</dt><dd>Edit Code or Text</dd></div><div><dt>A / B</dt><dd>Insert Text above / below</dd></div><div><dt>D, D</dt><dd>Delete selected cell</dd></div></dl></section>
                  <section><h3>Editing</h3><dl><div><dt>Esc</dt><dd>Return to command mode</dd></div><div><dt>Tab / Shift+Tab</dt><dd>Indent or dedent Code</dd></div><div><dt>Ctrl+M</dt><dd>Toggle Tab focus navigation</dd></div><div><dt>Ctrl+Space</dt><dd>Show Code completions</dd></div><div><dt>Ctrl+Shift+Space</dt><dd>Show function signature</dd></div><div><dt>Alt+I</dt><dd>Inspect symbol</dd></div><div><dt>Ctrl+Shift+[ / ]</dt><dd>Fold or unfold Code</dd></div></dl></section>
                  <section><h3>Saving</h3><dl><div><dt>Ctrl+Enter</dt><dd>Save cell</dd></div><div><dt>Shift+Enter</dt><dd>Run Code or save Text, select next</dd></div><div><dt>Ctrl+S</dt><dd>Save notebook</dd></div></dl></section>
                  <p>SQL and trusted Python Code cells run locally. Python needs an existing ipykernel environment.</p>
                  <section><h3>Saved output storage</h3><p>{outputUsage ? `${(outputUsage.total_bytes / 1024).toFixed(1)} KiB saved · ${(outputUsage.reclaimable_bytes / 1024).toFixed(1)} KiB reclaimable` : 'Loading usage…'}</p><p>Clearing output keeps execution history. Cleanup permanently removes unused snapshots and images.</p><div><Button variant="ghost" size="small" disabled={busy || !!analysisRunId || !notebook.blocks.some(cell => cell.kind === 'code')} onClick={() => setPendingOutputAction('clear-all')}>Clear All Outputs</Button><Button variant="ghost" size="small" disabled={busy || !!analysisRunId || !outputUsage?.reclaimable_blobs} onClick={() => setPendingOutputAction('cleanup')}>Clean up storage</Button></div></section>
                  <section><h3>Python environment</h3><p>Compatible Python is selected automatically. Override it with an existing ipykernel environment.</p><Select aria-label="Python environment override" value={pythonPath} disabled={busy || !!analysisRunId} onChange={event => { setPythonPath(event.target.value); if (event.target.value) localStorage.setItem(pythonPreferenceKey, event.target.value); else localStorage.removeItem(pythonPreferenceKey); }}><option value="">No compatible Python</option>{pythonPath && !readyPythonPath && <option value={pythonPath}>Unavailable: {pythonPath}</option>}{pythonEnvironments.map(env => <option key={env.path} value={env.path}>{env.version} · {env.path}</option>)}</Select><Button variant="ghost" size="small" disabled={busy || !!analysisRunId} onClick={() => void browsePython()}>Choose executable</Button></section>
                </div>
                </PopoverContent>
              </Popover>
            </div>
            <NotebookKernelControl status={summaryRuntime?.status ?? 'stopped'}
              version={summaryRuntime?.python ?? pythonEnvironments.find(environment => environment.path === readyPythonPath)?.version ?? null}
              pendingRun={!!pythonRunningBlock} restarting={pythonRestarting}
              error={kernelFailure?.scope === kernelScopeKey ? kernelFailure.detail : null}
              otherEnvironment={!!summaryRuntime?.environment && !!pythonPath && summaryRuntime.environment !== pythonPath}
              canRestart={summaryRuntime?.status === 'idle' && !pythonRestarting && !busy && !analysisRunId}
              onRestart={() => void restartPython()}/>
            {(runAllProgress || auditNotice) && <div className="notebook-toolbar-feedback">
              {runAllProgress && <span role="status">Running {runAllProgress.current} of {runAllProgress.total}</span>}
              {auditNotice && <span role="status">{auditNotice}</span>}
            </div>}
          </div>
        </div>
      </header>
      <div className="notebook-editor-content" ref={notebookViewport} onScroll={event => {
        if (active && !auditReportOpen) notebookScroll.current = event.currentTarget.scrollTop;
      }}>
      {error && <div className="inline-error" role="alert">{error}</div>}
      {interchangeStatus}
      <div className="notebook-blocks">{notebook.blocks.map((block, index) => {
        const draft = drafts[block.id] ?? block.content; const language = languages[block.id] ?? block.language;
        const changed = draft !== block.content || language !== block.language; const selected = selectedId === block.id; const editing = editingId === block.id;
        const savedStatus = language === 'python' ? pythonResults[block.id]?.status : sqlResults[block.id] || sqlErrors[block.id] ? codeExecutionForBlock(sqlExecutions, block.id)?.status : undefined;
        const runState = cellRuns[block.id] ?? (savedStatus === 'succeeded' ? 'completed' : savedStatus === 'interrupted' || savedStatus === 'cancelled' ? 'cancelled' : savedStatus ? 'failed' : undefined);
        const label = block.kind === 'markdown' ? 'Text' : block.kind === 'code' ? 'Code' : block.kind === 'chart' ? 'Chart' : 'Result';
        const chartExecution = block.kind === 'result' ? executions.find(item => item.id === block.execution_id)
          : block.kind === 'code' && language === 'sql' && !changed ? sqlResults[block.id]?.execution : undefined;
        const canAddChart = chartExecution?.status === 'succeeded';
          const sqlPanel = <SqlCodePanel sqlText={draft} sources={sources} result={sqlResults[block.id]} execution={codeExecutionForBlock(sqlExecutions, block.id)} error={sqlErrors[block.id]} running={sqlRunningBlock === block.id} disabled={busy || !!analysisRunId} canCancel={sqlCanCancel} resultName={sqlResultNames[block.id]} onResultNameChange={name => setSqlResultNames(current => ({ ...current, [block.id]: name }))} onRun={() => void executeCells([block])} onCancel={() => void cancelSql()}/>;
          const pythonPanel = <PythonCodePanel selected={readyPythonPath} result={pythonResults[block.id]} error={pythonErrors[block.id]} running={pythonRunningBlock === block.id} code={draft}/>;
        const cellActions = (Item: typeof DropdownMenuItem, Separator: typeof DropdownMenuSeparator) => <>
              {isEditableCell(block) && <><Item onClick={() => { setSelectedId(block.id); editing ? commandMode() : setEditingId(block.id); }}>{editing ? 'Preview' : 'Edit'}</Item><Separator /></>}
              <Item disabled={busy} onClick={() => void action(() => insert('code', block.id, 'before'))}>Insert Code above</Item>
              <Item disabled={busy} onClick={() => void action(() => insert('markdown', block.id, 'before'))}>Insert Text above</Item>
              <Item disabled={busy} onClick={() => void action(() => insert('code', block.id, 'after'))}>Insert Code below</Item>
              <Item disabled={busy} onClick={() => void action(() => insert('markdown', block.id, 'after'))}>Insert Text below</Item>
              <Separator />
              {block.kind !== 'chart' && <><Item disabled={busy || auditBusy} onClick={() => toggleAuditCell(block.id)}>{auditMarkedIds.includes(block.id) ? 'Unmark for Audit' : 'Mark for Audit'}</Item><Separator /></>}
              {canAddChart && <><Item disabled={busy || !!analysisRunId} onClick={() => void action(() => addChart(block.id, chartExecution.id))}>Add chart</Item><Separator /></>}
              <Item disabled={busy || index === 0} onClick={() => void action(() => move(block.id, 'up'))}>Move up</Item>
              <Item disabled={busy || index === notebook.blocks.length - 1} onClick={() => void action(() => move(block.id, 'down'))}>Move down</Item>
              <Separator />
              {block.kind === 'code' && <><Item disabled={busy || !!analysisRunId} onClick={() => void action(() => clearOutputs(block.id))}>Clear Output</Item><Separator /></>}
              <Item destructive disabled={busy} onClick={() => setPendingDelete({ kind: 'cell', id: block.id })}>Delete</Item>
        </>;
        return <Fragment key={block.id}><InsertionSlot disabled={busy} location={`before cell ${index + 1}`} insert={kind => void action(() => insert(kind, block.id, 'before'))}/><ContextMenu><ContextMenuTrigger render={<section/>} ref={element => { cellRefs.current[block.id] = element; }} tabIndex={selected ? 0 : -1} aria-label={`${label} cell ${index + 1}`} className={`notebook-block${block.kind === 'code' ? ' notebook-block--code' : ''}${selected ? ' selected' : ''}${editing ? ' editing' : ''}`} onClick={event => onCellClick(event, block.id)}>
          <div className={`notebook-block-toolbar${changed || deleteArmed === block.id ? ' has-state' : ''}`}>{(changed || deleteArmed === block.id) && <span className="notebook-cell-state">{changed && <em>Unsaved</em>}{deleteArmed === block.id && <em>Press D again to delete</em>}</span>}{block.kind === 'code' && <Combobox items={['Python', 'SQL']} value={language === 'sql' ? 'SQL' : 'Python'}
              onValueChange={choice => {
                if (choice !== 'Python' && choice !== 'SQL') return;
                const value = choice.toLowerCase() as 'python' | 'sql';
                setLanguages(current => {
                  const next = { ...current };
                  if (value === block.language) delete next[block.id];
                  else next[block.id] = value;
                  return next;
                });
              }}>
              <ComboboxTrigger aria-label={`Language for code cell ${index + 1}`} render={<Button variant="ghost" size="small" className="notebook-language-trigger" disabled={busy}/> }>
                {language === 'sql' ? 'SQL' : 'Python'}<ChevronDown aria-hidden="true"/>
              </ComboboxTrigger>
              <ComboboxContent align="start" className="notebook-language-popup">
                <ComboboxList>{(choice: string) => <ComboboxItem key={choice} value={choice}>{choice}</ComboboxItem>}</ComboboxList>
              </ComboboxContent>
            </Combobox>}
            {selected && !editing && isEditableCell(block) && <Button variant="ghost" size="small" aria-label={`Edit ${label} cell ${index + 1}`} disabled={busy} onClick={event => { event.stopPropagation(); setEditingId(block.id); }}>Edit {label}</Button>}
            {block.kind === 'result' && block.execution_id && executions.find(item => item.id === block.execution_id) && <Button variant="ghost" size="small" disabled={busy || !!analysisRunId} onClick={event => { event.stopPropagation(); editResult(block, executions.find(item => item.id === block.execution_id)!); }}>Edit analysis</Button>}
            {canAddChart && <Button variant="ghost" size="small" disabled={busy || !!analysisRunId} onClick={event => {
              event.stopPropagation();
              void action(() => addChart(block.id, chartExecution.id));
            }}>Add chart</Button>}
            <DropdownMenu><DropdownMenuTrigger render={<Button variant="icon" aria-label={`Actions for cell ${index + 1}`} title="Cell actions" disabled={busy} />} onClick={() => select(block.id)}><Ellipsis aria-hidden="true"/></DropdownMenuTrigger><DropdownMenuContent>
              {cellActions(DropdownMenuItem, DropdownMenuSeparator)}
            </DropdownMenuContent></DropdownMenu></div>
          {block.kind === 'code' ? <CodeGutter number={index + 1} state={runState} marked={auditMarkedIds.includes(block.id)} disabled={busy || !!analysisRunId} onRun={() => void executeCells([block])} onStop={() => void (language === 'sql' ? cancelSql() : interruptPython())}/> : auditMarkedIds.includes(block.id) && <span className="notebook-audit-gutter-mark notebook-audit-gutter-mark--standalone" role="img" aria-label="Marked for audit"><BookmarkCheck aria-hidden="true"/></span>}
          {block.kind === 'chart' ? <NotebookChartBlock notebookId={notebook.id} blockId={block.id} revision={chartSourceRevision}/>
              : block.kind === 'result' ? block.execution_id ? <ResultBlock key={block.execution_id} executionId={block.execution_id} execution={executions.find(item => item.id === block.execution_id)} sources={sources} initialResult={analysisResult?.execution.id === block.execution_id ? analysisResult : undefined}/> : <p>Execution reference unavailable.</p>
              : editing ? block.kind === 'code' ? <div className="notebook-code-frame">
                <CodeEditor ref={codeEditorRef} source={draft} language={language === 'sql' ? 'sql' : 'python'}
                  label={`${label} cell ${index + 1} editor`} readOnly={busy}
                  completionSource={editingSql ? sqlCompletion.source : editingLanguage === 'python' ? pythonCompletion : undefined}
                  helpEnabled={editingLanguage !== null}
                  readSymbolHelp={editingLanguage === 'python' ? pythonHelp : undefined}
                  onChange={value => updateCellDraft(block, value)}
                  onSelectionChange={selection => { cursor.current[block.id] = selection; }}/>
                <div className="notebook-code-output">{language === 'sql' ? sqlPanel : pythonPanel}</div>
              </div> : <div className="notebook-text-frame">
                <Textarea ref={textEditorRef} rows={Math.max(3, draft.split('\n').length + 1)}
                  aria-label={`${label} cell ${index + 1} editor`} value={draft} readOnly={busy} spellCheck
                  onSelect={event => { cursor.current[block.id] = [event.currentTarget.selectionStart, event.currentTarget.selectionEnd]; }}
                  onChange={event => updateCellDraft(block, event.target.value)}/>
              </div>
              : block.kind === 'markdown' ? <div className="notebook-preview" onDoubleClick={() => setEditingId(block.id)}><Markdown text={draft}/></div>
                : <div className="notebook-code-preview">
                  <div className="notebook-code-source">
                    <CodePreview source={draft} language={language === 'sql' ? 'sql' : 'python'}
                      placeholder="Press Enter to write code." deferHighlight={deferCodeHighlight}/>
                  </div>
                  <div className="notebook-code-output">{language === 'sql' ? sqlPanel : pythonPanel}</div>
                </div>}
          {chartFailure?.blockId === block.id && chartFailure.executionId === chartExecution?.id &&
            <p className="inline-error" role="alert">{chartFailure.message}</p>}
        </ContextMenuTrigger><ContextMenuContent>{cellActions(ContextMenuItem, ContextMenuSeparator)}</ContextMenuContent></ContextMenu></Fragment>;
      })}<InsertionSlot disabled={busy} location={notebook.blocks.length ? `after cell ${notebook.blocks.length}` : 'in the empty notebook'} insert={kind => void action(() => insert(kind, notebook.blocks.at(-1)?.id, notebook.blocks.length ? 'after' : undefined))}/>{!notebook.blocks.length && <Empty className="notebook-empty-hint"><EmptyHeader><EmptyDescription>Add a cell to begin this notebook.</EmptyDescription></EmptyHeader><EmptyContent><Button disabled={busy} onClick={() => void action(() => insert('code'))}>+ Code</Button><Button disabled={busy} onClick={() => void action(() => insert('markdown'))}>+ Text</Button></EmptyContent></Empty>}</div>
      <NotebookAnalysisForm sources={sources} sourceId={analysisSourceId} onSourceChange={id => { setAnalysisSourceId(id); setConfiguration(defaultConfiguration()); setTargetResultId(null); setAnalysisError(''); }} columns={columns} schemaLoading={schemaLoading} schemaError={schemaError} config={configuration} onConfigChange={setConfiguration} targetResultId={targetResultId} onNewResult={() => { setTargetResultId(null); setAnalysisNotice("The next run will add a new result cell."); }} running={!!analysisRunId} canCancel={analysisCanCancel} notice={analysisNotice} error={analysisError} onRun={() => void runAnalysis()} onCancel={() => void cancelAnalysis()}/>
      {!!executions.length && <div className="notebook-add"><label htmlFor="execution-select">Saved execution</label><Select id="execution-select" value={executionId} onChange={e => setExecutionId(e.target.value)}><option value="">Choose an execution</option>{executions.map(item => <option key={item.id} value={item.id}>{notebookExecutionLabel(item, sources)}</option>)}</Select><Button disabled={busy || !succeeded} onClick={() => void action(async () => { const block = await invoke<Block>('add_block', { notebookId: notebook.id, kind: 'result', content: '', executionId }); await reload(); setSelectedId(block.id); focusCell(block.id); })}>Add result</Button>{succeeded && <details className="notebook-execution-choice-details"><summary>Selected execution details</summary><small>Execution ID: {succeeded.id}<br/>Dataset ID: {succeeded.dataset_id}<br/>Source fingerprint: {succeeded.source_fingerprint}<br/>Recorded status: {succeeded.status}</small><div>Original parameters</div><pre>{succeeded.parameters}</pre></details>}</div>}
      </div>
    </>}
    <NotebookAuditDialog notebookId={notebook?.id} open={auditDialogOpen} blocks={notebook?.blocks ?? []} markedIds={auditMarkedIds} objective={auditObjective} context={auditContext} busy={auditBusy} error={auditError} onObjectiveChange={setAuditObjective} onContextChange={setAuditContext} onUnmark={toggleAuditCell} onClose={() => setAuditDialogOpen(false)} onSave={() => void saveAudit(false)} onConfirm={excluded => void saveAudit(true, excluded)}/>
    <ConfirmationDialog open={pendingOutputAction !== null} title={pendingOutputAction === 'cleanup' ? 'Permanently clean up saved outputs?' : 'Clear all Code outputs?'} description={pendingOutputAction === 'cleanup' ? `Permanently remove ${outputUsage?.reclaimable_blobs ?? 0} unused blobs (${((outputUsage?.reclaimable_bytes ?? 0) / 1024).toFixed(1)} KiB) from this project? Execution records remain.` : 'Hide all saved Code outputs in this notebook? Execution records remain. Unused storage can be reclaimed separately.'} confirmLabel={pendingOutputAction === 'cleanup' ? 'Clean up' : 'Clear outputs'} destructive onCancel={() => setPendingOutputAction(null)} onConfirm={() => { const selected=pendingOutputAction; setPendingOutputAction(null); if (selected) void action(() => selected === 'cleanup' ? cleanupOutputs() : clearOutputs()); }}/>
    <ConfirmationDialog open={pendingDelete !== null} title={pendingDelete?.kind === 'notebook' ? 'Delete notebook?' : 'Delete cell?'} description={pendingDelete?.kind === 'notebook' ? `Delete “${pendingDelete.title}” and all its cells? This cannot be undone.` : 'Delete this cell? This cannot be undone.'} confirmLabel="Delete" destructive onCancel={() => setPendingDelete(null)} onConfirm={confirmDelete}/>
  </div>
  {!notebook && auditInspectorTarget && createPortal(<p className="audit-sidebar-content">Open a notebook to see its audit history.</p>, auditInspectorTarget)}
  {notebook && <NotebookAuditResults key={notebook.id} notebookId={notebook.id} blocks={notebook.blocks}
    active={active} inspectorTarget={auditInspectorTarget} reportOpen={auditReportOpen}
    onExpand={openAuditReport} onBack={closeAuditReport} confirmed={confirmedAudit}
    onCell={(id, targetNotebook) => {
      onShowNotebook?.();
      rememberEditorSelection();
      if (targetNotebook && targetNotebook !== notebook.id) {
        if (busy || executionLock.current) return Promise.reject(new Error('Wait for the current Notebook operation to finish, then open the cited cell.'));
        setBusy(true);
        return (async () => {
          try {
            if (dirty) await saveNotebook();
            await load(targetNotebook, id);
            closeAuditReport(id);
          } finally { setBusy(false); }
        })();
      }
      select(id);
      closeAuditReport(id);
    }}/>}
  </>;
}
