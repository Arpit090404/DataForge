import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AlertTriangle, ExternalLink } from 'lucide-react';
import type { ContextSelection } from './chatContext';
import { contextKinds, contextNotices } from './chatContext';
import type { ConversationCitation, ConversationMessage } from './conversations';
import { Markdown } from './Markdown';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { HoverCard, HoverCardContent, HoverCardTrigger } from './components/ui/hover-card';

export type PinnedEvidence = {
  evidence_id: string;
  selection: ContextSelection;
  snapshot: Record<string, unknown>;
  current_status: string;
  source_notebook_id?: string | null;
};

export type NavigateEvidence = (evidence: PinnedEvidence) => void;

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value);
}

function labelFor(pin: PinnedEvidence) {
  const snapshot = pin.snapshot;
  const name = snapshot.name;
  if (typeof name === 'string' && name.trim()) return name;
  if (pin.selection.kind === 'notebook_cell') {
    const language = snapshot.language;
    return `${typeof language === 'string' ? language.toUpperCase() : 'Notebook'} cell`;
  }
  if (pin.selection.kind === 'retained_output') return 'Retained output';
  if (pin.selection.kind === 'analytical_result') return 'Session result';
  return 'Dataset';
}

function canNavigate(pin: PinnedEvidence) {
  if (pin.current_status === 'missing') return false;
  if (pin.selection.kind === 'dataset' || pin.selection.kind === 'analytical_result') return true;
  if (pin.selection.kind === 'notebook_cell') return typeof (pin.snapshot.notebook_id ?? pin.source_notebook_id) === 'string';
  return typeof (pin.snapshot.notebook_id ?? pin.source_notebook_id) === 'string' && typeof pin.snapshot.producer_cell_id === 'string';
}

function preview(pin: PinnedEvidence) {
  const data = pin.snapshot;
  if (pin.selection.kind === 'notebook_cell' && typeof data.saved_revision === 'string') return data.saved_revision;
  if (pin.selection.kind === 'dataset' && isRecord(data.cached_schema)) return JSON.stringify(data.cached_schema, null, 2);
  if (pin.selection.kind === 'retained_output' && data.outputs != null) return JSON.stringify(data.outputs, null, 2);
  if (pin.selection.kind === 'analytical_result' && data.table != null) return JSON.stringify(data.table, null, 2);
  return JSON.stringify(data, null, 2);
}

function InlineCitation({ citation, pin, loadFailed, onNavigate }: {
  citation?: ConversationCitation;
  pin?: PinnedEvidence;
  loadFailed: boolean;
  onNavigate: NavigateEvidence;
}) {
  const [open, setOpen] = useState(false);
  if (!citation?.verified) return <span className="chat-citation-unsupported" title="This ID was not disclosed for this turn"><AlertTriangle aria-hidden="true"/> Unsupported citation</span>;
  const label = pin ? labelFor(pin) : citation.label || (citation.selection ? contextKinds[citation.selection.kind] : 'Evidence');
  const state = pin ? pin.current_status : 'unavailable';
  const notices = pin ? contextNotices({ selection: pin.selection, status: pin.snapshot.status as string | undefined,
    limitations: Array.isArray(pin.snapshot.limitations) ? pin.snapshot.limitations.filter((item): item is string => typeof item === 'string') : [] }) : [];
  if (pin && pin.current_status !== 'current') notices.unshift(pin.current_status === 'missing' ? 'Source unavailable' : pin.current_status === 'stale' ? 'Source changed' : 'Source unverified');
  return <HoverCard open={open} onOpenChange={setOpen}>
    <HoverCardTrigger delay={10} closeDelay={100} onClick={() => setOpen(true)} render={<Button type="button" variant="ghost" size="xs" className="chat-citation-link" aria-label={`${label}, ${contextKinds[citation.selection!.kind]} citation`} />}>
      {label}
    </HoverCardTrigger>
    <HoverCardContent className="flex w-64 flex-col gap-1 chat-citation-card">
      <div className="font-medium">{label}</div>
      <div className="chat-citation-kind">{contextKinds[citation.selection!.kind]} · {citation.evidence_id.slice(0, 17)}…</div>
      {!pin ? <p>{loadFailed ? 'Pinned evidence could not be loaded.' : 'Loading pinned evidence…'}</p> : <>
        {!!notices.length && <div className="chat-citation-notices">{[...new Set(notices)].map(notice => <Badge key={notice} variant={notice.includes('unavailable') || notice === 'Missing' ? 'missing' : 'changed'}>{notice}</Badge>)}</div>}
        <p>Snapshot disclosed with this reply. Current source: {state}.</p>
        <pre className="chat-citation-preview">{preview(pin)}</pre>
        {canNavigate(pin) && <Button size="xs" variant="ghost" onClick={() => onNavigate(pin)}><ExternalLink aria-hidden="true"/> Open source</Button>}
      </>}
    </HoverCardContent>
  </HoverCard>;
}

export function CitedMarkdown({ message, projectId, conversationId, onNavigate }: {
  message: ConversationMessage; projectId: string; conversationId: string; onNavigate: NavigateEvidence;
}) {
  const [state, setState] = useState<{ pins: PinnedEvidence[]; failed: boolean }>({ pins: [], failed: false });
  const citations = message.citations ?? [];
  const hasVerified = citations.some(item => item.verified);
  useEffect(() => {
    if (!hasVerified) return;
    let current = true;
    invoke<PinnedEvidence[]>('get_conversation_turn_evidence_v1', { projectId, id: conversationId, turnId: message.turn_id })
      .then(pins => { if (current) setState({ pins, failed: false }); }, () => { if (current) setState({ pins: [], failed: true }); });
    return () => { current = false; };
  }, [projectId, conversationId, message.turn_id, hasVerified]);
  if (!citations.length) return <Markdown text={message.text}/>;
  const byId = new Map(citations.map(item => [item.evidence_id, item]));
  const pins = new Map(state.pins.map(item => [item.evidence_id, item]));
  return <Markdown text={message.text} citation={id => {
    const citation = byId.get(id);
    const pin = citation?.verified ? pins.get(id) : undefined;
    return <InlineCitation citation={citation && (!pin || pin.selection.kind === citation.selection?.kind && pin.selection.id === citation.selection.id) ? citation : undefined}
      pin={pin} loadFailed={state.failed} onNavigate={onNavigate}/>;
  }}/>;
}
