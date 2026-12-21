import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChevronDown, ClipboardCheck, DatabaseZap } from 'lucide-react';
import { cn } from 'cn';
import { Button } from './components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { Item, ItemActions, ItemContent, ItemDescription, ItemMedia, ItemTitle } from './components/ui/item';
import { Spinner } from './components/ui/spinner';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';
import { conversationError } from './conversations';
import { ChatResultDelivery, type ResultPreview } from './ChatResultDelivery';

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
  run_status: 'claimed' | 'running' | 'cancel_requested' | 'succeeded' | 'failed' | 'cancelled' | 'interrupted' | null;
  step_id: string | null; execution_id: string | null; evidence_id: string | null;
  planned_step_id: string | null; plan_revision_id: string | null; plan_revision_digest: string | null;
  result_id: string | null; preview: ResultPreview | null;
  run_error: string | null; result_row_count: number | null;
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

function detail(label: string, value: string, muted = false) {
  return <div className="flex flex-wrap gap-x-2" key={label}>
    <dt className="text-muted-foreground">{label}</dt><dd className={cn('min-w-0 break-words', muted && 'text-muted-foreground')}>{value}</dd>
  </div>;
}

export function ChatProposal({ proposal, projectId, datasetName, planStepTitle, recommendationStatus, busy, starting, cancelling, arrival, resultArrival, onDecide, onApproveAndRun, onRun, onCancel,
  onDiscuss, onPublished, onNotebook, onOpenSessionResult, onPreviewLoaded, readOnly = false }: {
  proposal: AnalyticalProposal; projectId: string; datasetName: string; planStepTitle?: string;
  recommendationStatus?: 'pending' | 'accepted' | 'rejected' | 'invalidated'; busy: boolean; starting: boolean; cancelling: boolean;
  arrival?: boolean; resultArrival?: boolean;
  readOnly?: boolean;
  onDecide: (proposal: AnalyticalProposal, approve: boolean) => void;
  onApproveAndRun: (proposal: AnalyticalProposal) => void;
  onRun: (proposal: AnalyticalProposal) => void; onCancel: (proposal: AnalyticalProposal) => void;
  onDiscuss: (proposal: AnalyticalProposal) => void; onPublished: (id: string) => void;
  onNotebook: (notebookId: string, blockId: string) => void; onOpenSessionResult: (id: string) => void;
  onPreviewLoaded: () => void;
}) {
  const request = proposal.request;
  const label = request.kind === 'rows' ? 'View rows' : 'Summarize groups';
  const planned = !!(proposal.planned_step_id || proposal.plan_revision_id || proposal.plan_revision_digest);
  const runStatus = proposal.run_status ? {
    claimed: 'Preparing', running: 'Running', cancel_requested: 'Stopping', succeeded: 'Completed',
    failed: 'Failed', cancelled: 'Cancelled', interrupted: 'Interrupted',
  }[proposal.run_status] : starting ? 'Preparing' : 'Approved to run';
  const status = {
    pending: starting ? 'Submitting approval' : 'Awaiting decision', approved: runStatus,
    rejected: 'Rejected', invalidated: 'Invalidated — source or proposal changed',
  }[proposal.status];
  const completed = proposal.run_status === 'succeeded';
  return <Item variant={completed ? 'default' : 'outline'} size="sm" className="items-start" data-slot="chat-analytical-proposal" tabIndex={proposal.planned_step_id ? -1 : undefined} data-proposal-id={proposal.id} data-revision-id={proposal.plan_revision_id ?? undefined} data-investigation-id={proposal.investigation_id} data-plan-step-id={proposal.planned_step_id ?? proposal.step_id ?? undefined} data-arrival={arrival ? 'proposal' : undefined}>
    <ItemMedia variant="icon"><ClipboardCheck aria-hidden="true"/></ItemMedia>
    <ItemContent className="min-w-0 basis-64">
      <ItemTitle className="flex-wrap">{label} <span className="chat-proposal-status" role="status" aria-live="polite">{readOnly && !proposal.run_status ? `Historical · ${status}` : status}</span></ItemTitle>
      {!completed && <ItemDescription className="line-clamp-none">{planStepTitle ? `Plan step: ${planStepTitle}. ` : ''}{recommendationStatus === 'pending' ? 'Review the progress recommendation first. ' : ''}Read-only analysis on the selected dataset.</ItemDescription>}
      <Collapsible key={completed ? 'completed' : 'open'} defaultOpen={!completed} className="chat-operation-details">
        {completed && <CollapsibleTrigger render={<Button variant="ghost" size="xs" className="chat-operation-trigger" />}>
          Operation details <ChevronDown aria-hidden="true"/>
        </CollapsibleTrigger>}
        <CollapsibleContent><ProposalRequestDetails proposal={proposal} datasetName={datasetName} completed={completed}/></CollapsibleContent>
      </Collapsible>
      {proposal.status === 'pending' && !readOnly && <ItemActions className="mt-3 flex-wrap">
        <Button size="small" variant="secondary" disabled={busy} onClick={() => onDecide(proposal, false)}>Reject</Button>
        {planned ? <Button size="small" variant="primary" disabled={busy || (recommendationStatus !== undefined && recommendationStatus !== 'accepted')} onClick={() => onDecide(proposal, true)}>Approve</Button>
          : <Button size="small" variant="primary" disabled={busy} loading={starting} onClick={() => onApproveAndRun(proposal)}>
            {starting && <Spinner aria-hidden="true" className="motion-reduce:animate-none"/>}Approve &amp; run
          </Button>}
      </ItemActions>}
      {proposal.status === 'approved' && !proposal.run_status && !readOnly && <ItemActions className="mt-3 flex-wrap">
        <Button size="small" variant="primary" disabled={busy} loading={starting} onClick={() => onRun(proposal)}>
          {starting && <Spinner aria-hidden="true" className="motion-reduce:animate-none"/>}Run analysis
        </Button>
      </ItemActions>}
      {(proposal.run_status || starting) && <Trace className="mt-3" aria-live="polite" data-slot="chat-proposal-tool">
        <ProposalTool proposal={proposal} starting={starting}/>
        {!readOnly && (['claimed', 'running'] as const).includes(proposal.run_status as 'claimed' | 'running') &&
          <Button size="small" variant="secondary" disabled={cancelling} onClick={() => onCancel(proposal)}>Stop analysis</Button>}
      </Trace>}
      {proposal.run_status === 'succeeded' && <ChatResultDelivery proposal={proposal} projectId={projectId} arrival={resultArrival} onDiscuss={onDiscuss}
        onPublished={onPublished} onNotebook={onNotebook} onOpenSessionResult={onOpenSessionResult}
        onPreviewLoaded={onPreviewLoaded}/>}
    </ItemContent>
  </Item>;
}

