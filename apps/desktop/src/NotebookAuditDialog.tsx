import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { BookmarkCheck, Plus, X } from 'lucide-react';
import { Button, IconButton } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Input } from './components/ui/input';
import { Select } from './components/ui/select';
import { Textarea } from './components/ui/textarea';
import type { AuditBlock, AuditContext } from './notebookAudit';
import { orderedAuditTargets } from './notebookAudit';

function cellName(block: AuditBlock, index: number) {
  return `${block.kind === 'markdown' ? 'Text' : block.kind === 'code' ? 'Code' : 'Result'} cell ${index + 1}`;
}

export function NotebookAuditDialog({ notebookId, open, blocks, markedIds, objective, context, busy, error, onObjectiveChange, onContextChange, onUnmark, onClose, onSave, onConfirm }: {
  notebookId?: string; open: boolean; blocks: AuditBlock[]; markedIds: string[]; objective: string; context: AuditContext[]; busy: boolean; error: string;
  onObjectiveChange: (value: string) => void; onContextChange: (value: AuditContext[]) => void; onUnmark: (id: string) => void;
  onClose: () => void; onSave: () => void; onConfirm: (excluded: string[]) => void;
}) {
  const [contextChoice, setContextChoice] = useState('');
  const targets = orderedAuditTargets(blocks, markedIds);
  const targetKey = JSON.stringify(targets);
  const [suggestions, setSuggestions] = useState<AuditContext[]>([]);
  const [rejected, setRejected] = useState<string[]>([]);
  const [suggestionStatus, setSuggestionStatus] = useState<'loading' | 'ready' | 'error'>('loading');
  useEffect(() => {
    setSuggestions([]);
    setRejected([]);
    if (!open || !notebookId) return;
    let current = true;
    setSuggestionStatus('loading');
    invoke<AuditContext[]>('suggest_audit_context_v1', { notebookId, targets: JSON.parse(targetKey) })
      .then(items => { if (current) { setSuggestions(items); setSuggestionStatus('ready'); } })
      .catch(() => { if (current) setSuggestionStatus('error'); });
    return () => { current = false; };
  }, [open, notebookId, targetKey]);
  const excluded = suggestions.filter(item => !context.some(cell => cell.cell_id === item.cell_id)).map(item => item.cell_id);
  const available = blocks.filter(block => !markedIds.includes(block.id) && !context.some(item => item.cell_id === block.id));
  return <Dialog open={open} onOpenChange={next => { if (!next && !busy) onClose(); }}>
    <DialogContent className="notebook-audit-dialog">
      <DialogHeader><div><span className="eyebrow">NOTEBOOK AUDIT</span><DialogTitle>Configure audit scope</DialogTitle></div><IconButton label="Close audit configuration" disabled={busy} onClick={onClose}><X size={16}/></IconButton></DialogHeader>
      <DialogBody><DialogDescription>Choose the cells to review and any supporting context. Saving a draft or confirming scope does not start a review.</DialogDescription></DialogBody>
      <div className="notebook-audit-fields">
        <label htmlFor="audit-objective">Objective</label>
        <Textarea id="audit-objective" rows={3} maxLength={2000} value={objective} disabled={busy} placeholder="What should this audit examine?" onChange={event => onObjectiveChange(event.target.value)}/>
        <div className="notebook-audit-section"><strong>Targets <span>{targets.length}</span></strong><p>Only marked cells are targets.</p>
          <ul>{targets.map(id => { const index=blocks.findIndex(block => block.id === id); return <li key={id}><BookmarkCheck aria-hidden="true" size={14}/><span>{cellName(blocks[index],index)}</span><Button type="button" variant="ghost" size="small" disabled={busy} onClick={() => onUnmark(id)}>Unmark</Button></li>; })}</ul>
          {!targets.length && <p role="status">Mark at least one cell from its actions menu.</p>}
        </div>
        <div className="notebook-audit-section"><strong>Supporting context</strong><p>Add cells manually. Context is included only when you save or confirm this scope.</p>
          {suggestionStatus === 'loading' && <p role="status">Looking for supporting cells…</p>}
          {suggestionStatus === 'error' && <p role="status">Suggestions are unavailable. You can still add context manually.</p>}
          {suggestions.some(item => !context.some(cell => cell.cell_id === item.cell_id)) && <ul aria-label="Suggested supporting cells">
            {suggestions.filter(item => !context.some(cell => cell.cell_id === item.cell_id)).map(item => {
              const index = blocks.findIndex(block => block.id === item.cell_id);
              if (index < 0) return null;
              const dismissed = rejected.includes(item.cell_id);
              return <li key={item.cell_id}>
                <span><strong>{cellName(blocks[index], index)}</strong><br/>{dismissed ? 'Excluded from scope' : item.reason}</span>
                {!dismissed && <Button size="small" disabled={busy} onClick={() => onContextChange([...context, item])}>Include</Button>}
                <Button size="small" variant="ghost" disabled={busy} onClick={() => setRejected(current => dismissed ? current.filter(id => id !== item.cell_id) : [...current, item.cell_id])}>{dismissed ? 'Undo' : 'Exclude'}</Button>
              </li>;
            })}
          </ul>}
          <div className="notebook-audit-add"><Select aria-label="Cell to add as supporting context" value={contextChoice} disabled={busy || !available.length} onChange={event => setContextChoice(event.target.value)}><option value="">Choose a cell</option>{available.map(block => { const index=blocks.findIndex(item => item.id === block.id); return <option key={block.id} value={block.id}>{cellName(block,index)}</option>; })}</Select><Button type="button" variant="secondary" size="small" disabled={busy || !contextChoice || !available.some(item => item.id === contextChoice)} onClick={() => { onContextChange([...context,{cell_id:contextChoice,reason:''}]); setContextChoice(''); }}><Plus aria-hidden="true"/> Add</Button></div>
          <ul>{context.map(item => { const index=blocks.findIndex(block => block.id === item.cell_id); return <li key={item.cell_id} className="notebook-audit-context"><span>{index < 0 ? 'Unavailable cell' : cellName(blocks[index],index)}</span><Input aria-label={`Reason for ${index < 0 ? 'unavailable cell' : cellName(blocks[index],index)}`} maxLength={500} placeholder="Why is this context relevant?" value={item.reason} disabled={busy} onChange={event => onContextChange(context.map(value => value.cell_id === item.cell_id ? {...value,reason:event.target.value} : value))}/><IconButton label={`Remove ${index < 0 ? 'unavailable cell' : cellName(blocks[index],index)} from context`} disabled={busy} onClick={() => onContextChange(context.filter(value => value.cell_id !== item.cell_id))}><X size={14}/></IconButton></li>; })}</ul>
        </div>
      </div>
      {error && <p className="inline-error" role="alert">{error}</p>}
      <DialogFooter><Button type="button" size="xs" variant="ghost" disabled={busy} onClick={onClose}>Close</Button><Button type="button" size="xs" variant="secondary" disabled={busy || !objective.trim() || !targets.length || context.some(item => !item.reason.trim())} onClick={onSave}>Save draft</Button><Button type="button" size="xs" variant="primary" disabled={busy || suggestionStatus === 'loading' || !objective.trim() || !targets.length || context.some(item => !item.reason.trim())} onClick={() => onConfirm(excluded)}>Confirm scope</Button></DialogFooter>
    </DialogContent>
  </Dialog>;
}
