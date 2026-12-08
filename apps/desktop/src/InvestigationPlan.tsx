import { useEffect, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowDown, ArrowUp, Check, Circle, CircleCheck, CircleDot, Ellipsis, Pencil, Plus, Route, Trash2 } from 'lucide-react';
import { Button } from './components/ui/button';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Input } from './components/ui/input';
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from './components/ui/item';
import { Textarea } from './components/ui/textarea';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';
import { conversationError, conversationErrorCode } from './conversations';

type PlanStep = { step_id: string; title: string; intended_outcome: string; depends_on_step_ids: string[] };
type DraftStep = { key: string; step_id: string | null; title: string; intended_outcome: string; depends_on: string[] };
type DraftInput = { schema_version: 1; expected_plan_digest: string | null; reason: string; steps: DraftStep[] };
type PlanDraft = { id: string; source: 'analyst' | 'model'; origin_turn_id: string | null; status: 'proposed' | 'accepted' | 'rejected' | 'cancelled' | 'superseded'; input: DraftInput; created_at: string };
type PlanRevision = { id: string; version: number; digest: string; status: 'accepted' | 'superseded'; steps: PlanStep[]; created_at: string };
type Recommendation = { id: string; turn_id: string; revision_id: string; kind: 'continue' | 'revise' | 'conclude';
  rationale: string; evidence_ids: string[]; target_step_id: string | null; proposal_id: string | null;
  draft_id: string | null; status: 'pending' | 'accepted' | 'rejected' | 'invalidated'; created_at: string };
export type PlanState = {
  schema_version: 1; conversation_id: string; investigation_id: string;
  investigation_status: 'draft' | 'active' | 'awaiting_review' | 'completed' | 'archived';
  objective: string; objective_revision_id: string; objective_stale: boolean;
  model_requests_used: number; model_requests_limit: number; steps_used: number; steps_limit: number;
  revisions_limit: number; drafts: PlanDraft[]; revisions: PlanRevision[]; recommendations?: Recommendation[];
};
type Investigation = { plan_steps: { id: string; status: string }[] };

export function useInvestigationPlan(projectId?: string, conversationId?: string, activityRevision?: string) {
  const [state, setState] = useState<PlanState | null>(null);
  const [investigation, setInvestigation] = useState<Investigation | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!projectId || !conversationId) { setState(null); setInvestigation(null); return; }
    let live = true;
    setState(current => current?.conversation_id === conversationId ? current : null);
    setError('');
    void invoke<PlanState>('get_investigation_plan_v1', { projectId, conversationId }).then(value => {
      if (!live) return;
      setState(value);
      return invoke<Investigation>('get_investigation_v1', { id: value.investigation_id }).then(detail => {
        if (live) setInvestigation(detail);
      });
    }).catch(cause => {
      if (live && conversationErrorCode(cause) !== 'plan_missing') setError(conversationError(cause));
    });
    return () => { live = false; };
  }, [projectId, conversationId, revision, activityRevision]);
  function refresh() { setRevision(value => value + 1); }
  async function mutate(command: string, args: Record<string, unknown>) {
    if (!projectId || !conversationId || busy) return false;
    setBusy(true); setError('');
    try {
      await invoke(command, { projectId, conversationId, ...args });
      refresh();
      return true;
    } catch (cause) { setError(conversationError(cause)); return false; }
    finally { setBusy(false); }
  }
  return { state, investigation, busy, error, refresh, mutate };
}

function editableSteps(state: PlanState): DraftStep[] {
  const proposed = [...state.drafts].reverse().find(item => item.status === 'proposed');
  if (proposed) return proposed.input.steps.map(step => ({ ...step, depends_on: [...step.depends_on] }));
  const current = state.revisions.at(-1);
  if (!current) return [{ key: 'step1', step_id: null, title: '', intended_outcome: '', depends_on: [] }];
  const keys = new Map(current.steps.map((step, index) => [step.step_id, `step${index + 1}`]));
  return current.steps.map(step => ({ key: keys.get(step.step_id)!, step_id: step.step_id,
    title: step.title, intended_outcome: step.intended_outcome,
    depends_on: step.depends_on_step_ids.map(id => keys.get(id)!).filter(Boolean) }));
}