export function ProposalRequestDetails({ proposal, datasetName, completed = false }: {
  proposal: AnalyticalProposal; datasetName: string; completed?: boolean;
}) {
  const request = proposal.request;
  return <dl className="mt-2 flex flex-col gap-1 text-sm">
    {detail('Dataset', datasetName)}
    {!completed && detail('Source revision', proposal.source_fingerprint.slice(0, 12), true)}
    {request.filters && detail('Filters', filterText(request.filters))}
    {request.group_by.length > 0 && detail('Group by', request.group_by.join(', '))}
    {request.aggregations.length > 0 && detail('Summaries', request.aggregations.map(item =>
      `${item.alias}: ${item.op.toUpperCase()}(${item.column ?? 'rows'})`).join(', '))}
    {request.sort.length > 0 && detail('Sort', request.sort.map(item =>
      `${item.column} ${item.direction}, nulls ${item.nulls}`).join('; '))}
    {detail('Limit', String(request.limit ?? 100))}
    {request.kind === 'rows' && detail('Offset', String(request.offset ?? 0))}
  </dl>;
}

function ProposalTool({ proposal, starting }: { proposal: AnalyticalProposal; starting: boolean }) {
  const status = proposal.run_status;
  const title = starting && !status ? 'Preparing analytical operation…' : {
    claimed: 'Preparing analytical operation…', running: 'Running analytical operation…',
    cancel_requested: 'Stopping analytical operation…', succeeded: 'Analyzed selected dataset',
    failed: 'Analytical operation failed', cancelled: 'Analytical operation stopped',
    interrupted: 'Analytical operation interrupted',
  }[status ?? 'claimed'];
  const icon = <TraceIcon><DatabaseZap/></TraceIcon>;
  if (status === 'succeeded' || status === 'failed' || status === 'cancelled' || status === 'interrupted') {
    return <TraceCollapsible><TraceCollapsibleTrigger>
      <TraceLine status={status === 'failed' || status === 'interrupted' ? 'error' : undefined}>
        {icon}<TraceTitle>{title}</TraceTitle>
      </TraceLine>
    </TraceCollapsibleTrigger><TraceCollapsibleContent>
      {status === 'succeeded' ? <dl className="flex flex-col gap-1 text-sm">
        {detail('Rows', String(proposal.result_row_count ?? 0))}
      </dl> : <div className="flex flex-col gap-1">
        <p>{proposal.run_error ?? 'No result was published.'}</p>
        {!proposal.plan_revision_id && status !== 'cancelled' && <p>Request a new proposal to try again.</p>}
      </div>}
    </TraceCollapsibleContent></TraceCollapsible>;
  }
  return <TraceLine status="running">{icon}<TraceTitle>{title}</TraceTitle></TraceLine>;
}

