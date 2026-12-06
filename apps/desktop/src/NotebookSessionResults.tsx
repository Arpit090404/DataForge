import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Braces, ChevronDown, Database, Table2 } from 'lucide-react';
import { Button } from './components/ui/button';
import { Badge } from './components/ui/badge';
import { ConfirmationDialog } from './components/ui/dialog';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger } from './components/ui/context-menu';
import { SidebarMenuButton, SidebarMenuItem, SidebarMenuSub, SidebarMenuSubItem } from './components/ui/sidebar';
import { pythonReference, resultAccessName, sqlReference } from './notebookDataRefs';

type Column = { name: string; data_type: string };
type Dataset = { id: string; name: string };
export type SessionResult = { id: string; name: string | null; execution_id: string; created_at: string;
  available: boolean; stale: boolean; columns: Column[]; row_count: number | null; operation_type: string;
  provenance: { inputs?: unknown[]; result_inputs?: unknown[] } | null };

export function matchesResult(term: string, result: SessionResult, source = ''): boolean {
  return !term || `${result.name ?? ''} ${result.id} ${source} ${result.columns.map(column => `${column.name} ${column.data_type}`).join(' ')}`.toLowerCase().includes(term.toLowerCase());
}

export function resultSource(item: SessionResult, datasets: Dataset[]): string {
  const names: string[] = [];
  for (const raw of [...(item.provenance?.inputs ?? []), ...(item.provenance?.result_inputs ?? [])]) {
    if (!raw || typeof raw !== 'object') continue;
    const input = raw as { id?: string; dataset_id?: string; result_id?: string; name?: string | null; names?: string[] };
    const dataset = datasets.find(source => source.id === (input.dataset_id ?? input.id));
    const name = dataset?.name ?? input.name ?? input.names?.find(value => !value.startsWith('dataset_'))
      ?? (input.result_id ? `result_${input.result_id.replaceAll('-', '')}` : undefined);
    if (name && !names.includes(name)) names.push(name);
  }
  return names.length ? names.join(' · ') : 'Source unavailable';
}

function message(error: unknown): string {
  if (error && typeof error === 'object' && 'message' in error && typeof error.message === 'string') return error.message;
  if (typeof error === 'string') {
    try { const parsed: unknown = JSON.parse(error); if (parsed && typeof parsed === 'object' && 'message' in parsed && typeof parsed.message === 'string') return parsed.message; } catch { /* Plain message. */ }
    return error;
  }
  return 'Session results could not be loaded.';
}

export function SessionResultItem({ item, source, selected, onSelect, onCopy, onRelease }: {
  item: SessionResult; source: string; selected: boolean; onSelect: () => void;
  onCopy: (language: 'SQL' | 'Python') => void; onRelease: () => void;
}) {
  return <ContextMenu><ContextMenuTrigger className="session-result-item">
    <span className={`session-result-glyph session-result-glyph--${item.operation_type === 'python' ? 'python' : 'sql'}`} title={item.operation_type === 'python' ? 'Python DataFrame' : 'SQL table'}>{item.operation_type === 'python' ? <Braces size={16} aria-hidden="true"/> : <Database size={16} aria-hidden="true"/>}</span>
    <Button variant="ghost" className="session-result-select" aria-expanded={selected} aria-label={`${item.name ?? `result_${item.id.replaceAll('-', '')}`}, source ${source}, ${!item.available ? 'unavailable' : item.stale ? 'stale' : 'complete'}`} onClick={onSelect}>
      <span className="session-result-name">{item.name ?? `result_${item.id.replaceAll('-', '')}`}</span>
      <span className="session-result-meta">{source}</span>
    </Button>
    {selected && <div className="session-result-details">
      <p><Badge variant={!item.available ? 'missing' : item.stale ? 'changed' : 'ready'}>{!item.available ? 'Unavailable' : item.stale ? 'Stale' : 'Complete'}</Badge> {!item.available ? 'Released or damaged result.' : item.stale ? 'An input has changed.' : 'Saved table, available after reopening the project.'} {item.row_count === null ? 'Rows unavailable.' : `${item.row_count.toLocaleString()} complete rows.`}</p>
      {!!item.columns.length && <div className="session-result-schema">{item.columns.map(column => <div key={column.name}><span>{column.name}</span><small>{column.data_type}</small></div>)}</div>}
      <div className="session-result-actions"><Button variant="ghost" size="small" disabled={!item.available} onClick={() => onCopy('SQL')}>Copy SQL</Button><Button variant="ghost" size="small" disabled={!item.available} onClick={() => onCopy('Python')}>Copy Python</Button>{item.available && <Button variant="ghost" size="small" onClick={onRelease}>Release</Button>}</div>
      <details><summary>Provenance</summary><dl><div><dt>Result ID</dt><dd>{item.id}</dd></div><div><dt>Execution ID</dt><dd>{item.execution_id}</dd></div><div><dt>Produced by</dt><dd>{item.operation_type.toUpperCase()}</dd></div><div><dt>Created</dt><dd>{item.created_at}</dd></div></dl><pre>{JSON.stringify({ inputs: item.provenance?.inputs ?? [], result_inputs: item.provenance?.result_inputs ?? [] }, null, 2)}</pre></details>
    </div>}
  </ContextMenuTrigger><ContextMenuContent>
    <ContextMenuItem onClick={onSelect}>{selected ? 'Hide details' : 'Show details'}</ContextMenuItem>
    <ContextMenuSeparator/>
    <ContextMenuItem disabled={!item.available} onClick={() => onCopy('SQL')}>Copy SQL</ContextMenuItem>
    <ContextMenuItem disabled={!item.available} onClick={() => onCopy('Python')}>Copy Python</ContextMenuItem>
    {item.available && <ContextMenuItem destructive onClick={onRelease}>Release</ContextMenuItem>}
  </ContextMenuContent></ContextMenu>;
}

