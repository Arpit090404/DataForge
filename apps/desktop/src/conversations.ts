import { useLayoutEffect, useRef, useState } from 'react';
import { Channel, invoke } from '@tauri-apps/api/core';
import type { ContextEvidence, ContextSelection } from './chatContext';
import { visibleMentionText } from './chatMentions';
import { useCodexCapabilities } from './codexCapabilities';
import type { ChatConfiguration } from './aiProvidersStatus';

export type ConversationCitation = { evidence_id: string; verified: boolean; selection: ContextSelection | null; label: string | null; status: string | null };

export type ConversationSummary = {
  configuration?: ChatConfiguration | null;
  id: string;
  project_id: string;
  investigation_id: string;
  title: string;
  created_at: string;
  updated_at: string;
};

export type ConversationMessage = {
  id: string;
  conversation_id: string;
  turn_id: string;
  sequence: number;
  schema_version: number;
  role: 'user' | 'assistant';
  status: 'saved';
  text: string;
  created_at: string;
  citations: ConversationCitation[];
};

export type ConversationTurn = {
  id: string;
  conversation_id: string;
  sequence: number;
  schema_version: number;
  status: 'local_only' | 'prepared' | 'running' | 'cancel_requested' | 'completed' | 'failed' | 'cancelled' | 'interrupted' | 'outcome_unknown';
  created_at: string;
  updated_at: string;
  request_origin?: 'analyst' | 'plan_tool';
  purpose?: 'ask' | 'analyze' | 'plan' | 'step_proposal' | 'progress' | 'synthesis' | 'local_note' | 'investigation_objective';
  analysis_handoff?: { schema_version: 1; kind: 'analysis_needed'; reason?: string };
  trace?: TraceActivity[];
};

export type Operation = { itemId: string; kind: string; title: string; detail?: string | null; durationMs?: number | null;
  status: 'running' | 'waiting' | 'completed' | 'failed' | 'granted' | 'denied' | 'interrupted' };
export function mergeCheckpoint<T extends TraceActivity>(items: T[], next: T): T[] {
  if (next.kind !== 'operation') return items.some(item => item.kind === next.kind) ? items : [...items, next];
  const op = next.operation;
  const index = items.findIndex(item => item.kind === 'operation' && item.operation.itemId === op.itemId);
  if (index < 0) return [...items, next];
  const old = items[index];
  if (old.kind === 'operation' && !['running', 'waiting'].includes(old.operation.status) &&
      ['running', 'waiting'].includes(op.status)) return items;
  return items.map((item, i) => i === index ? next : item);
}

export type TraceCheckpoint = { kind: 'operation'; operation: Operation } | { kind: 'context_pinned'; records: number }
  | { kind: 'provider_started' | 'response_received' };

export type TraceActivity = TraceCheckpoint
  | { kind: 'native_turn' | 'activity_limited' }
  | { kind: 'reasoning_summary'; text: string }
  | { kind: 'proposal_validated'; count: number }
  | { kind: 'plan_draft_validated' | 'recommendation_validated' | 'synthesis_validated' }
  | { kind: 'issue'; message: string };

type Conversation = ConversationSummary & { messages: ConversationMessage[]; turns: ConversationTurn[] };

export type TurnDisclosure = {
  token: string;
  model: string;
  effort?: string;
  text: string;
  recipient: string;
  includes_history: boolean;
  evidence?: ContextEvidence[];
  expires_in_seconds?: number;
  preparation_ms?: number;
  evidence_preparation_ms?: number;
};