function PlanEditor({ state, busy, onClose, onSave }: { state: PlanState; busy: boolean; onClose: () => void; onSave: (input: DraftInput) => void }) {
  const [steps, setSteps] = useState(() => editableSteps(state));
  const [reason, setReason] = useState([...state.drafts].reverse().find(item => item.status === 'proposed')?.input.reason ?? 'Analyst revision');
  const current = state.revisions.at(-1);
  function update(key: string, patch: Partial<DraftStep>) {
    setSteps(items => items.map(item => item.key === key ? { ...item, ...patch } : item));
  }
  function reordered(index: number, direction: -1 | 1) {
    const next = [...steps];
    const target = index + direction;
    if (target < 0 || target >= next.length) return null;
    [next[index], next[target]] = [next[target], next[index]];
    return next.every((step, position) => step.depends_on.every(dep => {
      const predecessor = next.findIndex(item => item.key === dep);
      return predecessor >= 0 && predecessor < position;
    })) ? next : null;
  }
  function move(index: number, direction: -1 | 1) {
    const next = reordered(index, direction);
    if (next) setSteps(next);
  }
  const valid = steps.length > 0 && steps.every(step => step.title.trim() && step.intended_outcome.trim()) && reason.trim();
  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose(); }}><DialogContent className="investigation-editor-dialog">
    <DialogHeader><DialogTitle>{current ? 'Revise investigation plan' : 'Draft investigation plan'}</DialogTitle></DialogHeader>
    <DialogBody>
      <p className="investigation-editor-intro">Plan changes are saved for review. Accepting a plan will not run analysis or send a model request.</p>
      <label className="investigation-editor-label">Reason for revision
        <Input value={reason} maxLength={4000} onChange={event => setReason(event.target.value)} disabled={busy}/>
      </label>
      <div className="investigation-editor-steps">
        {steps.map((step, index) => <section key={step.key} className="investigation-editor-step" aria-label={`Step ${index + 1}`}>
          <div className="investigation-editor-step-heading"><span>Step {index + 1}</span><span className="investigation-editor-step-actions">
            <Button type="button" size="xs" variant="ghost" aria-label={`Move step ${index + 1} up`} disabled={busy || !reordered(index, -1)} onClick={() => move(index, -1)}><ArrowUp/></Button>
            <Button type="button" size="xs" variant="ghost" aria-label={`Move step ${index + 1} down`} disabled={busy || !reordered(index, 1)} onClick={() => move(index, 1)}><ArrowDown/></Button>
            <Button type="button" size="xs" variant="ghost" aria-label={`Remove step ${index + 1}`} disabled={busy || steps.length === 1} onClick={() => setSteps(items => items.filter(item => item.key !== step.key).map(item => ({ ...item, depends_on: item.depends_on.filter(dep => dep !== step.key) })))}><Trash2/></Button>
          </span></div>
          <Input aria-label={`Step ${index + 1} title`} placeholder="What will this step examine?" maxLength={120} value={step.title} disabled={busy} onChange={event => update(step.key, { title: event.target.value })}/>
          <Textarea aria-label={`Step ${index + 1} intended outcome`} placeholder="Expected analytical outcome" maxLength={4000} rows={2} value={step.intended_outcome} disabled={busy} onChange={event => update(step.key, { intended_outcome: event.target.value })}/>
          {index > 0 && <div className="investigation-editor-dependencies"><span>After</span>{steps.slice(0, index).map(prior =>
            <Button key={prior.key} type="button" size="xs" variant={step.depends_on.includes(prior.key) ? 'secondary' : 'ghost'}
              aria-pressed={step.depends_on.includes(prior.key)} disabled={busy} onClick={() => update(step.key, { depends_on: step.depends_on.includes(prior.key)
                ? step.depends_on.filter(key => key !== prior.key) : [...step.depends_on, prior.key] })}>{prior.title || `Step ${steps.indexOf(prior) + 1}`}</Button>)}</div>}
        </section>)}
      </div>
      <Button type="button" size="small" variant="ghost" disabled={busy || state.steps_used + steps.filter(step => !step.step_id).length >= state.steps_limit}
        onClick={() => setSteps(items => [...items, { key: crypto.randomUUID(), step_id: null, title: '', intended_outcome: '', depends_on: [] }])}><Plus/> Add step</Button>
      <p className="investigation-plan-limits">{state.steps_used} of {state.steps_limit} lifetime steps · {state.revisions.length} of {state.revisions_limit} accepted revisions</p>
    </DialogBody>
    <DialogFooter><Button type="button" variant="ghost" disabled={busy} onClick={onClose}>Cancel</Button>
      <Button type="button" variant="primary" loading={busy} disabled={!valid || state.revisions.length >= state.revisions_limit}
        onClick={() => onSave({ schema_version: 1, expected_plan_digest: current?.digest ?? null, reason, steps })}>Save draft</Button></DialogFooter>
  </DialogContent></Dialog>;
}

