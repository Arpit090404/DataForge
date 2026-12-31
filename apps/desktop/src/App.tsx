import { DatasetRelationships } from './DatasetRelationships';
import { Badge } from './components/ui/badge';
import { Table, TableHeader, TableBody, TableRow, TableHead, TableCell, TableEmpty } from './components/ui/table';
import { useEffect, useRef, useState, useSyncExternalStore, type CSSProperties } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open, save } from '@tauri-apps/plugin-dialog';
import { Button, IconButton } from './components/ui/button';
import { Input } from './components/ui/input';
import { PlanTool, type PlanToolAction, type PlanToolRequest } from './PlanTool';
import { ChatSidebar, ChatWorkspace, useChatInvestigation, type PlanTarget } from './ChatWorkspace';
import type { PinnedEvidence } from './ChatCitation';
import { useConversations } from './conversations';
import { InputGroupInput, SearchInputGroup } from './components/ui/input-group';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from './components/ui/context-menu';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from './components/ui/empty';
import { Select } from './components/ui/select';
import { Sidebar, SidebarContent, SidebarGroup, SidebarHeader, SidebarMenu } from './components/ui/sidebar';
import { SidebarResizeHandle } from './components/ui/sidebar-resize-handle';
import { Tabs, TabsContent, TabsList, TabsTrigger } from './components/ui/tabs';
import NotebookWorkspace from './Notebook';
import NotebookSessionResults from './NotebookSessionResults';
import ChatSettings from './ChatSettings';
import CodexUsage from './CodexUsage';
import AIProvidersSettings from './AIProvidersSettings';
import { startCodexCapabilityRefresh } from './codexCapabilities';
import { ProjectFiles } from './ProjectFiles';
import { DataExplorer } from './DataExplorer';
import { useProjectFiles, type EntryRef } from './useProjectFiles';
import {
  Activity, Archive, ArrowRight, Download,
  ChevronDown, CircleAlert, ClipboardCheck, Database, FilePlus2, FileSpreadsheet, FolderOpen, FolderTree,
  LayoutDashboard, ListChecks, MessageSquare, NotebookPen, PanelLeftClose, PanelLeftOpen, PanelRightClose, PanelRightOpen,
  Plus, RefreshCw, Settings2, Table2, X, Minus, Square, Copy,
} from 'lucide-react';

type Mode = 'Chat' | 'Notebook' | 'Dashboard';
const modeTabs = [
  { value: 'Chat', icon: MessageSquare },
  { value: 'Notebook', icon: NotebookPen },
  { value: 'Dashboard', icon: LayoutDashboard },
] as const;
const inspectorTools = [
  { id: 'data', label: 'Data Explorer', icon: Database },
  { id: 'files', label: 'Files', icon: FolderTree },
  { id: 'audit', label: 'Audit', icon: ClipboardCheck },
  { id: 'plan', label: 'Plan', icon: ListChecks },
] as const;
type InspectorTool = (typeof inspectorTools)[number]['id'];
type Status = 'ready' | 'missing' | 'changed';
type Project = { id: string; name: string; path: string; created_at: string };
type Dataset = { id: string; name: string; path: string; size_bytes: number; registered_at: string; fingerprint: string; status: Status; project_relative_path?: string[] | null };
type ColumnProfile = { name: string; data_type: 'text' | 'integer' | 'decimal' | 'boolean'; null_count: number; distinct_count: number; distinct_exact: boolean; min: number | null; max: number | null; mean: number | null; median: number | null };
type Inspection = { dataset: Dataset; columns: ColumnProfile[]; rows: (string | null)[][]; row_count: number | null; row_count_exact: boolean; preview_truncated: boolean; scanned_rows: number };
type ProjectState = { project: Project; datasets: Dataset[] };
type Comparison = 'eq' | 'ne' | 'gt' | 'lt' | 'ge' | 'le' | 'contains' | 'is_null' | 'is_not_null';
type FilterExpr = { op: 'and' | 'or'; conditions: FilterExpr[] } | { column: string; op: Comparison; value?: string };
type SortSpec = { column: string; direction: 'asc' | 'desc'; nulls: 'first' | 'last' };
type Aggregation = { op: 'count' | 'sum' | 'average' | 'min' | 'max' | 'distinct_count'; column?: string; alias: string };
type AnalyticsRequest = { kind: 'rows' | 'group'; filters?: FilterExpr; sort?: SortSpec[]; group_by?: string[]; aggregations?: Aggregation[]; limit?: number; offset?: number };
type Execution = { id: string; dataset_id: string; operation_type: string; parameters: string; started_at: string; completed_at: string | null; status: string; result_row_count: number | null; error_summary: string | null; duckdb_version: string | null; source_fingerprint: string };
type AnalyticsResult = { execution: Execution; columns: { name: string; data_type: string }[]; rows: (string | null)[][]; total_rows: number | null; has_more: boolean };
type AnalysisSettings = { kind: AnalyticsRequest['kind']; filters: FilterGroup; sort: SortSpec[]; groupBy: string[]; aggregations: Aggregation[]; limit: number };
type DisplayedResult = { data: AnalyticsResult; request: AnalyticsRequest; settings: string; invalidated: boolean };

const SIDEBAR_WIDTH_DEFAULT = 248;
const SIDEBAR_WIDTH_MIN = 210;
const SIDEBAR_WIDTH_MAX = 340;
const SIDEBAR_WIDTH_KEY = 'dataforge:left-sidebar-width';
const INSPECTOR_WIDTH_DEFAULT = 270;
const INSPECTOR_WIDTH_MIN = 250;
const INSPECTOR_WIDTH_MAX = 480;
const INSPECTOR_WIDTH_KEY = 'dataforge:right-sidebar-width';
const INSPECTOR_MEDIA = '(min-width: 1101px)';

function subscribeInspectorWidth(onChange: () => void): () => void {
  const media = window.matchMedia(INSPECTOR_MEDIA);
  media.addEventListener('change', onChange);
  return () => media.removeEventListener('change', onChange);
}

function inspectorFits(): boolean { return window.matchMedia(INSPECTOR_MEDIA).matches; }

function storedSidebarWidth(key: string, min: number, max: number, fallback: number): number {
  try {
    const value = Number(window.localStorage.getItem(key));
    return Number.isFinite(value) && value > 0 ? Math.min(max, Math.max(min, value)) : fallback;
  } catch { return fallback; }
}

function errorMessage(error: unknown): string {
  if (error && typeof error === 'object' && 'message' in error && typeof error.message === 'string') return error.message;
  if (typeof error === 'string') {
    try { const parsed: unknown = JSON.parse(error); if (parsed && typeof parsed === 'object' && 'message' in parsed && typeof parsed.message === 'string') return parsed.message; } catch { /* Tauri may return a plain string. */ }
    return error;
  }
  return 'The operation could not be completed. Please try again.';
}

