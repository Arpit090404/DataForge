import { useEffect, useState } from 'react';
import { Circle, CircleCheck, CircleDot } from 'lucide-react';
import type { PlanEntry, useInvestigationPlans } from './InvestigationPlan';
import type { useChatProposals } from './ChatProposal';
import type { useChatContext } from './chatContext';
import { Button } from './components/ui/button';
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from './components/ui/accordion';
import { Select, SelectContent, SelectItem, SelectRoot, SelectTrigger } from './components/ui/select';
import { Trace, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';
import { Spinner } from './components/ui/spinner';
import { MentionText } from './chatMentions';

type PlanToolProps = {
  plans: ReturnType<typeof useInvestigationPlans>;
  proposals: ReturnType<typeof useChatProposals>;
  context: ReturnType<typeof useChatContext>;
  onStep: (investigationId: string, stepId: string, revisionId: string) => void;
  onProposal: (investigationId: string, stepId: string, revisionId: string, proposalId: string) => void;
  onSynthesis: (investigationId: string, synthesisId: string) => void;
  onAction: (action: Omit<PlanToolAction, 'serial'>) => void;
  onSelectResult: (executionId: string) => void;
  onUseResultsOnly: () => void;
  blocked?: boolean;
};

export type PlanToolAction = { serial: number; investigationId: string; revisionId?: string; kind: 'plan' | 'step_proposal' | 'progress' | 'synthesis'; stepId?: string; title?: string };

export function PlanTool({ plans, proposals, context, onStep, onProposal, onSynthesis, onAction, onSelectResult, onUseResultsOnly, blocked = false }: PlanToolProps) {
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
        {plans.entries.length > 1 && <Select aria-label="Investigation" className="w-full"
          value={entry.state.investigation_id} onChange={event => setSelectedId(event.target.value)}>
          {[...plans.entries].reverse().map(({ header }) => <option key={header.investigation_id} value={header.investigation_id}>
            {header.active ? 'Active' : 'History'} · {header.title} · {new Date(header.created_at).toLocaleString()}
          </option>)}
        </Select>}
        <PlanDetails key={entry.state.investigation_id} entry={entry} plans={plans} proposals={proposals} context={context}
          busy={plans.busy || blocked} onStep={onStep} onProposal={onProposal} onSynthesis={onSynthesis} onAction={onAction}
          onSelectResult={onSelectResult} onUseResultsOnly={onUseResultsOnly}/>
      </>}
  </section>;
}

