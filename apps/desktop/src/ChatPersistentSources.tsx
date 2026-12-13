import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Database, RotateCw } from 'lucide-react';
import { contextKey, contextKinds, contextNotices, type ContextCatalog, type ContextOption, type ContextSelection, type PersistentContextState } from './chatContext';
import { Button } from './components/ui/button';
import { Combobox, ComboboxContent, ComboboxEmpty, ComboboxInput, ComboboxItem, ComboboxList } from './components/ui/combobox';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';

export function ChatPersistentSources({ projectId, id, context, ready, busy, disabled, error, onChange, onRetry }: {
  projectId: string;
  id: string;
  context?: PersistentContextState;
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
  for (const item of selected) options.set(contextKey(item.selection), { selection: item.selection, label: item.label,
    detail: item.detail, status: item.current_status });
  const optionKeys = [...options.keys()];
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

  return <Popover open={open} onOpenChange={setOpen}>
    <PopoverTrigger render={<Button type="button" variant="ghost" size="small" className="chat-sources-trigger"
      aria-label={`Conversation sources, ${selected.length} selected`} title="Conversation sources" disabled={disabled}/> }>
      <Database aria-hidden="true"/>
      {selected.length > 0 && <span className="chat-sources-count-badge" data-needs-review={affected.length > 0 || undefined}
        aria-label={affected.length ? `${affected.length} sources need review` : undefined}>{selected.length}</span>}
    </PopoverTrigger>
    <PopoverContent align="start" className="chat-sources-popover">
      <PopoverTitle>Conversation sources</PopoverTitle>
      <p className="chat-sources-help">Saved for this conversation. New or changed exposure needs conversation consent or exact disclosure.</p>
      {error && <p className="inline-error" role="alert">{error} <Button type="button" size="small" variant="ghost" onClick={onRetry}><RotateCw aria-hidden="true"/> Retry</Button></p>}
      {!ready && !error && <p role="status">Loading sources…</p>}
      {affected.length > 0 && <div className="chat-sources-status" aria-label="Sources needing review">
        {affected.map(item => <p key={contextKey(item.selection)} title={item.label}>
          <span className="truncate">{item.label}</span><span>{contextNotices({ selection: item.selection, status: item.current_status }).join(', ')}</span>
        </p>)}
      </div>}
      <Combobox items={optionKeys} multiple value={selectedKeys} onValueChange={update}
        itemToStringLabel={key => options.get(key)?.label ?? key}
        itemToStringValue={key => key} onInputValueChange={value => { setQuery(value); setCatalog(undefined); }}>
        <ComboboxInput aria-label="Search conversation sources" placeholder="Search project records…" disabled={!ready || busy || disabled}/>
        <ComboboxContent align="start" className="chat-sources-options">
          <ComboboxEmpty>{visibleCatalog?.value ? 'No matching records.' : 'Searching project records…'}</ComboboxEmpty>
          <ComboboxList>{(key: string) => {
            const item = options.get(key);
            if (!item) return null;
            const notice = contextNotices(item).join(', ');
            return <ComboboxItem key={key} value={key} disabled={busy || disabled || (!selectedKeys.includes(key) && limited)}>
              <span className="chat-sources-option-copy"><span className="truncate" title={item.label}>{item.label}</span>
                <small>{notice || item.detail || contextKinds[item.selection.kind]}</small></span>
            </ComboboxItem>;
          }}</ComboboxList>
        </ComboboxContent>
      </Combobox>
      {visibleCatalog && !visibleCatalog.value && <Button type="button" size="small" variant="ghost" onClick={() => setSearchRevision(value => value + 1)}>Retry search</Button>}
      {visibleCatalog?.value?.has_more && <p className="chat-sources-help">More records available. Narrow the search.</p>}
      <p className="chat-sources-count" role="status">{selected.length} of {context?.limit ?? 8} saved · Temporary attachments stay separate</p>
    </PopoverContent>
  </Popover>;
}