function byteSize(value: number): string {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / (1024 * 1024)).toFixed(1)} MB`;
}

function shortNumber(value: number | null): string {
  if (value === null) return '—';
  return Number.isInteger(value) ? String(value) : Number(value.toPrecision(5)).toString();
}

function ProjectDialog({ onClose, onCreate, busy }: { onClose: () => void; onCreate: (name: string, location: string) => Promise<void>; busy: boolean }) {
  const nameRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState('');
  const [location, setLocation] = useState('');
  const [error, setError] = useState('');
  async function pickFolder() {
    try {
      const result = await open({ directory: true, multiple: false, title: 'Choose parent folder for new project' });
      if (typeof result === 'string') setLocation(result);
    } catch (e) { setError(errorMessage(e)); }
  }
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    if (!name.trim() || !location) { setError('Enter a project name and choose a parent folder.'); return; }
    setError('');
    try { await onCreate(name.trim(), location); } catch (e) { setError(errorMessage(e)); }
  }
  return <Dialog open onOpenChange={next => { if (!next && !busy) onClose(); }} disablePointerDismissal>
    <DialogContent className="project-dialog" initialFocus={nameRef}>
    <DialogHeader><div><span className="eyebrow">NEW WORKSPACE</span><DialogTitle>Create project</DialogTitle></div><IconButton label="Close" onClick={onClose} disabled={busy}><X size={16} /></IconButton></DialogHeader>
    <DialogBody><DialogDescription>Choose where DataForge will keep this project's metadata. Your source files stay in their original locations.</DialogDescription></DialogBody>
    <form onSubmit={submit}>
      <label className="field-label" htmlFor="project-name">Project name</label>
      <Input ref={nameRef} id="project-name" maxLength={100} value={name} onChange={e => setName(e.target.value)} placeholder="Quarterly research" disabled={busy} />
      <label className="field-label" htmlFor="project-location">Parent folder</label>
      <div className="folder-field"><Input id="project-location" value={location} readOnly placeholder="Choose a folder" /><Button type="button" variant="secondary" onClick={pickFolder} disabled={busy}>Browse</Button></div>
      {error && <div className="inline-error" role="alert"><CircleAlert size={16}/>{error}</div>}
      <DialogFooter><Button type="button" size="xs" variant="text" onClick={onClose} disabled={busy}>Cancel</Button><Button type="submit" size="xs" variant="primary" loading={busy}>{busy ? 'Creating…' : 'Create project'}<ArrowRight size={16}/></Button></DialogFooter>
    </form>
    </DialogContent>
  </Dialog>;
}

export default function App() {
  useEffect(startCodexCapabilityRefresh, []);
  const [project, setProject] = useState<Project | null>(null);
  const [datasets, setDatasets] = useState<Dataset[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [inspection, setInspection] = useState<Inspection | null>(null);
  const [inspectedExecution, setInspectedExecution] = useState<Execution | null>(null);
  const [mode, setMode] = useState<Mode>('Chat');
  const [notebookDirty, setNotebookDirty] = useState(false);
  const [projectSession, setProjectSession] = useState(0);
  const [auditReportOpen, setAuditReportOpen] = useState(false);
  const [resultRevision, setResultRevision] = useState(0);
  const [citationTarget, setCitationTarget] = useState<{ serial: number; notebookId: string; cellId: string } | null>(null);
  const [resultTarget, setResultTarget] = useState<{ serial: number; id: string } | null>(null);
  const [sidebarSearch, setSidebarSearch] = useState('');
  const [dataDialogOpen, setDataDialogOpen] = useState(false);
  const [sourceSearch, setSourceSearch] = useState('');
  const [sourceError, setSourceError] = useState<string | null>(null);
  const [fileSourceError, setFileSourceError] = useState<string | null>(null);
  const [filesDialogOpen, setFilesDialogOpen] = useState(false);
  const narrowToolsTrigger = useRef<HTMLButtonElement>(null);
  const filesDialogClose = useRef<HTMLButtonElement>(null);
  const dataDialogClose = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => { if (notebookDirty) { event.preventDefault(); event.returnValue = ''; } };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  }, [notebookDirty]);
  const [inspectorOpen, setInspectorOpen] = useState(false);

  const [inspectorToolsState, setInspectorToolsState] = useState<{ open: InspectorTool[]; selected: InspectorTool | null }>({ open: [], selected: null });
  const inspectorTool = inspectorToolsState.selected;
  const [auditInspectorTarget, setAuditInspectorTarget] = useState<HTMLDivElement | null>(null);
  const inspectorCanShow = useSyncExternalStore(subscribeInspectorWidth, inspectorFits);
  useEffect(() => { if (inspectorCanShow) { setFilesDialogOpen(false); setDataDialogOpen(false); } }, [inspectorCanShow]);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [maximized, setMaximized] = useState(false);
  const [pendingClose, setPendingClose] = useState(false);
  const allowClose = useRef(false);
  const notebookDirtyRef = useRef(notebookDirty);
  notebookDirtyRef.current = notebookDirty;
  useEffect(() => {
    const appWindow = getCurrentWindow();
    let active = true;
    void appWindow.isMaximized().then(value => { if (active) setMaximized(value); }).catch(() => {});
    let unlistenResize: (() => void) | undefined;
    let unlistenClose: (() => void) | undefined;
    void appWindow.onResized(() => { void appWindow.isMaximized().then(value => { if (active) setMaximized(value); }).catch(() => {}); }).then(unlisten => { if (active) unlistenResize = unlisten; else unlisten(); }).catch(() => {});
    void appWindow.onCloseRequested(event => {
      if (notebookDirtyRef.current && !allowClose.current) { event.preventDefault(); setPendingClose(true); }
    }).then(unlisten => { if (active) unlistenClose = unlisten; else unlisten(); }).catch(() => {});
    return () => { active = false; unlistenResize?.(); unlistenClose?.(); };
  }, []);
  function windowAction(action: Promise<void>) { void action.catch(e => setError(errorMessage(e))); }
  const [sidebarWidth, setSidebarWidth] = useState(() => storedSidebarWidth(SIDEBAR_WIDTH_KEY, SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_DEFAULT));
  const [inspectorWidth, setInspectorWidth] = useState(() => storedSidebarWidth(INSPECTOR_WIDTH_KEY, INSPECTOR_WIDTH_MIN, INSPECTOR_WIDTH_MAX, INSPECTOR_WIDTH_DEFAULT));
  const [resizingSidebar, setResizingSidebar] = useState(false);
  useEffect(() => {
    try {
      window.localStorage.setItem(SIDEBAR_WIDTH_KEY, String(sidebarWidth));
      window.localStorage.setItem(INSPECTOR_WIDTH_KEY, String(inspectorWidth));
    } catch { /* Layout remains usable when storage is unavailable. */ }
  }, [sidebarWidth, inspectorWidth]);
  const [showCreate, setShowCreate] = useState(false);
  const [showChatSettings, setShowChatSettings] = useState(false);
  const [showProviders, setShowProviders] = useState(false);
  const [pendingProject, setPendingProject] = useState<'new' | 'open' | null>(null);
  const [pendingSource, setPendingSource] = useState<Dataset | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const conversations = useConversations(project?.id, projectSession, cause => setError(errorMessage(cause)));
  const chat = { ...conversations, start: () => { selectMode('Chat'); void conversations.create(); } };
  const investigation = useChatInvestigation(chat.active);
  const { plans, proposals, context } = investigation;
  const [planTarget, setPlanTarget] = useState<PlanTarget>();
  const [planAction, setPlanAction] = useState<PlanToolAction>();
  const [planRequest, setPlanRequest] = useState<PlanToolRequest>();
  const planActionSerial = useRef(0);
  const waitingForPlan = useRef(new Set<string>());
  useEffect(() => {
    const state = plans.activeEntry?.state;
    if (!state) return;
    if (!state.drafts.length && !state.revisions.length) {
      waitingForPlan.current.add(state.investigation_id);
    } else if (waitingForPlan.current.delete(state.investigation_id)) {
      openInspectorTool('plan');
    }
  }, [plans.activeEntry]);
  useEffect(() => { setPlanTarget(undefined); setPlanAction(undefined); setPlanRequest(undefined); }, [chat.active?.id, projectSession]);
  const requestSerial = useRef(0);
  const sourceSession = useRef(0);
  const selected = datasets.find(item => item.id === selectedId) ?? null;

  function activate(state: ProjectState) {
    requestSerial.current += 1;
    sourceSession.current += 1;
    setNotebookDirty(false);
    waitingForPlan.current.clear();
    setProjectSession(value => value + 1);
    setAuditReportOpen(false);
    setResultRevision(0);
    setSidebarSearch('');
    setSourceSearch('');
    setSourceError(null);
    setFileSourceError(null);
    setPendingSource(null);
    setResultTarget(null);
    setDataDialogOpen(false);
    if (!inspectorCanShow) setFilesDialogOpen(false);
    setProject(state.project);
    setDatasets(state.datasets);
    setSelectedId(null);
    setInspection(null);
    setInspectedExecution(null);
    setError(null);
    setMode('Chat');
  }

  async function createProject(name: string, location: string) {
    setBusy('Creating project'); setError(null);
    try { activate(await invoke<ProjectState>('create_project', { name, location })); setShowCreate(false); }
    finally { setBusy(null); }
  }

  async function openProject() {
    setError(null);
    try {
      const path = await open({ directory: true, multiple: false, title: 'Open a DataForge project folder' });
      if (typeof path !== 'string') return;
      setBusy('Opening project');
      activate(await invoke<ProjectState>('open_project', { path }));
    } catch (e) { setError(errorMessage(e)); }
    finally { setBusy(null); }
  }

  function requestProject(next: 'new' | 'open') {
    if (notebookDirty) setPendingProject(next);
    else if (next === 'new') setShowCreate(true);
    else void openProject();
  }

  function confirmProject() {
    const next = pendingProject;
    setPendingProject(null);
    if (next === 'new') setShowCreate(true);
    else if (next === 'open') void openProject();
  }

  async function refreshDatasets() {
    if (!project) return;
    const session = sourceSession.current;
    const selection = requestSerial.current;
    setBusy('Checking sources'); setSourceError(null);
    try {
      const next = await invoke<Dataset[]>('list_datasets');
      if (session !== sourceSession.current) return;
      setDatasets(next);
      if (selectedId && selection === requestSerial.current) {
        const item = next.find(dataset => dataset.id === selectedId);
        if (item?.status !== 'ready') setInspection(null);
      }
    } catch (e) { if (session === sourceSession.current) setSourceError(errorMessage(e)); }
    finally { if (session === sourceSession.current && selection === requestSerial.current) setBusy(null); }
  }

  async function registerCsv(fromExplorer = false) {
    if (!project) return;
    const session = sourceSession.current;
    const reportError = fromExplorer ? setSourceError : setError;
    reportError(null);
    try {
      const path = await open({ multiple: false, filters: [{ name: 'CSV files', extensions: ['csv'] }], title: 'Choose a CSV file' });
      if (typeof path !== 'string' || session !== sourceSession.current) return;
      setBusy('Registering source');
      const dataset = await invoke<Dataset>('register_csv', { path, projectId: project.id });
      if (session !== sourceSession.current) return;
      setDatasets(current => current.some(item => item.id === dataset.id) ? current : [...current, dataset]);
      if (!fromExplorer) setDataDialogOpen(false);
      setSourceSearch('');
      await selectDataset(dataset.id, fromExplorer);
    } catch (e) { if (session === sourceSession.current) reportError(errorMessage(e)); }
    finally { if (session === sourceSession.current) setBusy(null); }
  }

  async function removeSource() {
    if (!pendingSource || !project) return;
    const session = sourceSession.current;
    const id = pendingSource.id;
    setBusy('Removing source'); setSourceError(null);
    try {
      await invoke('unregister_source_v1', { datasetId: id });
      if (session !== sourceSession.current) return;
      setDatasets(current => current.filter(item => item.id !== id));
      if (selectedId === id) { requestSerial.current += 1; setSelectedId(null); setInspection(null); setInspectedExecution(null); }
      setPendingSource(null);
    } catch (e) { if (session === sourceSession.current) { setSourceError(errorMessage(e)); setPendingSource(null); } }
    finally { if (session === sourceSession.current) setBusy(null); }
  }

  async function selectDataset(id: string, keepMode = false) {
    const serial = ++requestSerial.current;
    if (!keepMode) setMode('Chat');
    setSelectedId(id); setInspection(null); setInspectedExecution(null); setError(null); setSourceError(null);
    setBusy('Reading CSV');
    try {
      const result = await invoke<Inspection>('inspect_csv', { datasetId: id, limit: 100 });
      if (serial === requestSerial.current) {
        setInspection(result);
        setDatasets(previous => previous.map(item => item.id === id ? { ...item, ...result.dataset,
          project_relative_path: result.dataset.project_relative_path ?? item.project_relative_path } : item));
      }
    } catch (e) {
      if (serial === requestSerial.current) {
        (keepMode ? setSourceError : setError)(errorMessage(e));
        try {
          const next = await invoke<Dataset[]>('list_datasets');
          if (serial === requestSerial.current) setDatasets(next);
        } catch { /* The first error is more useful. */ }
      }
    } finally { if (serial === requestSerial.current) setBusy(null); }
  }

  function navigateEvidence(pin: PinnedEvidence) {
    const { selection, snapshot } = pin;
    if (selection.kind === 'dataset') { void selectDataset(selection.id); return; }
    if (selection.kind === 'analytical_result') {
      openSessionResult(selection.id);
      return;
    }
    const notebookId = snapshot.notebook_id ?? pin.source_notebook_id;
    const cellId = selection.kind === 'notebook_cell' ? selection.id : snapshot.producer_cell_id;
    if (typeof notebookId === 'string' && typeof cellId === 'string') {
      setCitationTarget(previous => ({ serial: (previous?.serial ?? 0) + 1, notebookId, cellId }));
      setMode('Notebook');
    }
  }

  function selectMode(next: Mode) {
    requestSerial.current += 1;
    setSelectedId(null); setInspection(null); setMode(next); setError(null); setBusy(null);
  }

  function openInspectorTool(id: InspectorTool) {
    setInspectorToolsState(previous => ({ open: previous.open.includes(id) ? previous.open : [...previous.open, id], selected: id }));
    setInspectorOpen(true);
  }

  function closeInspectorTool() {
    setInspectorToolsState(previous => {
      const index = previous.open.findIndex(id => id === previous.selected);
      const open = previous.open.filter(id => id !== previous.selected);
      return { open, selected: open[Math.min(index, open.length - 1)] ?? null };
    });
  }

  const notebookMode = !!project && mode === 'Notebook';
  const auditInspectorHidden = notebookMode && auditReportOpen && inspectorTool === 'audit';
  const inspectorAvailable = inspectorCanShow && !auditInspectorHidden;
  const inspectorVisible = inspectorAvailable && inspectorOpen;
  function openDataExplorer() {
    openInspectorTool('data');
    if (!inspectorCanShow) {
      setFilesDialogOpen(false);
      setDataDialogOpen(true);
    }
  }
  function openFiles() {
    openInspectorTool('files');
    if (!inspectorCanShow) {
      setDataDialogOpen(false);
      setFilesDialogOpen(true);
    }
  }
  const filesInDialog = !inspectorCanShow && filesDialogOpen;
  const filesModel = useProjectFiles(project?.id, projectSession, inspectorToolsState.open.includes('files'));
  const filesSources = new Map(datasets.flatMap(source => source.project_relative_path
    ? [[JSON.stringify(source.project_relative_path), source.id] as const] : []));
  function openRegisteredSource(id: string) {
    setSourceSearch('');
    openDataExplorer();
    void selectDataset(id, true);
  }
  async function registerFile(entry: EntryRef) {
    const scope = filesModel.scope;
    if (!scope || busy) return;
    const session = sourceSession.current;
    setFileSourceError(null);
    setBusy('Registering source');
    try {
      const source = await invoke<Dataset>('files_register_source_v1', { scope, entry });
      if (session !== sourceSession.current) return;
      setDatasets(current => current.some(item => item.id === source.id) ? current : [...current, source]);
      setSourceSearch('');
      openDataExplorer();
      await selectDataset(source.id, true);
    } catch (cause) {
      if (session === sourceSession.current) setFileSourceError(errorMessage(cause));
    } finally {
      if (session === sourceSession.current) setBusy(null);
    }
  }

  const filesSourceActions = {
    registered: filesSources, busy: !!busy, error: fileSourceError,
    onRegister: (entry: EntryRef) => void registerFile(entry), onView: openRegisteredSource,
  };

  function openSessionResult(id: string) {
    setResultTarget(previous => ({ serial: (previous?.serial ?? 0) + 1, id }));
    openDataExplorer();
  }

  const dataExplorer = <DataExplorer projectOpen={!!project} sources={datasets} selected={selected}
    busy={busy} error={sourceError} search={sourceSearch} onSearch={setSourceSearch}
    onAdd={() => void registerCsv(true)} onRefresh={() => void refreshDatasets()}
    onSelect={source => void selectDataset(source.id, true)}
    onPreview={source => { setDataDialogOpen(false); void selectDataset(source.id); }}
    onRemove={setPendingSource}>
    <SidebarMenu>
      <NotebookSessionResults key={projectSession} projectId={project?.id ?? null} datasets={datasets}
        revision={resultRevision} search="" citationTarget={resultTarget} onReleased={() => setResultRevision(value => value + 1)}/>
    </SidebarMenu>
    {selected && <DatasetInspector dataset={selected} inspection={inspection} execution={inspectedExecution?.dataset_id === selected.id ? inspectedExecution : null}/>}
  </DataExplorer>;

  const welcome = <Empty className="welcome-state"><EmptyHeader><EmptyMedia variant="icon"><Table2 aria-hidden="true"/></EmptyMedia><EmptyTitle role="heading" aria-level={1}>Start with a project.</EmptyTitle><EmptyDescription>Create a local workspace for your data sources and analysis history. You can add a CSV after the project opens.</EmptyDescription></EmptyHeader><EmptyContent className="welcome-actions"><Button variant="secondary" size="xs" onClick={() => requestProject('new')}><Plus aria-hidden="true"/> Create project</Button><Button variant="secondary" size="xs" onClick={() => requestProject('open')}><FolderOpen aria-hidden="true"/> Open project</Button></EmptyContent></Empty>;

  return <ContextMenu><ContextMenuTrigger render={<Tabs value={mode} onValueChange={next => { if (next === 'Chat' || next === 'Notebook' || next === 'Dashboard') selectMode(next); }} className={`app-shell${notebookMode ? ' notebook-mode' : ''}${!sidebarOpen ? ' sidebar-closed' : ''}${resizingSidebar ? ' resizing-sidebar' : ''}`} style={{ '--sidebar-width': `${sidebarWidth}px`, '--inspector-width': `${inspectorWidth}px` } as CSSProperties}/>}>
    <header className="topbar">
      <div className="titlebar-brand">
        <IconButton label={sidebarOpen ? 'Hide project sidebar' : 'Show project sidebar'} aria-pressed={sidebarOpen}
          onClick={() => setSidebarOpen(open => !open)}>{sidebarOpen ? <PanelLeftClose aria-hidden="true"/> : <PanelLeftOpen aria-hidden="true"/>}</IconButton>
        <div className="brand-mark" aria-hidden="true"><span/><span/><span/><span/></div>
        <span data-tauri-drag-region>DataForge</span>
      </div>
      <div className="titlebar-drag" data-tauri-drag-region aria-hidden="true" />
      <TabsList variant="line" className="mode-switch" aria-label="Workspace mode">{modeTabs.map(({ value, icon: Icon }) => <TabsTrigger key={value} value={value}><Icon aria-hidden="true"/>{value}</TabsTrigger>)}</TabsList>
      <div className="titlebar-drag" data-tauri-drag-region aria-hidden="true" />
      <div className="top-actions">
        <IconButton label="New project" onClick={() => requestProject('new')}><Plus size={16}/></IconButton>
        <IconButton label="Open project" onClick={() => requestProject('open')}><FolderOpen size={16}/></IconButton>
        <CodexUsage onOpenProviders={() => setShowProviders(true)}/>
        <DropdownMenu>
          <DropdownMenuTrigger render={<Button variant="icon" aria-label="Settings" title="Settings"/>}><Settings2 size={16}/></DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onClick={() => setShowChatSettings(true)}>Chat</DropdownMenuItem>
            <DropdownMenuItem onClick={() => setShowProviders(true)}>AI Providers</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        {inspectorAvailable ? <IconButton label={inspectorVisible ? 'Hide inspector' : 'Show inspector'} aria-pressed={inspectorVisible} onClick={() => setInspectorOpen(open => !open)}>{inspectorVisible ? <PanelRightClose size={16}/> : <PanelRightOpen size={16}/>}</IconButton> :
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button ref={narrowToolsTrigger} variant="icon" aria-label="Open sidebar tool" title="Open sidebar tool"/>}><PanelRightOpen aria-hidden="true"/></DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onClick={openDataExplorer}><Database aria-hidden="true"/>Data Explorer</DropdownMenuItem>
              <DropdownMenuItem onClick={openFiles}><FolderTree aria-hidden="true"/>Files</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>}
        <div className="window-controls" role="group" aria-label="Window controls">
          <Button variant="icon" type="button" aria-label="Minimize window" onClick={() => windowAction(getCurrentWindow().minimize())}><Minus size={16}/></Button>
          <Button variant="icon" type="button" aria-label={maximized ? 'Restore window' : 'Maximize window'} onClick={() => windowAction(getCurrentWindow().toggleMaximize())}>{maximized ? <Copy size={14}/> : <Square size={14}/>}</Button>
          <Button variant="icon" type="button" aria-label="Close window" className="window-close" onClick={() => windowAction(getCurrentWindow().close())}><X size={16}/></Button>
        </div>
      </div>
    </header>
    <div className={`body-grid ${inspectorVisible ? '' : 'inspector-hidden'}${!sidebarOpen ? ' sidebar-hidden' : ''}`}>
      {sidebarOpen && <Sidebar aria-label="Conversation navigation">
        <SidebarHeader>
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button className="sidebar-project-switcher" size="small" variant="ghost" aria-label={`Switch project: ${project?.name ?? 'No project open'}`} title={project?.name ?? 'No project open'}/>}>
              <FolderOpen aria-hidden="true"/><span>{project?.name ?? 'No project open'}</span><ChevronDown aria-hidden="true"/>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start">
              <DropdownMenuItem disabled={!!busy} onClick={() => requestProject('new')}><Plus aria-hidden="true"/>New project</DropdownMenuItem>
              <DropdownMenuItem disabled={!!busy} onClick={() => requestProject('open')}><FolderOpen aria-hidden="true"/>Open project…</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          <SearchInputGroup>
            <InputGroupInput aria-label="Search conversations" value={sidebarSearch} disabled={!project} onChange={event => setSidebarSearch(event.target.value)}
              onKeyDown={event => { if (event.key === 'Escape') setSidebarSearch(''); }} placeholder="Search chats"/>
          </SearchInputGroup>
        </SidebarHeader>
        <SidebarContent>
          <SidebarGroup>
            <ChatSidebar key={`chats-${projectSession}`} chat={{ ...chat, start: () => { setSidebarSearch(''); chat.start(); } }} enabled={!!project && !busy} visible={mode === 'Chat' && !selected}
              search={sidebarSearch} onOpen={id => { selectMode('Chat'); void conversations.open(id); }} errorMessage={errorMessage}/>
          </SidebarGroup>
        </SidebarContent>
        <SidebarResizeHandle side="left" width={sidebarWidth} min={SIDEBAR_WIDTH_MIN} max={SIDEBAR_WIDTH_MAX}
          defaultWidth={SIDEBAR_WIDTH_DEFAULT} onWidth={setSidebarWidth} onResize={setResizingSidebar}/>
      </Sidebar>}

      <main className="main-workspace">
        {error && <div className="error-banner" role="alert"><CircleAlert size={16}/><span>{error}</span><IconButton label="Dismiss error" onClick={() => setError(null)}><X size={16}/></IconButton></div>}
        <div className="workspace-content">
          <TabsContent value="Chat" keepMounted className="workspace-panel">{!project ? welcome : <>
            {selected && <><DatasetWorkspace projectId={project.id} datasets={datasets} dataset={selected} inspection={inspection} busy={busy} onRefresh={() => selectDataset(selected.id)} />{inspection && <AnalyticsPanel key={selected.id} dataset={selected} columns={inspection.columns} onSelectExecution={setInspectedExecution} />}</>}
            <div className={selected ? 'hidden' : 'contents'}><ChatWorkspace key={projectSession} chat={chat} investigation={investigation} target={planTarget} onTargetShown={() => setPlanTarget(undefined)} planAction={planAction} authorizationAnchorVisible={mode === 'Chat' && !selected}
            onPlanRequestState={(serial, state) => {
              if (planAction?.serial === serial && planActionSerial.current === serial) {
                setPlanRequest(state && { ...planAction, ...state });
                if (!state || state.error) setPlanAction(undefined);
              }
            }} datasets={datasets} onAddSource={datasets.length ? undefined : () => void registerCsv()} onNavigateEvidence={navigateEvidence}
            onNotebookResult={(notebookId, blockId) => { setCitationTarget(previous => ({ serial: (previous?.serial ?? 0) + 1, notebookId, cellId: blockId })); setMode('Notebook'); }}
            onOpenSessionResult={openSessionResult}
            onSessionResultPublished={id => { setResultRevision(value => value + 1); openSessionResult(id); }}/></div></>}</TabsContent>
          <TabsContent value="Notebook" keepMounted className="workspace-panel">{!project ? welcome : <div className="notebook-surface"><NotebookWorkspace key={projectSession} active={mode === 'Notebook'} projectId={project.id} projectName={project.name} citationTarget={citationTarget} auditInspectorTarget={inspectorVisible && inspectorTool === 'audit' ? auditInspectorTarget : null} onShowNotebook={() => setMode('Notebook')} onShowAudit={() => { if (!inspectorCanShow) return false; openInspectorTool('audit'); return true; }} sources={datasets} catalogRevision={resultRevision} auditReportOpen={auditReportOpen} setAuditReportOpen={setAuditReportOpen} onDirtyChange={setNotebookDirty} onResultsChange={() => setResultRevision(value => value + 1)} /></div>}</TabsContent>
          <TabsContent value="Dashboard" keepMounted className="workspace-panel">{!project ? welcome : <DashboardEmpty onAddSource={() => void registerCsv()} hasSources={datasets.length > 0} />}</TabsContent>
        </div>
      </main>

      {inspectorVisible && <aside className="inspector" aria-label="Context inspector">
        <SidebarResizeHandle side="right" width={inspectorWidth} min={INSPECTOR_WIDTH_MIN} max={INSPECTOR_WIDTH_MAX}
          defaultWidth={INSPECTOR_WIDTH_DEFAULT} onWidth={setInspectorWidth} onResize={setResizingSidebar}/>
        <Tabs value={inspectorTool} onValueChange={value => {
          const tool = inspectorTools.find(item => item.id === value);
          if (tool) setInspectorToolsState(previous => ({ ...previous, selected: tool.id }));
        }} className="audit-inspector-tabs">
          <div className="notebook-tool-bar">
            {!!inspectorToolsState.open.length && <TabsList variant="line" className="notebook-tool-tabs" aria-label="Open inspector tools">
              {inspectorToolsState.open.map(id => {
                const tool = inspectorTools.find(item => item.id === id)!;
                return <TabsTrigger key={id} value={id} title={tool.label} aria-label={tool.label}><tool.icon aria-hidden="true"/><span>{tool.label}</span></TabsTrigger>;
              })}
            </TabsList>}
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button variant="icon" aria-label="Open sidebar tool" title="Open sidebar tool"/>}><Plus aria-hidden="true"/></DropdownMenuTrigger>
              <DropdownMenuContent align="start">{inspectorTools.map(tool => <DropdownMenuItem key={tool.id} onClick={() => openInspectorTool(tool.id)}>
                <tool.icon aria-hidden="true"/>{tool.label}
              </DropdownMenuItem>)}</DropdownMenuContent>
            </DropdownMenu>
            {inspectorTool && <IconButton label="Close active sidebar tab" onClick={closeInspectorTool}><X aria-hidden="true"/></IconButton>}
          </div>
          {!inspectorToolsState.open.length && <div className="notebook-tool-picker">
            <h2>Open a tool</h2>
            {inspectorTools.map(tool => <Button key={tool.id} size="small" variant="ghost" onClick={() => openInspectorTool(tool.id)}>
              <tool.icon aria-hidden="true"/>{tool.label}
            </Button>)}
          </div>}
          {inspectorToolsState.open.includes('data') && <TabsContent value="data" keepMounted className="audit-inspector-panel">
            {!dataDialogOpen && dataExplorer}
          </TabsContent>}
          {inspectorToolsState.open.includes('files') && <TabsContent value="files" keepMounted className="audit-inspector-panel project-files-panel">
            <ProjectFiles key={projectSession} model={filesModel} projectName={project?.name} active={inspectorTool === 'files'} sources={filesSourceActions}/>
          </TabsContent>}
          {inspectorToolsState.open.includes('plan') && <TabsContent value="plan" keepMounted className="audit-inspector-panel">
            {chat.active ? <PlanTool key={`${projectSession}/${chat.active.id}`}
              plans={plans} proposals={proposals} context={context} persistent={investigation.persistent} datasets={datasets}
              blocked={chat.pending || !!chat.reply || (!!planRequest && !planRequest.error)}
              request={planRequest} onStopRequest={() => void chat.stopReply()}
              onSelectResult={executionId => {
                if (!chat.active || !context.ready || !context.value) return;
                const selected = context.value.selected.map(item => item.selection);
                if (selected.some(item => item.kind === 'analytical_result' && item.id === executionId) || selected.length >= context.value.limit) return;
                chat.setContext(chat.active.id, [...selected, { kind: 'analytical_result', id: executionId }], context.refresh,
                  cause => setError(errorMessage(cause)));
              }} onAction={action => {
              const request = { ...action, serial: ++planActionSerial.current };
              setPlanRequest({ ...request, text: 'Preparing request…' });
              setPlanAction(request);
            }} onProposal={(investigationId, stepId, revisionId, proposalId) => {
              selectMode('Chat');
              setPlanTarget({ investigationId, stepId, revisionId, proposalId });
            }} onSynthesis={(investigationId, synthesisId) => {
              selectMode('Chat');
              setPlanTarget({ investigationId, synthesisId });
            }}/> : <p className="audit-source-picker">Open a conversation to see its investigation plans.</p>}
          </TabsContent>}
          {inspectorToolsState.open.includes('audit') && <TabsContent value="audit" className="audit-inspector-panel"><div ref={setAuditInspectorTarget}>{!project && <p className="audit-source-picker">Open a project to see its audit history.</p>}</div></TabsContent>}
        </Tabs>
      </aside>}
    </div>
    {showCreate && <ProjectDialog onClose={() => setShowCreate(false)} onCreate={createProject} busy={!!busy}/>}
    {dataDialogOpen && <Dialog open onOpenChange={open => { if (!open) setDataDialogOpen(false); }}>
      <DialogContent initialFocus={dataDialogClose} finalFocus={narrowToolsTrigger}>
        <DialogHeader><DialogTitle>Data Explorer</DialogTitle></DialogHeader>
        <DialogBody>{dataExplorer}</DialogBody>
        <DialogFooter><Button ref={dataDialogClose} size="small" onClick={() => setDataDialogOpen(false)}>Close</Button></DialogFooter>
      </DialogContent>
    </Dialog>}
    {filesInDialog && <Dialog open onOpenChange={open => { if (!open) setFilesDialogOpen(false); }}>
      <DialogContent className="project-files-dialog" initialFocus={filesDialogClose} finalFocus={narrowToolsTrigger}>
        <DialogHeader><DialogTitle>Files</DialogTitle></DialogHeader>
        <DialogBody><ProjectFiles key={projectSession} model={filesModel} projectName={project?.name} active sources={filesSourceActions}/></DialogBody>
        <DialogFooter><Button ref={filesDialogClose} size="small" onClick={() => setFilesDialogOpen(false)}>Close</Button></DialogFooter>
      </DialogContent>
    </Dialog>}
    {showChatSettings && <ChatSettings onClose={() => setShowChatSettings(false)}/>}
    {showProviders && <AIProvidersSettings projectId={project?.id} onClose={() => setShowProviders(false)}/>}
    <ConfirmationDialog open={pendingProject !== null} title="Discard unsaved notebook edits?" description={`Your unsaved notebook edits will be lost if you ${pendingProject === 'new' ? 'create' : 'open'} another project.`} confirmLabel="Discard edits" destructive onCancel={() => setPendingProject(null)} onConfirm={confirmProject}/>
    <ConfirmationDialog open={pendingSource !== null} title="Remove source from project?" description={`${pendingSource?.name ?? 'This source'} will be removed from this project's source list. The original CSV file and saved execution history will remain. Re-adding it later creates a new registration.`} confirmLabel="Remove source" destructive busy={!!busy} onCancel={() => setPendingSource(null)} onConfirm={() => void removeSource()}/>
    <ConfirmationDialog open={pendingClose} title="Discard unsaved notebook edits?" description="Your unsaved notebook edits will be lost if you close DataForge." confirmLabel="Discard edits and close" destructive onCancel={() => setPendingClose(false)} onConfirm={() => { allowClose.current = true; void getCurrentWindow().close().catch(e => { allowClose.current = false; setError(errorMessage(e)); setPendingClose(false); }); }}/>
  </ContextMenuTrigger>
    <ContextMenuContent>
      <ContextMenuItem onClick={() => setSidebarOpen(open => !open)}>{sidebarOpen ? 'Hide project sidebar' : 'Show project sidebar'}</ContextMenuItem>
      <ContextMenuItem disabled={!inspectorAvailable} onClick={() => setInspectorOpen(open => !open)}>{inspectorVisible ? 'Hide inspector' : 'Show inspector'}</ContextMenuItem>
      <ContextMenuItem onClick={() => requestProject('open')}>Open project</ContextMenuItem>
    </ContextMenuContent>
  </ContextMenu>;
}

