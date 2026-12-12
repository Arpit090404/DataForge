import type { PlanTarget } from './ChatWorkspace';
import { useLayoutEffect, useEffect, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowDown, ArrowUp, Check, Circle, CircleCheck, CircleDot, Ellipsis, Pencil, Plus, Route, Trash2 } from 'lucide-react';
import { Button } from './components/ui/button';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Input } from './components/ui/input';
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from './components/ui/item';
import { Textarea } from './components/ui/textarea';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';
import { conversationError } from './conversations';

export type PlanStep = { step_id: string; title: string; intended_outcome: string; depends_on_step_ids: string[] };
type DraftStep = { key: string; step_id: string | null; title: string; intended_outcome: string; depends_on: string[] };
type DraftInput = { schema_version: 1; expected_plan_digest: string | null; reason: string; steps: DraftStep[] };
type PlanDraft = { id: string; source: 'analyst' | 'model'; origin_turn_id: string | null; status: 'proposed' | 'accepted' | 'rejected' | 'cancelled' | 'superseded'; input: DraftInput; created_at: string };
export type PlanRevision = { id: string; version: number; digest: string; status: 'accepted' | 'superseded'; steps: PlanStep[]; created_at: string };
export type Recommendation = { id: string; turn_id: string; revision_id: string; kind: 'continue' | 'revise' | 'conclude';
  rationale: string; evidence_ids: string[]; target_step_id: string | null; proposal_id: string | null;
  draft_id: string | null; status: 'pending' | 'accepted' | 'rejected' | 'invalidated'; created_at: string };
export type Synthesis = { id: string; turn_id: string; revision_id: string; created_at: string;
  status: 'draft' | 'accepted' | 'superseded'; complete: boolean; sufficient: boolean; evidence_ids: string[] };
export type PlanHeader = {
  schema_version: 1;
  investigation_id: string;
  title: string;
  objective: string;
  status: 'draft' | 'active' | 'awaiting_review' | 'completed' | 'archived';
  active: boolean;
  created_at: string;
  ended_at: string | null;
};
export type PlanState = {
  schema_version: 1; conversation_id: string; investigation_id: string;
  investigation_status: 'draft' | 'active' | 'awaiting_review' | 'completed' | 'archived';
  objective: string; objective_revision_id: string; objective_stale: boolean;
  model_requests_used: number; model_requests_limit: number; steps_used: number; steps_limit: number;
  revisions_limit: number; drafts: PlanDraft[]; revisions: PlanRevision[]; recommendations?: Recommendation[];
  syntheses?: Synthesis[];
};
type Investigation = { plan_steps: { id: string; status: string }[] };
export type PlanEntry = { header: PlanHeader; state: PlanState; investigation: Investigation | null };

