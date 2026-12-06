import { useEffect, useRef, useState, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Check, Plus, X } from 'lucide-react';
import { contextKey, contextKinds, contextNotices, type ContextCatalog, type ContextOption, type ContextState } from './chatContext';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Input } from './components/ui/input';

export function ChatContextChips({ items, disabled, onRemove }: {
  items: ContextOption[];
  disabled: boolean;
  onRemove: (item: ContextOption) => void;
}) {
  return <ul className="chat-context-chips" aria-label="Attached context">
    {items.map(item => {
      const notices = contextNotices(item);
      return <li key={contextKey(item.selection)}>
        <Badge className="chat-context-chip">
          <span className="truncate" title={`${contextKinds[item.selection.kind]} · ${item.label}`}>{item.label}</span>
          {notices.length > 0 && <span className="chat-context-chip-status" title={notices.join(', ')}>{notices[0]}</span>}
          <Button type="button" variant="icon" disabled={disabled} aria-label={`Remove ${item.label}`}
            onClick={() => onRemove(item)}><X aria-hidden="true"/></Button>
        </Badge>
      </li>;
    })}
  </ul>;
}

export function ChatContextPicker({ projectId, id, context, pending, ready, error, returnFocus, onRetry, onToggle, onClose }: {
  projectId: string;
  id: string;
  context?: ContextState;
  pending: boolean;
  ready: boolean;
  error?: string;
  returnFocus: RefObject<HTMLButtonElement | null>;
  onRetry?: () => void;
  onToggle: (item: ContextOption) => void;
  onClose: () => void;
}) {
  const search = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<{ query: string; catalog?: ContextCatalog }>();
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let current = true;
    const timer = window.setTimeout(() => {
      invoke<ContextCatalog>('list_conversation_context_options_v1', { projectId, id, query }).then(catalog => {
        if (current) setResults({ query, catalog });
      }, () => {
        if (current) setResults({ query });
      });
    }, query ? 150 : 0);
    return () => { current = false; window.clearTimeout(timer); };
  }, [projectId, id, query, retry]);

  const selected = new Map(context?.selected.map(item => [contextKey(item.selection), item]));
  const atLimit = !!context && selected.size >= context.limit;
  const catalog = results?.query === query ? results.catalog : undefined;
  const items = new Map(catalog?.items.map(item => [contextKey(item.selection), item]));
  const text = query.trim().toLowerCase();
  for (const [key, item] of selected) {
    if (items.has(key) || `${item.label} ${item.detail ?? ''} ${contextKinds[item.selection.kind]}`.toLowerCase().includes(text)) {
      items.set(key, item);
    }
  }
  const visible = [...items.values()];

  return <Dialog open onOpenChange={open => { if (!open && !pending) onClose(); }}>
    <DialogContent className="chat-context-dialog" initialFocus={search} finalFocus={returnFocus}>
      <DialogHeader><DialogTitle>Attach context</DialogTitle></DialogHeader>
      <DialogBody>
        <DialogDescription>Choose project records to include in this conversation’s Codex disclosure.</DialogDescription>
        <Input ref={search} aria-label="Search context" placeholder="Search datasets, cells, outputs, and results…"
          value={query} maxLength={128} onChange={event => { setResults(undefined); setQuery(event.target.value); }}/>
        {error && <p className="inline-error" role="alert">{error}</p>}
        {!ready && !onRetry && <p role="status">Loading saved context…</p>}
        {onRetry && <Button variant="secondary" size="small" onClick={onRetry}>Reload saved context</Button>}
        {results?.query !== query ? <p role="status">Searching project records…</p>
          : !catalog ? <div><p role="alert">Project records could not be loaded.</p><Button size="small" onClick={() => {
            setResults(undefined);
            setRetry(value => value + 1);
          }}>Retry search</Button></div>
          : !visible.length && <p role="status">{query ? 'No matching records.' : 'No project records to attach.'}</p>}
        {visible.length > 0 && <div className="chat-context-options" aria-label="Project records">
          {Object.entries(contextKinds).map(([kind, label]) => {
            const group = visible.filter(item => item.selection.kind === kind);
            return group.length > 0 && <section key={kind} aria-label={label}>
              <h3>{label}</h3>
              {group.map(item => {
                const key = contextKey(item.selection);
                const checked = selected.has(key);
                const notices = contextNotices(item);
                return <Button key={key} type="button" variant="ghost" className="chat-context-option"
                  aria-label={item.detail ? `${item.label}, ${item.detail}` : item.label}
                  aria-description={notices.join(', ') || undefined}
                  aria-pressed={checked} disabled={pending || !ready || (atLimit && !checked)} onClick={() => onToggle(item)}>
                  {checked ? <Check aria-hidden="true"/> : <Plus aria-hidden="true"/>}
                  <span className="chat-context-option-copy">
                    <span className="truncate" title={item.label}>{item.label}</span>
                    {item.detail && <small className="truncate" title={item.detail}>{item.detail}</small>}
                  </span>
                  {notices.length > 0 && <Badge variant={item.status === 'missing' ? 'missing' : 'changed'}>{notices.join(', ')}</Badge>}
                </Button>;
              })}
            </section>;
          })}
        </div>}
        {catalog?.has_more && <p role="status">More records are available. Narrow your search to find them.</p>}
      </DialogBody>
      <DialogFooter>
        {context && <span className="chat-context-count" role="status">{selected.size} of {context.limit} attached{atLimit ? ' · Limit reached' : ''}</span>}
        <Button type="button" variant="primary" disabled={pending} onClick={onClose}>Done</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