export default function NotebookSessionResults({ projectId, datasets, revision, search, citationTarget, onReleased }: {
  projectId: string | null; datasets: Dataset[]; revision: number; search: string; citationTarget?: { serial: number; id: string } | null; onReleased: () => void;
}) {
  const [results, setResults] = useState<SessionResult[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [releaseTarget, setReleaseTarget] = useState<SessionResult | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');

  useEffect(() => {
    if (!citationTarget) return;
    setExpanded(true);
    setSelectedId(citationTarget.id);
  }, [citationTarget?.serial]);

  useEffect(() => {
    if (!projectId) { setResults([]); setLoading(false); setError(''); return; }
    let current = true;
    setLoading(true);
    invoke<SessionResult[]>('explore_named_results').then(items => { if (current) { setResults(items); setError(''); } })
      .catch(failure => { if (current) setError(message(failure)); })
      .finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [projectId, revision, datasets]);

  async function copy(item: SessionResult, language: 'SQL' | 'Python') {
    const name = resultAccessName(item, datasets);
    const reference = language === 'SQL' ? sqlReference(name) : pythonReference('result', name);
    try { await navigator.clipboard.writeText(reference); setNotice(`Copied ${language}: ${reference}`); setError(''); }
    catch { setError('Could not copy the result reference.'); }
  }

  async function release() {
    const target = releaseTarget;
    setReleaseTarget(null);
    if (!target) return;
    try { await invoke('release_named_result', { id: target.id }); setNotice('Result released. Its name and stable handle are unavailable.'); setError(''); onReleased(); }
    catch (failure) { setError(message(failure)); }
  }

  const visible = results.filter(item => matchesResult(search.trim(), item, resultSource(item, datasets)));
  useEffect(() => {
    if (citationTarget && results.some(item => item.id === citationTarget.id)) {
      requestAnimationFrame(() => document.getElementById(`session-result-${citationTarget.id}`)?.scrollIntoView({ block: 'nearest' }));
    }
  }, [citationTarget?.serial, results]);
  return <>
    <SidebarMenuItem>
      <div className="sidebar-menu-row">
        <SidebarMenuButton className="session-results-trigger" aria-expanded={expanded} aria-controls="session-results-list" onClick={() => setExpanded(open => !open)}>
          <Table2 aria-hidden="true"/><span>Session Results</span><span className="session-results-count">{visible.length}</span>
        </SidebarMenuButton>
        <Button variant="icon" size="small" aria-label={expanded ? 'Collapse session results' : 'Expand session results'} aria-expanded={expanded} aria-controls="session-results-list" onClick={() => setExpanded(open => !open)}><ChevronDown className={expanded ? 'sidebar-chevron open' : 'sidebar-chevron'} aria-hidden="true"/></Button>
      </div>
      <SidebarMenuSub id="session-results-list" className="session-results-list" hidden={!expanded}>
        {error && <SidebarMenuSubItem><p className="inline-error" role="alert">{error}</p></SidebarMenuSubItem>}{notice && <SidebarMenuSubItem><p className="session-results-notice" role="status">{notice}</p></SidebarMenuSubItem>}
        {loading ? <SidebarMenuSubItem className="session-results-empty" role="status">Loading results…</SidebarMenuSubItem> : visible.length ? visible.map(item =>
          <SidebarMenuSubItem key={item.id} id={`session-result-${item.id}`}><SessionResultItem item={item} source={resultSource(item, datasets)} selected={selectedId === item.id} onSelect={() => setSelectedId(current => current === item.id ? null : item.id)} onCopy={language => void copy(item, language)} onRelease={() => setReleaseTarget(item)}/></SidebarMenuSubItem>)
          : <SidebarMenuSubItem className="session-results-empty">{!projectId ? 'No project open' : search ? 'No matching results.' : 'No named results yet.'}</SidebarMenuSubItem>}
      </SidebarMenuSub>
    </SidebarMenuItem>
    <ConfirmationDialog open={releaseTarget !== null} title="Release named result?" description={`Release ${releaseTarget?.name ?? releaseTarget?.id ?? ''}? Its name and stable handle will stop resolving. Saved execution output remains until cleared; unused storage can then be cleaned up.`} confirmLabel="Release" destructive onCancel={() => setReleaseTarget(null)} onConfirm={() => void release()}/>
  </>;
}