export function useChatProposals(projectId: string | undefined, conversationId: string | undefined, revision: string | undefined) {
  const [items, setItems] = useState<AnalyticalProposal[]>([]);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [loaded, setLoaded] = useState<{ key: string; revision?: string }>();
  const resetKey = useRef('');
  const currentKey = useRef('');
  const currentRevision = useRef(revision);
  currentRevision.current = revision;
  const reads = useRef(0);
  const launch = useRef<{ key: string } | null>(null);
  const key = `${projectId}/${conversationId}`;
  if (currentKey.current !== key) {
    currentKey.current = key;
    reads.current += 1;
  }
  useEffect(() => {
    if (!projectId || !conversationId) { setItems([]); setBusy(false); setRunningId(null); return; }
    let live = true;
    if (resetKey.current !== key) {
      resetKey.current = key;
      setItems([]);
      setError('');
      setBusy(false);
      setRunningId(null);
      setCancellingId(null);
    }
    const before = reads.current;
    void invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId })
      .then(value => { if (live && reads.current === before) { setItems(value); setLoaded({ key, revision }); } },
        cause => { if (live) setError(conversationError(cause)); });
    return () => { live = false; };
  }, [projectId, conversationId, revision]);

  const activeRun = !!runningId || items.some(item =>
    item.run_status === 'claimed' || item.run_status === 'running' || item.run_status === 'cancel_requested');
  useEffect(() => {
    if (!projectId || !conversationId || !activeRun) return;
    const key = `${projectId}/${conversationId}`;
    const timer = window.setInterval(() => {
      const before = reads.current;
      void invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId })
        .then(value => { if (currentKey.current === key && reads.current === before) setItems(value); },
          cause => { if (currentKey.current === key) setError(conversationError(cause)); });
    }, 500);
    return () => window.clearInterval(timer);
  }, [projectId, conversationId, activeRun]);

  async function decide(proposal: AnalyticalProposal, approve: boolean) {
    if (!projectId || !conversationId || busy || launch.current?.key === key || proposal.conversation_id !== conversationId) return;
    setBusy(true);
    setError('');
    try {
      const changed = await invoke<AnalyticalProposal>('decide_conversation_proposal_v1', {
        projectId, id: conversationId, turnId: proposal.turn_id, proposalId: proposal.id,
        binding: proposal.binding, approve,
      });
      if (currentKey.current === key) {
        reads.current += 1;
        setItems(previous => previous.map(item => item.id === changed.id ? changed : item));
        if (loaded?.revision !== currentRevision.current) refresh();
      }
    } catch (cause) {
      if (currentKey.current === key) setError(conversationError(cause));
      try {
        const refreshed = await invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId });
        if (currentKey.current === key) setItems(refreshed);
      } catch { /* Keep the error from the decision. */ }
    } finally { if (currentKey.current === key) setBusy(false); }
  }
  async function run(proposal: AnalyticalProposal, approve = false) {
    if (!projectId || !conversationId || launch.current?.key === key || busy || proposal.conversation_id !== conversationId ||
      proposal.status !== (approve ? 'pending' : 'approved') || proposal.run_status) return;
    const attempt = { key };
    launch.current = attempt;
    setRunningId(proposal.id);
    setError('');
    try {
      const finished = await invoke<AnalyticalProposal>(approve ? 'approve_and_run_conversation_proposal_v1' : 'run_conversation_proposal_v1', {
        projectId, id: conversationId, turnId: proposal.turn_id, proposalId: proposal.id, binding: proposal.binding,
      });
      if (currentKey.current === key && launch.current === attempt) {
        reads.current += 1;
        setItems(previous => previous.map(item => item.id === finished.id ? finished : item));
        if (loaded?.revision !== currentRevision.current) refresh();
      }
    } catch (cause) {
      let message = conversationError(cause);
      try {
        const refreshed = await invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId });
        if (currentKey.current === key && launch.current === attempt) {
          reads.current += 1;
          setItems(refreshed);
          if (refreshed.some(item => item.id === proposal.id && ['failed', 'cancelled', 'interrupted'].includes(item.run_status ?? ''))) message = '';
        }
      } catch { /* Show the command error when saved state is unavailable. */ }
      if (currentKey.current === key && launch.current === attempt) setError(message);
    } finally {
      if (launch.current === attempt) {
        launch.current = null;
        if (currentKey.current === key) setRunningId(null);
      }
    }
  }
  async function cancel(proposal: AnalyticalProposal) {
    if (!projectId || !conversationId || cancellingId || proposal.conversation_id !== conversationId) return;
    const key = `${projectId}/${conversationId}`;
    setCancellingId(proposal.id);
    try {
      const changed = await invoke<AnalyticalProposal>('cancel_conversation_proposal_v1', {
        projectId, id: conversationId, turnId: proposal.turn_id, proposalId: proposal.id,
      });
      if (currentKey.current === key) {
        reads.current += 1;
        setItems(previous => previous.map(item => item.id === changed.id ? changed : item));
        if (loaded?.revision !== currentRevision.current) refresh();
      }
    } catch (cause) {
      if (currentKey.current === key) setError(conversationError(cause));
    } finally { if (currentKey.current === key) setCancellingId(null); }
  }
  function refresh() {
    if (!projectId || !conversationId) return;
    const before = reads.current;
    const requested = currentRevision.current;
    void invoke<AnalyticalProposal[]>('list_conversation_proposals_v1', { projectId, id: conversationId })
      .then(value => {
        if (currentKey.current === key && reads.current === before && currentRevision.current === requested) {
          setItems(value);
          setLoaded({ key, revision: requested });
        }
      },
        cause => { if (currentKey.current === key) setError(conversationError(cause)); });
  }
  const visible = !!projectId && !!conversationId && loaded?.key === key;
  const ready = visible && loaded.revision === revision;
  return { items: visible ? items : [], ready, error, busy, runningId, cancellingId, decide, run,
    approveAndRun: (proposal: AnalyticalProposal) => run(proposal, true), cancel, refresh };
}
