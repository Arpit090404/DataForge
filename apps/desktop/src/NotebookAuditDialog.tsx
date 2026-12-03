import { useState } from 'react';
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

export function NotebookAuditDialog({ open, blocks, markedIds, objective, context, busy, error, onObjectiveChange, onContextChange, onUnmark, onClose, onSave, onConfirm }: {
  open: boolean; blocks: AuditBlock[]; markedIds: string[]; objective: string; context: AuditContext[]; busy: boolean; error: string;
  onObjectiveChange: (value: string) => void; onContextChange: (value: AuditContext[]) => void; onUnmark: (id: string) => void;
  onClose: () => void; onSave: () => void; onConfirm: () => void;
}) {
  const [contextChoice, setContextChoice] = useState('');
  const targets = orderedAuditTargets(blocks, markedIds);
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
          <div className="notebook-audit-add"><Select aria-label="Cell to add as supporting context" value={contextChoice} disabled={busy || !available.length} onChange={event => setContextChoice(event.target.value)}><option value="">Choose a cell</option>{available.map(block => { const index=blocks.findIndex(item => item.id === block.id); return <option key={block.id} value={block.id}>{cellName(block,index)}</option>; })}</Select><Button type="button" variant="secondary" size="small" disabled={busy || !contextChoice || !available.some(item => item.id === contextChoice)} onClick={() => { onContextChange([...context,{cell_id:contextChoice,reason:''}]); setContextChoice(''); }}><Plus aria-hidden="true"/> Add</Button></div>
          <ul>{context.map(item => { const index=blocks.findIndex(block => block.id === item.cell_id); return <li key={item.cell_id} className="notebook-audit-context"><span>{index < 0 ? 'Unavailable cell' : cellName(blocks[index],index)}</span><Input aria-label={`Reason for ${index < 0 ? 'unavailable cell' : cellName(blocks[index],index)}`} maxLength={500} placeholder="Why is this context relevant?" value={item.reason} disabled={busy} onChange={event => onContextChange(context.map(value => value.cell_id === item.cell_id ? {...value,reason:event.target.value} : value))}/><IconButton label={`Remove ${index < 0 ? 'unavailable cell' : cellName(blocks[index],index)} from context`} disabled={busy} onClick={() => onContextChange(context.filter(value => value.cell_id !== item.cell_id))}><X size={14}/></IconButton></li>; })}</ul>
        </div>
      </div>
      {error && <p className="inline-error" role="alert">{error}</p>}
      <DialogFooter><Button type="button" variant="ghost" disabled={busy} onClick={onClose}>Close</Button><Button type="button" variant="secondary" disabled={busy || !objective.trim() || !targets.length || context.some(item => !item.reason.trim())} onClick={onSave}>Save draft</Button><Button type="button" variant="primary" disabled={busy || !objective.trim() || !targets.length || context.some(item => !item.reason.trim())} onClick={onConfirm}>Confirm scope</Button></DialogFooter>
    </DialogContent>
  </Dialog>;
}
