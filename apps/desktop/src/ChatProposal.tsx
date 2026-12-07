import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ClipboardCheck } from 'lucide-react';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { Item, ItemActions, ItemContent, ItemDescription, ItemMedia, ItemTitle } from './components/ui/item';
import { conversationError } from './conversations';

type Filter = { op: string; column?: string; value?: string; conditions?: Filter[] };
type Request = {
  kind: 'rows' | 'group'; filters?: Filter | null;
  sort: { column: string; direction: string; nulls: string }[];
  group_by: string[];
  aggregations: { op: string; column: string | null; alias: string }[];
  limit: number | null; offset: number | null;
};
export type AnalyticalProposal = {
  id: string; conversation_id: string; turn_id: string; investigation_id: string;
  dataset_id: string; source_fingerprint: string; request: Request; created_at: string;
  status: 'pending' | 'approved' | 'rejected' | 'invalidated'; binding: string; decided_at: string | null;
};

function filterText(filter: Filter): string {
  if (filter.op === 'and' || filter.op === 'or') {
    return `(${(filter.conditions ?? []).map(filterText).join(` ${filter.op.toUpperCase()} `)})`;
  }
  const column = filter.column ?? '';
  if (filter.op === 'is_null') return `${column} is empty`;
  if (filter.op === 'is_not_null') return `${column} is not empty`;
  const operators: Record<string, string> = {
    eq: '=', ne: '≠', gt: '>', lt: '<', ge: '≥', le: '≤', contains: 'contains',
  };
  return `${column} ${operators[filter.op] ?? filter.op} ${filter.value ?? ''}`;
}

function detail(label: string, value: string) {
  return <div className="flex flex-wrap gap-x-2" key={label}>
    <dt className="text-muted-foreground">{label}</dt><dd className="min-w-0 break-words">{value}</dd>
  </div>;
}

export function ChatProposal({ proposal, datasetName, busy, onDecide }: {
  proposal: AnalyticalProposal; datasetName: string; busy: boolean;
  onDecide: (proposal: AnalyticalProposal, approve: boolean) => void;
}) {
  const request = proposal.request;
  const label = request.kind === 'rows' ? 'View rows' : 'Summarize groups';
  const status = {
    pending: 'Awaiting decision', approved: 'Approved for planning',
    rejected: 'Rejected', invalidated: 'Invalidated — source or proposal changed',
  }[proposal.status];
  return <Item variant="outline" size="sm" className="items-start" data-slot="chat-analytical-proposal">
    <ItemMedia variant="icon"><ClipboardCheck aria-hidden="true"/></ItemMedia>
    <ItemContent className="min-w-0 basis-64">
      <ItemTitle className="flex-wrap">{label} <Badge variant="outline" role="status" aria-live="polite">{status}</Badge></ItemTitle>
      <ItemDescription className="line-clamp-none">Analytical proposal · approval records a decision; it does not run analysis.</ItemDescription>
      <dl className="mt-2 flex flex-col gap-1 text-sm">
        {detail('Dataset', datasetName)}
        {detail('Source revision', proposal.source_fingerprint.slice(0, 12))}
        {request.filters && detail('Filters', filterText(request.filters))}
        {request.group_by.length > 0 && detail('Group by', request.group_by.join(', '))}
        {request.aggregations.length > 0 && detail('Summaries', request.aggregations.map(item =>
          `${item.alias}: ${item.op.toUpperCase()}(${item.column ?? 'rows'})`).join(', '))}
        {request.sort.length > 0 && detail('Sort', request.sort.map(item =>
          `${item.column} ${item.direction}, nulls ${item.nulls}`).join('; '))}
        {detail('Limit', String(request.limit ?? 100))}
        {request.kind === 'rows' && detail('Offset', String(request.offset ?? 0))}
      </dl>
      {proposal.status === 'pending' && <ItemActions className="mt-3 flex-wrap">
        <Button size="small" variant="secondary" disabled={busy} onClick={() => onDecide(proposal, false)}>Reject</Button>
        <Button size="small" variant="primary" disabled={busy} onClick={() => onDecide(proposal, true)}>Approve</Button>
      </ItemActions>}
    </ItemContent>
  </Item>;
}

export function useChatProposals(projectId: string | undefined, conversationId: string | undefined, revision: string | undefined) {
  const [items, setItems] = useState<AnalyticalProposal[]>([]);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const currentKey = useRef('');
  currentKey.current = `${projectId}/${conversationId}`;
  useEffect(() => {
    if (!projectId || !conversationId) { setItems([]); setBusy(false); return; }
    let live = true;
    setItems([]);
    setError('');
    setBusy(false);
    void invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId })
      .then(value => { if (live) setItems(value); }, cause => { if (live) setError(conversationError(cause)); });
    return () => { live = false; };
  }, [projectId, conversationId, revision]);

  async function decide(proposal: AnalyticalProposal, approve: boolean) {
    if (!projectId || !conversationId || busy || proposal.conversation_id !== conversationId) return;
    const key = `${projectId}/${conversationId}`;
    setBusy(true);
    setError('');
    try {
      const changed = await invoke<AnalyticalProposal>('decide_conversation_proposal_v1', {
        projectId, id: conversationId, turnId: proposal.turn_id, proposalId: proposal.id,
        binding: proposal.binding, approve,
      });
      if (currentKey.current === key) setItems(previous => previous.map(item => item.id === changed.id ? changed : item));
    } catch (cause) {
      if (currentKey.current === key) setError(conversationError(cause));
      try {
        const refreshed = await invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId });
        if (currentKey.current === key) setItems(refreshed);
      } catch { /* Keep the error from the decision. */ }
    } finally { if (currentKey.current === key) setBusy(false); }
  }
  return { items, error, busy, decide };
}
