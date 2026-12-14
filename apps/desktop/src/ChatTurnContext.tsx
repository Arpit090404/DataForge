import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Paperclip } from 'lucide-react';
import { contextKinds, contextNotices } from './chatContext';
import type { PinnedEvidence } from './ChatCitation';
import { Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia, AttachmentTitle } from './components/ui/attachment';

export function ChatTurnContext({ projectId, conversationId, turnId, pendingLabels = [], pendingOnly = false, localOnly = false }: {
  projectId: string; conversationId: string; turnId: string; pendingLabels?: string[]; pendingOnly?: boolean; localOnly?: boolean;
}) {
  const [pins, setPins] = useState<PinnedEvidence[]>();
  const fallback = useRef(pendingLabels);
  if (pendingLabels.length) fallback.current = pendingLabels;
  const target = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (pendingOnly) return;
    const node = target.current;
    if (!node) return;
    let live = true;
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      void invoke<PinnedEvidence[]>('get_conversation_turn_evidence_v1', { projectId, id: conversationId, turnId })
        .then(value => { if (live) setPins(value); }, () => { if (live) setPins([]); });
    });
    observer.observe(node);
    return () => { live = false; observer.disconnect(); };
  }, [projectId, conversationId, turnId, pendingOnly]);
  const labels = pins !== undefined ? pins.map(pin => {
    const snapshot = pin.snapshot;
    const name = typeof snapshot.name === 'string' && snapshot.name ? snapshot.name : contextKinds[pin.selection.kind];
    const notices = contextNotices({ selection: pin.selection, status: snapshot.status as string | undefined,
      limitations: Array.isArray(snapshot.limitations) ? snapshot.limitations.filter((item): item is string => typeof item === 'string') : [] });
    return { key: pin.evidence_id, name, detail: notices.join(', ') || contextKinds[pin.selection.kind] };
  }) : fallback.current.map((name, index) => ({ key: `${turnId}-${index}`, name, detail: 'Selected context' }));
  return <div ref={target} className="chat-turn-context">
    {labels.length > 0 && <span className="chat-context-caption">{pendingOnly ? 'Selected context · awaiting save'
      : localOnly ? 'Saved context · pinned to this message' : 'Sent snapshot · pinned to this turn'}</span>}
    {labels.length > 0 && <AttachmentGroup aria-label="Context sent with this message">{labels.map(item =>
      <Attachment key={item.key} size="xs" orientation="horizontal">
        <AttachmentMedia><Paperclip aria-hidden="true"/></AttachmentMedia>
        <AttachmentContent><AttachmentTitle title={item.name}>{item.name}</AttachmentTitle><AttachmentDescription>{item.detail}</AttachmentDescription></AttachmentContent>
      </Attachment>)}</AttachmentGroup>}
  </div>;
}
