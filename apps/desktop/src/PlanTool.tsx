import { useEffect, useState } from 'react';
import { ArrowUpRight, ChartNoAxesColumn, ChevronDown, Circle, CircleAlert, CircleCheck, CircleDot, Ellipsis, Plus } from 'lucide-react';
import { CompleteInvestigation, type PlanEntry, type useInvestigationPlans } from './InvestigationPlan';
import { ProposalRequestDetails, type useChatProposals } from './ChatProposal';
import type { useChatContext, usePersistentChatContext } from './chatContext';
import { Button, IconButton } from './components/ui/button';
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from './components/ui/accordion';
import { Select, SelectContent, SelectItem, SelectRoot, SelectTrigger } from './components/ui/select';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Progress, ProgressLabel } from './components/ui/progress';
import { Spinner } from './components/ui/spinner';
import { Item, ItemActions, ItemContent } from './components/ui/item';
import { TraceLine, TraceTitle } from './components/ui/trace';
import { MentionText } from './chatMentions';

type PlanToolProps = {
  plans: ReturnType<typeof useInvestigationPlans>;
  proposals: ReturnType<typeof useChatProposals>;
  context: ReturnType<typeof useChatContext>;
  persistent: ReturnType<typeof usePersistentChatContext>;
  datasets: { id: string; name: string }[];
  onProposal: (investigationId: string, stepId: string, revisionId: string, proposalId: string) => void;
  onSynthesis: (investigationId: string, synthesisId: string) => void;
  onAction: (action: Omit<PlanToolAction, 'serial'>) => void;
  onSelectResult: (executionId: string) => void;
  request?: PlanToolRequest;
  onStopRequest: () => void;
  blocked?: boolean;
};

export type PlanToolAction = { serial: number; investigationId: string; revisionId?: string; kind: 'plan' | 'step_proposal' | 'progress' | 'synthesis'; stepId?: string; title?: string };
export type PlanRequestState = { text: string; error?: boolean; stoppable?: boolean };
export type PlanToolRequest = PlanToolAction & PlanRequestState;