export function useInvestigationPlans(projectId?: string, conversationId?: string, activityRevision?: string) {
  const [entries, setEntries] = useState<PlanEntry[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ investigationId?: string; synthesisId?: string; message: string } | null>(null);
  const [errorContext, setErrorContext] = useState('');
  const [revision, setRevision] = useState(0);
  const [mutationRevision, setMutationRevision] = useState(0);
  const contextKey = `${projectId ?? ''}/${conversationId ?? ''}`;
  const [loadedContext, setLoadedContext] = useState('');
  const currentContext = useRef(contextKey);
  const contextEpoch = useRef(0);
  const lastContext = useRef(contextKey);
  const loadGeneration = useRef(0);
  const busyRef = useRef(false);
  if (currentContext.current !== contextKey) {
    currentContext.current = contextKey;
    contextEpoch.current += 1;
  }

  useEffect(() => {
    const contextChanged = lastContext.current !== contextKey;
    lastContext.current = contextKey;
    const gen = ++loadGeneration.current;
    if (!projectId || !conversationId) {
      setEntries([]);
      setError(null);
      busyRef.current = false;
      setBusy(false);
      return;
    }
    if (contextChanged) {
      setEntries([]);
      setError(null);
      busyRef.current = false;
      setBusy(false);
    }
    let live = true;
    void (async () => {
      try {
        const headers = await invoke<PlanHeader[]>('list_investigation_plans_v2', { projectId, conversationId });
        if (!live || gen !== loadGeneration.current || currentContext.current !== contextKey) return;
        if (!headers.length) {
          setEntries([]);
          setLoadedContext(contextKey);
          setError(null);
          return;
        }
        const loaded = await Promise.all(headers.map(async header => {
          const [state, investigation] = await Promise.all([
            invoke<PlanState>('get_investigation_plan_v2', { projectId, conversationId, investigationId: header.investigation_id }),
            invoke<Investigation>('get_investigation_v1', { id: header.investigation_id }),
          ]);
          return { header, state, investigation };
        }));
        if (!live || gen !== loadGeneration.current || currentContext.current !== contextKey) return;
        if (loaded.some(entry => entry.header.investigation_id !== entry.state.investigation_id ||
          entry.state.conversation_id !== conversationId)) throw Error('Investigation identity mismatch. Reload the conversation.');
        setEntries(loaded);
        setLoadedContext(contextKey);
        setError(null);
      } catch (cause) {
        if (!live || gen !== loadGeneration.current || currentContext.current !== contextKey) return;
        setEntries([]);
        setLoadedContext('');
        setErrorContext(contextKey);
        setError({ message: conversationError(cause) });
      }
    })();
    return () => { live = false; };
  }, [projectId, conversationId, contextKey, revision, activityRevision]);

  function refresh() {
    loadGeneration.current += 1;
    setRevision(value => value + 1);
  }

  async function mutate(investigationId: string, command: string, args: Record<string, unknown>) {
    if (!projectId || !conversationId || busyRef.current) return false;
    const target = loadedContext === contextKey && entries.find(entry => entry.state.investigation_id === investigationId);
    if (!target || !target.header.active || target.state.investigation_status === 'archived' || target.state.investigation_status === 'completed') {
      return false;
    }
    const expectedContext = contextKey;
    const expectedEpoch = contextEpoch.current;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      if (command === 'revise_investigation_objective_v1') {
        await invoke(command, { id: investigationId, ...args });
      } else {
        await invoke(command, { projectId, conversationId, investigationId, ...args });
      }
      if (currentContext.current !== expectedContext || contextEpoch.current !== expectedEpoch) return false;
      setMutationRevision(value => value + 1);
      setLoadedContext('');
      refresh();
      return true;
    } catch (cause) {
      if (currentContext.current === expectedContext && contextEpoch.current === expectedEpoch) {
        setErrorContext(contextKey);
        setError({ investigationId, synthesisId: typeof args.synthesisId === 'string' ? args.synthesisId : undefined,
          message: conversationError(cause) });
      }
      return false;
    } finally {
      if (contextEpoch.current === expectedEpoch) {
        busyRef.current = false;
        setBusy(false);
      }
    }
  }

  const visibleEntries = loadedContext === contextKey ? entries : [];
  const activeEntry = visibleEntries.find(entry =>
    entry.header.active && entry.state.investigation_status !== 'archived' && entry.state.investigation_status !== 'completed');

  return { entries: visibleEntries, activeEntry, busy, error: errorContext === contextKey ? error : null,
    refresh, mutate, mutationRevision, ready: loadedContext === contextKey };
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

export function InvestigationRecommendation({ item, investigationId, readOnly = false, revisions, busy, onDecide, onDecision, rationale }: {
  item: Recommendation;
  investigationId: string;
  readOnly?: boolean;
  revisions: PlanRevision[];
  busy: boolean;
  onDecide: (investigationId: string, recommendationId: string, accept: boolean) => Promise<boolean>;
  onDecision?: () => void;
  rationale?: ReactNode;
}) {
  const revision = revisions.find(entry => entry.id === item.revision_id);
  const statusLabel = item.status === 'pending' ? (readOnly ? 'Read-only' : 'Review needed') : item.status;
  return <Item size="sm" variant="default" className="items-start" data-slot="investigation-recommendation" data-investigation-id={investigationId}>
    <ItemContent><ItemTitle>{item.kind === 'continue' ? 'Continue investigation' : item.kind === 'revise' ? 'Revise plan' : 'Consider concluding'}
      <span className="chat-proposal-status">{statusLabel}</span></ItemTitle>
      {rationale ? <div className="text-sm text-muted-foreground">{rationale}</div>
        : <ItemDescription className="line-clamp-none">{item.rationale}</ItemDescription>}
      {item.kind === 'continue' && item.target_step_id && <p className="investigation-plan-dependency">Next step: {revision?.steps.find(step => step.step_id === item.target_step_id)?.title ?? item.target_step_id}{item.proposal_id ? ' · Typed operation suggested below' : ''}</p>}
      {item.kind === 'revise' && item.draft_id && <p className="investigation-plan-dependency">Review the proposed plan draft before accepting any revision.</p>}
      {item.kind === 'conclude' && <p className="investigation-plan-dependency">This recommendation does not complete the investigation.</p>}
      {item.status === 'pending' && !readOnly && <ItemActions className="mt-2">
        <Button type="button" variant="ghost" size="small" disabled={busy} onClick={() => void onDecide(investigationId, item.id, false).then(saved => { if (saved) onDecision?.(); })}>Reject</Button>
        <Button type="button" variant="secondary" size="small" disabled={busy} onClick={() => void onDecide(investigationId, item.id, true).then(saved => { if (saved) onDecision?.(); })}>Accept recommendation</Button>
      </ItemActions>}
    </ItemContent>
  </Item>;
}

