import { useEffect, useState } from 'react';
import { ArrowUpRight, ChartNoAxesColumn, ChevronDown, Circle, CircleAlert, CircleCheck, CircleDot, Ellipsis, Plus } from 'lucide-react';
import type { PlanEntry, useInvestigationPlans } from './InvestigationPlan';
import { ProposalRequestDetails, type useChatProposals } from './ChatProposal';
import type { useChatContext } from './chatContext';
import { Button, IconButton } from './components/ui/button';
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from './components/ui/accordion';
import { Select, SelectContent, SelectItem, SelectRoot, SelectTrigger } from './components/ui/select';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Progress, ProgressLabel } from './components/ui/progress';
import { Spinner } from './components/ui/spinner';
import { MentionText } from './chatMentions';

type PlanToolProps = {
  plans: ReturnType<typeof useInvestigationPlans>;
  proposals: ReturnType<typeof useChatProposals>;
  context: ReturnType<typeof useChatContext>;
  datasets: { id: string; name: string }[];
  onProposal: (investigationId: string, stepId: string, revisionId: string, proposalId: string) => void;
  onSynthesis: (investigationId: string, synthesisId: string) => void;
  onAction: (action: Omit<PlanToolAction, 'serial'>) => void;
  onSelectResult: (executionId: string) => void;
  onUseResultsOnly: () => void;
  blocked?: boolean;
};

export type PlanToolAction = { serial: number; investigationId: string; revisionId?: string; kind: 'plan' | 'step_proposal' | 'progress' | 'synthesis'; stepId?: string; title?: string };