export function planRequestLabel(kind: PlanToolAction['kind']) {
  return { plan: 'Requesting plan…', step_proposal: 'Requesting operation…', progress: 'Evaluating progress…', synthesis: 'Requesting synthesis…' }[kind];
}
// These labels are for scanning. The original title is kept in details and in the operation request.
function stepLabel(title: string) {
  const summary = title.split(/\r?\n|;|[.!?]\s/)[0]
    .replace(/\s+(?:using|with|grouped by|sorted by)\s+.*(?:`|\b\w+_\w+\b).*$/iu, '')
    .replace(/`([^`]+)`/g, '$1').replace(/(?<=\p{L})_(?=\p{L})/gu, ' ').trim();
  const words = summary.split(/\s+/);
  return words.length > 8 ? `${words.slice(0, 8).join(' ')}…` : summary || title;
}

export function PlanTool({ plans, proposals, context, persistent, datasets, onProposal, onSynthesis, onAction, onSelectResult, request, onStopRequest, blocked = false }: PlanToolProps) {
  const [selectedId, setSelectedId] = useState<string>();
  const entry = plans.entries.find(item => item.state.investigation_id === selectedId)
    ?? plans.activeEntry ?? plans.entries.at(-1);
  return <section className="audit-sidebar-content plan-tool" data-slot="plan-tool" aria-label="Investigation plan">
    {!plans.ready && plans.error ? <>
      <p role="alert">{plans.error.message}</p>
      <Button size="small" onClick={plans.refresh}>Retry</Button>
    </> : !plans.ready ? <p role="status">Loading investigations…</p>
      : !entry ? <p>Choose Investigate in Chat to start a plan in this conversation.</p>
      : <>
        {plans.entries.length > 1 && <Select aria-label="Investigation" className="plan-tool-history-select w-full"
          value={entry.state.investigation_id} onChange={event => setSelectedId(event.target.value)}>
          {[...plans.entries].reverse().map(({ header }) => <option key={header.investigation_id} value={header.investigation_id}
            title={`${header.title} · ${new Date(header.created_at).toLocaleString()}`}>
            {header.active ? 'Current investigation' : `History · ${header.title}`}
          </option>)}
        </Select>}
        <PlanDetails key={entry.state.investigation_id} entry={entry} plans={plans} proposals={proposals} context={context} persistent={persistent}
          busy={plans.busy || blocked} datasets={datasets} onProposal={onProposal} onSynthesis={onSynthesis} onAction={onAction}
          onSelectResult={onSelectResult} request={request?.investigationId === entry.state.investigation_id ? request : undefined}
          onStopRequest={onStopRequest}/>
      </>}
  </section>;
}

function PlanDetails({ entry, plans, proposals, context, persistent, busy, datasets, onProposal, onSynthesis, onAction, onSelectResult, request, onStopRequest }: {
  entry: PlanEntry; busy: boolean;
} & Omit<PlanToolProps, 'blocked'>) {
  const { state, header, investigation } = entry;
  const [versionId, setVersionId] = useState<string>();
  const current = state.revisions.at(-1);
  const proposed = [...state.drafts].reverse().find(item => item.status === 'proposed');
  const revision = state.revisions.find(item => item.id === versionId) ?? (proposed ? undefined : current);
  const draft = revision ? undefined : proposed;
  const version = revision ?? draft;
  const pendingRecommendation = state.recommendations?.find(item => item.revision_id === current?.id && item.status === 'pending');
  const draftNeedsDecision = !!draft && pendingRecommendation?.draft_id === draft.id;
  const historical = !header.active || !!revision && revision.id !== current?.id;
  const statuses = new Map(investigation?.plan_steps.map(step => [step.id, step.status]));
  const steps = revision ? revision.steps.map(step => ({
    id: step.step_id, title: step.title, outcome: step.intended_outcome, dependencies: step.depends_on_step_ids,
    status: historical ? 'saved' : statuses.get(step.step_id) ?? 'unavailable',
  })) : (draft?.input.steps ?? []).map(step => ({
    id: step.key, title: step.title, outcome: step.intended_outcome, dependencies: step.depends_on, status: 'proposed',
  }));
  const done = steps.filter(step => step.status === 'succeeded').length;
  const remaining = (limit: number, used: number) => Math.max(0, limit - used);
  const editable = header.active && !['archived', 'completed'].includes(state.investigation_status);
  const canPlanRequest = editable && !busy && !historical && !draft && !pendingRecommendation && context.ready &&
    persistent.ready && !persistent.busy && state.model_requests_used < state.model_requests_limit;
  const canRequest = canPlanRequest && !state.objective_stale;
  const selections = [...(context.value?.selected ?? []), ...(persistent.value?.selected.filter(item => item.current_status === 'current') ?? [])]
    .map(item => item.selection);
  const savedResults = proposals.items.filter(item => item.investigation_id === state.investigation_id &&
    !!item.planned_step_id && current?.steps.some(step => step.step_id === item.planned_step_id) &&
    statuses.get(item.planned_step_id) === 'succeeded' && item.run_status === 'succeeded' && !!item.execution_id);
  const hasSelectedResult = selections.some(item => item.kind === 'analytical_result' &&
    savedResults.some(result => item.id === result.execution_id || item.id === result.result_id));
  const next = editable && !draft && !historical ? steps.find(step =>
    ['authorized', 'running', 'cancel_requested'].includes(step.status)) ?? steps.find(step =>
    ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) &&
    step.dependencies.every(id => statuses.get(id) === 'succeeded')) : undefined;
  const [openStep, setOpenStep] = useState<string | undefined>(next?.id);
  useEffect(() => {
    if (next?.id) setOpenStep(next.id);
  }, [next?.id]);
  const selectedLabel = draft ? 'Proposed draft' : `Revision ${revision?.version ?? '—'}`;
  const choices = [...(proposed ? [{ value: proposed.id, label: 'Proposed draft' }] : []),
    ...[...state.revisions].reverse().map(item => ({ value: item.id, label: `Revision ${item.version}` }))];
  const canSuggestPlan = canPlanRequest && state.revisions.length < state.revisions_limit;
  const canEvaluate = done > 0 && canRequest && proposals.ready;
  const nextResult = savedResults.at(-1)?.execution_id;
  const reviewedSynthesis = state.syntheses?.filter(item => item.revision_id === current?.id &&
    item.complete && item.sufficient && item.status === 'draft').at(-1);
  const evidenceAction = (kind: 'progress' | 'synthesis') => onAction({ investigationId: state.investigation_id, revisionId: current?.id, kind });
  const suggestPlan = () => onAction({ investigationId: state.investigation_id, revisionId: current?.id, kind: 'plan' });
  const requestLimit = remaining(state.model_requests_limit, state.model_requests_used);
  const requestFeedback = request && !historical ? <div className="plan-tool-actions" data-slot="plan-request-status">
    <span className={request.error ? 'inline-error' : 'plan-tool-progress-label'} role={request.error ? 'alert' : 'status'}>
      {request.text}
    </span>
    {request.stoppable && <Button variant="ghost" size="small" onClick={onStopRequest}>Stop request</Button>}
  </div> : null;

  return <>
    <div>
      <h2 className="investigation-plan-objective"><MentionText text={state.objective}/></h2>
      {!header.active && plans.entries.length === 1 && <p className="plan-tool-progress-label">History</p>}
      {state.objective_stale && <p role="status">The objective changed after this plan was accepted.</p>}
    </div>
    {plans.error?.investigationId === state.investigation_id && <p className="inline-error" role="alert">{plans.error.message}</p>}
    {proposals.error && <p className="inline-error" role="alert">{proposals.error}</p>}
    {context.error && <p className="inline-error" role="alert">{context.error}</p>}
    {(!request?.stepId || request.stepId !== openStep || !steps.some(step => step.id === openStep)) && requestFeedback}
    {(choices.length > 0 || editable && !!version) && <div className="plan-tool-toolbar">
    {choices.length > 0 && <SelectRoot items={choices} value={version?.id ?? null}
      onValueChange={value => { if (value) setVersionId(value === (proposed ?? current)?.id ? undefined : value); }}>
      <SelectTrigger aria-label="Plan revision" size="small" className="plan-tool-revision-select">{selectedLabel}</SelectTrigger>
      <SelectContent>
        {proposed && <SelectItem value={proposed.id}>Proposed draft</SelectItem>}
        {[...state.revisions].reverse().map(item => <SelectItem key={item.id} value={item.id}>
          Revision {item.version}{item.id === current?.id ? ' · Current' : ''}
        </SelectItem>)}
      </SelectContent>
    </SelectRoot>}
    {version && !draft && (canSuggestPlan || canEvaluate) && <DropdownMenu>
      <DropdownMenuTrigger render={<Button type="button" variant="icon" aria-label="Plan tool actions" title="Plan actions"/>}><Ellipsis aria-hidden="true"/></DropdownMenuTrigger>
      <DropdownMenuContent className="plan-tool-action-menu">
        {canSuggestPlan && <DropdownMenuItem onClick={suggestPlan}>Suggest plan</DropdownMenuItem>}
        {canEvaluate && <>
          <DropdownMenuItem disabled={!hasSelectedResult} onClick={() => evidenceAction('progress')}>Evaluate progress</DropdownMenuItem>
          <DropdownMenuItem disabled={!hasSelectedResult} onClick={() => evidenceAction('synthesis')}>Request synthesis</DropdownMenuItem>
        </>}
      </DropdownMenuContent>
    </DropdownMenu>}
    </div>}
    {draft && editable && !draftNeedsDecision && <div className="plan-tool-draft-actions" aria-label="Review proposed plan">
      <p className="inspector-hint">{draft.input.reason}</p>
      <div className="plan-tool-actions">
        <Button variant="ghost" size="small" disabled={busy} onClick={() => void plans.mutate(state.investigation_id,
          'decide_investigation_plan_v2', { draftId: draft.id, accept: false })}>Reject draft</Button>
        <Button variant="secondary" size="small" disabled={busy} onClick={() => void plans.mutate(state.investigation_id,
          'decide_investigation_plan_v2', { draftId: draft.id, accept: true })}>Accept plan</Button>
      </div>
    </div>}
    {!version ? <>
      {canSuggestPlan ? <Button size="small" className="plan-tool-primary" onClick={suggestPlan}>Suggest plan</Button>
        : <p className="plan-tool-progress-label">No accepted plan.</p>}
    </>
      : <>
        {draft || historical || !steps.length ? <p className="plan-tool-progress-label">{steps.length} steps</p>
          : <Progress max={steps.length} value={done} aria-valuetext={`${done} of ${steps.length} completed`}>
            <ProgressLabel className="plan-tool-progress-label">{done} of {steps.length} completed</ProgressLabel>
          </Progress>}
        <Accordion className="plan-tool-steps" value={openStep ? [openStep] : []}
          onValueChange={value => setOpenStep(value[0])}>
          {steps.map(step => {
            const dependencies = steps.filter(prior => step.dependencies.includes(prior.id));
            const related = revision ? proposals.items.filter(item => item.investigation_id === state.investigation_id &&
              item.planned_step_id === step.id && (item.plan_revision_id === revision.id ||
                !historical && step.status === 'succeeded' && item.run_status === 'succeeded')) : [];
            const activeProposal = related.some(item => item.status === 'pending' ||
              item.status === 'approved' && (!item.run_status || ['claimed', 'running', 'cancel_requested', 'succeeded'].includes(item.run_status)));
            const canRun = editable && !historical && !draft && !busy && !proposals.busy && !state.objective_stale;
            const label = stepLabel(step.title);
            const failed = ['failed', 'cancelled', 'interrupted'].includes(step.status);
            const working = ['running', 'cancel_requested'].includes(step.status);
            const Icon = step.status === 'succeeded' ? CircleCheck : failed ? CircleAlert : next?.id === step.id ? CircleDot : Circle;
            return <AccordionItem key={step.id} value={step.id} className="plan-tool-step"
              data-step-id={step.id} data-status={step.status} data-current={next?.id === step.id ? 'true' : undefined}>
              <AccordionTrigger>
                <span className="plan-tool-step-heading">
                  <span className="plan-tool-step-icon" aria-hidden="true">{working ? <Spinner aria-hidden="true"/> : <Icon/>}</span>
                  <span className="plan-tool-step-title">{label}</span>
                  <span className="sr-only">{step.status === 'succeeded' ? 'Completed' : step.status.replaceAll('_', ' ')}</span>
                </span>
              </AccordionTrigger>
              <AccordionContent>
                {request?.stepId === step.id && requestFeedback}
                {next?.id === step.id && canRequest && proposals.ready && !activeProposal &&
                  ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) && <Button variant="secondary" size="small"
                    className="plan-tool-primary" onClick={() => onAction({ investigationId: state.investigation_id, revisionId: version.id,
                      kind: 'step_proposal', stepId: step.id, title: step.title })}><CircleDot aria-hidden="true"/>Suggest operation</Button>}
                {related.map(proposal => {
                  const selected = !!proposal.execution_id && selections.some(item =>
                    item.kind === 'analytical_result' && (item.id === proposal.execution_id || item.id === proposal.result_id));
                  const recommendation = state.recommendations?.find(item => item.proposal_id === proposal.id);
                  const reviewable = canRun && (!recommendation || recommendation.status === 'accepted');
                  return <div key={proposal.id} className="plan-tool-proposal" data-proposal-id={proposal.id}>
                    {proposal.status === 'pending' && <>
                      <span className="plan-tool-progress-label">{recommendation?.status === 'pending' ? 'Review recommendation first' : 'Awaiting approval'}</span>
                      {!historical && editable && <>
                        <Item size="xs" variant="muted"><ItemContent className="min-w-0">
                          <p className="plan-tool-proposal-title">{proposal.request.kind === 'rows' ? 'View rows' : 'Grouped summary'}</p>
                          <p className="plan-tool-step-outcome">{datasets.find(dataset => dataset.id === proposal.dataset_id)?.name ?? proposal.dataset_id}</p>
                          {!!proposal.request.group_by.length && <p className="plan-tool-step-outcome">
                            Group by {proposal.request.group_by.map(column => column.replaceAll('_', ' ')).join(', ')}
                          </p>}
                          {proposal.request.aggregations.map(aggregation => <p key={aggregation.alias} className="plan-tool-step-outcome">
                            {aggregation.op.replaceAll('_', ' ')} {aggregation.column?.replaceAll('_', ' ') ?? 'rows'}
                          </p>)}
                        </ItemContent></Item>
                        <ItemActions className="plan-tool-actions">
                          <Button variant="ghost" size="small" disabled={!reviewable} onClick={() => void proposals.decide(proposal, false)}>Reject</Button>
                          <Button variant="secondary" size="small" disabled={!reviewable} onClick={() => void proposals.decide(proposal, true)}>Approve operation</Button>
                        </ItemActions>
                      </>}
                    </>}
                    {proposal.status === 'approved' && !proposal.run_status && !historical && !proposals.runningId &&
                      <span className="plan-tool-progress-label" role="status">Approved</span>}
                    {proposal.status === 'approved' && !proposal.run_status && canRun &&
                      <Button variant="secondary" size="small" className="plan-tool-primary" disabled={!!proposals.runningId}
                        onClick={() => void proposals.run(proposal)}><CircleCheck aria-hidden="true"/>Run analysis</Button>}
                    {(['claimed', 'running', 'cancel_requested'].includes(proposal.run_status ?? '') || proposals.runningId === proposal.id) &&
                      <TraceLine className="plan-tool-progress-label" role="status" status="running">
                        <TraceTitle>{proposal.run_status === 'cancel_requested' || proposals.cancellingId === proposal.id ? 'Stopping analysis…' : proposal.run_status ? 'Running analysis…' : 'Starting analysis…'}</TraceTitle>
                      </TraceLine>}
                    {proposal.run_error && <p className="inline-error" role="alert">{proposal.run_error}</p>}
                    {!proposal.run_error && ['cancelled', 'interrupted', 'failed'].includes(proposal.run_status ?? '') &&
                      <p className="plan-tool-progress-label" role="status">Analysis {proposal.run_status}</p>}
                    {['claimed', 'running'].includes(proposal.run_status ?? '') && editable && !historical &&
                      <Button variant="ghost" size="small" disabled={proposals.cancellingId === proposal.id}
                        onClick={() => void proposals.cancel(proposal)}>Stop analysis</Button>}
                    {proposal.run_status === 'succeeded' && proposal.execution_id && <div className="plan-tool-actions">
                      <Button variant="ghost" size="small" className="plan-tool-result" onClick={() => onProposal(state.investigation_id, step.id, proposal.plan_revision_id!, proposal.id)}>
                        <ChartNoAxesColumn aria-hidden="true"/>View Result<ArrowUpRight aria-hidden="true"/>
                      </Button>
                      {editable && !historical && !draft && !selected &&
                        <IconButton label="Add result to context" disabled={busy || !context.ready ||
                          (context.value?.selected.length ?? 0) >= (context.value?.limit ?? 0)}
                          onClick={() => onSelectResult(proposal.execution_id!)}><Plus aria-hidden="true"/></IconButton>}
                      {selected && <span className="plan-tool-context-mark" title="Added to context" aria-label="Added to context"><CircleCheck aria-hidden="true"/></span>}
                    </div>}
                  </div>;
                })}
                <Collapsible key={`${version.id}/${step.id}`} className="plan-tool-step-details">
                  <CollapsibleTrigger render={<Button variant="ghost" size="xs" className="plan-tool-ghost"/>}>Step details <ChevronDown aria-hidden="true"/></CollapsibleTrigger>
                  <CollapsibleContent>
                    {label !== step.title && <p className="plan-tool-step-outcome"><strong>{step.title}</strong></p>}
                    <p className="plan-tool-step-outcome">{step.outcome}</p>
                    {!!dependencies.length && <p className="plan-tool-step-dependency">After {dependencies.map(prior => prior.title).join(', ')}</p>}
                    {related.map(proposal => <ProposalRequestDetails key={proposal.id} proposal={proposal}
                      datasetName={datasets.find(dataset => dataset.id === proposal.dataset_id)?.name ?? proposal.dataset_id}/>) }
                  </CollapsibleContent>
                </Collapsible>
              </AccordionContent>
            </AccordionItem>;
          })}
        </Accordion>
      </>}
    {!next && !draft && !historical && editable && !reviewedSynthesis && !pendingRecommendation && done > 0 && <>
      {canEvaluate && hasSelectedResult && <Button variant="secondary" size="small" className="plan-tool-primary"
        onClick={() => evidenceAction('synthesis')}>Request synthesis</Button>}
      {canEvaluate && !hasSelectedResult && nextResult && <Button variant="secondary" size="small" className="plan-tool-primary"
        disabled={(context.value?.selected.length ?? 0) >= (context.value?.limit ?? 0)}
        onClick={() => onSelectResult(nextResult)}>Add result to context</Button>}
    </>}
    {!!state.recommendations?.length && <div className="inspector-group" aria-label="Investigation recommendations">
      <span className="group-label">RECOMMENDATIONS</span>
      {[...state.recommendations].reverse().map(item => {
        const ownerRevision = state.revisions.find(candidate => candidate.id === item.revision_id);
        const target = ownerRevision?.steps.find(step => step.step_id === item.target_step_id);
        const actionable = editable && !busy && !historical && (!draft || item.draft_id === draft.id) &&
          item.revision_id === current?.id && item.status === 'pending';
        return <div key={item.id} className="plan-tool-recommendation" data-recommendation-id={item.id}>
          <p className="plan-tool-proposal-title">{item.kind === 'continue' ? 'Continue' : item.kind === 'revise' ? 'Revise' : 'Conclude'} · {item.status}</p>
          <p className="inspector-hint">Revision {ownerRevision?.version ?? 'saved'}{target ? ` · ${target.title}` : ''}</p>
          <p className="plan-tool-step-outcome">{item.rationale}</p>
          {actionable && <div className="plan-tool-actions">
            <Button variant="ghost" size="small" onClick={() => void plans.mutate(state.investigation_id,
              'decide_investigation_recommendation_v2', { recommendationId: item.id, accept: false }).then(saved => { if (saved) proposals.refresh(); })}>Reject</Button>
            <Button variant="secondary" size="small" onClick={() => void plans.mutate(state.investigation_id,
              'decide_investigation_recommendation_v2', { recommendationId: item.id, accept: true }).then(saved => { if (saved) proposals.refresh(); })}>Accept recommendation</Button>
          </div>}
          {target && <Button variant="ghost" size="small" onClick={() => { setVersionId(ownerRevision?.id); setOpenStep(target.step_id); }}>Review step</Button>}
        </div>;
      })}
    </div>}
    {!!state.syntheses?.length && <div className="inspector-group">
      <span className="group-label">SYNTHESIS</span>
      {[...state.syntheses].reverse().map((item, index, items) => {
        const version = state.revisions.find(revision => revision.id === item.revision_id)?.version;
        const status = item.status !== 'draft' ? item.status : !item.complete ? 'Incomplete investigation' : !item.sufficient ? 'Insufficient evidence' : 'draft';
        return <Button key={item.id} variant="ghost" size="small" data-synthesis-id={item.id}
          className="min-h-[var(--control-height-small)] h-auto w-full min-w-0 justify-start px-0 text-left whitespace-normal"
          onClick={() => onSynthesis(state.investigation_id, item.id)}>
          Show synthesis{items.length > 1 ? ` ${items.length - index}` : ''} · v{version} · {status}
        </Button>;
      })}
      {editable && !historical && !draft && !state.objective_stale && reviewedSynthesis &&
        <CompleteInvestigation busy={busy || !!proposals.runningId} onComplete={async () => {
          if (await plans.mutate(state.investigation_id, 'complete_investigation_synthesis_v2',
            { synthesisId: reviewedSynthesis.id })) proposals.refresh();
        }}/>}
    </div>}
    <p className="plan-tool-limits" title={`${remaining(state.steps_limit, state.steps_used)} steps and ${remaining(state.revisions_limit, state.revisions.length)} revisions remaining`}>
      {requestLimit} model {requestLimit === 1 ? 'request' : 'requests'} remaining
      <span className="sr-only">. {remaining(state.steps_limit, state.steps_used)} steps and {remaining(state.revisions_limit, state.revisions.length)} revisions remaining.</span>
    </p>
  </>;
}