export function InvestigationRecommendation({ item, plan, onDecision, rationale }: { item: Recommendation; plan: ReturnType<typeof useInvestigationPlan>; onDecision?: () => void; rationale?: ReactNode }) {
  const current = plan.state?.revisions.at(-1);
  return <Item size="sm" variant="default" className="items-start" data-slot="investigation-recommendation">
    <ItemContent><ItemTitle>{item.kind === 'continue' ? 'Continue investigation' : item.kind === 'revise' ? 'Revise plan' : 'Consider concluding'}
      <span className="chat-proposal-status">{item.status === 'pending' ? 'Review needed' : item.status}</span></ItemTitle>
      {rationale ? <div className="text-sm text-muted-foreground">{rationale}</div>
        : <ItemDescription className="line-clamp-none">{item.rationale}</ItemDescription>}
      {item.kind === 'continue' && item.target_step_id && <p className="investigation-plan-dependency">Next step: {current?.steps.find(step => step.step_id === item.target_step_id)?.title ?? item.target_step_id}{item.proposal_id ? ' · Typed operation suggested below' : ''}</p>}
      {item.kind === 'revise' && item.draft_id && <p className="investigation-plan-dependency">Review the proposed plan draft before accepting any revision.</p>}
      {item.kind === 'conclude' && <p className="investigation-plan-dependency">This recommendation does not complete the investigation.</p>}
      {item.status === 'pending' && <ItemActions className="mt-2">
        <Button type="button" variant="ghost" size="small" disabled={plan.busy} onClick={() => void plan.mutate('decide_investigation_recommendation_v1', { recommendationId: item.id, accept: false }).then(saved => { if (saved) onDecision?.(); })}>Reject</Button>
        <Button type="button" variant="secondary" size="small" disabled={plan.busy} onClick={() => void plan.mutate('decide_investigation_recommendation_v1', { recommendationId: item.id, accept: true }).then(saved => { if (saved) onDecision?.(); })}>Accept recommendation</Button>
      </ItemActions>}
    </ItemContent>
  </Item>;
}

