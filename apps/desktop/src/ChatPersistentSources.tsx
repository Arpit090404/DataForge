import { useEffect, useState, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChartNoAxesColumn, Database, NotebookText, RotateCw, Search } from 'lucide-react';
import { contextKey, contextNotices, type ContextCatalog, type ContextOption, type ContextSelection, type PersistentContextState } from './chatContext';
import { Button } from './components/ui/button';
import { Combobox, ComboboxCollection, ComboboxEmpty, ComboboxGroup, ComboboxGroupLabel, ComboboxInput, ComboboxItem, ComboboxList } from './components/ui/combobox';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';

const sourceGroups = [
  { label: 'Datasets', kinds: ['dataset'], icon: Database },
  { label: 'Notebook', kinds: ['notebook_cell'], icon: NotebookText },
  { label: 'Results', kinds: ['retained_output', 'analytical_result'], icon: ChartNoAxesColumn },
];

export function ChatPersistentSources({ projectId, id, context, anchor, ready, busy, disabled, error, onChange, onRetry }: {
  projectId: string;
  id: string;
  context?: PersistentContextState;
  anchor: RefObject<HTMLDivElement | null>;
  ready: boolean;
  busy: boolean;
  disabled: boolean;
  error?: string;
  onChange: (selection: ContextSelection, remove: boolean) => void;
  onRetry: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const owner = `${projectId}/${id}`;
  const [catalog, setCatalog] = useState<{ owner: string; query: string; value?: ContextCatalog }>();
  const [searchRevision, setSearchRevision] = useState(0);
  useEffect(() => { setOpen(false); setQuery(''); setCatalog(undefined); }, [projectId, id]);
  useEffect(() => {
    if (!open) return;
    let current = true;
    const timer = window.setTimeout(() => {
      invoke<ContextCatalog>('list_conversation_context_options_v1', { projectId, id, query }).then(value => {
        if (current) setCatalog({ owner, query, value });
      }, () => {
        if (current) setCatalog({ owner, query });
      });
    }, query ? 150 : 0);
    return () => { current = false; window.clearTimeout(timer); };
  }, [open, projectId, id, owner, query, searchRevision]);

  const selected = context?.selected ?? [];
  const selectedKeys = selected.map(item => contextKey(item.selection));
  const options = new Map<string, ContextOption>();
  const visibleCatalog = catalog?.owner === owner && catalog.query === query ? catalog : undefined;
  for (const item of visibleCatalog?.value?.items ?? []) options.set(contextKey(item.selection), item);
  for (const item of selected) {
    const key = contextKey(item.selection);
    if (options.has(key) || item.label.toLowerCase().includes(query.trim().toLowerCase())) {
      options.set(key, { selection: item.selection, label: item.label, detail: item.detail, status: item.current_status });
    }
  }
  const groups = sourceGroups.map(group => ({ ...group, items: [...options.entries()]
    .filter(([, item]) => group.kinds.includes(item.selection.kind)).map(([key]) => key) }))
    .filter(group => group.items.length > 0);
  const limited = selected.length >= (context?.limit ?? 8);
  const affected = selected.filter(item => item.current_status !== 'current');

  function update(next: string[]) {
    if (!ready || busy || disabled) return;
    const removed = selectedKeys.find(key => !next.includes(key));
    if (removed) {
      const item = selected.find(entry => contextKey(entry.selection) === removed);
      if (item) onChange(item.selection, true);
      return;
    }
    const added = next.find(key => !selectedKeys.includes(key));
    const item = added ? options.get(added) : undefined;
    if (item && !limited) onChange(item.selection, false);
  }

  return <Popover open={open} onOpenChange={next => { setOpen(next); if (!next) setQuery(''); }}>
    <PopoverTrigger render={<Button type="button" variant="ghost" size="small" className="chat-sources-trigger"
      aria-label={`Conversation sources, ${selected.length} selected`} title="Conversation sources" disabled={disabled}/> }>
      <Database aria-hidden="true"/>
      <span className="chat-sources-label">Sources</span>
      <span aria-hidden="true">·</span>
      <span className="chat-sources-count-badge" data-needs-review={affected.length > 0 || undefined}
        aria-label={affected.length ? `${affected.length} sources need review` : undefined}>{selected.length}</span>
    </PopoverTrigger>
    <PopoverContent align="start" side="top" anchor={anchor} className="chat-sources-popover">
      <div className="chat-source-menu-heading"><PopoverTitle className="chat-menu-title">Sources</PopoverTitle>
        <span className="chat-sources-count" role="status" aria-label={`${selected.length} of ${context?.limit ?? 8} sources saved`}>{selected.length}/{context?.limit ?? 8}</span></div>
      {error && <p className="inline-error" role="alert">{error} <Button type="button" size="small" variant="ghost" onClick={onRetry}><RotateCw aria-hidden="true"/> Retry</Button></p>}
      {!ready && !error && <p role="status">Loading sources…</p>}
      {open && <Combobox inline open items={groups} filter={null} multiple value={selectedKeys} onValueChange={update}
        itemToStringLabel={key => options.get(key)?.label ?? key}
        itemToStringValue={key => key} onInputValueChange={value => { setQuery(value); setCatalog(undefined); }}>
        <div className="chat-sources-search">
          <Search aria-hidden="true"/>
          <ComboboxInput autoFocus aria-label="Search conversation sources" placeholder="Search…" disabled={!ready || disabled}/>
        </div>
        {ready && !error && <ComboboxEmpty className="chat-sources-empty">{visibleCatalog?.value ? 'No matching sources' : !visibleCatalog ? 'Searching…' : null}</ComboboxEmpty>}
        <ComboboxList className="chat-sources-options">{(group: typeof groups[number]) => (
          <ComboboxGroup key={group.label} items={group.items} className="chat-sources-group">
            <ComboboxGroupLabel className="chat-sources-group-label">{group.label}</ComboboxGroupLabel>
            <ComboboxCollection>{(key: string) => {
              const item = options.get(key)!;
              const notice = contextNotices({ selection: item.selection, status: item.status }).join(', ');
              const isSaved = selectedKeys.includes(key);
              return <ComboboxItem key={key} value={key} className="chat-sources-option"
                disabled={busy || disabled || (!isSaved && limited)} title={notice ? `${item.label} · ${notice}` : item.label}>
                <group.icon aria-hidden="true"/>
                <span className="truncate">{item.label}</span>
                {notice && <span className="chat-sources-status">{notice}</span>}
              </ComboboxItem>;
            }}</ComboboxCollection>
          </ComboboxGroup>
        )}</ComboboxList>
      </Combobox>}
      {visibleCatalog && !visibleCatalog.value && <Button type="button" size="small" variant="ghost" onClick={() => setSearchRevision(value => value + 1)}>Retry search</Button>}
      {visibleCatalog?.value?.has_more && <p className="chat-sources-help">More records available. Narrow the search.</p>}
    </PopoverContent>
  </Popover>;
}