export function InvestigationPlan({ entry, target, busy, error, mutate, resultStepIds, onViewResult, onGenerate, onSuggestStep, onEvaluate, onSynthesize, hasSelectedResult }: {
  entry: PlanEntry;
  target?: PlanTarget;
  busy: boolean;
  error?: string;
  mutate: (investigationId: string, command: string, args: Record<string, unknown>) => Promise<boolean>;
  resultStepIds: string[];
  onViewResult: (stepId: string) => void;
  onGenerate?: () => void;
  onSuggestStep?: (stepId: string, title: string) => void;
  onEvaluate?: () => void;
  onSynthesize?: () => void;
  hasSelectedResult?: boolean;
}) {
  const { header, state, investigation } = entry;
  const [editing, setEditing] = useState(false);
  const [objectiveEdit, setObjectiveEdit] = useState(false);
  const [objectiveText, setObjectiveText] = useState('');
  const [cancelOpen, setCancelOpen] = useState(false);
  const [viewVersion, setViewVersion] = useState<number | null>(null);
  const [viewDraftId, setViewDraftId] = useState<string | null>(null);
  const [jump, setJump] = useState(0);
  useLayoutEffect(() => {
    if (!target || 'synthesisId' in target) return;
    const revision = state.revisions.find(item => item.id === target.revisionId);
    const showCurrent = revision === state.revisions.at(-1) && !state.drafts.some(item => item.status === 'proposed');
    setViewVersion(showCurrent ? null : revision?.version ?? null);
    setViewDraftId(revision ? null : target.revisionId);
    setJump(value => value + 1);
  }, [target]);
  const inactive = !header.active || state.investigation_status === 'archived' || state.investigation_status === 'completed';
  const current = state.revisions.at(-1);
  const draft = [...state.drafts].reverse().find(item => item.status === 'proposed');
  const historical = viewVersion === null ? null : state.revisions.find(item => item.version === viewVersion);
  const savedDraft = viewDraftId === null ? null : state.drafts.find(item => item.id === viewDraftId);
  const displayedDraft = savedDraft ?? (!historical && !inactive ? draft : null);
  const displayed = historical ?? current;
  const draftVisible = !!displayedDraft;
  const draftActionable = !inactive && !historical && !!draft && (!savedDraft || savedDraft.id === draft.id);
  const keys = new Map((displayedDraft?.input.steps ?? []).map(step => [step.key, step.title]));
  const steps = displayedDraft ? displayedDraft.input.steps.map(step => ({ id: step.step_id ?? step.key, title: step.title,
    outcome: step.intended_outcome, dependencies: step.depends_on.map(key => keys.get(key) ?? key), status: 'proposed' }))
    : (displayed?.steps ?? []).map(step => ({ id: step.step_id, title: step.title, outcome: step.intended_outcome,
      dependencies: step.depends_on_step_ids.map(id => displayed?.steps.find(item => item.step_id === id)?.title ?? id),
      status: historical ? 'historical' : investigation?.plan_steps.find(item => item.id === step.step_id)?.status ?? 'proposed' }));
  const done = steps.filter(step => step.status === 'succeeded').length;
  const canGenerate = !!onGenerate && !inactive && !busy && state.model_requests_used < state.model_requests_limit && state.revisions.length < state.revisions_limit;
  const hasMenu = !inactive || state.revisions.length > 0 || state.drafts.length > 0;
  const terminalLabel = state.investigation_status === 'completed' ? 'Completed' : inactive ? 'Archived' : null;
  return <section className="investigation-plan" aria-label={`Investigation plan: ${state.objective}`}
    data-slot="investigation-plan" data-investigation-id={state.investigation_id} data-investigation-active={inactive ? 'false' : 'true'}>
    <div className="investigation-plan-topline">
      <span className="investigation-plan-eyebrow">{terminalLabel ? `Investigation · ${terminalLabel}` : 'Investigation'}</span>
      {hasMenu && <DropdownMenu><DropdownMenuTrigger render={<Button type="button" variant="ghost" size="xs" aria-label={inactive ? `Plan actions · ${state.objective}` : 'Plan actions'}/>}><Ellipsis/></DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          {canGenerate && <DropdownMenuItem onClick={onGenerate}>Suggest plan with Codex</DropdownMenuItem>}
          {onEvaluate && !inactive && current && done > 0 && state.model_requests_used < state.model_requests_limit &&
            <DropdownMenuItem disabled={!hasSelectedResult} title={!hasSelectedResult ? 'Add a saved analytical result to context first' : undefined} onClick={onEvaluate}>Evaluate progress with Codex</DropdownMenuItem>}
          {onSynthesize && !inactive && current && !state.objective_stale && !historical && !draftVisible && done > 0 &&
            <DropdownMenuItem disabled={busy || !hasSelectedResult || state.model_requests_used >= state.model_requests_limit}
              title={state.model_requests_used >= state.model_requests_limit ? 'Model request limit reached' : !hasSelectedResult ? 'Attach a saved result from a completed step first' : undefined}
              onClick={onSynthesize}>Request synthesis</DropdownMenuItem>}
          {!inactive && <DropdownMenuItem onClick={() => setEditing(true)}><Pencil/> {current ? 'Revise plan' : 'Draft plan'}</DropdownMenuItem>}
          {!inactive && <DropdownMenuItem onClick={() => { setObjectiveText(state.objective); setObjectiveEdit(true); }}><Pencil/> Edit objective</DropdownMenuItem>}
          {draft && !inactive && <DropdownMenuItem onClick={() => void mutate(state.investigation_id, 'cancel_investigation_plan_draft_v2', { draftId: draft.id })}>Discard draft</DropdownMenuItem>}
          {current && <DropdownMenuItem onClick={() => { setViewVersion(null); setViewDraftId(null); }}>Current plan · v{current.version}</DropdownMenuItem>}
          {!current && !inactive && <DropdownMenuItem onClick={() => { setViewVersion(null); setViewDraftId(null); }}>Current investigation</DropdownMenuItem>}
          {state.revisions.slice(0, -1).reverse().map(revision => <DropdownMenuItem key={revision.id}
            onClick={() => { setViewVersion(revision.version); setViewDraftId(null); }}>Revision {revision.version} · {new Date(revision.created_at).toLocaleDateString()}</DropdownMenuItem>)}
          {[...state.drafts].reverse().map((item, index) => <DropdownMenuItem key={item.id}
            onClick={() => { setViewDraftId(item.id); setViewVersion(null); }}>Draft {state.drafts.length - index} · {item.status}</DropdownMenuItem>)}
          {!inactive && <DropdownMenuItem destructive onClick={() => setCancelOpen(true)}>Cancel investigation</DropdownMenuItem>}
        </DropdownMenuContent></DropdownMenu>}
    </div>
    <h2 className="investigation-plan-objective">{state.objective}</h2>
    {state.objective_stale && !inactive && <p className="investigation-plan-warning" role="status">Objective changed. Review a new plan revision before continuing.</p>}
    <Trace className="investigation-plan-trace"><TraceCollapsible defaultOpen={!inactive || jump > 0} key={`${jump}-${inactive ? 'history' : 'active'}-${displayedDraft?.id ?? displayed?.id ?? 'empty'}`}>
      <TraceCollapsibleTrigger><TraceLine status={draftActionable ? 'pending' : undefined}>
        <TraceIcon><Route/></TraceIcon><TraceTitle>{historical ? `Plan revision ${historical.version}` : displayedDraft ? `${displayedDraft.status === 'proposed' ? 'Proposed' : 'Saved'} plan draft` : current ? 'Plan' : 'No plan yet'}</TraceTitle>
        <TraceDescription>{historical ? 'Saved revision' : displayedDraft ? `${displayedDraft.source === 'model' ? 'Codex suggestion' : 'Analyst draft'} · ${draftActionable ? 'Review needed' : displayedDraft.status}` : displayed ? `${done} of ${steps.length} done` : inactive ? 'No accepted plan' : 'Draft steps to begin'}</TraceDescription>
      </TraceLine></TraceCollapsibleTrigger>
      <TraceCollapsibleContent><Trace className="investigation-plan-steps">
        {steps.map((step, index) => <div key={step.id} className="investigation-plan-step" tabIndex={-1}
          data-investigation-id={state.investigation_id} data-revision-id={displayedDraft?.id ?? displayed?.id}
          data-plan-step-id={displayedDraft?.input.steps[index].key ?? step.id}>
          <TraceLine status={step.status === 'running' || step.status === 'authorized' ? 'running'
            : step.status === 'failed' || step.status === 'interrupted' ? 'error' : step.status === 'proposed' ? 'pending' : undefined}>
            <TraceIcon>{step.status === 'succeeded' ? <CircleCheck/> : step.status === 'running' || step.status === 'authorized' ? <CircleDot/> : <Circle/>}</TraceIcon>
            <TraceTitle title={step.title}>{index + 1}. {step.title}</TraceTitle>
            {step.status !== 'proposed' && step.status !== 'historical' && <TraceDescription>{step.status.replaceAll('_', ' ')}</TraceDescription>}
          </TraceLine>
          <p className="investigation-plan-outcome">{step.outcome}</p>
          {step.dependencies.length > 0 && <p className="investigation-plan-dependency">After {step.dependencies.join(', ')}</p>}
          {step.status === 'succeeded' && resultStepIds.includes(step.id) && <Button type="button" variant="ghost" size="xs" onClick={() => onViewResult(step.id)}>View result</Button>}
          {!inactive && !historical && !draftVisible && !state.objective_stale && onSuggestStep &&
            ['awaiting_review', 'failed', 'cancelled', 'interrupted'].includes(step.status) &&
            state.model_requests_used < state.model_requests_limit &&
            <Button type="button" variant="ghost" size="xs" disabled={busy} onClick={() => onSuggestStep(step.id, step.title)}>Suggest operation</Button>}
        </div>)}
        {!steps.length && <p className="investigation-plan-empty">{inactive ? 'This historical investigation has no accepted plan.' : 'Add ordered analytical steps, then review and accept the draft.'}</p>}
      </Trace></TraceCollapsibleContent>
    </TraceCollapsible></Trace>
    {draftActionable && <div className="investigation-plan-decisions">
      <Button type="button" size="small" variant="ghost" disabled={busy} onClick={() => setEditing(true)}>Edit</Button>
      <Button type="button" size="small" variant="secondary" disabled={busy} onClick={() => void mutate(state.investigation_id, 'decide_investigation_plan_v2', { draftId: draft!.id, accept: false })}>Reject</Button>
      <Button type="button" size="small" variant="secondary" disabled={busy} onClick={() => void mutate(state.investigation_id, 'decide_investigation_plan_v2', { draftId: draft!.id, accept: true })}><Check/> Accept plan</Button>
    </div>}
    {!draftVisible && !current && !inactive && <Button type="button" size="small" variant="ghost" onClick={() => setEditing(true)}><Plus/> Draft plan</Button>}
    {!draftVisible && !current && canGenerate && <Button type="button" size="small" variant="secondary" onClick={onGenerate}>Suggest plan</Button>}
    <p className="investigation-plan-limits">{state.steps_used}/{state.steps_limit} steps · {state.revisions.length}/{state.revisions_limit} revisions · {state.model_requests_used}/{state.model_requests_limit} model requests{terminalLabel ? ` · ${terminalLabel}` : ''}</p>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {editing && !inactive && <PlanEditor key={draft?.id ?? current?.id ?? 'new'} state={state} busy={busy} onClose={() => setEditing(false)}
      onSave={input => { void mutate(state.investigation_id, 'propose_investigation_plan_v2', { input }).then(saved => { if (saved) { setEditing(false); setViewVersion(null); } }); }}/>}
    {objectiveEdit && !inactive && <Dialog open onOpenChange={open => { if (!open && !busy) setObjectiveEdit(false); }}><DialogContent>
      <DialogHeader><DialogTitle>Edit investigation objective</DialogTitle></DialogHeader><DialogBody>
        <Textarea aria-label="Investigation objective" rows={4} maxLength={4000} value={objectiveText} disabled={busy} onChange={event => setObjectiveText(event.target.value)}/>
        <p className="investigation-plan-limits">Changing the objective makes the accepted plan stale until you accept a revision.</p>
      </DialogBody><DialogFooter><Button type="button" variant="ghost" onClick={() => setObjectiveEdit(false)} disabled={busy}>Cancel</Button>
        <Button type="button" variant="primary" disabled={!objectiveText.trim() || objectiveText.trim() === state.objective} loading={busy}
          onClick={() => { void mutate(state.investigation_id, 'revise_investigation_objective_v1', { objective: objectiveText }).then(saved => { if (saved) setObjectiveEdit(false); }); }}>Save objective</Button>
      </DialogFooter></DialogContent></Dialog>}
    {!inactive && <ConfirmationDialog open={cancelOpen} title="Cancel investigation?" description="The plan and completed evidence remain available, but this investigation becomes read-only."
      confirmLabel="Cancel investigation" destructive busy={busy} onCancel={() => setCancelOpen(false)}
      onConfirm={() => { void mutate(state.investigation_id, 'cancel_investigation_plan_v2', {}).then(saved => { if (saved) setCancelOpen(false); }); }}/>}
  </section>;
}