export function InvestigationPlan({ plan, resultStepIds, onViewResult, onGenerate, onSuggestStep, onEvaluate, hasSelectedResult }: { plan: ReturnType<typeof useInvestigationPlan>; resultStepIds: string[]; onViewResult: (stepId: string) => void; onGenerate?: () => void; onSuggestStep?: (stepId: string, title: string) => void; onEvaluate?: () => void; hasSelectedResult?: boolean }) {
  const { state, investigation, busy, error, mutate } = plan;
  const [editing, setEditing] = useState(false);
  const [objectiveEdit, setObjectiveEdit] = useState(false);
  const [objectiveText, setObjectiveText] = useState('');
  const [cancelOpen, setCancelOpen] = useState(false);
  const [viewVersion, setViewVersion] = useState<number | null>(null);
  if (!state) return error ? <p className="inline-error" role="alert">{error}</p> : null;
  const current = state.revisions.at(-1);
  const draft = [...state.drafts].reverse().find(item => item.status === 'proposed');
  const historical = viewVersion === null ? null : state.revisions.find(item => item.version === viewVersion);
  const displayed = historical ?? current;
  const draftVisible = !historical && !!draft;
  const keys = new Map((draftVisible ? draft!.input.steps : []).map(step => [step.key, step.title]));
  const steps = draftVisible ? draft!.input.steps.map(step => ({ id: step.step_id ?? step.key, title: step.title,
    outcome: step.intended_outcome, dependencies: step.depends_on.map(key => keys.get(key) ?? key), status: 'proposed' }))
    : (displayed?.steps ?? []).map(step => ({ id: step.step_id, title: step.title, outcome: step.intended_outcome,
      dependencies: step.depends_on_step_ids.map(id => displayed?.steps.find(item => item.step_id === id)?.title ?? id),
      status: historical ? 'historical' : investigation?.plan_steps.find(item => item.id === step.step_id)?.status ?? 'proposed' }));
  const done = steps.filter(step => step.status === 'succeeded').length;
  const inactive = state.investigation_status === 'archived' || state.investigation_status === 'completed';
  const canGenerate = !!onGenerate && !inactive && !busy && state.model_requests_used < state.model_requests_limit && state.revisions.length < state.revisions_limit;
  return <section className="investigation-plan" aria-label="Investigation plan" data-slot="investigation-plan">
    <div className="investigation-plan-topline"><span className="investigation-plan-eyebrow">Investigation</span>
      <DropdownMenu><DropdownMenuTrigger render={<Button type="button" variant="ghost" size="xs" aria-label="Plan actions"/>}><Ellipsis/></DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          {canGenerate && <DropdownMenuItem onClick={onGenerate}>Suggest plan with Codex</DropdownMenuItem>}
          {onEvaluate && !inactive && current && done > 0 && state.model_requests_used < state.model_requests_limit &&
            <DropdownMenuItem disabled={!hasSelectedResult} title={!hasSelectedResult ? 'Add a saved analytical result to context first' : undefined} onClick={onEvaluate}>Evaluate progress with Codex</DropdownMenuItem>}
          {!inactive && <DropdownMenuItem onClick={() => setEditing(true)}><Pencil/> {current ? 'Revise plan' : 'Draft plan'}</DropdownMenuItem>}
          {!inactive && <DropdownMenuItem onClick={() => { setObjectiveText(state.objective); setObjectiveEdit(true); }}><Pencil/> Edit objective</DropdownMenuItem>}
          {draft && !inactive && <DropdownMenuItem onClick={() => void mutate('cancel_investigation_plan_draft_v1', { draftId: draft.id })}>Discard draft</DropdownMenuItem>}
          {current && <DropdownMenuItem onClick={() => setViewVersion(null)}>Current plan · v{current.version}</DropdownMenuItem>}
          {state.revisions.slice(0, -1).reverse().map(revision => <DropdownMenuItem key={revision.id}
            onClick={() => setViewVersion(revision.version)}>Revision {revision.version} · {new Date(revision.created_at).toLocaleDateString()}</DropdownMenuItem>)}
          {!inactive && <DropdownMenuItem destructive onClick={() => setCancelOpen(true)}>Cancel investigation</DropdownMenuItem>}
        </DropdownMenuContent></DropdownMenu>
    </div>
    <h2 className="investigation-plan-objective">{state.objective}</h2>
    {state.objective_stale && <p className="investigation-plan-warning" role="status">Objective changed. Review a new plan revision before continuing.</p>}
    <Trace className="investigation-plan-trace"><TraceCollapsible defaultOpen key={draft?.id ?? displayed?.id ?? 'empty'}>
      <TraceCollapsibleTrigger><TraceLine status={draftVisible ? 'pending' : undefined}>
        <TraceIcon><Route/></TraceIcon><TraceTitle>{historical ? `Plan revision ${historical.version}` : draftVisible ? 'Proposed plan' : current ? 'Plan' : 'No plan yet'}</TraceTitle>
        <TraceDescription>{historical ? 'Saved revision' : draftVisible ? draft?.source === 'model' ? 'Codex suggestion · Review needed' : 'Review needed' : displayed ? `${done} of ${steps.length} done` : 'Draft steps to begin'}</TraceDescription>
      </TraceLine></TraceCollapsibleTrigger>
      <TraceCollapsibleContent><Trace className="investigation-plan-steps">
        {steps.map((step, index) => <div key={step.id} className="investigation-plan-step">
          <TraceLine status={step.status === 'running' || step.status === 'authorized' ? 'running'
            : step.status === 'failed' || step.status === 'interrupted' ? 'error' : step.status === 'proposed' ? 'pending' : undefined}>
            <TraceIcon>{step.status === 'succeeded' ? <CircleCheck/> : step.status === 'running' || step.status === 'authorized' ? <CircleDot/> : <Circle/>}</TraceIcon>
            <TraceTitle title={step.title}>{index + 1}. {step.title}</TraceTitle>
            {step.status !== 'proposed' && step.status !== 'historical' && <TraceDescription>{step.status.replaceAll('_', ' ')}</TraceDescription>}
          </TraceLine>
          <p className="investigation-plan-outcome">{step.outcome}</p>
          {step.dependencies.length > 0 && <p className="investigation-plan-dependency">After {step.dependencies.join(', ')}</p>}
          {step.status === 'succeeded' && resultStepIds.includes(step.id) && <Button type="button" variant="ghost" size="xs" onClick={() => onViewResult(step.id)}>View result</Button>}
          {!historical && !draftVisible && !state.objective_stale && onSuggestStep &&
            ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) &&
            state.model_requests_used < state.model_requests_limit &&
            <Button type="button" variant="ghost" size="xs" disabled={busy} onClick={() => onSuggestStep(step.id, step.title)}>Suggest operation</Button>}
        </div>)}
        {!steps.length && <p className="investigation-plan-empty">Add ordered analytical steps, then review and accept the draft.</p>}
      </Trace></TraceCollapsibleContent>
    </TraceCollapsible></Trace>
    {draftVisible && !inactive && <div className="investigation-plan-decisions">
      <Button type="button" size="small" variant="ghost" disabled={busy} onClick={() => setEditing(true)}>Edit</Button>
      <Button type="button" size="small" variant="secondary" disabled={busy} onClick={() => void mutate('decide_investigation_plan_v1', { draftId: draft!.id, accept: false })}>Reject</Button>
      <Button type="button" size="small" variant="secondary" disabled={busy} onClick={() => void mutate('decide_investigation_plan_v1', { draftId: draft!.id, accept: true })}><Check/> Accept plan</Button>
    </div>}
    {!draftVisible && !current && !inactive && <Button type="button" size="small" variant="ghost" onClick={() => setEditing(true)}><Plus/> Draft plan</Button>}
    {!draftVisible && !current && canGenerate && <Button type="button" size="small" variant="secondary" onClick={onGenerate}>Suggest plan</Button>}
    <p className="investigation-plan-limits">{state.steps_used}/{state.steps_limit} steps · {state.revisions.length}/{state.revisions_limit} revisions · {state.model_requests_used}/{state.model_requests_limit} model requests{inactive ? ' · Archived' : ''}</p>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {editing && <PlanEditor key={draft?.id ?? current?.id ?? 'new'} state={state} busy={busy} onClose={() => setEditing(false)}
      onSave={input => { void mutate('propose_investigation_plan_v1', { input }).then(saved => { if (saved) { setEditing(false); setViewVersion(null); } }); }}/>} 
    {objectiveEdit && <Dialog open onOpenChange={open => { if (!open && !busy) setObjectiveEdit(false); }}><DialogContent>
      <DialogHeader><DialogTitle>Edit investigation objective</DialogTitle></DialogHeader><DialogBody>
        <Textarea aria-label="Investigation objective" rows={4} maxLength={4000} value={objectiveText} disabled={busy} onChange={event => setObjectiveText(event.target.value)}/>
        <p className="investigation-plan-limits">Changing the objective makes the accepted plan stale until you accept a revision.</p>
      </DialogBody><DialogFooter><Button type="button" variant="ghost" onClick={() => setObjectiveEdit(false)} disabled={busy}>Cancel</Button>
        <Button type="button" variant="primary" disabled={!objectiveText.trim() || objectiveText.trim() === state.objective} loading={busy}
          onClick={() => { void mutate('revise_investigation_objective_v1', { id: state.investigation_id, objective: objectiveText }).then(saved => { if (saved) setObjectiveEdit(false); }); }}>Save objective</Button>
      </DialogFooter></DialogContent></Dialog>}
    <ConfirmationDialog open={cancelOpen} title="Cancel investigation?" description="The plan and completed evidence remain available, but this investigation becomes read-only."
      confirmLabel="Cancel investigation" destructive busy={busy} onCancel={() => setCancelOpen(false)}
      onConfirm={() => { void mutate('cancel_investigation_plan_v1', {}).then(saved => { if (saved) setCancelOpen(false); }); }}/>
  </section>;
}