type TurnStage = 'subscription_check' | 'subscription_admitted' | 'context_saved' | 'provider_starting';
export type NativeAgentStatus = {
  enabled: boolean; provider: string; account: string | null; permission_scope: string;
  disclosure_key: string | null; blocker?: string | null;
  models: import('./aiProvidersStatus').CodexModel[];
};
type NativePermission = { kind: 'native_permission'; approval_id: string; summary: string; allow_once: boolean };
type NativePlan = { kind: 'native_plan'; explanation: string | null; steps: { step: string; status: string }[] };
type NativeTurnInput = { model: string; effort: string; planMode: boolean; disclosureKey: string };
type TurnEvent = { kind: 'progress'; text: string } | { kind: 'waiting' } | { kind: 'stage'; stage: Exclude<TurnStage, 'subscription_check'> }
  | { kind: 'activity'; activity: TraceCheckpoint }
  | { kind: 'timing'; phase: 'admission' | 'claim' | 'first_provider_event' | 'provider_startup'; elapsed_ms: number }
  | { kind: 'native_delta' | 'native_text_snapshot'; item_id: string; text: string } | NativePlan | NativePermission
  | { kind: 'native_results_changed' }
  | { kind: 'native_permission_resolved'; approval_id: string };
type ReplyRequest = { token: string; id: string; projectId: string; ready: boolean; stopping: boolean; terminal?: boolean;
  approval?: NativePermission; decidingApproval?: string };
type ActiveReply = ReplyRequest & { question: string; attachments: string[]; stage: TurnStage; startedAt: number;
  origin: 'analyst' | 'plan_tool'; purpose: 'ask' | 'analyze' | 'plan' | 'step_proposal' | 'progress' | 'synthesis';
  trace: TraceCheckpoint[]; native?: { parts: { id: string; text: string }[]; plan?: NativePlan; resultsRevision: number } };
type LocalSubmission = { id: string; token: string; question: string; attachments: string[]; startedAt: number };

export function recordChatTiming(phase: string, elapsed?: number) {
  if (elapsed === undefined || !Number.isFinite(elapsed) || elapsed < 0) return;
  const name = `dataforge.chat.${phase}`;
  performance.clearMeasures(name);
  performance.measure(name, { start: Math.max(0, performance.now() - elapsed), duration: elapsed });
}

export function conversationError(failure: unknown): string {
  if (failure && typeof failure === 'object' && 'message' in failure && typeof failure.message === 'string') {
    return failure.message;
  }
  return 'Codex could not finish this request.';
}

export function conversationErrorCode(failure: unknown): string | undefined {
  if (failure && typeof failure === 'object' && 'code' in failure && typeof failure.code === 'string') {
    return failure.code;
  }
}

function savedSelection(projectId: string) {
  try { return localStorage.getItem(`dataforge.chat.selection.${projectId}`); }
  catch { return null; }
}

