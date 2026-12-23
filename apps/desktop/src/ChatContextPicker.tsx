import { useEffect, useRef, useState, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Check, FileCode2, FileSpreadsheet, NotebookPen, Plus, Table2, X } from 'lucide-react';
import { contextKey, contextKinds, contextNotices, type ContextCatalog, type ContextOption, type ContextSelection, type ContextState } from './chatContext';
import { Attachment, AttachmentAction, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia, AttachmentTitle } from './components/ui/attachment';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from './components/ui/context-menu';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Input } from './components/ui/input';

export function ChatContextAttachments({ items, disabled, onRemove }: {
  items: ContextOption[];
  disabled: boolean;
  onRemove: (item: ContextOption) => void;
}) {
  const icons = { dataset: FileSpreadsheet, notebook_cell: NotebookPen, retained_output: FileCode2, analytical_result: Table2 };
  return <AttachmentGroup aria-label="Attached context" className="chat-draft-attachment-group">
    {items.map(item => {
      const notices = contextNotices(item);
      const Icon = icons[item.selection.kind];
      return <ContextMenu key={contextKey(item.selection)}><ContextMenuTrigger render={<Attachment orientation="horizontal" size="xs" state={item.status === 'missing' ? 'error' : 'done'}/> }>
        <AttachmentMedia><Icon aria-hidden="true"/></AttachmentMedia>
        <AttachmentContent>
          <AttachmentTitle title={item.label}>{item.label}</AttachmentTitle>
          <AttachmentDescription title={notices.join(', ') || item.detail || contextKinds[item.selection.kind]}>
            {notices.join(', ') || contextKinds[item.selection.kind]}
          </AttachmentDescription>
        </AttachmentContent>
        <AttachmentActions><AttachmentAction type="button" disabled={disabled} aria-label={`Remove ${item.label}`}
          onClick={() => onRemove(item)}><X aria-hidden="true"/></AttachmentAction></AttachmentActions>
      </ContextMenuTrigger><ContextMenuContent>
        <ContextMenuItem disabled={disabled} onClick={() => onRemove(item)}>Remove {item.label}</ContextMenuItem>
      </ContextMenuContent></ContextMenu>;
    })}
  </AttachmentGroup>;
}

export function ChatContextPicker({ projectId, id, context, persistentSelections, datasetsOnly = false, pending, ready, error, returnFocus, onRetry, onToggle, onClose }: {
  projectId: string;
  id: string;
  context?: ContextState;
  persistentSelections?: ContextSelection[];
  datasetsOnly?: boolean;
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
  const persistentKeys = new Set((persistentSelections ?? []).map(contextKey));
  const combinedCount = new Set([...selected.keys(), ...persistentKeys]).size;
  const atLimit = !!context && combinedCount >= context.limit;
  const catalog = results?.query === query ? results.catalog : undefined;
  const items = new Map(catalog?.items.map(item => [contextKey(item.selection), item]));
  const text = query.trim().toLowerCase();
  for (const [key, item] of selected) {
    if (items.has(key) || `${item.label} ${item.detail ?? ''} ${contextKinds[item.selection.kind]}`.toLowerCase().includes(text)) {
      items.set(key, item);
    }
  }
  const visible = [...items.values()].filter(item => !datasetsOnly || item.selection.kind === 'dataset');

  return <Dialog open onOpenChange={open => { if (!open && !pending) onClose(); }}>
    <DialogContent className="chat-context-dialog" initialFocus={search} finalFocus={returnFocus}>
      <DialogHeader><DialogTitle>{datasetsOnly ? 'Attach dataset' : 'Attach context'}</DialogTitle></DialogHeader>
      <DialogBody>
        <DialogDescription>{datasetsOnly ? 'Add a registered dataset reference to your message.'
          : 'Choose project records to include in this conversation’s Codex disclosure.'}</DialogDescription>
        <Input ref={search} aria-label={datasetsOnly ? 'Search datasets' : 'Search context'}
          placeholder={datasetsOnly ? 'Search datasets…' : 'Search datasets, cells, outputs, and results…'}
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
                  aria-pressed={datasetsOnly ? undefined : checked}
                  disabled={pending || !ready || (datasetsOnly && item.status === 'missing') || (atLimit && !checked && !persistentKeys.has(key))}
                  onClick={() => onToggle(item)}>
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
        {context && <span className="chat-context-count" role="status">{selected.size} one-turn · {combinedCount} of {context.limit} total{atLimit ? ' · Limit reached' : ''}</span>}
        <Button type="button" variant="primary" disabled={pending} onClick={onClose}>Done</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