function PlanDetails({ entry, plans, proposals, context, busy, onStep, onProposal, onSynthesis, onAction, onSelectResult, onUseResultsOnly }: {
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
  const next = !draft && !historical ? steps.find(step =>
    ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) &&
    step.dependencies.every(id => statuses.get(id) === 'succeeded')) : undefined;
  const [openStep, setOpenStep] = useState<string>();
  useEffect(() => { if (next?.id) setOpenStep(next.id); }, [next?.id]);
  const selectedLabel = draft ? 'Proposed draft' : `Revision ${revision?.version ?? '—'}`;
  const choices = [...(proposed ? [{ value: proposed.id, label: 'Proposed draft' }] : []),
    ...[...state.revisions].reverse().map(item => ({ value: item.id, label: `Revision ${item.version}` }))];

  return <>
    <div>
      <h2 className="investigation-plan-objective"><MentionText text={state.objective}/></h2>
      <p className="inspector-hint">{header.active ? 'Current' : 'History'} · {state.investigation_status.replaceAll('_', ' ')}</p>
      {state.objective_stale && <p role="status">The objective changed after this plan was accepted.</p>}
    </div>
    {plans.error?.investigationId === state.investigation_id && <p className="inline-error" role="alert">{plans.error.message}</p>}
    {proposals.error && <p className="inline-error" role="alert">{proposals.error}</p>}
    {context.error && <p className="inline-error" role="alert">{context.error}</p>}
    {state.revisions.length > 0 && <SelectRoot items={choices} value={version?.id ?? null}
      onValueChange={value => { if (value) setVersionId(value === (proposed ?? current)?.id ? undefined : value); }}>
      <SelectTrigger aria-label="Plan revision" className="plan-tool-revision-select w-full">{selectedLabel}</SelectTrigger>
      <SelectContent>
        {proposed && <SelectItem value={proposed.id}><span className="plan-tool-revision-option"><strong>Proposed draft</strong><small>Review needed</small></span></SelectItem>}
        {[...state.revisions].reverse().map(item => <SelectItem key={item.id} value={item.id}>
          <span className="plan-tool-revision-option"><strong>Revision {item.version}</strong><small>{item.status} · {new Date(item.created_at).toLocaleDateString()}</small></span>
        </SelectItem>)}
      </SelectContent>
    </SelectRoot>}
    {editable && <div className="plan-tool-actions" aria-label="Investigation actions">
      {canPlanRequest && state.revisions.length < state.revisions_limit &&
        <Button variant="secondary" size="small" onClick={() => onAction({ investigationId: state.investigation_id, revisionId: current?.id, kind: 'plan' })}>Suggest plan</Button>}
      {done > 0 && canRequest && <Button variant="ghost" size="small" disabled={!hasSelectedResult}
        onClick={() => onAction({ investigationId: state.investigation_id, revisionId: current?.id, kind: 'progress' })}>Evaluate progress</Button>}
      {done > 0 && canRequest && !!revision && !draft && !historical &&
        <Button variant="ghost" size="small" disabled={!hasSelectedResult || hasOtherContext}
          onClick={() => onAction({ investigationId: state.investigation_id, revisionId: revision.id, kind: 'synthesis' })}>Request synthesis</Button>}
      {hasSelectedResult && hasOtherContext && <Button variant="ghost" size="small" disabled={busy}
        onClick={onUseResultsOnly}>Keep only selected results</Button>}
      {done > 0 && !hasSelectedResult && <p className="inspector-hint">Select a completed result in a step to evaluate progress.</p>}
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
    {!version ? <p>{header.active ? 'Draft a plan to see its steps here.' : 'No accepted plan.'}</p>
      : <>
        <p className="plan-tool-progress-label" role="status">{draft || historical ? `${steps.length} steps` : `${done} of ${steps.length} done`}</p>
        <Accordion className="plan-tool-steps" value={openStep ? [openStep] : []}
          onValueChange={value => setOpenStep(value[0])}>
          {steps.map((step, index) => {
            const blockedBy = steps.filter(prior => step.dependencies.includes(prior.id) && prior.status !== 'succeeded');
            const related = revision ? proposals.items.filter(item => item.investigation_id === state.investigation_id &&
              item.plan_revision_id === revision.id && item.planned_step_id === step.id) : [];
            const activeProposal = related.some(item => item.status === 'pending' ||
              item.status === 'approved' && (!item.run_status || ['claimed', 'running', 'cancel_requested', 'succeeded'].includes(item.run_status)));
            const canRun = editable && !historical && !draft && !busy && !proposals.busy;
            return <AccordionItem key={step.id} value={step.id} className="plan-tool-step"
              data-step-id={step.id} data-status={step.status} data-current={next?.id === step.id ? 'true' : undefined}>
              <AccordionTrigger>
                <span className="plan-tool-step-heading">
                  <span className="plan-tool-step-icon" aria-hidden="true">{step.status === 'succeeded' ? <CircleCheck/> :
                    ['running', 'authorized'].includes(step.status) ? <CircleDot/> : <Circle/>}</span>
                  <span className="plan-tool-step-heading-copy">
                    <span className="plan-tool-step-title">{index + 1}. {step.title}</span>
                    <span className="plan-tool-step-status">{step.status === 'succeeded' ? 'Done' : step.status.replaceAll('_', ' ')}</span>
                  </span>
                </span>
              </AccordionTrigger>
              <AccordionContent>
                {!related.length && <p className="plan-tool-step-outcome">{step.outcome}</p>}
                {!!blockedBy.length && <p className="plan-tool-step-dependency">
                  {draft || historical ? 'After' : 'Waiting for'} {blockedBy.map(prior => prior.title).join(', ')}
                </p>}
                {related.map(proposal => {
                  const selected = !!proposal.execution_id && context.value?.selected.some(item =>
                    item.selection.kind === 'analytical_result' && item.selection.id === proposal.execution_id);
                  return <div key={proposal.id} className="plan-tool-proposal" data-proposal-id={proposal.id}>
                    {proposal.status === 'pending' && <span className="plan-tool-proposal-state" role="status">
                      <Spinner aria-hidden="true"/> Waiting for approval
                    </span>}
                    {proposal.status === 'approved' && !proposal.run_status && <span className="plan-tool-proposal-state" role="status">
                      <CircleCheck aria-hidden="true"/> Approved
                    </span>}
                    {proposal.status === 'approved' && !proposal.run_status && canRun &&
                      <Button variant="secondary" size="small" disabled={!!proposals.runningId}
                        onClick={() => void proposals.run(proposal)}>Run analysis</Button>}
                    {((proposal.run_status && proposal.run_status !== 'succeeded') || proposals.runningId === proposal.id) && <Trace aria-live="polite">
                      <TraceLine status={['claimed', 'running', 'cancel_requested'].includes(proposal.run_status ?? '') ||
                        proposals.runningId === proposal.id ? 'running' : ['failed', 'interrupted'].includes(proposal.run_status ?? '') ? 'error' : undefined}>
                        <TraceIcon><CircleDot/></TraceIcon><TraceTitle>{proposal.run_status === 'succeeded' ? 'Analysis completed' :
                          proposal.run_status === 'failed' ? 'Analysis failed' : proposal.run_status === 'cancelled' ? 'Analysis stopped' :
                          proposal.run_status === 'interrupted' ? 'Analysis interrupted' : proposal.run_status === 'cancel_requested' ?
                          'Stopping analysis…' : 'Running analysis…'}</TraceTitle>
                      </TraceLine>
                    </Trace>}
                    {proposal.run_error && <p className="inline-error" role="alert">{proposal.run_error}</p>}
                    {['claimed', 'running'].includes(proposal.run_status ?? '') && canRun &&
                      <Button variant="ghost" size="small" disabled={proposals.cancellingId === proposal.id}
                        onClick={() => void proposals.cancel(proposal)}>Stop analysis</Button>}
                    {proposal.run_status === 'succeeded' && <div className="plan-tool-actions">
                      <Popover><PopoverTrigger render={<Button variant="ghost" size="small" aria-label="Results"/>}>Results</PopoverTrigger>
                        <PopoverContent className="plan-tool-results-popover">
                          <PopoverTitle>Step result</PopoverTitle>
                          {editable && !historical && !draft && !selected && proposal.execution_id &&
                            <Button variant="ghost" size="small" disabled={busy || !context.ready ||
                              (context.value?.selected.length ?? 0) >= (context.value?.limit ?? 0)}
                              onClick={() => onSelectResult(proposal.execution_id!)}>Add result to context</Button>}
                          {selected && <span className="inspector-hint">Added to context</span>}
                          <Button variant="ghost" size="small" onClick={() => onProposal(state.investigation_id, step.id, version.id, proposal.id)}>View Result</Button>
                        </PopoverContent>
                      </Popover>
                    </div>}
                    {proposal.run_status !== 'succeeded' && <Button variant="ghost" size="small"
                      onClick={() => onProposal(state.investigation_id, step.id, version.id, proposal.id)}>View in Chat</Button>}
                  </div>;
                })}
                {next?.id === step.id && canRequest && !activeProposal && <Button variant="secondary" size="small"
                  onClick={() => onAction({ investigationId: state.investigation_id, revisionId: version.id,
                    kind: 'step_proposal', stepId: step.id, title: step.title })}>Suggest operation</Button>}
                {!related.length && <Button variant="ghost" size="small"
                  onClick={() => onStep(state.investigation_id, step.id, version.id)}>View in Chat</Button>}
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
    <p className="plan-tool-limits" aria-label="Remaining investigation limits">
      {remaining(state.steps_limit, state.steps_used)} steps · {remaining(state.revisions_limit, state.revisions.length)} revisions · {remaining(state.model_requests_limit, state.model_requests_used)} requests left
    </p>
  </>;
}