export function useConversations(projectId: string | undefined, projectSession: number, reportError: (error: unknown) => void) {
  const { configuration: defaults } = useCodexCapabilities();
  const [savingConfiguration, setSavingConfiguration] = useState(false);
  const [list, setList] = useState<ConversationSummary[]>([]);
  const [active, setActive] = useState<Conversation | null>(null);
  const [pending, setPending] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const [reload, setReload] = useState(0);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [reply, setReply] = useState<ActiveReply | null>(null);
  const [replyError, setReplyError] = useState<{ id: string; message: string; code?: string; nativeTurnId?: string } | null>(null);
  const [localSubmission, setLocalSubmission] = useState<LocalSubmission | null>(null);
  const replyRequest = useRef<ReplyRequest | null>(null);
  const generation = useRef(0);
  const locked = useRef(false);
  const submission = useRef<{ conversationId: string; text: string; messageId: string } | null>(null);
  const report = useRef(reportError);
  report.current = reportError;

  useLayoutEffect(() => {
    const current = ++generation.current;
    setSavingConfiguration(false);
    setList([]);
    setActive(null);
    setDrafts({});
    setReply(null);
    setReplyError(null);
    setLocalSubmission(null);
    replyRequest.current = null;
    setLoadError(false);
    submission.current = null;
    locked.current = !!projectId;
    setPending(!!projectId);
    if (!projectId) return;

    async function load() {
      try {
        const items = await invoke<ConversationSummary[]>('list_conversations_v1', { projectId });
        if (current !== generation.current) return;
        setList(items);
        const lastId = savedSelection(projectId!);
        const selected = items.find(item => item.id === lastId) ?? items[0];
        if (!selected) return;
        const detail = await invoke<Conversation>('open_conversation_v1', { projectId, id: selected.id });
        if (current === generation.current) setActive(detail);
      } catch (error) {
        if (current === generation.current) {
          setLoadError(true);
          report.current(error);
        }
      } finally {
        if (current === generation.current) {
          locked.current = false;
          setPending(false);
        }
      }
    }

    void load();
    return () => { generation.current += 1; };
  }, [projectId, projectSession, reload]);

  function select(detail: Conversation | null) {
    setActive(previous => previous && detail && previous.id === detail.id && previous.configuration
      ? { ...detail, configuration: previous.configuration } : detail);
    try {
      const key = `dataforge.chat.selection.${projectId}`;
      if (detail) localStorage.setItem(key, detail.id);
      else localStorage.removeItem(key);
    } catch { /* Conversation storage does not depend on UI preferences. */ }
  }

  function updateSummary(item: ConversationSummary) {
    const { id, project_id, investigation_id, title, created_at, updated_at, configuration } = item;
    setList(previous => [{ id, project_id, investigation_id, title, created_at, updated_at, configuration }, ...previous.filter(entry => entry.id !== id)]);
  }

  const needsDefaults = !pending && list.some(item => item.configuration === null);
  const defaultModel = defaults?.model;
  const defaultEffort = defaults?.effort;
  useLayoutEffect(() => {
    if (!projectId || !needsDefaults || !defaultModel || defaultEffort === undefined) return;
    const current = generation.current;
    const configuration = { model: defaultModel, effort: defaultEffort };
    void invoke('set_conversation_configuration_v1', { projectId, id: null, configuration }).then(() => {
      if (current !== generation.current) return;
      setList(items => items.map(item => item.configuration === null ? { ...item, configuration } : item));
      setActive(item => item?.configuration === null ? { ...item, configuration } : item);
    }, error => { if (current === generation.current) report.current(error); });
  }, [projectId, projectSession, needsDefaults, defaultModel, defaultEffort]);

  function saveConfiguration(configuration: ChatConfiguration) {
    if (!projectId || !active || savingConfiguration) return;
    const id = active.id;
    const current = generation.current;
    setSavingConfiguration(true);
    void invoke('set_conversation_configuration_v1', { projectId, id, configuration }).then(() => {
      if (current !== generation.current) return;
      setList(items => items.map(item => item.id === id ? { ...item, configuration } : item));
      setActive(item => item?.id === id ? { ...item, configuration } : item);
    }, error => { if (current === generation.current) report.current(error); })
      .finally(() => { if (current === generation.current) setSavingConfiguration(false); });
  }

  async function run<T>(command: string, args: Record<string, unknown>, apply: (value: T) => void, onError = report.current) {
    if (!projectId || locked.current) return;
    const current = generation.current;
    locked.current = true;
    setPending(true);
    try {
      const result = await invoke<T>(command, { projectId, ...args });
      if (current === generation.current) apply(result);
    } catch (error) {
      if (current === generation.current) onError(error);
    } finally {
      if (current === generation.current) {
        locked.current = false;
        setPending(false);
      }
    }
  }

  const draft = active ? drafts[active.id] ?? '' : '';
  const liveDraft = useRef({ projectId, id: active?.id, draft });
  liveDraft.current = { projectId, id: active?.id, draft };
  function submit() {
    if (!active || !draft.trim() || locked.current) return;
    const id = active.id;
    const text = draft;
    const prior = submission.current;
    const messageId = prior?.conversationId === id && prior.text === text ? prior.messageId : crypto.randomUUID();
    submission.current = { conversationId: id, text, messageId };
    return run<Conversation>('save_conversation_message_v1', { id, text, messageId }, detail => {
      updateSummary(detail);
      select(detail);
      setDrafts(previous => ({ ...previous, [id]: '' }));
      submission.current = null;
    });
  }

  function startReply(id: string, question: string, disclosure: TurnDisclosure, automaticReloadDisabled: boolean,
    attachments: string[] = [], originalDraft = question, onContextPinned?: () => void, scoped = false,
    origin: ActiveReply['origin'] = 'analyst', purpose: ActiveReply['purpose'] = 'ask', preserveDraft = false) {
    return runReply(id, question, disclosure.token, { acknowledgedDisclosure: !scoped,
      automaticReloadDisabled: scoped ? false : automaticReloadDisabled }, attachments, originalDraft, onContextPinned,
      origin, purpose, preserveDraft, scoped || automaticReloadDisabled);
  }

  function startNativeReply(id: string, question: string, native: NativeTurnInput) {
    return runReply(id, question, crypto.randomUUID(), { ...native, text: question }, [], question,
      undefined, 'analyst', 'ask', false, true, true);
  }

  function runReply(id: string, question: string, token: string, outbound: Record<string, unknown>,
    attachments: string[], originalDraft: string, onContextPinned: (() => void) | undefined,
    origin: ActiveReply['origin'], purpose: ActiveReply['purpose'], preserveDraft: boolean,
    canDispatch: boolean, native = false) {
    const consumesDraft = origin === 'analyst' && !preserveDraft;
    if (!projectId || liveDraft.current.projectId !== projectId || liveDraft.current.id !== id || locked.current ||
      (consumesDraft && liveDraft.current.draft !== originalDraft) || !canDispatch) return false;
    const current = generation.current;
    const request: ReplyRequest = { token, id, projectId, ready: false, stopping: false };
    let contextPinned = false;
    const reconcileContext = () => {
      if (!contextPinned) { contextPinned = true; onContextPinned?.(); }
    };
    replyRequest.current = request;
    setReply({ ...request, question, attachments, stage: native ? 'provider_starting' : 'subscription_check',
      startedAt: Date.now(), origin, purpose, trace: [], native: native ? { parts: [], resultsRevision: 0 } : undefined });
    setReplyError(null);
    if (consumesDraft) setDrafts(previous => ({ ...previous, [id]: '' }));
    const events = new Channel<TurnEvent>(event => {
      if (current !== generation.current || replyRequest.current !== request || request.terminal) return;
      if (event.kind === 'timing') {
        recordChatTiming(event.phase, event.elapsed_ms);
        return;
      }
      const becameReady = !request.ready;
      request.ready = true;
      if (native && event.kind === 'native_permission') request.approval = event;
      if (event.kind === 'native_permission_resolved' && request.approval?.approval_id === event.approval_id) {
        request.approval = undefined;
        request.decidingApproval = undefined;
      }
      setReply(previous => {
        if (previous?.token !== request.token) return previous;
        if (previous.native && (event.kind === 'native_delta' || event.kind === 'native_text_snapshot')) {
          const parts = previous.native.parts;
          const part = parts.find(item => item.id === event.item_id);
          if (part) return { ...previous, ready: true, native: { ...previous.native, parts: parts.map(item =>
            item === part ? { ...item, text: event.kind === 'native_delta' ? item.text + event.text : event.text } : item) } };
          return { ...previous, ready: true, native: { ...previous.native, parts: [...parts, { id: event.item_id, text: event.text }] } };
        }
        if (previous.native && event.kind === 'native_plan') return { ...previous, ready: true, native: { ...previous.native, plan: event } };
        if (previous.native && event.kind === 'native_results_changed') return {
          ...previous, ready: true, native: { ...previous.native, resultsRevision: previous.native.resultsRevision + 1 },
        };
        if (previous.native && (event.kind === 'native_permission' || event.kind === 'native_permission_resolved'))
          return { ...previous, ready: true, approval: request.approval, decidingApproval: request.decidingApproval };
        if (event.kind === 'activity') {
          const activity = event.activity;
          if (!['operation', 'context_pinned', 'provider_started', 'response_received'].includes(activity.kind)) return previous;
          return { ...previous, ready: true, trace: mergeCheckpoint(previous.trace, activity) };
        }
        const stage = event.kind === 'waiting' ? (native ? 'provider_starting' : 'subscription_check') : event.kind === 'stage' ? event.stage : previous.stage;
        return previous.ready && previous.stage === stage ? previous : { ...previous, ready: true, stage };
      });
      if (becameReady && request.stopping) void sendStop(request, current);
      if (event.kind === 'stage' && event.stage === 'context_saved') {
        reconcileContext();
        void invoke<Conversation>('open_conversation_v1', { projectId, id }).then(detail => {
          if (current === generation.current && replyRequest.current === request && !request.terminal) {
            updateSummary(detail);
            select(detail);
          }
        }).catch(() => { /* The terminal read will reconcile this turn. */ });
      }
    });
    locked.current = true;
    setPending(true);
    void (async () => {
      try {
        const detail = await invoke<Conversation>(native ? 'start_native_conversation_turn_v1' : 'start_conversation_turn_v1', {
          projectId, id, token: request.token, ...outbound, events,
        });
        request.terminal = true;
        if (current !== generation.current) return;
        updateSummary(detail);
        select(detail);
        if (detail.turns.some(turn => turn.id === request.token)) reconcileContext();
        if (consumesDraft && !detail.turns.some(turn => turn.id === request.token)) {
          setDrafts(previous => ({ ...previous, [id]: previous[id] || originalDraft }));
        }
      } catch (failure) {
        request.terminal = true;
        if (current !== generation.current) return;
        setReplyError({ id, message: conversationError(failure), code: conversationErrorCode(failure),
          nativeTurnId: native ? request.token : undefined });
        try {
          const detail = await invoke<Conversation>('open_conversation_v1', { projectId, id });
          if (current !== generation.current) return;
          updateSummary(detail);
          select(detail);
          if (detail.turns.some(turn => turn.id === request.token)) reconcileContext();
          if (consumesDraft && !detail.turns.some(turn => turn.id === request.token)) {
            setDrafts(previous => ({ ...previous, [id]: previous[id] || originalDraft }));
          }
        } catch {
          if (current === generation.current && consumesDraft) setDrafts(previous => ({ ...previous, [id]: previous[id] || originalDraft }));
        }
      } finally {
        if (current === generation.current) { locked.current = false; setPending(false); }
      if (current !== generation.current || replyRequest.current !== request) return;
      replyRequest.current = null;
      setReply(null);
      }
    })();
    return true;
  }

  async function stopReply() {
    const request = replyRequest.current;
    if (!request || request.id !== active?.id || request.projectId !== projectId || request.stopping) return;
    const current = generation.current;
    request.stopping = true;
    setReply(previous => previous?.token === request.token ? { ...previous, stopping: true } : previous);
    setReplyError(null);
    if (request.ready) await sendStop(request, current);
  }

  async function resolveNativePermission(approvalId: string, decision: 'allow_once' | 'deny') {
    const request = replyRequest.current;
    if (!request || request.id !== active?.id || request.projectId !== projectId || request.stopping || request.decidingApproval ||
      request.approval?.approval_id !== approvalId || decision === 'allow_once' && !request.approval.allow_once) return;
    const current = generation.current;
    request.decidingApproval = approvalId;
    setReply(previous => previous?.token === request.token ? { ...previous, decidingApproval: approvalId } : previous);
    try {
      await invoke('resolve_native_conversation_permission_v1', {
        projectId: request.projectId, id: request.id, token: request.token, approvalId, decision,
      });
    } catch (failure) {
      if (generation.current !== current || replyRequest.current !== request || request.approval?.approval_id !== approvalId) return;
      request.decidingApproval = undefined;
      setReply(previous => previous?.token === request.token ? { ...previous, decidingApproval: undefined } : previous);
      setReplyError({ id: request.id, message: conversationError(failure) });
    }
  }

  async function sendStop(request: ReplyRequest, current: number) {
    try {
      await invoke('stop_conversation_turn_v1', { projectId: request.projectId, id: request.id, token: request.token });
    } catch (failure) {
      if (current !== generation.current || replyRequest.current !== request) return;
      request.stopping = false;
      setReply(previous => previous?.token === request.token ? { ...previous, stopping: false } : previous);
      setReplyError({ id: request.id, message: conversationError(failure) });
    }
  }

  return {
    list, active, pending: pending || savingConfiguration, draft, loadError, saveConfiguration, savingConfiguration,
    localSubmission: localSubmission?.id === active?.id ? localSubmission : null,
    reply: reply?.id === active?.id && reply?.projectId === projectId ? reply : null,
    replyError: replyError?.id === active?.id ? replyError : null,
    startReply, startNativeReply, resolveNativePermission, stopReply,
    setContext: (id: string, selections: ContextSelection[], after: () => void, onError: (error: unknown) => void) => {
      if (active?.id === id) return run<void>('set_conversation_context_v1', { id, selections }, after, onError);
    },
    retryLoad: () => setReload(value => value + 1),
    setDraft: (text: string) => { if (active) setDrafts(previous => ({ ...previous, [active.id]: text })); },
    create: () => run<Conversation>('create_conversation_v1', { defaults }, detail => { updateSummary(detail); select(detail); setLoadError(false); }),
    createPlan: async (conversationId: string, objective: string, after: () => void, onError: (error: unknown) => void,
      attachments: string[] = []) => {
      if (!projectId || active?.id !== conversationId || locked.current) return;
      const title = Array.from(visibleMentionText(objective).trim()).slice(0, 120).join('');
      const current = generation.current;
      locked.current = true;
      setPending(true);
      const prior = submission.current;
      const messageId = prior?.conversationId === conversationId && prior.text === objective ? prior.messageId : crypto.randomUUID();
      submission.current = { conversationId, text: objective, messageId };
      setLocalSubmission({ id: conversationId, token: messageId, question: objective, attachments, startedAt: Date.now() });
      setDrafts(previous => ({ ...previous, [conversationId]: '' }));
      try {
        await invoke('create_investigation_plan_v2', { projectId, conversationId, title, objective, messageId });
        if (current !== generation.current) return;
        const detail = await invoke<Conversation>('open_conversation_v1', { projectId, id: conversationId });
        if (current !== generation.current) return;
        updateSummary(detail); select(detail);
        submission.current = null;
        after();
      } catch (cause) {
        if (current !== generation.current) return;
        // A failed transport can follow a committed local save. Reconcile before offering recovery.
        try {
          const detail = await invoke<Conversation>('open_conversation_v1', { projectId, id: conversationId });
          if (current !== generation.current) return;
          updateSummary(detail); select(detail);
          if (detail.messages.some(message => message.id === messageId)) { submission.current = null; after(); return; }
        } catch { /* Preserve the exact draft for a deliberate retry with the same idempotency key. */ }
        if (current === generation.current) {
          setDrafts(previous => ({ ...previous, [conversationId]: previous[conversationId] || objective }));
          onError(cause);
        }
      } finally {
        if (current === generation.current) { locked.current = false; setPending(false); setLocalSubmission(null); }
      }
    },
    open: (id: string) => {
      if (active?.id !== id) return run<Conversation>('open_conversation_v1', { id }, detail => { select(detail); setLoadError(false); });
    },
    rename: (id: string, title: string, after: () => void, onError: (error: unknown) => void) =>
      run<ConversationSummary>('rename_conversation_v1', { id, title }, summary => {
        updateSummary(summary);
        setActive(current => current?.id === id ? { ...current, ...summary } : current);
        after();
      }, onError),
    remove: (id: string, after: () => void, onError: (error: unknown) => void) =>
      run<void>('delete_conversation_v1', { id }, () => {
        setList(previous => previous.filter(item => item.id !== id));
        setDrafts(previous => {
          const remaining = { ...previous };
          delete remaining[id];
          return remaining;
        });
        if (active?.id === id) select(null);
        after();
      }, onError),
    submit,
  };
}

export type Conversations = ReturnType<typeof useConversations>;
