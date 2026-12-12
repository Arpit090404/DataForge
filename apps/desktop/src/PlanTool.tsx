import { useState } from 'react';
import { Circle, CircleCheck, CircleDot, ListChecks } from 'lucide-react';
import type { PlanEntry, useInvestigationPlans } from './InvestigationPlan';
import { Button } from './components/ui/button';
import { Select } from './components/ui/select';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';

type PlanToolProps = {
  plans: ReturnType<typeof useInvestigationPlans>;
  onStep: (investigationId: string, stepId: string, revisionId: string) => void;
  onSynthesis: (investigationId: string, synthesisId: string) => void;
};

export function PlanTool({ plans, onStep, onSynthesis }: PlanToolProps) {
  const [selectedId, setSelectedId] = useState<string>();
  const entry = plans.entries.find(item => item.state.investigation_id === selectedId)
    ?? plans.activeEntry ?? plans.entries.at(-1);
  return <section className="audit-sidebar-content grid-cols-1" data-slot="plan-tool" aria-label="Investigation plan">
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
        <PlanDetails key={entry.state.investigation_id} entry={entry} onStep={onStep} onSynthesis={onSynthesis}/>
      </>}
  </section>;
}

function PlanDetails({ entry, onStep, onSynthesis }: { entry: PlanEntry } & Omit<PlanToolProps, 'plans'>) {
  const { state, header, investigation } = entry;
  const [versionId, setVersionId] = useState<string>();
  const current = state.revisions.at(-1);
  const proposed = [...state.drafts].reverse().find(item => item.status === 'proposed');
  const revision = state.revisions.find(item => item.id === versionId) ?? (proposed ? undefined : current);
  const draft = revision ? undefined : proposed;
  const version = revision ?? draft;
  const historical = revision && revision.id !== current?.id;
  const statuses = new Map(investigation?.plan_steps.map(step => [step.id, step.status]));
  const steps = revision ? revision.steps.map(step => ({
    id: step.step_id, title: step.title, dependencies: step.depends_on_step_ids,
    status: historical ? 'saved' : statuses.get(step.step_id) ?? 'unavailable',
  })) : (draft?.input.steps ?? []).map(step => ({
    id: step.key, title: step.title, dependencies: step.depends_on, status: 'proposed',
  }));
  const done = steps.filter(step => step.status === 'succeeded').length;
  const remaining = (limit: number, used: number) => Math.max(0, limit - used);

  return <>
    <div>
      <h2 className="investigation-plan-objective">{state.objective}</h2>
      <p className="inspector-hint">{header.active ? 'Current' : 'History'} · {state.investigation_status.replaceAll('_', ' ')}</p>
      {state.objective_stale && <p role="status">The objective changed after this plan was accepted.</p>}
    </div>
    {state.revisions.length > 0 && <Select aria-label="Plan revision" className="w-full" value={version?.id}
      onChange={event => setVersionId(event.target.value === (proposed ?? current)?.id ? undefined : event.target.value)}>
      {proposed && <option value={proposed.id}>Proposed draft</option>}
      {[...state.revisions].reverse().map(item => <option key={item.id} value={item.id}>
        Revision {item.version} · {item.status} · {new Date(item.created_at).toLocaleDateString()}
      </option>)}
    </Select>}
    {!version ? <p>{header.active ? 'Draft a plan in Chat to see its steps here.' : 'No accepted plan.'}</p>
      : <Trace><TraceCollapsible defaultOpen key={version.id}>
        <TraceCollapsibleTrigger>
          <TraceLine>
            <TraceIcon><ListChecks/></TraceIcon>
            <TraceTitle>{draft ? 'Draft' : 'Plan'}</TraceTitle>
            <TraceDescription>{draft || historical ? `${steps.length} steps` : `${done} of ${steps.length} done`}</TraceDescription>
          </TraceLine>
        </TraceCollapsibleTrigger>
        <TraceCollapsibleContent><Trace className="investigation-plan-steps">
          {steps.map((step, index) => {
            const blockedBy = steps.filter(prior => step.dependencies.includes(prior.id) && prior.status !== 'succeeded');
            const running = step.status === 'running';
            const failed = step.status === 'failed' || step.status === 'interrupted';
            return <div key={step.id} className="investigation-plan-step">
              <Button variant="ghost" size="small" className="h-auto w-full min-w-0 justify-start px-0 text-left"
                data-step-id={step.id} aria-label={`Show ${step.title} in Chat`}
                onClick={() => onStep(state.investigation_id, step.id, version.id)}>
                <TraceLine status={running ? 'running' : failed ? 'error' : undefined}>
                  <TraceIcon>{step.status === 'succeeded' ? <CircleCheck/> : running ? <CircleDot/> : <Circle/>}</TraceIcon>
                  <TraceTitle>{index + 1}. {step.title}</TraceTitle>
                </TraceLine>
              </Button>
              <span className="investigation-plan-outcome">{step.status.replaceAll('_', ' ')}</span>
              {!!blockedBy.length && <span className="investigation-plan-dependency">
                {draft || historical ? 'After' : 'Waiting for'} {blockedBy.map(prior => prior.title).join(', ')}
              </span>}
            </div>;
          })}
        </Trace></TraceCollapsibleContent>
      </TraceCollapsible></Trace>}
    {!!state.recommendations?.length && <div className="inspector-group" aria-label="Investigation recommendations">
      <span className="group-label">RECOMMENDATIONS</span>
      <Trace>{[...state.recommendations].reverse().map(item => {
        const ownerRevision = state.revisions.find(revision => revision.id === item.revision_id);
        const target = ownerRevision?.steps.find(step => step.step_id === item.target_step_id);
        return <div key={item.id} className="flex-col items-start" data-recommendation-id={item.id}>
          <TraceLine status={item.status === 'pending' ? 'pending' : undefined}>
            <TraceIcon>{item.status === 'accepted' ? <CircleCheck/> : item.status === 'pending' ? <CircleDot/> : <Circle/>}</TraceIcon>
            <TraceTitle>{item.kind === 'continue' ? 'Continue' : item.kind === 'revise' ? 'Revise' : 'Conclude'}</TraceTitle>
            <TraceDescription>{item.status}</TraceDescription>
          </TraceLine>
          <span className="investigation-plan-dependency block min-w-0 max-w-full break-words">Revision {ownerRevision?.version ?? 'saved'}{target ? ` · ${target.title}` : ''}</span>
        </div>;
      })}</Trace>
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
    </div>}
    <div className="inspector-group">
      <span className="group-label">REMAINING</span>
      <dl>
        <div><dt>Steps</dt><dd>{remaining(state.steps_limit, state.steps_used)}</dd></div>
        <div><dt>Revisions</dt><dd>{remaining(state.revisions_limit, state.revisions.length)}</dd></div>
        <div><dt>Model requests</dt><dd>{remaining(state.model_requests_limit, state.model_requests_used)}</dd></div>
      </dl>
    </div>
  </>;
}