// These labels are for scanning. The original title is kept in details and in the operation request.
function stepLabel(title: string) {
  const summary = title.split(/\r?\n|;|[.!?]\s/)[0]
    .replace(/\s+(?:using|with|grouped by|sorted by)\s+.*(?:`|\b\w+_\w+\b).*$/iu, '')
    .replace(/`([^`]+)`/g, '$1').replace(/(?<=\p{L})_(?=\p{L})/gu, ' ').trim();
  const words = summary.split(/\s+/);
  return words.length > 8 ? `${words.slice(0, 8).join(' ')}…` : summary || title;
}

export function PlanTool({ plans, proposals, context, datasets, onProposal, onSynthesis, onAction, onSelectResult, onUseResultsOnly, blocked = false }: PlanToolProps) {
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
        <PlanDetails key={entry.state.investigation_id} entry={entry} plans={plans} proposals={proposals} context={context}
          busy={plans.busy || blocked} datasets={datasets} onProposal={onProposal} onSynthesis={onSynthesis} onAction={onAction}
          onSelectResult={onSelectResult} onUseResultsOnly={onUseResultsOnly}/>
      </>}
  </section>;
}

function PlanDetails({ entry, plans, proposals, context, busy, datasets, onProposal, onSynthesis, onAction, onSelectResult, onUseResultsOnly }: {
  entry: PlanEntry; busy: boolean;
} & Omit<PlanToolProps, 'blocked'>) {
  const { state, header, investigation } = entry;
  const [versionId, setVersionId] = useState<string>();
  const current = state.revisions.at(-1);
  const proposed = [...state.drafts].reverse().find(item => item.status === 'proposed');
  const revision = state.revisions.find(item => item.id === versionId) ?? (proposed ? undefined : current);
  const draft = revision ? undefined : proposed;
  const version = revision ?? draft;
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
  const canPlanRequest = editable && !busy && !historical && !draft && state.model_requests_used < state.model_requests_limit;
  const canRequest = canPlanRequest && !state.objective_stale;
  const hasSelectedResult = !!context.value?.selected.some(item => item.selection.kind === 'analytical_result');
  const hasOtherContext = !!context.value?.selected.some(item => item.selection.kind !== 'analytical_result');
  const next = editable && !draft && !historical ? steps.find(step =>
    ['authorized', 'running', 'cancel_requested'].includes(step.status)) ?? steps.find(step =>
    ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) &&
    step.dependencies.every(id => statuses.get(id) === 'succeeded')) : undefined;
  const [openStep, setOpenStep] = useState<string>();
  useEffect(() => { if (next?.id) setOpenStep(next.id); }, [next?.id]);
  const selectedLabel = draft ? 'Proposed draft' : `Revision ${revision?.version ?? '—'}`;
  const choices = [...(proposed ? [{ value: proposed.id, label: 'Proposed draft' }] : []),
    ...[...state.revisions].reverse().map(item => ({ value: item.id, label: `Revision ${item.version}` }))];
  const canSuggestPlan = canPlanRequest && state.revisions.length < state.revisions_limit;
  const canEvaluate = done > 0 && canRequest;
  const resultsOnly = editable && !historical && hasSelectedResult && hasOtherContext;
  const suggestPlan = () => onAction({ investigationId: state.investigation_id, revisionId: current?.id, kind: 'plan' });
  const requestLimit = remaining(state.model_requests_limit, state.model_requests_used);

  return <>
    <div>
      <h2 className="investigation-plan-objective"><MentionText text={state.objective}/></h2>
      {!header.active && plans.entries.length === 1 && <p className="plan-tool-progress-label">History</p>}
      {state.objective_stale && <p role="status">The objective changed after this plan was accepted.</p>}
    </div>
    {plans.error?.investigationId === state.investigation_id && <p className="inline-error" role="alert">{plans.error.message}</p>}
    {proposals.error && <p className="inline-error" role="alert">{proposals.error}</p>}
    {context.error && <p className="inline-error" role="alert">{context.error}</p>}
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
    {version && !draft && (canSuggestPlan || canEvaluate || resultsOnly) && <DropdownMenu>
      <DropdownMenuTrigger render={<Button type="button" variant="icon" aria-label="Plan tool actions" title="Plan actions"/>}><Ellipsis aria-hidden="true"/></DropdownMenuTrigger>
      <DropdownMenuContent className="plan-tool-action-menu">
        {canSuggestPlan && <DropdownMenuItem onClick={suggestPlan}>Suggest plan</DropdownMenuItem>}
        {canEvaluate && <>
          <DropdownMenuItem disabled={!hasSelectedResult} onClick={() => onAction({ investigationId: state.investigation_id,
            revisionId: current?.id, kind: 'progress' })}>Evaluate progress</DropdownMenuItem>
          <DropdownMenuItem disabled={!hasSelectedResult || hasOtherContext} onClick={() => onAction({ investigationId: state.investigation_id,
            revisionId: revision?.id, kind: 'synthesis' })}>Request synthesis</DropdownMenuItem>
        </>}
        {resultsOnly && <DropdownMenuItem disabled={busy} onClick={onUseResultsOnly}>Keep only selected results</DropdownMenuItem>}
      </DropdownMenuContent>
    </DropdownMenu>}
    </div>}
    {draft && editable && <div className="plan-tool-draft-actions" aria-label="Review proposed plan">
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
          {steps.map((step, index) => {
            const dependencies = steps.filter(prior => step.dependencies.includes(prior.id));
            const related = revision ? proposals.items.filter(item => item.investigation_id === state.investigation_id &&
              item.plan_revision_id === revision.id && item.planned_step_id === step.id) : [];
            const activeProposal = related.some(item => item.status === 'pending' ||
              item.status === 'approved' && (!item.run_status || ['claimed', 'running', 'cancel_requested', 'succeeded'].includes(item.run_status)));
            const canRun = editable && !historical && !draft && !busy && !proposals.busy;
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
                {next?.id === step.id && canRequest && !activeProposal &&
                  ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) && <Button variant="secondary" size="small"
                    className="plan-tool-primary" onClick={() => onAction({ investigationId: state.investigation_id, revisionId: version.id,
                      kind: 'step_proposal', stepId: step.id, title: step.title })}><CircleDot aria-hidden="true"/>Suggest operation</Button>}
                {related.map(proposal => {
                  const selected = !!proposal.execution_id && context.value?.selected.some(item =>
                    item.selection.kind === 'analytical_result' && item.selection.id === proposal.execution_id);
                  return <div key={proposal.id} className="plan-tool-proposal" data-proposal-id={proposal.id}>
                    {proposal.status === 'pending' && (!historical && editable
                      ? <Button variant="ghost" size="small" className="plan-tool-ghost" onClick={() => onProposal(state.investigation_id, step.id, version.id, proposal.id)}>
                          <Spinner aria-hidden="true"/> Review approval <ArrowUpRight aria-hidden="true"/>
                        </Button>
                      : <span className="plan-tool-progress-label">Awaiting approval</span>)}
                    {proposal.status === 'approved' && !proposal.run_status && canRun &&
                      <Button variant="secondary" size="small" className="plan-tool-primary" disabled={!!proposals.runningId}
                        onClick={() => void proposals.run(proposal)}><CircleCheck aria-hidden="true"/>Run analysis</Button>}
                    {(['claimed', 'running', 'cancel_requested'].includes(proposal.run_status ?? '') || proposals.runningId === proposal.id) &&
                      <span className="plan-tool-progress-label" role="status">{proposal.run_status === 'cancel_requested' ? 'Stopping analysis…' : 'Running analysis…'}</span>}
                    {proposal.run_error && <p className="inline-error" role="alert">{proposal.run_error}</p>}
                    {['claimed', 'running'].includes(proposal.run_status ?? '') && canRun &&
                      <Button variant="ghost" size="small" disabled={proposals.cancellingId === proposal.id}
                        onClick={() => void proposals.cancel(proposal)}>Stop analysis</Button>}
                    {proposal.run_status === 'succeeded' && proposal.execution_id && <div className="plan-tool-actions">
                      <Button variant="ghost" size="small" className="plan-tool-result" onClick={() => onProposal(state.investigation_id, step.id, version.id, proposal.id)}>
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
                <Collapsible key={`${version.id}/${index}`} className="plan-tool-step-details">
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
    {!!state.recommendations?.length && <div className="inspector-group" aria-label="Investigation recommendations">
      <span className="group-label">RECOMMENDATIONS</span>
      {[...state.recommendations].reverse().map(item => {
        const ownerRevision = state.revisions.find(candidate => candidate.id === item.revision_id);
        const target = ownerRevision?.steps.find(step => step.step_id === item.target_step_id);
        const actionable = editable && !busy && !historical && !draft &&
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
    </div>}    {!!state.syntheses?.length && <div className="inspector-group">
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
    </div>}
    <p className="plan-tool-limits" title={`${remaining(state.steps_limit, state.steps_used)} steps and ${remaining(state.revisions_limit, state.revisions.length)} revisions remaining`}>
      {requestLimit} model {requestLimit === 1 ? 'request' : 'requests'} remaining
      <span className="sr-only">. {remaining(state.steps_limit, state.steps_used)} steps and {remaining(state.revisions_limit, state.revisions.length)} revisions remaining.</span>
    </p>
  </>;
}