function DashboardEmpty({ onAddSource, hasSources }: { onAddSource: () => void; hasSources: boolean }) {
  if (!hasSources) return <Empty><EmptyHeader><EmptyMedia variant="icon"><Database aria-hidden="true"/></EmptyMedia><EmptyTitle role="heading" aria-level={1}>Add your first data source.</EmptyTitle><EmptyDescription>Choose a CSV file to see its preview and column profile. Then you can run an analysis.</EmptyDescription></EmptyHeader><EmptyContent><Button variant="primary" size="small" onClick={onAddSource}><FilePlus2 aria-hidden="true"/> Add CSV source</Button></EmptyContent></Empty>;
  return <Empty><EmptyHeader><EmptyMedia variant="icon"><LayoutDashboard aria-hidden="true"/></EmptyMedia><EmptyTitle role="heading" aria-level={1}>No dashboard yet.</EmptyTitle><EmptyDescription>Charts and findings will appear here when dashboard tools are available.</EmptyDescription></EmptyHeader></Empty>;
}

function DatasetWorkspace({ projectId, datasets, dataset, inspection, busy, onRefresh }: { projectId: string; datasets: Dataset[]; dataset: Dataset; inspection: Inspection | null; busy: string | null; onRefresh: () => void }) {
  return <div className="dataset-workspace"><div className="dataset-title-row"><div><span className="eyebrow">REGISTERED SOURCE / CSV</span><h1>{dataset.name}</h1><div className="dataset-subtitle"><Badge variant={dataset.status}>{dataset.status === 'ready' ? 'Ready' : dataset.status === 'changed' ? 'Changed' : 'Missing'}</Badge><span>{byteSize(dataset.size_bytes)}</span><span>Read-only source</span></div></div><div className="flex flex-wrap gap-2"><DatasetRelationships key={dataset.id} projectId={projectId} datasets={datasets} datasetId={dataset.id}/><Button variant="secondary" size="small" onClick={onRefresh} disabled={!!busy}><RefreshCw size={14}/> Check source</Button></div></div>
    {dataset.status !== 'ready' ? <div className="source-warning"><CircleAlert size={20}/><div><strong>{dataset.status === 'missing' ? 'Source file is missing' : 'Source file has changed'}</strong><p>{dataset.status === 'missing' ? 'DataForge cannot find the original CSV at its registered location.' : 'The file no longer matches the registered fingerprint. Its preview is paused; DataForge will not silently refresh it.'}</p></div></div>
    : busy === 'Reading CSV' && !inspection ? <div className="loading-state"><Activity size={20}/> Reading a bounded preview and profiling columns…</div>
    : inspection ? <><section className="data-section"><div className="content-section-heading"><div><h2>Data preview</h2><p>First {inspection.rows.length} rows{inspection.row_count_exact && inspection.row_count !== null ? ` of ${inspection.row_count.toLocaleString()}` : ` · at least ${inspection.scanned_rows.toLocaleString()} scanned`}</p></div><span className="section-tag">{inspection.preview_truncated ? 'TRUNCATED PREVIEW' : 'COMPLETE PREVIEW'}</span></div>{inspection.columns.length ? <div className="table-scroll"><Table><TableHeader><TableRow><TableHead className="row-number">#</TableHead>{inspection.columns.map((column, index) => <TableHead key={`${column.name}-${index}`}><span>{column.name || '(unnamed)'}</span><small>{column.data_type}</small></TableHead>)}</TableRow></TableHeader><TableBody>{inspection.rows.map((row, rowIndex) => <TableRow key={rowIndex}><TableCell className="row-number">{rowIndex + 1}</TableCell>{row.map((value, colIndex) => <TableCell key={colIndex} title={value ?? 'null'}>{value === null || value === '' ? <span className="null-value">{value === null ? 'null' : 'empty'}</span> : value}</TableCell>)}</TableRow>)}</TableBody></Table>{inspection.rows.length === 0 && <TableEmpty>This CSV has column headers but no data rows.</TableEmpty>}</div> : <TableEmpty>This CSV is empty.</TableEmpty>}</section><section className="data-section profile-section"><div className="content-section-heading"><div><h2>Column profile</h2><p>{inspection.row_count_exact ? 'Counts cover the entire file.' : `Statistics cover ${inspection.scanned_rows.toLocaleString()} scanned rows.`}</p></div><span className="section-tag">{inspection.row_count_exact ? 'EXACT' : 'PARTIAL'}</span></div><div className="profile-grid">{inspection.columns.map((column, index) => <div className="profile-row" key={`${column.name}-${index}`}><div className="profile-name"><span className="profile-field-icon"><Table2 size={14}/></span><strong>{column.name || '(unnamed)'}</strong><small>{column.data_type}</small></div><div className="profile-metric"><span>Nulls</span><strong>{column.null_count.toLocaleString()}</strong></div><div className="profile-metric"><span>Distinct{column.distinct_exact ? '' : ' ≥'}</span><strong>{column.distinct_count.toLocaleString()}</strong></div><div className="profile-metric"><span>Min</span><strong>{shortNumber(column.min)}</strong></div><div className="profile-metric"><span>Max</span><strong>{shortNumber(column.max)}</strong></div><div className="profile-metric"><span>Mean</span><strong>{shortNumber(column.mean)}</strong></div><div className="profile-metric"><span>Median</span><strong>{shortNumber(column.median)}</strong></div></div>)}</div></section></>
    : <div className="loading-state">Select “Check source” to inspect this CSV.</div>}
  </div>;
}

function DatasetInspector({ dataset, inspection, execution }: { dataset: Dataset; inspection: Inspection | null; execution: Execution | null }) {
  return <div className="inspector-body"><div className="inspector-source-icon"><FileSpreadsheet size={20}/></div><h2>{dataset.name}</h2><Badge variant={dataset.status}>{dataset.status === 'ready' ? 'Ready' : dataset.status === 'changed' ? 'Changed' : 'Missing'}</Badge><div className="inspector-divider"/><div className="inspector-group"><span className="group-label">SOURCE DETAILS</span><dl><div><dt>Format</dt><dd>CSV</dd></div><div><dt>Size</dt><dd>{byteSize(dataset.size_bytes)}</dd></div><div><dt>Registered</dt><dd>{new Date(dataset.registered_at).toLocaleString()}</dd></div><div><dt>Fingerprint</dt><dd className="mono" title={dataset.fingerprint}>{dataset.fingerprint.slice(0, 14)}…</dd></div></dl><div className="path-block" title={dataset.path}>{dataset.path}</div></div><div className="inspector-divider"/><div className="inspector-group"><span className="group-label">COLUMNS {inspection ? `· ${inspection.columns.length}` : ''}</span>{inspection ? <div className="inspector-columns">{inspection.columns.map((column, index) => <div key={`${column.name}-${index}`}><span>{column.name || '(unnamed)'}</span><small>{column.data_type}</small></div>)}</div> : <p className="inspector-hint">{dataset.status === 'ready' ? 'Column details will appear after inspection.' : 'Source must be available and unchanged for inspection.'}</p>}</div>{execution && <><div className="inspector-divider"/><div className="inspector-group"><span className="group-label">SELECTED EXECUTION</span><dl><div><dt>Status</dt><dd>{execution.status}</dd></div><div><dt>Rows returned</dt><dd>{execution.result_row_count ?? '—'}</dd></div><div><dt>Engine</dt><dd>{execution.duckdb_version ? `DuckDB ${execution.duckdb_version}` : '—'}</dd></div><div><dt>Started</dt><dd>{new Date(execution.started_at).toLocaleString()}</dd></div></dl></div></>}</div>;
}

type FilterGroup = { op: 'and' | 'or'; conditions: FilterExpr[] };
function isGroup(expr: FilterExpr): expr is FilterGroup { return 'conditions' in expr; }
export function analysisSettingsKey(settings: AnalysisSettings): string { return JSON.stringify(settings); }
export function isAnalysisResultStale(result: Pick<DisplayedResult, 'settings' | 'invalidated'> | null, settings: string): boolean {
  return !result || result.invalidated || result.settings !== settings;
}
export function canExportAnalysisResult(result: Pick<DisplayedResult, 'settings' | 'invalidated'> | null, settings: string, loading: boolean): boolean {
  return !!result && !loading && !isAnalysisResultStale(result, settings);
}
export function describeFilter(expr: FilterExpr): string {
  if (isGroup(expr)) return `(${expr.conditions.map(describeFilter).join(` ${expr.op.toUpperCase()} `)})`;
  const comparison: Record<Comparison, string> = { eq: '=', ne: '≠', gt: '>', lt: '<', ge: '≥', le: '≤', contains: 'contains', is_null: 'is null', is_not_null: 'is not null' };
  return `${JSON.stringify(expr.column)} ${comparison[expr.op]}${expr.op === 'is_null' || expr.op === 'is_not_null' ? '' : ` ${JSON.stringify(expr.value ?? '')}`}`;
}
export function describeAggregation(item: Aggregation): string {
  const operation: Record<Aggregation['op'], string> = { count: 'Count rows', sum: 'Sum', average: 'Average', min: 'Minimum', max: 'Maximum', distinct_count: 'Distinct count' };
  return `${operation[item.op]}${item.op === 'count' ? '' : ` of ${JSON.stringify(item.column ?? '')}`} as ${JSON.stringify(item.alias)}`;
}
function cleaned(group: FilterGroup): FilterExpr | undefined {
  const conditions = group.conditions.flatMap(item => {
    if (isGroup(item)) { const nested = cleaned(item); return nested ? [nested] : []; }
    return item.op === 'is_null' || item.op === 'is_not_null' || item.value?.length ? [item] : [];
  });
  return conditions.length ? { op: group.op, conditions } : undefined;
}
function incompleteFilter(group: FilterGroup): boolean {
  return group.conditions.some(item => isGroup(item) ? incompleteFilter(item) :
    item.op !== 'is_null' && item.op !== 'is_not_null' && !item.value?.length);
}
export function describeAnalysisOperation({ kind, filters, sort, groupBy, aggregations, limit }: AnalysisSettings): string {
  return `${kind === 'group' ? `Group ${groupBy.length ? `by ${groupBy.length} ${groupBy.length === 1 ? 'column' : 'columns'}` : 'all rows'} · ${aggregations.length} ${aggregations.length === 1 ? 'measure' : 'measures'}` : 'View rows'} · ${incompleteFilter(filters) ? 'Incomplete filter' : cleaned(filters) ? 'Filtered' : 'No filters'} · ${sort.length ? `Sort by ${sort.length} ${sort.length === 1 ? 'column' : 'columns'}` : 'No sort'} · ${limit} rows/page`;
}

export function describeExecution(execution: Execution): { operation: string; configuration: [string, string][]; duration: string } {
  const operation = execution.operation_type === 'group' ? 'Group and summarize' : execution.operation_type === 'rows' ? 'Filter and view rows' : `Operation: ${execution.operation_type}`;
  const configuration: [string, string][] = [];
  try {
    const request: unknown = JSON.parse(execution.parameters);
    if (request && typeof request === 'object' && !Array.isArray(request)) {
      const params = request as Record<string, unknown>;
      if (params.filters === null) configuration.push(['Filters', 'None']);
      else if (params.filters && typeof params.filters === 'object') configuration.push(['Filters', describeFilter(params.filters as FilterExpr)]);
      if (execution.operation_type === 'group') {
        if (Array.isArray(params.group_by) && params.group_by.every(value => typeof value === 'string')) configuration.push(['Group by', params.group_by.length ? params.group_by.map(value => JSON.stringify(value)).join(', ') : 'All rows together']);
        if (Array.isArray(params.aggregations) && params.aggregations.every(value => value && typeof value === 'object' && typeof value.op === 'string' && typeof value.alias === 'string')) configuration.push(['Measures', params.aggregations.length ? (params.aggregations as Aggregation[]).map(describeAggregation).join('; ') : 'None']);
      }
      if (Array.isArray(params.sort) && params.sort.every(value => value && typeof value.column === 'string' && (value.direction === 'asc' || value.direction === 'desc') && (value.nulls === 'first' || value.nulls === 'last'))) configuration.push(['Sort', params.sort.length ? (params.sort as SortSpec[]).map(item => `${JSON.stringify(item.column)} ${item.direction === 'asc' ? 'ascending' : 'descending'}, nulls ${item.nulls}`).join('; ') : 'Unspecified']);
      if (typeof params.limit === 'number' && Number.isInteger(params.limit) && params.limit > 0) configuration.push(['Page size', `${params.limit} rows`]);
      if (typeof params.offset === 'number' && Number.isInteger(params.offset) && params.offset >= 0) configuration.push(['Offset', `${params.offset} rows`]);
    }
  } catch { /* Original parameters remain available below. */ }
  const elapsed = execution.completed_at ? Date.parse(execution.completed_at) - Date.parse(execution.started_at) : NaN;
  return { operation, configuration, duration: Number.isFinite(elapsed) && elapsed >= 0 ? elapsed < 1000 ? `${elapsed} ms` : `${(elapsed / 1000).toFixed(1)} s` : '—' };
}

export function executionStatus(status: string): string {
  return ({ succeeded: 'Succeeded', failed: 'Failed', cancelled: 'Cancelled', interrupted: 'Interrupted', running: 'Running', queued: 'Queued', awaiting_approval: 'Awaiting approval' } as Record<string, string>)[status] ?? status;
}

function FilterEditor({ group, onChange, columns, depth = 0 }: { group: FilterGroup; onChange: (next: FilterGroup) => void; columns: string[]; depth?: number }) {
  const replace = (index: number, item: FilterExpr) => onChange({ ...group, conditions: group.conditions.map((value, i) => i === index ? item : value) });
  const remove = (index: number) => onChange({ ...group, conditions: group.conditions.filter((_, i) => i !== index) });
  return <div className={`filter-group depth-${depth}`}>
    <div className="filter-group-heading"><span>Match</span><Select aria-label="Filter group combination" value={group.op} onChange={e => onChange({ ...group, op: e.target.value as 'and' | 'or' })}><option value="and">all (AND)</option><option value="or">any (OR)</option></Select><span>conditions</span></div>
    {group.conditions.map((item, index) => isGroup(item)
      ? <div className="nested-filter" key={index}><FilterEditor group={item} columns={columns} depth={depth + 1} onChange={next => replace(index, next)} /><IconButton label="Remove filter group" onClick={() => remove(index)}><X size={14}/></IconButton></div>
      : <div className="filter-rule" key={index}>
        <Select aria-label={`Filter ${index + 1} column`} value={item.column} onChange={e => replace(index, { ...item, column: e.target.value })}>{columns.map((name, i) => <option key={i} value={name}>{name || '(unnamed)'}</option>)}</Select>
        <Select aria-label={`Filter ${index + 1} comparison`} value={item.op} onChange={e => replace(index, { ...item, op: e.target.value as Comparison })}>{[['eq','='],['ne','≠'],['gt','>'],['lt','<'],['ge','≥'],['le','≤'],['contains','contains'],['is_null','is null'],['is_not_null','is not null']].map(([value,label]) => <option key={value} value={value}>{label}</option>)}</Select>
        {item.op !== 'is_null' && item.op !== 'is_not_null' && <Input aria-label={`Filter ${index + 1} value`} value={item.value ?? ''} onChange={e => replace(index, { ...item, value: e.target.value })} placeholder="Value" />}
        <IconButton label={`Remove filter ${index + 1}`} onClick={() => remove(index)}><X size={14}/></IconButton>
      </div>)}
    <div className="rule-actions"><Button variant="secondary" size="small" type="button" onClick={() => onChange({ ...group, conditions: [...group.conditions, { column: columns[0], op: 'eq', value: '' }] })}><Plus size={14}/> Condition</Button>{depth < 2 && <Button variant="secondary" size="small" type="button" onClick={() => onChange({ ...group, conditions: [...group.conditions, { op: 'or', conditions: [] }] })}><Plus size={14}/> Group</Button>}</div>
  </div>;
}

function AnalyticsPanel({ dataset, columns, onSelectExecution }: { dataset: Dataset; columns: ColumnProfile[]; onSelectExecution: (execution: Execution | null) => void }) {
  const names = columns.map(column => column.name);
  const [kind, setKind] = useState<'rows' | 'group'>('rows');
  const [filters, setFilters] = useState<FilterGroup>({ op: 'and', conditions: [] });
  const [sort, setSort] = useState<SortSpec[]>([]);
  const [groupBy, setGroupBy] = useState<string[]>([]);
  const [aggregations, setAggregations] = useState<Aggregation[]>([{ op: 'count', alias: 'count_rows' }]);
  const [limit, setLimit] = useState(100);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [errorField, setErrorField] = useState<'filters' | 'sort' | 'aggregations' | 'limit' | null>(null);
  const [displayed, setDisplayed] = useState<DisplayedResult | null>(null);
  const [history, setHistory] = useState<Execution[]>([]);
  const [selectedExecution, setSelectedExecution] = useState<Execution | null>(null);
  useEffect(() => onSelectExecution(selectedExecution), [selectedExecution, onSelectExecution]);
  const [loading, setLoading] = useState(false);
  const [activeExecutionId, setActiveExecutionId] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const sortNames = kind === 'rows' ? names : [...groupBy, ...aggregations.map(item => item.alias)];
  const settings = analysisSettingsKey({ kind, filters, sort, groupBy, aggregations, limit });
  const result = displayed?.data;
  const lastRequest = displayed?.request;
  const stale = !!displayed && isAnalysisResultStale(displayed, settings);
  const canExport = canExportAnalysisResult(displayed, settings, loading);
  const operationSummary = describeAnalysisOperation({ kind, filters, sort, groupBy, aggregations, limit });
  const selectedDescription = selectedExecution && describeExecution(selectedExecution);
  const exportState = useRef({ canExport, executionId: result?.execution.id });
  exportState.current = { canExport, executionId: result?.execution.id };

  useEffect(() => { invoke<Execution[]>('list_executions').then(setHistory).catch(e => setError(errorMessage(e))); }, [dataset.id]);
  useEffect(() => {
    if (!loading) return;
    let current = true;
    async function poll() {
      try { const id = await invoke<string | null>('active_execution'); if (current) setActiveExecutionId(id); }
      catch { /* Execution result carries the useful error. */ }
    }
    void poll();
    const timer = window.setInterval(() => void poll(), 300);
    return () => { current = false; window.clearInterval(timer); setActiveExecutionId(null); };
  }, [loading]);

  async function execute(request: AnalyticsRequest, requestSettings: string) {
    setDisplayed(current => current && { ...current, invalidated: true });
    setLoading(true); setError(''); setNotice('');
    try {
      const next = await invoke<AnalyticsResult>('run_analytics', { datasetId: dataset.id, request });
      setDisplayed({ data: next, request, settings: requestSettings, invalidated: false }); setSelectedExecution(next.execution);
      setHistory(await invoke<Execution[]>('list_executions'));
    } catch (e) {
      setError(errorMessage(e));
      try { setHistory(await invoke<Execution[]>('list_executions')); } catch { /* Keep the operation error. */ }
    } finally { setLoading(false); setActiveExecutionId(null); }
  }

  async function cancel() {
    if (!activeExecutionId) return;
    try { await invoke('cancel_execution', { executionId: activeExecutionId }); setNotice('Cancellation requested.'); }
    catch (e) { setError(errorMessage(e)); }
  }

  function run() {
    setDisplayed(current => current && { ...current, invalidated: true });
    setNotice('');
    setErrorField(null);
    if (incompleteFilter(filters)) { setAdvancedOpen(true); setErrorField('filters'); setError('Enter a value for each filter condition, or remove the unfinished condition.'); return; }
    if (sort.some(item => !sortNames.includes(item.column))) { setAdvancedOpen(true); setErrorField('sort'); setError('A sort column is no longer in the result. Update or remove it.'); return; }
    const validSort = sort.filter(item => sortNames.includes(item.column));
    if (kind === 'group' && aggregations.some(item => !item.alias.trim() || (item.op !== 'count' && !item.column))) {
      setErrorField('aggregations'); setError('Each aggregation needs a name and a column, except count rows.'); return;
    }
    if (!Number.isInteger(limit) || limit < 1 || limit > 200) { setAdvancedOpen(true); setErrorField('limit'); setError('Choose a page size from 1 to 200.'); return; }
    const request: AnalyticsRequest = { kind, limit, offset: 0 };
    const validFilters = cleaned(filters);
    if (validFilters) request.filters = validFilters;
    if (validSort.length) request.sort = validSort;
    if (kind === 'group') { request.group_by = groupBy; request.aggregations = aggregations; }
    void execute(request, settings);
  }

  async function exportPage() {
    if (!result || !canExport) return;
    setError(''); setNotice('');
    try {
      const path = await save({ defaultPath: `${dataset.name.replace(/\.csv$/i, '')}-result.csv`, filters: [{ name: 'CSV', extensions: ['csv'] }], title: 'Export current result page' });
      if (typeof path !== 'string') return;
      if (!exportState.current.canExport || exportState.current.executionId !== result.execution.id) {
        setError('The result changed while choosing a file. Run the operation again before exporting.'); return;
      }
      await invoke('export_result', { path, columns: result.columns.map(column => column.name), rows: result.rows });
      setNotice(`Saved ${result.rows.length} rows from the current page.`);
    } catch (e) { setError(errorMessage(e)); }
  }

  return <section className="analytics-panel" aria-label="Analytical operations">
    <div className="analytics-title"><div><span className="eyebrow">LOCAL ANALYTICS</span><h2>Explore this dataset</h2><p>Run bounded, application-defined operations on the registered CSV. No SQL or code entry.</p></div></div>
    <div className="analytics-builder">
      <div className="analytics-field-row"><label>Operation<Select value={kind} onChange={e => { setKind(e.target.value as 'rows' | 'group'); setSort([]); setError(''); setErrorField(null); }}><option value="rows">Filter and view rows</option><option value="group">Group and summarize</option></Select></label></div>
      {kind === 'group' && <><div className="analytics-subheading">Group by <span>Choose one or more columns</span></div><div className="group-chips">{names.map((name, index) => <label key={index}><input type="checkbox" checked={groupBy.includes(name)} onChange={e => setGroupBy(e.target.checked ? [...groupBy, name] : groupBy.filter(value => value !== name))}/>{name || '(unnamed)'}</label>)}</div><div className="analytics-subheading">Aggregations <span>At least one measure</span></div><div className="builder-list">{aggregations.map((item, index) => <div className="builder-row" key={index}><Select aria-label={`Aggregation ${index + 1} function`} value={item.op} onChange={e => setAggregations(current => current.map((value, i) => i === index ? { ...value, op: e.target.value as Aggregation['op'], column: e.target.value === 'count' ? undefined : (value.column ?? names[0]) } : value))}>{[['count','Count rows'],['sum','Sum'],['average','Average'],['min','Minimum'],['max','Maximum'],['distinct_count','Distinct count']].map(([value,label]) => <option key={value} value={value}>{label}</option>)}</Select>{item.op !== 'count' && <Select aria-label={`Aggregation ${index + 1} column`} value={item.column ?? ''} onChange={e => setAggregations(current => current.map((value, i) => i === index ? { ...value, column: e.target.value } : value))}>{names.map((name, i) => <option key={i} value={name}>{name || '(unnamed)'}</option>)}</Select>}<Input aria-label={`Aggregation ${index + 1} result name`} value={item.alias} onChange={e => setAggregations(current => current.map((value, i) => i === index ? { ...value, alias: e.target.value } : value))} placeholder="Result name"/>{aggregations.length > 1 && <IconButton label={`Remove aggregation ${index + 1}`} onClick={() => setAggregations(current => current.filter((_, i) => i !== index))}><X size={14}/></IconButton>}</div>)}</div><Button variant="secondary" size="small" onClick={() => setAggregations(current => [...current, { op: 'count', alias: `count_${current.length + 1}` }])}><Plus size={14}/> Add aggregation</Button></>}
      {errorField === 'aggregations' && error && <div className="inline-error" role="alert"><CircleAlert size={16}/>{error}</div>}
      <details className="analytics-advanced" open={advancedOpen} onToggle={e => setAdvancedOpen(e.currentTarget.open)}><summary>More options <span>{errorField && errorField !== 'aggregations' ? 'Needs attention · ' : ''}{cleaned(filters) ? 'Filters · ' : ''}{sort.length ? 'Sorting · ' : ''}Page size</span></summary>
        <div className="analytics-subheading">Filters <span>Optional · nested AND / OR groups</span></div>
        <FilterEditor group={filters} onChange={setFilters} columns={names} />
        {errorField === 'filters' && error && <div className="inline-error" role="alert"><CircleAlert size={16}/>{error}</div>}
        <div className="analytics-subheading">Sort order <span>Multiple columns supported</span></div><div className="builder-list">{sort.map((item, index) => <div className="builder-row" key={index}><Select aria-label={`Sort ${index + 1} column`} value={item.column} onChange={e => setSort(current => current.map((value, i) => i === index ? { ...value, column: e.target.value } : value))}>{sortNames.map((name, i) => <option key={i} value={name}>{name || '(unnamed)'}</option>)}</Select><Select aria-label={`Sort ${index + 1} direction`} value={item.direction} onChange={e => setSort(current => current.map((value, i) => i === index ? { ...value, direction: e.target.value as SortSpec['direction'] } : value))}><option value="asc">Ascending</option><option value="desc">Descending</option></Select><Select aria-label={`Sort ${index + 1} null placement`} value={item.nulls} onChange={e => setSort(current => current.map((value, i) => i === index ? { ...value, nulls: e.target.value as SortSpec['nulls'] } : value))}><option value="last">Nulls last</option><option value="first">Nulls first</option></Select><IconButton label={`Remove sort ${index + 1}`} onClick={() => setSort(current => current.filter((_, i) => i !== index))}><X size={14}/></IconButton></div>)}</div><Button variant="secondary" size="small" onClick={() => sortNames.length && setSort(current => [...current, { column: sortNames[0], direction: 'asc', nulls: 'last' }])} disabled={!sortNames.length}><Plus size={14}/> Add sort column</Button>
        {errorField === 'sort' && error && <div className="inline-error" role="alert"><CircleAlert size={16}/>{error}</div>}
        <div className="analytics-field-row analytics-page-size"><label>Rows per page<Input type="number" min={1} max={200} value={limit} aria-invalid={errorField === 'limit'} onChange={e => setLimit(Number(e.target.value))}/></label></div>
        {errorField === 'limit' && error && <div className="inline-error" role="alert"><CircleAlert size={16}/>{error}</div>}
      </details>
      <div className="analytics-run"><span>{operationSummary}</span><div className="analytics-run-actions">{loading && <Button variant="secondary" onClick={cancel} disabled={!activeExecutionId}>Cancel</Button>}<Button variant="primary" onClick={run} loading={loading}>{loading ? 'Running…' : 'Run operation'}<ArrowRight size={16}/></Button></div></div>
      {error && !errorField && <div className="inline-error" role="alert"><CircleAlert size={16}/>{error}</div>}{notice && <div className="inline-success" role="status">{notice}</div>}
    </div>
    {result && lastRequest && displayed && <div className="analytics-results">
      <div className="content-section-heading"><div><h2>Result</h2><p>{result.total_rows === null ? `${result.rows.length} rows on this page` : `${result.total_rows.toLocaleString()} matching rows · ${result.rows.length} on this page`}</p></div><Button variant="secondary" size="small" onClick={exportPage} disabled={!canExport}><Download size={14}/> Export current page</Button></div>
      {stale && <div className="result-stale" role="status"><CircleAlert size={16}/><span>{loading ? 'Previous result. A new operation is running; export is unavailable.' : displayed.invalidated ? 'Previous result. The latest attempt did not complete; run the operation again before exporting.' : 'Previous result. Settings changed; run the operation again before exporting.'}</span></div>}
      <div className="result-configuration"><strong>Configuration for this result</strong><dl>
        <div><dt>Operation</dt><dd>{lastRequest.kind === 'group' ? 'Group and summarize' : 'Filter and view rows'}</dd></div>
        <div><dt>Filters</dt><dd>{lastRequest.filters ? describeFilter(lastRequest.filters) : 'None'}</dd></div>
        {lastRequest.kind === 'group' && <><div><dt>Group by</dt><dd>{lastRequest.group_by?.length ? lastRequest.group_by.map(name => JSON.stringify(name)).join(', ') : 'All rows together'}</dd></div><div><dt>Measures</dt><dd>{lastRequest.aggregations?.map(describeAggregation).join('; ') || 'None'}</dd></div></>}
        <div><dt>Sort</dt><dd>{lastRequest.sort?.length ? lastRequest.sort.map(item => `${JSON.stringify(item.column)} ${item.direction === 'asc' ? 'ascending' : 'descending'}, nulls ${item.nulls}`).join('; ') : 'Unspecified'}</dd></div>
        <div><dt>Page</dt><dd>Starts at row {(lastRequest.offset ?? 0) + 1}; up to {lastRequest.limit ?? 100} rows</dd></div>
      </dl></div>
      <div className="table-scroll"><Table><TableHeader><TableRow>{result.columns.map((column, i) => <TableHead key={i}><span>{column.name}</span><small>{column.data_type}</small></TableHead>)}</TableRow></TableHeader><TableBody>{result.rows.map((row, i) => <TableRow key={i}>{row.map((value, j) => <TableCell key={j} title={value ?? 'null'}>{value === null ? <span className="null-value">null</span> : value}</TableCell>)}</TableRow>)}</TableBody></Table>{!result.rows.length && <TableEmpty>No rows matched this operation.</TableEmpty>}</div>
      <div className="result-pagination"><span>Offset {lastRequest.offset ?? 0}</span><Button variant="secondary" size="small" disabled={loading || !lastRequest.offset} onClick={() => void execute({ ...lastRequest, offset: Math.max(0, (lastRequest.offset ?? 0) - (lastRequest.limit ?? 100)) }, displayed.settings)}>Previous</Button><Button variant="secondary" size="small" disabled={loading || !result.has_more} onClick={() => void execute({ ...lastRequest, offset: (lastRequest.offset ?? 0) + (lastRequest.limit ?? 100) }, displayed.settings)}>Next</Button></div>
    </div>}
    <div className="analytics-history">
      <div className="content-section-heading"><div><h2>Execution history</h2><p>Saved in this project. Earlier result pages are not stored.</p></div></div>
      {history.filter(item => item.dataset_id === dataset.id).length
        ? <div className="history-list">{history.filter(item => item.dataset_id === dataset.id).map(item => {
          const description = describeExecution(item);
          return <Button variant="ghost" key={item.id} className={selectedExecution?.id === item.id ? 'selected' : ''} onClick={() => setSelectedExecution(item)} aria-pressed={selectedExecution?.id === item.id}>
            <span className="history-operation"><strong>{description.operation}</strong><span>{description.configuration.map(([label, value]) => `${label}: ${value}`).join(' · ') || 'Configuration unavailable'}</span></span>
            <small><span className={`execution-status status-${item.status}`}>{executionStatus(item.status)}</span> · {new Date(item.started_at).toLocaleString()} · {description.duration}</small>
          </Button>;
        })}</div>
        : <TableEmpty>No analytical operations have been run for this source.</TableEmpty>}
      {selectedExecution && selectedDescription && <div className="execution-details">
        <div className="analytics-subheading">Execution details</div>
        <dl className="execution-summary">
          <div><dt>Operation</dt><dd>{selectedDescription.operation}</dd></div>
          {selectedDescription.configuration.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
          <div><dt>Status</dt><dd className={`execution-status status-${selectedExecution.status}`}>{executionStatus(selectedExecution.status)}</dd></div>
          <div><dt>Duration</dt><dd>{selectedDescription.duration}</dd></div>
          {selectedExecution.result_row_count !== null && <div><dt>Rows returned</dt><dd>{selectedExecution.result_row_count}</dd></div>}
        </dl>
        {selectedExecution.error_summary && <p className="inline-error">{selectedExecution.error_summary}</p>}
        <details className="execution-technical"><summary>Technical details</summary>
          <dl>
            <div><dt>Execution ID</dt><dd className="mono">{selectedExecution.id}</dd></div>
            <div><dt>Engine</dt><dd>{selectedExecution.duckdb_version ? `DuckDB ${selectedExecution.duckdb_version}` : '—'}</dd></div>
            <div><dt>Source fingerprint</dt><dd className="mono">{selectedExecution.source_fingerprint}</dd></div>
            <div><dt>Started</dt><dd>{new Date(selectedExecution.started_at).toLocaleString()}</dd></div>
            <div><dt>Completed</dt><dd>{selectedExecution.completed_at ? new Date(selectedExecution.completed_at).toLocaleString() : '—'}</dd></div>
          </dl>
          <div className="execution-parameters-label">Original parameters</div><pre>{selectedExecution.parameters}</pre>
        </details>
      </div>}
    </div>
  </section>;
}
