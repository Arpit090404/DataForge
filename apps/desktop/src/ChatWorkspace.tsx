import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowDown, ArrowUp, Check, ChevronDown, Copy, Ellipsis, Info, MessageSquare, Pencil, Plus, RotateCcw, ShieldCheck, Square, Trash2 } from 'lucide-react';
import { ChatContextAttachments, ChatContextPicker } from './ChatContextPicker';
import { ChatPersistentSources } from './ChatPersistentSources';
import { ChatMentionComposer } from './ChatMentionComposer';
import { datasetMentions, mentionToken, MentionText, visibleMentionText } from './chatMentions';
import { CitedMarkdown, type NavigateEvidence } from './ChatCitation';
import { Markdown } from './Markdown';
import { NativeChatResult, useNativeResults, type NativeResult } from './NativeChatResult';
import { ChatProposal, useChatProposals, type AnalyticalProposal } from './ChatProposal';
import { CompleteInvestigation, InvestigationPlan, InvestigationRecommendation, useInvestigationPlans, type PlanEntry, type Synthesis } from './InvestigationPlan';
import { planRequestLabel, type PlanRequestState, type PlanToolAction } from './PlanTool';
import { ChatTurnContext } from './ChatTurnContext';
import { contextKey, useChatContext, usePersistentChatContext, type ContextOption } from './chatContext';
import { conversationError, conversationErrorCode, recordChatTiming, type NativeAgentStatus, type TurnDisclosure } from './conversations';
import type { Conversations, ConversationMessage, ConversationSummary, ConversationTurn } from './conversations';
import { ConversationDisclosureDialog, type DisclosureMode } from './ConversationDisclosureDialog';
import { ConversationScopeDialog, ConversationScopeIndicator, type ScopeStatus } from './ConversationScope';
import { admissionMessage, DEFAULT_CHAT_EFFORT, effortLabel, type ChatConfiguration } from './aiProvidersStatus';
import { refreshCodexCapabilities, useCodexCapabilities } from './codexCapabilities';
import { Button, IconButton } from './components/ui/button';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { Combobox, ComboboxContent, ComboboxItem, ComboboxList, ComboboxTrigger } from './components/ui/combobox';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from './components/ui/context-menu';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator,
  DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from './components/ui/empty';
import { Input } from './components/ui/input';
import { Item, ItemActions, ItemContent, ItemDescription } from './components/ui/item';
import { ChoiceSelect } from './components/ui/select';
import { Spinner } from './components/ui/spinner';
import { InputGroup, InputGroupAddon, InputGroupButton } from './components/ui/prompt-input/input-group';
import { Bubble, BubbleContent } from './components/ui/bubble';
import { Message, MessageContent, MessageFooter } from './components/ui/message';
import { Tooltip, TooltipContent, TooltipTrigger } from './components/ui/tooltip';
import { MessageScroller, MessageScrollerContent, MessageScrollerItem, MessageScrollerProvider, MessageScrollerViewport } from './components/ui/message-scroller';
import { SidebarMenu, SidebarMenuButton, SidebarMenuItem } from './components/ui/sidebar';
import { TurnActivityTrace, type SavedRationale } from './ChatTurnTrace';

type ChatActions = Conversations & { start: () => void };
type OutboundDraft = { id: string; investigationId?: string; question: string; mode: DisclosureMode;
  targetStepId?: string; regenerateFrom?: string; originalDraft?: string; handoffTurnId?: string; requestOrigin?: 'analyst' | 'plan_tool';
  presentationId?: string };
type OutboundRequest = OutboundDraft & { configuration: ChatConfiguration; modelLabel: string };
type PendingSend = { token: string; question: string; attachments: string[]; mode: DisclosureMode; startedAt: number; sentAt: number };
type Edit = { kind: 'rename' | 'delete'; item: ConversationSummary };
const chatModes = [
  { value: 'ask', label: 'Ask' },
  { value: 'analyze', label: 'Analyze' },
  { value: 'investigate', label: 'Investigate' },
] as const;

const ChatResponse = memo(function ChatResponse(props: Parameters<typeof CitedMarkdown>[0]) {
  return <div className="chat-response"><CitedMarkdown {...props}/></div>;
});

function MessageAction({ label, disabled, onClick, children }: {
  label: string; disabled?: boolean; onClick: () => void; children: ReactNode;
}) {
  const button = <Button type="button" variant="ghost" size="xs" className="chat-message-action" aria-label={label}
    disabled={disabled} onClick={onClick}>{children}</Button>;
  return <Tooltip>{disabled ? <TooltipTrigger render={<span className="chat-message-action-wrap"/>}>{button}</TooltipTrigger>
    : <TooltipTrigger render={button}/>}<TooltipContent>{label}</TooltipContent></Tooltip>;
}

function MessageActions({ text, createdAt, user, canEdit, canRegenerate, onEdit, onRegenerate, pendingLabel }: {
  text: string; createdAt: string; user: boolean; canEdit: boolean; canRegenerate?: boolean;
  onEdit: () => void; onRegenerate: () => void;
  pendingLabel?: string;
}) {
  const [copied, setCopied] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);
  const timer = useRef<number | null>(null);
  useEffect(() => () => { if (timer.current !== null) window.clearTimeout(timer.current); }, []);
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true); setCopyFailed(false);
    } catch { setCopied(false); setCopyFailed(true); }
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => { setCopied(false); setCopyFailed(false); }, 2000);
  }
  return <MessageFooter className="chat-message-footer">
    <time dateTime={createdAt} title={new Date(createdAt).toLocaleString()}>
      {new Date(createdAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}
    </time>
    {pendingLabel && <span role="status" className="inline-flex items-center gap-1">
      {pendingLabel === 'Preparing' && <Spinner aria-hidden="true" className="motion-reduce:animate-none"/>}{pendingLabel}
    </span>}
    <span className="chat-message-actions">
      <MessageAction label={copyFailed ? 'Copy failed' : copied ? 'Copied' : 'Copy message'} onClick={() => void copy()}>
        {copied ? <Check aria-hidden="true"/> : <Copy aria-hidden="true"/>}
      </MessageAction>
      {user ? <MessageAction label={canEdit ? 'Edit message in composer' : 'Finish the current draft to edit'}
        disabled={!canEdit} onClick={onEdit}><Pencil aria-hidden="true"/></MessageAction>
        : canRegenerate !== undefined && <MessageAction label={canRegenerate ? 'Regenerate as a new turn' : 'Finish the current draft to regenerate'}
          disabled={!canRegenerate} onClick={onRegenerate}><RotateCcw aria-hidden="true"/></MessageAction>}
    </span>
    <span className="sr-only" role="status">{copied ? 'Copied to clipboard' : copyFailed ? 'Copy failed' : ''}</span>
  </MessageFooter>;
}

export function ChatSidebar({ chat, enabled, visible, search, onOpen, errorMessage }: {
  chat: ChatActions;
  enabled: boolean;
  visible: boolean;
  search: string;
  onOpen: (id: string) => void;
  errorMessage: (error: unknown) => string;
}) {
  const [edit, setEdit] = useState<Edit | null>(null);
  const [title, setTitle] = useState('');
  const [error, setError] = useState('');

  function editConversation(kind: Edit['kind'], item: ConversationSummary) {
    setEdit({ kind, item });
    setTitle(item.title);
    setError('');
  }

  const close = () => setEdit(null);
  const failed = (cause: unknown) => setError(errorMessage(cause));

  const term = search.trim().toLowerCase();
  const matches = chat.list.filter(item => item.title.toLowerCase().includes(term));

  return <>
    <div className="sidebar-menu-row">
      <h2 className="chat-sidebar-heading">Chats</h2>
      <Button size="small" variant="ghost" aria-label="New conversation" disabled={!enabled || chat.pending} onClick={chat.start}><Plus aria-hidden="true"/>New chat</Button>
    </div>
    <SidebarMenu aria-label="Conversations">
      {matches.map(item => {
        const current = visible && item.id === chat.active?.id;
        return <ContextMenu key={item.id}><ContextMenuTrigger render={<SidebarMenuItem/>} className={`chat-sidebar-item${current ? ' selected' : ''}`}>
          <SidebarMenuButton aria-current={current ? 'true' : undefined} title={item.title} disabled={chat.pending} onClick={() => onOpen(item.id)}>
            <span>{item.title}</span>
          </SidebarMenuButton>
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button variant="icon" aria-label={`Actions for ${item.title}`} disabled={chat.pending}/>}><Ellipsis aria-hidden="true"/></DropdownMenuTrigger>
            <DropdownMenuContent>
              <DropdownMenuItem onClick={() => editConversation('rename', item)}><Pencil aria-hidden="true"/> Rename</DropdownMenuItem>
              <DropdownMenuItem destructive onClick={() => editConversation('delete', item)}><Trash2 aria-hidden="true"/> Delete</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </ContextMenuTrigger><ContextMenuContent>
          <ContextMenuItem onClick={() => onOpen(item.id)}>Open conversation</ContextMenuItem>
          <ContextMenuItem onClick={() => editConversation('rename', item)}>Rename</ContextMenuItem>
          <ContextMenuItem destructive onClick={() => editConversation('delete', item)}>Delete</ContextMenuItem>
        </ContextMenuContent></ContextMenu>;
      })}
      {!matches.length && <SidebarMenuItem className="sidebar-menu-empty">
        {chat.pending ? 'Loading chats…' : chat.loadError ? 'Chats unavailable' : term ? 'No matching chats' : 'No conversations yet'}
      </SidebarMenuItem>}
    </SidebarMenu>
    <Dialog open={edit?.kind === 'rename'} onOpenChange={open => { if (!open && !chat.pending) close(); }}>
      <DialogContent>
        <form onSubmit={event => {
          event.preventDefault();
          if (edit && title.trim()) chat.rename(edit.item.id, title, close, failed);
        }}>
          <DialogHeader><DialogTitle>Rename conversation</DialogTitle></DialogHeader>
          <DialogBody>
            <Input aria-label="Conversation title" value={title} onChange={event => setTitle(event.target.value)} maxLength={120} readOnly={chat.pending}/>
            {error && <p className="inline-error" role="alert">{error}</p>}
          </DialogBody>
          <DialogFooter>
            <Button type="button" variant="ghost" disabled={chat.pending} onClick={close}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={!title.trim()} loading={chat.pending}>Save title</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
    <ConfirmationDialog open={edit?.kind === 'delete'} title="Delete conversation?"
      description={error || `“${edit?.item.title ?? ''}” and its saved messages will be permanently deleted.`}
      confirmLabel="Delete conversation" destructive busy={chat.pending} onCancel={close}
      onConfirm={() => { if (edit) chat.remove(edit.item.id, close, failed); }}/>
  </>;
}

type TimelineEntry =
  | { kind: 'plan'; entry: PlanEntry }
  | { kind: 'activity'; turn: ConversationTurn }
  | { kind: 'message'; message: ConversationMessage };

type NativeTimelineEntry = { kind: 'native_result'; result: NativeResult } |
  { kind: 'native_supporting'; turnId: string; results: NativeResult[] };

function appendNativeResults(timeline: TimelineEntry[], results: NativeResult[]): (TimelineEntry | NativeTimelineEntry)[] {
  const finalIndex = new Map<string, number>();
  timeline.forEach((node, index) => {
    if (node.kind === 'activity') finalIndex.set(node.turn.id, index);
    if (node.kind === 'message') finalIndex.set(node.message.turn_id, index);
  });
  const byIndex = new Map<number, NativeResult[]>();
  for (const result of results) {
    const index = finalIndex.get(result.turn_id);
    if (index === undefined) continue;
    const group = byIndex.get(index);
    if (group) group.push(result);
    else byIndex.set(index, [result]);
  }
  return timeline.flatMap((node, index) => {
    const entries: (TimelineEntry | NativeTimelineEntry)[] = [node];
    const supporting: NativeResult[] = [];
    for (const result of byIndex.get(index) ?? []) {
      if (!result.chart && result.preview.presentation === 'supporting') supporting.push(result);
      else entries.push({ kind: 'native_result', result });
    }
    if (supporting.length) entries.push({ kind: 'native_supporting', turnId: supporting[0].turn_id, results: supporting });
    return entries;
  });
}

function buildChatTimeline(
  messages: ConversationMessage[],
  turns: ConversationTurn[],
  entries: PlanEntry[],
  proposals: AnalyticalProposal[],
): TimelineEntry[] {
  const turnById = new Map(turns.map(turn => [turn.id, turn]));
  const base: TimelineEntry[] = messages.map(message => ({ kind: 'message', message }));
  // A single stable activity item survives optimistic, claimed, and terminal reads.
  for (const turn of turns) {
    if (turn.status === 'local_only') continue;
    const index = base.findIndex(node => node.kind === 'message' && ((node.message.turn_id === turn.id && node.message.role === 'assistant') ||
      (turnById.get(node.message.turn_id)?.sequence ?? Infinity) > turn.sequence));
    base.splice(index < 0 ? base.length : index, 0, { kind: 'activity', turn });
  }
  if (!entries.length) return base;
  const firstTurnSeq = new Map<string, number>();
  const recordTurn = (investigationId: string, turnId: string | null | undefined) => {
    if (!turnId) return;
    const seq = turnById.get(turnId)?.sequence;
    if (seq === undefined) return;
    const prev = firstTurnSeq.get(investigationId);
    if (prev === undefined || seq < prev) firstTurnSeq.set(investigationId, seq);
  };
  for (const entry of entries) {
    const investigationId = entry.state.investigation_id;
    for (const draft of entry.state.drafts) recordTurn(investigationId, draft.origin_turn_id);
    for (const rec of entry.state.recommendations ?? []) recordTurn(investigationId, rec.turn_id);
    for (const item of entry.state.syntheses ?? []) recordTurn(investigationId, item.turn_id);
  }
  for (const proposal of proposals) {
    recordTurn(proposal.investigation_id, proposal.turn_id);
  }

  const orderedEntries = [...entries].sort((left, right) =>
    left.header.created_at.localeCompare(right.header.created_at) ||
    left.header.investigation_id.localeCompare(right.header.investigation_id));
  const timeline: TimelineEntry[] = [];
  const seenTurns = new Set<string>();
  let planIdx = 0;
  for (const node of base) {
    if (node.kind === 'plan') continue;
    const turnId = node.kind === 'activity' ? node.turn.id : node.message.turn_id;
    if (!seenTurns.has(turnId)) {
      seenTurns.add(turnId);
      const turn = turnById.get(turnId);
      const turnSeq = turn?.sequence ?? Infinity;
      const turnTimeMs = Date.parse(turn?.created_at ?? (node.kind === 'message' ? node.message.created_at : ''));
      while (planIdx < orderedEntries.length) {
        const entry = orderedEntries[planIdx];
        const planSeq = firstTurnSeq.get(entry.state.investigation_id) ?? Infinity;
        const planTimeMs = Date.parse(entry.header.created_at);
        // Creation time places the plan among ordinary turns; its first owned turn is a hard upper bound.
        const beforeTurn = planSeq <= turnSeq ||
          (Number.isFinite(planTimeMs) && Number.isFinite(turnTimeMs) && planTimeMs < turnTimeMs);
        if (!beforeTurn) break;
        timeline.push({ kind: 'plan', entry });
        planIdx += 1;
      }
    }
    timeline.push(node);
  }
  while (planIdx < orderedEntries.length) {
    timeline.push({ kind: 'plan', entry: orderedEntries[planIdx] });
    planIdx += 1;
  }
  return timeline;
}

export type PlanTarget = { investigationId: string; stepId: string; revisionId: string; proposalId?: string }
  | { investigationId: string; synthesisId: string };

function SynthesisReview({ entry, item, busy, error, onComplete, children }: {
  entry: PlanEntry; item: Synthesis; busy: boolean; error?: string; onComplete: () => Promise<void>; children: ReactNode;
}) {
  const { state, header } = entry;
  const revision = state.revisions.find(candidate => candidate.id === item.revision_id);
  const current = header.active && !state.objective_stale && revision && revision.id === state.revisions.at(-1)?.id &&
    state.investigation_status !== 'archived' && state.investigation_status !== 'completed' && item.status === 'draft';
  const label = item.status === 'accepted' ? 'Accepted synthesis' : item.status === 'superseded' ? 'Superseded synthesis'
    : current ? 'Synthesis draft' : 'Historical synthesis';
  return <section tabIndex={-1} aria-label={label} data-slot="investigation-synthesis"
    data-synthesis-id={item.id} data-investigation-id={state.investigation_id}>
    <p className="investigation-plan-limits">{label}{revision && ` · Revision ${revision.version}`}</p>
    {!item.complete && <p className="investigation-plan-warning">Incomplete investigation. This draft covers completed steps only.</p>}
    {!item.sufficient && <p className="investigation-plan-warning">Insufficient evidence. Review the gaps before requesting another synthesis.</p>}
    {children}
    {error && <p className="inline-error" role="alert">{error}</p>}
    {current && item.complete && item.sufficient && <CompleteInvestigation busy={busy} onComplete={onComplete}/>}
  </section>;
}

export function useChatInvestigation(active: Conversations['active']) {
  const proposals = useChatProposals(active?.project_id, active?.id, active?.updated_at);
  const plans = useInvestigationPlans(active?.project_id, active?.id,
    `${active?.updated_at ?? ''}/${proposals.items.map(item => `${item.id}:${item.run_status ?? item.status}`).join(',')}`);
  const context = useChatContext(active?.project_id, active?.id);
  const persistent = usePersistentChatContext(active?.project_id, active?.id);
  return { proposals, plans, context, persistent };
}

export function ChatWorkspace({ chat, investigation, target, onTargetShown, planAction, onPlanRequestState, datasets, onAddSource, onNavigateEvidence, onNotebookResult,
  onOpenSessionResult, onSessionResultPublished, authorizationAnchorVisible = true }: { chat: ChatActions; investigation: ReturnType<typeof useChatInvestigation>; target?: PlanTarget; onTargetShown?: () => void; datasets: { id: string; name: string }[];
  authorizationAnchorVisible?: boolean;
  planAction?: PlanToolAction; onPlanRequestState?: (serial: number, state?: PlanRequestState) => void;
  onAddSource?: () => void; onNavigateEvidence: NavigateEvidence;
  onNotebookResult: (notebookId: string, blockId: string) => void;
  onOpenSessionResult: (id: string) => void; onSessionResultPublished: (id: string) => void;
}) {
  const active = chat.active;
  const projectId = active?.project_id;
  const [nativeStatus, setNativeStatus] = useState<{ projectId: string; value: NativeAgentStatus }>();
  const [statusFailure, setStatusFailure] = useState<{ projectId: string; message: string }>();
  const [nativeRefresh, setNativeRefresh] = useState(0);
  const [cloudReview, setCloudReview] = useState<'send' | 'details'>();
  const [acknowledgedScope, setAcknowledgedScope] = useState<string>();
  const [nativeMode, setNativeMode] = useState<'ask' | 'plan'>('ask');
  const [nativeModelChoice, setNativeModelChoice] = useState<string>();
  const native = nativeStatus?.projectId === projectId ? nativeStatus?.value : undefined;
  const nativeStatusError = statusFailure?.projectId === projectId ? statusFailure?.message : undefined;
  const nativeEnabled = native?.enabled === true;
  const guardedEnabled = native?.enabled === false;
  const nativeModel = native?.models?.find(item => item.model === nativeModelChoice)
    ?? native?.models?.find(item => item.is_default) ?? native?.models?.[0];
  useEffect(() => {
    if (!projectId) return;
    let current = true;
    setStatusFailure(undefined);
    void invoke<NativeAgentStatus>('native_agent_chat_status_v1', { projectId }).then(value => {
      if (current) setNativeStatus({ projectId, value });
    }, cause => {
      if (current) setStatusFailure({ projectId, message: conversationError(cause) });
    });
    return () => { current = false; };
  }, [projectId, nativeRefresh]);
  useEffect(() => { setCloudReview(undefined); setAcknowledgedScope(undefined); setNativeModelChoice(undefined); setNativeMode('ask'); }, [projectId]);
  const { proposals, plans, context, persistent } = investigation;
  const persistentItems: ContextOption[] = persistent.value?.selected.map(item => ({ selection: item.selection,
    status: item.current_status, label: item.label, detail: item.detail })) ?? [];
  const allContextItems = [...persistentItems, ...(context.value?.selected ?? []).filter(item =>
    !persistentItems.some(saved => contextKey(saved.selection) === contextKey(item.selection)))];
  const activeEntry = plans.activeEntry;
  const activePlan = activeEntry?.state;
  const latestDraft = activePlan?.drafts.at(-1);
  const planBinding = activePlan && JSON.stringify({
    investigationId: activePlan.investigation_id,
    objectiveRevisionId: activePlan.objective_revision_id,
    objectiveStale: activePlan.objective_stale,
    planDigest: activePlan.revisions.at(-1)?.digest,
    latestDraft: latestDraft && [latestDraft.id, latestDraft.status],
    modelRequestsUsed: activePlan.model_requests_used,
    steps: activeEntry?.investigation?.plan_steps.map(step => [step.id, step.status]),
  });
  const contextBinding = JSON.stringify(allContextItems.map(item => [item.selection, item.status, item.limitations]));
  const [pickerOpen, setPickerOpen] = useState(false);
  const [contextError, setContextError] = useState<string>();
  const [analysisRecovery, setAnalysisRecovery] = useState<{ turnId: string; message: string }>();
  const [disclosure, setDisclosure] = useState<OutboundRequest | null>(null);
  const [consentRequest, setConsentRequest] = useState<OutboundRequest | null>(null);
  const currentConsent = useRef(consentRequest);
  currentConsent.current = consentRequest;
  const currentPlanBinding = useRef(planBinding);
  currentPlanBinding.current = planBinding;
  const [scopeStatus, setScopeStatus] = useState<ScopeStatus | null>(null);
  const [scopeReadFailed, setScopeReadFailed] = useState(false);
  const [authorizationOpen, setAuthorizationOpen] = useState(false);
  const [authorizationReason, setAuthorizationReason] = useState<string>();
  const [reuseReviewedGrant, setReuseReviewedGrant] = useState(false);
  const scopeBusy = useRef(false);
  const [exactNext, setExactNext] = useState(false);
  const [preparing, setPreparing] = useState(false);
  const [pendingSend, setPendingSend] = useState<PendingSend | null>(null);
  const pendingSendRef = useRef<PendingSend | null>(null);
  const presentationIds = useRef(new Map<string, string>());
  const [trackedPlanAction, setTrackedPlanAction] = useState<number>();
  const planReplyToken = useRef<string | undefined>(undefined);
  const requestPreparation = useRef<symbol | null>(null);
  const [mode, setMode] = useState<'ask' | 'analyze' | 'investigate'>('ask');
  const [atBottom, setAtBottom] = useState(true);
  const { diagnostic, loading, error: capabilityError, models, configuration, model, issue,
    configurationReady, chooseModel, chooseEffort } = useCodexCapabilities();

  function captureRequest(request: OutboundDraft): OutboundRequest | undefined {
    if (!configurationReady || !configuration || !model) {
      setContextError('Choose a supported Codex model and reasoning effort before sending.');
      return;
    }
    return { ...request, configuration, modelLabel: model.display_name };
  }
  const composer = useRef<HTMLTextAreaElement>(null);
  const prompt = useRef<HTMLDivElement>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const thread = useRef<HTMLDivElement>(null);
  const followBottom = useRef(true);
  const scrollAnimation = useRef<number | null>(null);
  const seen = useRef<{ conversation: string; messages: Set<string>; proposals: Map<string, string> }>({ conversation: '', messages: new Set(), proposals: new Map() });
  const arriving = useRef<{ responses: Set<string>; proposals: Set<string>; results: Set<string> }>({ responses: new Set(), proposals: new Set(), results: new Set() });
  const recentTurn = useRef<string | null>(null);
  const [hiddenDraftToken, setHiddenDraftToken] = useState<string | null>(null);
  const stopButton = useRef<HTMLButtonElement>(null);
  const promptActions = useRef<HTMLButtonElement>(null);
  const priorReply = useRef(false);
  const reply = chat.reply;
  const optimistic = chat.localSubmission ?? (reply?.origin === 'analyst' ? reply : pendingSend);
  const rationaleByTurn = useMemo(() => {
    const result = new Map<string, SavedRationale[]>();
    function add(turnId: string, rationale: SavedRationale) {
      if (rationale.text.trim()) result.set(turnId, [...(result.get(turnId) ?? []), rationale]);
    }
    for (const entry of plans.entries) {
      for (const draft of entry.state.drafts) {
        if (draft.origin_turn_id && draft.source === 'model') add(draft.origin_turn_id, { label: 'Plan rationale', text: draft.input.reason });
      }
      for (const item of entry.state.recommendations ?? []) {
        add(item.turn_id, { label: 'Recommendation rationale', text: item.rationale });
      }
    }
    return result;
  }, [plans.entries]);
  const citationCounts = useMemo(() => new Map((active?.messages ?? []).filter(message => message.role === 'assistant')
    .map(message => [message.turn_id, new Set(message.citations.filter(citation => citation.verified).map(citation => citation.evidence_id)).size])),
  [active?.messages]);
  const nativeResults = useNativeResults(active?.project_id, active?.id, active?.updated_at,
    reply?.native ? reply.token : undefined, reply?.native?.resultsRevision);
  const timeline = useMemo(() => {
    if (!active) return [];
    const turns = [...active.turns];
    const messages = [...active.messages];
    const pendingTurn = reply ?? chat.localSubmission;
    if (pendingTurn && !turns.some(turn => turn.id === pendingTurn.token)) turns.push({
      id: pendingTurn.token, conversation_id: active.id, sequence: (turns.at(-1)?.sequence ?? 0) + 1,
      schema_version: 1, status: chat.localSubmission ? 'local_only' : 'prepared',
      created_at: new Date(pendingTurn.startedAt).toISOString(), updated_at: new Date(pendingTurn.startedAt).toISOString(),
      request_origin: reply?.origin, purpose: reply?.purpose,
    });
    if (optimistic && !messages.some(message => message.turn_id === optimistic.token && message.role === 'user')) messages.push({
      id: optimistic.token, conversation_id: active.id, turn_id: optimistic.token, sequence: (messages.at(-1)?.sequence ?? 0) + 1,
      schema_version: 1, status: 'saved', role: 'user', text: optimistic.question,
      created_at: new Date(optimistic.startedAt).toISOString(), citations: [],
    });
    const base = buildChatTimeline(messages, turns, plans.entries, proposals.items);
    return nativeResults?.results.length ? appendNativeResults(base, nativeResults.results) : base;
  }, [active?.messages, active?.turns, active?.id, reply?.token, chat.localSubmission, pendingSend, plans.entries, proposals.items, nativeResults?.results]);
  const activeIdentity = useRef(`${active?.project_id}:${active?.id}`);
  activeIdentity.current = `${active?.project_id}:${active?.id}`;
  const identity = activeIdentity.current;
  const scopeRead = useRef(0);
  async function refreshScope() {
    if (!active) return;
    const read = ++scopeRead.current;
    const expected = `${active.project_id}:${active.id}`;
    try {
      const status = await invoke<ScopeStatus | null>('get_conversation_scope_v1', { projectId: active.project_id, id: active.id });
      if (activeIdentity.current === expected && read === scopeRead.current) {
        setScopeStatus(status); setScopeReadFailed(false);
      }
    } catch (cause) {
      if (activeIdentity.current === expected && read === scopeRead.current) {
        setScopeReadFailed(true); setContextError(conversationError(cause));
      }
    }
  }
  useEffect(() => { setScopeStatus(null); setScopeReadFailed(false); void refreshScope(); }, [identity, persistent.value?.revision, !!reply]);
  useEffect(() => {
    if (scopeStatus?.status !== 'active') return;
    const delay = Date.parse(scopeStatus.expires_at) - Date.now();
    if (delay <= 0 || !Number.isFinite(delay)) return;
    const timer = window.setTimeout(() => void refreshScope(), delay);
    return () => window.clearTimeout(timer);
  }, [identity, scopeStatus]);

  function clearPendingSend(id?: string) {
    if (id && pendingSendRef.current?.token !== id) return;
    pendingSendRef.current = null;
    setPendingSend(null);
  }

  function submitRequest(draft: OutboundDraft) {
    if (!guardedEnabled) return;
    if (pendingSendRef.current || requestPreparation.current || scopeBusy.current || disclosure || consentRequest) return;
    const request = captureRequest(draft);
    if (!request) return;
    const pending = { token: crypto.randomUUID(), question: request.question, mode: request.mode, startedAt: Date.now(), sentAt: performance.now(),
      attachments: allContextItems.map(item => item.label) };
    pendingSendRef.current = pending;
    followBottom.current = true;
    setPendingSend(pending);
    void beginRequest({ ...request, presentationId: pending.token });
  }

  useLayoutEffect(() => {
    if (pendingSend) recordChatTiming('send_to_dom', performance.now() - pendingSend.sentAt);
  }, [pendingSend]);

  function reconcilePresentation(request: OutboundRequest, token?: string) {
    if (!request.presentationId || pendingSendRef.current?.token !== request.presentationId) return;
    if (token) presentationIds.current.set(token, request.presentationId);
    clearPendingSend(request.presentationId);
  }

  function cancelPreparation() {
    requestPreparation.current = null;
    currentConsent.current = null;
    setPreparing(false);
    clearPendingSend();
    setConsentRequest(null);
    setDisclosure(null);
    setAuthorizationReason(undefined);
    setAuthorizationOpen(false);
    setReuseReviewedGrant(false);
  }

  async function beginRequest(draft: OutboundDraft | OutboundRequest, authorized?: ScopeStatus) {
    const request = 'configuration' in draft ? draft : captureRequest(draft);
    if (!request) return;
    const expected = `${active?.project_id}:${request.id}`;
    if (!active || activeIdentity.current !== expected || chat.pending || reply || requestPreparation.current ||
      scopeBusy.current && !authorized || request.presentationId && pendingSendRef.current?.token !== request.presentationId) return;
    const preparation = Symbol();
    const planned = request.mode !== 'ask' && request.mode !== 'analyze';
    const currentPreparation = () => activeIdentity.current === expected && requestPreparation.current === preparation &&
      (!request.presentationId || pendingSendRef.current?.token === request.presentationId) &&
      (!planned || currentPlanBinding.current === planBinding);
    requestPreparation.current = preparation;
    setPreparing(true);
    try {
      setContextError(undefined);
      setAuthorizationReason(undefined);
      setReuseReviewedGrant(false);
      const outsideScope = exactDisclosureReason(request);
      if (outsideScope || exactNext && !authorized) {
        setAuthorizationReason(outsideScope);
        setExactNext(false); setDisclosure(request); return;
      }
      const standing = authorized ?? await invoke<ScopeStatus | null>('get_conversation_scope_v1', { projectId: active.project_id, id: request.id });
      if (!currentPreparation()) return;
      setScopeStatus(standing ?? null);
      if (standing?.status !== 'active' || standing.remaining <= 0 || standing.model !== request.configuration.model ||
        (standing.effort ?? DEFAULT_CHAT_EFFORT) !== request.configuration.effort) {
        setConsentRequest(request); return;
      }
      const prepared = await invoke<TurnDisclosure>('prepare_scoped_conversation_turn_v1', {
        projectId: active.project_id, id: request.id, grantId: standing.id,
        investigationId: request.investigationId, text: request.question, ...request.configuration,
        replaceThread: false, mode: request.mode, targetStepId: request.targetStepId,
        handoffTurnId: request.handoffTurnId,
        requestOrigin: request.requestOrigin ?? 'analyst',
      });
      if (!currentPreparation()) return;
      recordChatTiming('preparation', prepared.preparation_ms);
      recordChatTiming('evidence_preparation', prepared.evidence_preparation_ms);
      if (prepared.model !== request.configuration.model || (prepared.effort ?? DEFAULT_CHAT_EFFORT) !== request.configuration.effort) {
        reconcilePresentation(request);
        setContextError('Codex prepared different settings. Review the current model and effort before sending.'); return;
      }
      if (chat.startReply(request.id, request.question, prepared, false,
        (prepared.evidence ?? []).map(evidence => allContextItems.find(item => contextKey(item.selection) === contextKey(evidence.selection))?.label ?? evidence.selection.kind),
        request.originalDraft ?? (request.regenerateFrom ? '' : request.question), context.refresh, true,
        request.requestOrigin, request.mode, !!request.handoffTurnId)) {
        reconcilePresentation(request, prepared.token);
        if (request.requestOrigin !== 'plan_tool') followBottom.current = true;
        setHiddenDraftToken(prepared.token);
        void refreshScope();
      } else {
        reconcilePresentation(request);
        setContextError('The conversation or draft changed. Send again from the current conversation.');
      }
    } catch (cause) {
      if (!currentPreparation()) return;
      const code = conversationErrorCode(cause);
      if (code?.startsWith('conversation_grant_')) {
        void refreshScope(); setConsentRequest(request);
        setAuthorizationReason(conversationError(cause));
      } else {
        reconcilePresentation(request);
        setContextError(`${conversationError(cause)} Your draft and attachments are still available.`);
      }
    } finally {
      if (requestPreparation.current === preparation) { requestPreparation.current = null; setPreparing(false); }
    }
  }
  async function analyzeQuestion(turnId: string) {
    if (!active || !context.ready || !persistent.ready || !configurationReady || chat.pending || reply ||
      requestPreparation.current || scopeBusy.current || disclosure || consentRequest) return;
    const attempt = Symbol();
    requestPreparation.current = attempt;
    setPreparing(true);
    setContextError(undefined);
    setAnalysisRecovery(undefined);
    const current = () => activeIdentity.current === identity && requestPreparation.current === attempt;
    let request: OutboundRequest | undefined;
    try {
      const source = await invoke<{ question: string; notice?: string }>('resolve_conversation_analysis_handoff_v1', {
        projectId: active.project_id, id: active.id, turnId,
      });
      if (!current()) return;
      if (source.notice) { setAnalysisRecovery({ turnId, message: source.notice }); return; }
      request = captureRequest({ id: active.id, question: source.question, mode: 'analyze', handoffTurnId: turnId });
    } catch (cause) {
      if (current()) setAnalysisRecovery({ turnId, message: conversationError(cause) });
    } finally {
      if (current()) { requestPreparation.current = null; setPreparing(false); }
    }
    if (request) await beginRequest(request);
  }
  function exactDisclosureReason(request: OutboundRequest) {
    if (request.regenerateFrom) return 'Sending an earlier question needs authorization for this request.';
    const saved = new Set(persistentItems.map(item => contextKey(item.selection)));
    if (context.value?.selected.some(item => !saved.has(contextKey(item.selection)))) {
      return 'This request includes a one-turn attachment outside the saved conversation scope.';
    }
    const objective = request.investigationId && activePlan?.investigation_id === request.investigationId ? activePlan.objective : '';
    if (datasetMentions(`${request.question}\n${objective}`).some(item => !saved.has(`dataset:${item.id}`))) {
      return 'This request mentions a dataset outside the saved conversation scope.';
    }
  }
  useEffect(() => {
    if (!planAction) return;
    setTrackedPlanAction(planAction.serial);
    planReplyToken.current = undefined;
    setContextError(undefined);
    if (!active || !plans.ready || plans.busy || chat.pending || reply || !context.ready || !persistent.ready || persistent.busy ||
      activeEntry?.state.investigation_id !== planAction.investigationId) {
      setContextError('The active investigation changed. Review the Plan tool again.');
      return;
    }
    const currentRevision = activeEntry.state.revisions.at(-1);
    if (planAction.revisionId && planAction.revisionId !== currentRevision?.id ||
      planAction.kind === 'step_proposal' && (!currentRevision || !planAction.stepId ||
        !currentRevision.steps.some(step => step.step_id === planAction.stepId))) {
      setContextError('The selected plan step or revision changed. Review the Plan tool again.');
      return;
    }
    if (planAction.kind === 'progress' || planAction.kind === 'synthesis') {
      if (!context.ready || !persistent.ready || !allContextItems.some(item => item.selection.kind === 'analytical_result')) {
        setContextError('Attach a saved result from a completed step before requesting progress or synthesis.');
        return;
      }
    }
    const question = planAction.kind === 'plan'
      ? 'Propose an ordered plan for the current investigation objective.'
      : planAction.kind === 'step_proposal' ? `Suggest a typed analytical operation for “${planAction.title}”.`
      : planAction.kind === 'progress' ? 'Evaluate the completed investigation steps and recommend the next action.'
      : 'Synthesize the completed investigation steps using the selected results.';
    setContextError(undefined);
    void beginRequest({ id: active.id, investigationId: planAction.investigationId, question,
      originalDraft: chat.draft, mode: planAction.kind, targetStepId: planAction.stepId, requestOrigin: 'plan_tool' });
  }, [planAction?.serial]);
  useEffect(() => {
    if (!planAction || trackedPlanAction !== planAction.serial) return;
    const planReply = reply?.origin === 'plan_tool' ? reply : undefined;
    if (planReply) planReplyToken.current = planReply.token;
    const outcome = active?.turns.find(turn => turn.id === planReplyToken.current);
    const stopped = outcome?.status === 'cancelled';
    const terminalError = outcome && ['failed', 'interrupted', 'outcome_unknown'].includes(outcome.status)
      ? outcome.trace?.find(item => item.kind === 'issue')?.message ?? 'Request did not finish. Review the plan and try again.'
      : undefined;
    const error = contextError ?? (planReplyToken.current ? terminalError ?? chat.replyError?.message : undefined);
    const waiting = disclosure?.requestOrigin === 'plan_tool' || consentRequest?.requestOrigin === 'plan_tool';
    onPlanRequestState?.(planAction.serial, planReply ? {
      text: planReply.stopping ? 'Stopping request…' : planRequestLabel(planAction.kind),
      stoppable: planReply.ready && !planReply.stopping,
    } : waiting ? { text: 'Waiting for authorization…' }
      : preparing ? { text: 'Preparing request…' }
      : error ? { text: error, error: true }
      : stopped ? { text: 'Request cancelled.', error: true } : undefined);
  }, [planAction?.serial, trackedPlanAction, reply, active?.turns, chat.replyError, preparing, disclosure, consentRequest, contextError]);
  const replyToken = reply?.token;
  const empty = timeline.length === 0;
  useEffect(() => { setMode('ask'); }, [active?.id]);
  useLayoutEffect(() => {
    requestPreparation.current = null;
    setPreparing(false);
    clearPendingSend();
    setDisclosure(current => current && !current.regenerateFrom ? null : current);
    setConsentRequest(null);
  }, [mode]);
  useLayoutEffect(() => {
    if (pendingSendRef.current?.mode === 'plan') clearPendingSend();
    setDisclosure(current => {
      if (!current) return null;
      if (current.mode !== 'ask' && current.mode !== 'analyze') {
        return null;
      }
      return current;
    });
    setConsentRequest(current => current && current.mode !== 'ask' && current.mode !== 'analyze' ? null : current);
  }, [planBinding, plans.mutationRevision]);
  useLayoutEffect(() => {
    requestPreparation.current = null;
    setPreparing(false);
    clearPendingSend();
    setDisclosure(null);
    setConsentRequest(current => current?.question.trim() ? null : current);
    setAnalysisRecovery(undefined);
  }, [contextBinding]);
  if (active && seen.current.conversation !== active.id) {
    seen.current = { conversation: active.id, messages: new Set(active.messages.map(message => message.id)),
      proposals: new Map(proposals.items.map(item => [item.id, item.run_status ?? item.status])) };
    arriving.current = { responses: new Set(), proposals: new Set(), results: new Set() };
    recentTurn.current = null;
  }
  if (replyToken) recentTurn.current = replyToken;
  active?.messages.filter(message => message.role === 'assistant' && message.turn_id === recentTurn.current &&
    !seen.current.messages.has(message.id)).forEach(message => arriving.current.responses.add(message.id));
  proposals.items.filter(item => item.turn_id === recentTurn.current && !seen.current.proposals.has(item.id))
    .forEach(item => arriving.current.proposals.add(item.id));
  proposals.items.filter(item => item.run_status === 'succeeded' && seen.current.proposals.has(item.id) &&
    seen.current.proposals.get(item.id) !== 'succeeded').forEach(item => arriving.current.results.add(item.id));
  useLayoutEffect(() => {
    active?.messages.forEach(message => seen.current.messages.add(message.id));
    proposals.items.forEach(item => seen.current.proposals.set(item.id, item.run_status ?? item.status));
  }, [active?.messages, proposals.items]);
  useEffect(() => {
    if (!hiddenDraftToken || !active) return;
    if (context.ready && !context.value?.selected.length) { setHiddenDraftToken(null); return; }
    if (!reply && !active.turns.some(turn => turn.id === hiddenDraftToken)) setHiddenDraftToken(null);
  }, [hiddenDraftToken, reply, active, context.ready, context.value]);
  useEffect(() => {
    if (!target) return;
    followBottom.current = false;
    if (scrollAnimation.current !== null) cancelAnimationFrame(scrollAnimation.current);
    scrollAnimation.current = null;
    const frame = requestAnimationFrame(() => {
      const nodes = [...thread.current?.querySelectorAll<HTMLElement>('[data-plan-step-id], [data-synthesis-id]') ?? []]
        .filter(node => node.dataset.investigationId === target.investigationId &&
          ('synthesisId' in target ? node.dataset.synthesisId === target.synthesisId
            : node.dataset.planStepId === target.stepId && node.dataset.revisionId === target.revisionId &&
              (!target.proposalId || node.dataset.proposalId === target.proposalId)));
      const destination = 'proposalId' in target && target.proposalId ? nodes.at(-1)
        : nodes.filter(node => node.querySelector('.chat-result-delivery')).at(-1) ?? nodes.at(-1);
      destination?.focus({ preventScroll: true });
      destination?.scrollIntoView({ block: 'synthesisId' in target ? 'start' : 'center' });
      onTargetShown?.();
    });
    return () => cancelAnimationFrame(frame);
  }, [target]);
  const draftAttachments = hiddenDraftToken ? [] : context.value?.selected ?? [];
  function scrollToLatest(instant = false) {
    const node = viewport.current;
    if (!node) return;
    if (instant || window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      if (scrollAnimation.current !== null) cancelAnimationFrame(scrollAnimation.current);
      scrollAnimation.current = null;
      node.scrollTop = node.scrollHeight;
      return;
    }
    if (scrollAnimation.current !== null) return;
    let previousTime = performance.now();
    const step = (time: number) => {
      if (!followBottom.current) { scrollAnimation.current = null; return; }
      const remaining = node.scrollHeight - node.clientHeight - node.scrollTop;
      const blend = 1 - Math.exp(-Math.min(64, time - previousTime) / 65);
      previousTime = time;
      if (Math.abs(remaining) <= 1) {
        scrollAnimation.current = null;
        node.scrollTop = node.scrollHeight;
        return;
      }
      node.scrollTop += Math.sign(remaining) * Math.max(1, Math.abs(remaining) * blend);
      scrollAnimation.current = requestAnimationFrame(step);
    };
    scrollAnimation.current = requestAnimationFrame(step);
  }
  useLayoutEffect(() => {
    followBottom.current = true;
    setAtBottom(true);
    scrollToLatest(true);
  }, [active?.id]);
  useEffect(() => {
    const node = viewport.current;
    const content = thread.current;
    if (!node || !content) return;
    const onScroll = () => {
      if (scrollAnimation.current !== null) return;
      const close = node.scrollHeight - node.scrollTop - node.clientHeight < 80;
      followBottom.current = close;
      setAtBottom(close);
    };
    const cancelFollow = () => {
      if (scrollAnimation.current !== null) cancelAnimationFrame(scrollAnimation.current);
      scrollAnimation.current = null;
      followBottom.current = false;
    };
    const keyboardScroll = (event: KeyboardEvent) => {
      if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(event.key)) cancelFollow();
    };
    const resize = new ResizeObserver(() => { if (followBottom.current) scrollToLatest(); });
    node.addEventListener('scroll', onScroll, { passive: true });
    node.addEventListener('wheel', cancelFollow, { passive: true });
    node.addEventListener('touchstart', cancelFollow, { passive: true });
    node.addEventListener('keydown', keyboardScroll);
    resize.observe(content);
    resize.observe(node);
    scrollToLatest(true);
    return () => { node.removeEventListener('scroll', onScroll); node.removeEventListener('wheel', cancelFollow);
      node.removeEventListener('touchstart', cancelFollow);
      node.removeEventListener('keydown', keyboardScroll);
      resize.disconnect(); if (scrollAnimation.current !== null) cancelAnimationFrame(scrollAnimation.current);
      scrollAnimation.current = null; };
  }, [active?.id, empty]);
  useLayoutEffect(() => {
    if (followBottom.current) scrollToLatest();
  }, [active?.messages.length, replyToken, pendingSend?.token, chat.localSubmission?.token, proposals.items, plans.entries.length]);
  useLayoutEffect(() => {
    requestPreparation.current = null;
    setPreparing(false);
    clearPendingSend();
    presentationIds.current.clear();
    setDisclosure(null);
    setConsentRequest(null);
    setExactNext(false);
    setAuthorizationReason(undefined);
    setAuthorizationOpen(false);
    setPickerOpen(false);
    setContextError(undefined);
    setAnalysisRecovery(undefined);
  }, [active?.project_id, active?.id]);
  useLayoutEffect(() => {
    if (reply?.origin === 'plan_tool') {
      priorReply.current = false;
      return;
    }
    if (reply?.ready) stopButton.current?.focus({ preventScroll: true });
    if (!reply && priorReply.current) composer.current?.focus({ preventScroll: true });
    priorReply.current = !!reply;
  }, [reply?.ready, replyToken]);
  useLayoutEffect(() => {
    const field = composer.current;
    if (!field) return;
    field.style.height = 'auto';
    field.style.height = `${Math.min(field.scrollHeight, window.innerHeight * 0.3)}px`;
  }, [chat.draft, active?.id, native?.enabled]);

  if (!active) return <Empty className="chat-empty">
    <EmptyHeader>
      <EmptyMedia variant="icon"><MessageSquare aria-hidden="true"/></EmptyMedia>
      <EmptyTitle role="heading" aria-level={1}>{chat.pending ? 'Opening chats…' : chat.loadError ? 'Could not open chats' : 'Start a conversation'}</EmptyTitle>
      {!chat.pending && <EmptyDescription>{chat.loadError ? 'Try loading the project’s conversations again.' : 'Keep analytical questions and notes together in this project.'}</EmptyDescription>}
    </EmptyHeader>
    {!chat.pending && <EmptyContent className="chat-empty-actions">
        {chat.loadError ? <Button variant="primary" onClick={chat.retryLoad}>Retry</Button>
          : <Button variant="primary" onClick={chat.start}><Plus aria-hidden="true"/> New conversation</Button>}
        {onAddSource && <Button variant="secondary" onClick={onAddSource}>Add CSV source</Button>}
      </EmptyContent>}
  </Empty>;

  function save() {
    void chat.submit()?.then(() => { context.refresh(); composer.current?.focus(); });
  }

  function toggleContext(item: ContextOption) {
    if (!active || !context.ready || !context.value || chat.pending || reply) return;
    const selection = context.value.selected.map(option => option.selection);
    const key = contextKey(item.selection);
    const attached = selection.some(option => contextKey(option) === key);
    if (!attached && allContextItems.length >= context.value.limit && !persistentItems.some(option => contextKey(option.selection) === key)) return;
    setContextError(undefined);
    setDisclosure(null);
    void chat.setContext(active.id, attached ? selection.filter(option => contextKey(option) !== key) : [...selection, item.selection],
      context.refresh, cause => setContextError(conversationError(cause)));
  }

  function attachNativeDataset(item: ContextOption) {
    if (item.selection.kind !== 'dataset' || chat.pending || reply) return;
    const id = item.selection.id;
    if (!datasetMentions(chat.draft).some(mention => mention.id === id)) {
      try {
        const separator = chat.draft && !/\s$/.test(chat.draft) ? ' ' : '';
        const next = chat.draft + separator + mentionToken(id, item.label) + ' ';
        if (new TextEncoder().encode(next).length > 16384) {
          setContextError('Shorten your message before attaching a dataset.');
          return;
        }
        chat.setDraft(next);
      } catch {
        setContextError('This dataset cannot be added as a reference.');
        return;
      }
    }
    setPickerOpen(false);
  }

  function discussResult(proposal: AnalyticalProposal) {
    if (!active || proposal.conversation_id !== active.id || proposal.run_status !== 'succeeded' ||
      !proposal.execution_id || !proposal.preview || !context.ready || !context.value || chat.pending || reply) return;
    const selection = { kind: 'analytical_result' as const, id: proposal.execution_id };
    const selected = context.value.selected.map(item => item.selection);
    if (allContextItems.some(item => contextKey(item.selection) === contextKey(selection))) { composer.current?.focus(); return; }
    if (allContextItems.length >= context.value.limit) {
      setContextError('Remove an attachment before discussing this result.'); return;
    }
    setDisclosure(null); setContextError(undefined);
    void chat.setContext(active.id, [...selected, selection], () => { context.refresh(); composer.current?.focus(); },
      cause => setContextError(conversationError(cause)));
  }

  function regenerate(messageId: string, turnId: string) {
    if (!active || chat.pending || reply || chat.draft || !context.ready) return;
    const source = active.messages.find(item => item.role === 'user' && item.turn_id === turnId);
    const response = active.messages.find(item => item.id === messageId && item.role === 'assistant' && item.turn_id === turnId);
    if (!source || !response) return;
    const purpose = active.turns.find(turn => turn.id === turnId)?.purpose;
    const requestMode = purpose === 'analyze' || purpose === 'plan' || purpose === 'step_proposal' || purpose === 'progress' || purpose === 'synthesis'
      ? purpose : 'ask';
    const planned = requestMode !== 'ask' && requestMode !== 'analyze';
    const owner = planned ? plans.entries.find(entry => entry.state.drafts.some(draft => draft.origin_turn_id === turnId) ||
      entry.state.recommendations?.some(item => item.turn_id === turnId) || entry.state.syntheses?.some(item => item.turn_id === turnId) ||
      proposals.items.some(item => item.turn_id === turnId && item.investigation_id === entry.state.investigation_id)) : undefined;
    const targetStepId = requestMode === 'step_proposal' ? proposals.items.find(item => item.turn_id === turnId)?.planned_step_id ?? undefined : undefined;
    if (planned && (!owner?.header.active || owner.state.investigation_status === 'completed' || owner.state.investigation_status === 'archived' ||
      requestMode === 'step_proposal' && !owner.state.revisions.at(-1)?.steps.some(step => step.step_id === targetStepId))) {
      setContextError('This historical investigation request cannot be regenerated. Use the active Plan tool for a new request.'); return;
    }
    const request = captureRequest({ id: active.id, question: source.text, mode: requestMode,
      investigationId: owner?.state.investigation_id, targetStepId, regenerateFrom: messageId });
    if (request) setDisclosure(request);
  }

  const canSave = !chat.pending && !reply && !preparing && !pendingSend && !!chat.draft.trim();
  const hasDatasetContext = allContextItems.some(item => item.selection.kind === 'dataset') || datasetMentions(chat.draft).length > 0;
  const canSendNative = canSave && !nativeStatusError && !!native?.disclosure_key && !!nativeModel;
  const canSend = nativeEnabled ? canSendNative : canSave && guardedEnabled && configurationReady
    && context.ready && persistent.ready && !persistent.busy && (mode === 'ask' || mode === 'analyze' && hasDatasetContext);
  const sendNative = (key: string) => {
    if (!active || !nativeModel || !canSendNative || native?.disclosure_key !== key) return;
    followBottom.current = true;
    chat.startNativeReply(active.id, chat.draft, { model: nativeModel.model, effort: 'low',
      planMode: nativeMode === 'plan', disclosureKey: key });
  };
  const planByInvestigation = new Map(plans.entries.map(entry => [entry.state.investigation_id, entry]));
  const synthesisByTurn = new Map(plans.entries.flatMap(entry =>
    (entry.state.syntheses ?? []).map(item => [item.turn_id, { entry, item }] as const)));
  const planLoadError = plans.error && !plans.error.investigationId ? plans.error.message : null;
  const activePlanExhausted = !!activePlan && (activePlan.model_requests_used >= activePlan.model_requests_limit || activePlan.revisions.length >= activePlan.revisions_limit);

  const authorizationReview = <>
    {consentRequest?.id === active.id && !disclosure && (reuseReviewedGrant && scopeStatus?.status === 'active' ?
      <section className="chat-authorization-section">
        <Button type="button" variant="primary" className="chat-authorization-primary" onClick={() => {
          setConsentRequest(null);
          setAuthorizationOpen(false);
          void beginRequest(consentRequest, scopeStatus);
        }}>Send with conversation authorization</Button>
      </section> : <ConversationScopeDialog key={persistent.value?.revision} inline={authorizationAnchorVisible}
      onBusyChange={busy => { scopeBusy.current = busy; }} projectId={active.project_id} id={active.id}
      investigationId={consentRequest.investigationId ?? activePlan?.investigation_id}
      context={allContextItems} configuration={consentRequest.configuration} modelLabel={consentRequest.modelLabel}
      requestPending={!!consentRequest.question.trim()}
      onClose={() => closeAuthorization(false)}
      onExact={() => { if (consentRequest.question.trim()) setDisclosure(consentRequest); setConsentRequest(null); }}
      onAuthorize={status => {
        if (activeIdentity.current !== identity) return;
        scopeRead.current++; setScopeReadFailed(false); setScopeStatus(status);
        if (currentConsent.current !== consentRequest) return;
        setExactNext(false);
        setAuthorizationReason(undefined);
        setConsentRequest(null);
        if (consentRequest.question.trim()) {
          setAuthorizationOpen(false);
          void beginRequest(consentRequest, status);
        }
      }}/>)}
    {disclosure?.id === active.id && <ConversationDisclosureDialog inline={authorizationAnchorVisible} projectId={active.project_id} id={active.id}
      investigationId={disclosure.investigationId}
      requestOrigin={disclosure.requestOrigin}
      question={disclosure.question} mode={disclosure.mode} targetStepId={disclosure.targetStepId} regeneration={!!disclosure.regenerateFrom}
      handoffTurnId={disclosure.handoffTurnId}
      configuration={disclosure.configuration} modelLabel={disclosure.modelLabel}
      contextItems={allContextItems}
      onClose={() => closeAuthorization(false)}
      onAuthorize={(grant, reloadOff) => {
        if (disclosure.presentationId && pendingSendRef.current?.token !== disclosure.presentationId) return;
        const isPlanned = disclosure.mode !== 'ask' && disclosure.mode !== 'analyze';
        if (isPlanned && (!activePlan || disclosure.investigationId !== activePlan.investigation_id)) {
          reconcilePresentation(disclosure);
          setDisclosure(null);
          setContextError('The active investigation changed. Review a fresh disclosure.');
          return;
        }
        if (chat.startReply(active.id, disclosure.question, grant, reloadOff,
          (grant.evidence ?? []).map(evidence => allContextItems.find(item => contextKey(item.selection) === contextKey(evidence.selection))?.label ?? evidence.selection.kind),
          disclosure.originalDraft ?? (disclosure.regenerateFrom ? '' : disclosure.question), context.refresh, false,
          disclosure.requestOrigin, disclosure.mode, !!disclosure.handoffTurnId)) {
          reconcilePresentation(disclosure, grant.token);
          if (disclosure.requestOrigin !== 'plan_tool') followBottom.current = true;
          setHiddenDraftToken(grant.token);
          setDisclosure(null);
          setAuthorizationOpen(false);
        } else {
          reconcilePresentation(disclosure);
          setDisclosure(null);
          setContextError('The conversation or draft changed. Review a fresh disclosure.');
        }
      }}/>}
  </>;
  const hasAuthorizationReview = disclosure?.id === active.id || consentRequest?.id === active.id;
  const authorizationScope = disclosure || !consentRequest && exactNext ? 'request' : 'conversation';
  const exactOnlyReason = disclosure ? exactDisclosureReason(disclosure) : undefined;
  const canReviewExact = canSend || (mode === 'investigate' && canSave && !!activePlan && configurationReady &&
    !activePlanExhausted && plans.ready && !plans.busy && !plans.error && context.ready && persistent.ready && !persistent.busy);
  const route = diagnostic?.route === 'native_chatgpt' ? 'ChatGPT subscription'
    : diagnostic?.route === 'api_key' ? 'API key'
    : diagnostic?.route === 'custom' ? 'Custom route' : 'Unavailable';
  const providerBlock = diagnostic?.blocking_reasons?.[0];
  const blocked = providerBlock ? admissionMessage(providerBlock)
    : capabilityError || (!loading ? issue : undefined);
  const scopeChanged = !!scopeStatus && configurationReady && (scopeStatus.model !== configuration?.model ||
    (scopeStatus.effort ?? DEFAULT_CHAT_EFFORT) !== configuration.effort);
  const scopeUnverifiable = scopeReadFailed || persistentItems.some(item => item.status === 'unverifiable');
  const usableScope = scopeStatus?.status === 'active' && scopeStatus.remaining > 0 && !scopeChanged && !scopeUnverifiable;

  function selectAuthorizationScope(scope: 'request' | 'conversation') {
    if (!active || scopeBusy.current || blocked || (scope === 'conversation' && exactOnlyReason)) return;
    const pending = disclosure ?? consentRequest;
    setReuseReviewedGrant(scope === 'conversation' && !!pending?.question.trim() && !!usableScope);
    setAuthorizationReason(undefined);
    setExactNext(scope === 'request' && !pending?.question.trim() && !canReviewExact);
    if (scope === 'request') {
      setConsentRequest(null);
      const request = pending?.question.trim() ? pending : canReviewExact ? captureRequest({ id: active.id, question: chat.draft,
        investigationId: mode === 'investigate' ? activePlan?.investigation_id : undefined,
        mode: mode === 'investigate' ? 'plan' : mode }) : null;
      setDisclosure(request ?? null);
    } else {
      setDisclosure(null);
      setConsentRequest(!usableScope || pending?.question.trim()
        ? pending ?? captureRequest({ id: active.id, question: '', mode: 'ask' }) ?? null : null);
    }
  }
  function closeAuthorization(open: boolean) {
    if (scopeBusy.current) return;
    if (open) {
      void refreshScope();
      selectAuthorizationScope(exactNext ? 'request' : 'conversation');
    } else if (pendingSendRef.current) cancelPreparation();
    else { setConsentRequest(null); setDisclosure(null); setAuthorizationReason(undefined); setReuseReviewedGrant(false); }
    setAuthorizationOpen(open);
  }
  const replyError = chat.replyError;
  const errorInTranscript = nativeEnabled && replyError?.nativeTurnId && active.turns.some(turn =>
    turn.id === replyError.nativeTurnId && ['failed', 'interrupted', 'outcome_unknown'].includes(turn.status)
      && turn.trace?.some(item => item.kind === 'issue' && item.message === replyError.message));
  return <section className="chat-workspace" aria-labelledby="chat-title">
    <header className="chat-header">
      <h1 id="chat-title" title={active.title}>{active.title}</h1>
    </header>
    <div className="chat-conversation" data-empty={empty}>
      {!empty ? <MessageScrollerProvider key={active.id} autoScroll={false} defaultScrollPosition="end">
        <MessageScroller className="chat-transcript-frame">
          <MessageScrollerViewport ref={viewport} className="chat-transcript scroll-fade-t" tabIndex={0} aria-label="Conversation messages">
            <MessageScrollerContent ref={thread} className="chat-thread">
              {timeline.map(node => {
                if (node.kind === 'native_supporting') return <MessageScrollerItem key={`native-supporting-${node.turnId}`}
                  messageId={`native-supporting-${node.turnId}`}>
                  <Message align="start" className="chat-message"><MessageContent>
                    <Collapsible>
                      <CollapsibleTrigger render={<Button variant="ghost" size="small" className="chat-operation-trigger"/>}>
                        Supporting results ({node.results.length}) <ChevronDown aria-hidden="true"/>
                      </CollapsibleTrigger>
                      <CollapsibleContent>{node.results.map(result => <NativeChatResult key={result.execution_id}
                        result={result} projectId={active.project_id} id={active.id}/>)}</CollapsibleContent>
                    </Collapsible>
                  </MessageContent></Message>
                </MessageScrollerItem>;
                if (node.kind === 'native_result') return <MessageScrollerItem key={`native-result-${node.result.execution_id}`}
                  messageId={`native-result-${node.result.execution_id}`}>
                  <Message align="start" className="chat-message"><MessageContent>
                    <NativeChatResult result={node.result} projectId={active.project_id} id={active.id}/>
                  </MessageContent></Message>
                </MessageScrollerItem>;
                if (node.kind === 'activity') return <MessageScrollerItem key={`activity-${node.turn.id}`} messageId={`activity-${node.turn.id}`}
                  data-activity-turn={node.turn.id}>
                  <Message align="start" className="chat-message chat-activity-message" data-role="activity"><MessageContent>
                    <TurnActivityTrace turn={node.turn} reply={reply?.token === node.turn.id ? reply : null}
                      rationales={rationaleByTurn.get(node.turn.id)} verifiedCitations={citationCounts.get(node.turn.id)}
                      showSavedIssue={nativeEnabled}/>
                    {node.turn.request_origin === 'plan_tool' && <ChatTurnContext projectId={active.project_id} conversationId={active.id} turnId={node.turn.id}
                      pendingOnly={!active.turns.some(turn => turn.id === node.turn.id)}
                      pendingLabels={reply?.token === node.turn.id ? reply.attachments : []}/>}
                  </MessageContent></Message>
                </MessageScrollerItem>;
                if (node.kind === 'plan') {
                  const entry = node.entry;
                  const entryId = entry.state.investigation_id;
                  const resultStepIds = proposals.items
                    .filter(item => item.investigation_id === entryId && item.run_status === 'succeeded' && item.preview && (item.planned_step_id || item.step_id))
                    .map(item => (item.planned_step_id ?? item.step_id)!);
                  const entryError = plans.error?.investigationId === entryId && !plans.error.synthesisId ? plans.error.message : undefined;
                  return <MessageScrollerItem key={`plan-${entryId}`} messageId={`plan-${entryId}`}>
                    <InvestigationPlan
                      entry={entry}
                      target={target?.investigationId === entryId ? target : undefined}
                      busy={plans.busy}
                      error={entryError}
                      mutate={plans.mutate}
                      resultStepIds={resultStepIds}
                      onViewResult={stepId => {
                        [...document.querySelectorAll(`[data-investigation-id="${entryId}"][data-plan-step-id="${stepId}"]`)].at(-1)?.scrollIntoView({
                          behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth',
                          block: 'center',
                        });
                      }}/>
                  </MessageScrollerItem>;
                }
                const message = node.message;
                const turn = active.turns.find(turn => turn.id === message.turn_id);
                const user = message.role === 'user';
                const unsaved = user && !active.messages.some(saved => saved.id === message.id);
                const pending = optimistic?.token === message.turn_id ? optimistic : null;
                const synthesis = user ? undefined : synthesisByTurn.get(message.turn_id);
                const response = <ChatResponse message={message} projectId={active.project_id} conversationId={active.id} onNavigate={onNavigateEvidence}/>;
                const preparingBubble = user && pendingSend?.token === message.turn_id;
                const itemId = user ? `user-${presentationIds.current.get(message.turn_id) ?? message.turn_id}` : message.id;
                return <MessageScrollerItem key={itemId} messageId={itemId} data-response-turn={!user ? message.turn_id : undefined}>
                  <Message align={user ? 'end' : 'start'} className="chat-message" data-role={message.role}
                    data-message-state={preparingBubble ? 'preparing' : unsaved ? 'pending' : turn?.status} data-arrival={arriving.current.responses.has(message.id) ? 'response' : undefined}>
                    <MessageContent>
                      {user && <ChatTurnContext projectId={active.project_id} conversationId={active.id}
                        turnId={message.turn_id} pendingOnly={unsaved} localOnly={turn?.status === 'local_only' || chat.localSubmission?.token === message.turn_id}
                        pendingLabels={pending?.attachments ?? []}/>}
                      {user ? <Bubble align="end" variant="muted" className="chat-user-bubble">
                        <BubbleContent className="chat-message-body"><MentionText text={message.text}
                          missingIds={datasetMentions(message.text).filter(item => !datasets.some(source => source.id === item.id)).map(item => item.id)}/></BubbleContent>
                      </Bubble> : synthesis ? <SynthesisReview {...synthesis} busy={plans.busy || !!reply || chat.pending}
                        error={plans.error?.synthesisId === synthesis.item.id ? plans.error.message : undefined}
                        onComplete={async () => {
                          const saved = await plans.mutate(synthesis.entry.state.investigation_id,
                            'complete_investigation_synthesis_v2', { synthesisId: synthesis.item.id });
                          if (saved) proposals.refresh();
                        }}>
                        {response}
                      </SynthesisReview> : response}
                      <MessageActions text={user ? visibleMentionText(message.text) : message.text} createdAt={message.created_at} user={user}
                        pendingLabel={preparingBubble ? hasAuthorizationReview ? 'Awaiting authorization' : 'Preparing'
                          : unsaved && chat.localSubmission?.token === message.turn_id ? 'Saving' : undefined}
                        canEdit={!chat.pending && !reply && !chat.draft} canRegenerate={!guardedEnabled || synthesis || !active.messages.some(item => item.role === 'user' && item.turn_id === message.turn_id)
                          ? undefined : !chat.pending && !reply && !chat.draft && context.ready}
                        onEdit={() => { chat.setDraft(message.text); composer.current?.focus(); }}
                        onRegenerate={() => regenerate(message.id, message.turn_id)}/>
                      {guardedEnabled && !user && turn?.analysis_handoff?.schema_version === 1 && turn.analysis_handoff.kind === 'analysis_needed' &&
                        <Item variant="outline" size="xs" data-chat-analysis-handoff>
                          {turn.analysis_handoff.reason && <ItemContent><ItemDescription>{turn.analysis_handoff.reason}</ItemDescription></ItemContent>}
                          <ItemActions><Button type="button" variant="secondary" size="small"
                            disabled={preparing || chat.pending || !!reply || !configurationReady || !context.ready || !persistent.ready || persistent.busy || hasAuthorizationReview}
                            onClick={() => void analyzeQuestion(turn.id)}>Analyze this question</Button></ItemActions>
                        </Item>}
                      {!user && analysisRecovery && analysisRecovery.turnId === turn?.id &&
                        <p className="inline-error" role="alert">{analysisRecovery.message}</p>}
                      {!user && plans.entries.flatMap(entry =>
                        (entry.state.recommendations ?? [])
                          .filter(item => item.turn_id === message.turn_id)
                          .map(item => {
                            const readOnly = !entry.header.active || entry.state.investigation_status === 'archived' || entry.state.investigation_status === 'completed';
                            return <InvestigationRecommendation
                              key={item.id}
                              item={item}
                              investigationId={entry.state.investigation_id}
                              readOnly={readOnly}
                              revisions={entry.state.revisions}
                              busy={plans.busy}
                              onDecide={(investigationId, recommendationId, accept) =>
                                plans.mutate(investigationId, 'decide_investigation_recommendation_v2', { recommendationId, accept })}
                              onDecision={proposals.refresh}
                              rationale={<CitedMarkdown message={{ ...message, text: item.rationale }} projectId={active.project_id}
                                conversationId={active.id} onNavigate={onNavigateEvidence}/>}/>;
                          }))}
                      {!user && proposals.items.filter(item => item.turn_id === message.turn_id).map(item => {
                        const ownerPlan = planByInvestigation.get(item.investigation_id);
                        const ownerRevision = ownerPlan?.state.revisions.find(rev => rev.id === item.plan_revision_id);
                        return <ChatProposal key={item.id} proposal={item} projectId={active.project_id} datasetName={datasets.find(dataset => dataset.id === item.dataset_id)?.name ?? item.dataset_id}
                          planStepTitle={ownerRevision?.steps.find(step => step.step_id === item.planned_step_id)?.title}
                          recommendationStatus={ownerPlan?.state.recommendations?.find(recommendation => recommendation.proposal_id === item.id)?.status}
                          readOnly={!!item.plan_revision_id && (!ownerPlan || !ownerPlan.header.active ||
                            ownerPlan.state.investigation_status === 'archived' || ownerPlan.state.investigation_status === 'completed')}
                          arrival={arriving.current.proposals.has(item.id)} resultArrival={arriving.current.results.has(item.id)}
                          busy={proposals.busy || !!proposals.runningId} starting={proposals.runningId === item.id} cancelling={proposals.cancellingId === item.id}
                          onDecide={(proposal, approve) => void proposals.decide(proposal, approve)}
                          onApproveAndRun={proposal => void proposals.approveAndRun(proposal)}
                          onRun={proposal => void proposals.run(proposal)} onCancel={proposal => void proposals.cancel(proposal)}
                          onDiscuss={discussResult} onPublished={id => { proposals.refresh(); onSessionResultPublished(id); }}
                          onNotebook={onNotebookResult} onOpenSessionResult={onOpenSessionResult} onPreviewLoaded={proposals.refresh}/>;
                      })}
                    </MessageContent>
                  </Message>
                </MessageScrollerItem>;
              })}
              {reply?.native && <MessageScrollerItem messageId={`native-${reply.token}`}>
                <Message align="start" className="chat-message" data-role="assistant">
                  <MessageContent>
                    {reply.native.plan && <Item variant="outline" size="xs">
                      <ItemContent>
                        <strong>Codex plan</strong>
                        {reply.native.plan.explanation && <ItemDescription>{reply.native.plan.explanation}</ItemDescription>}
                        <ol>{reply.native.plan.steps.map((step, index) => <li key={index}>
                          {step.step} <span className="chat-mode-hint">· {step.status === 'inProgress' ? 'In progress' : step.status === 'completed' ? 'Completed' : 'Pending'}</span>
                        </li>)}</ol>
                      </ItemContent>
                    </Item>}
                    {reply.native.parts.filter(part => part.text.trim()).map(part => <div key={part.id} className="chat-response" aria-label="Streaming Codex reply">
                      <Markdown text={part.text}/>
                    </div>)}
                  </MessageContent>
                </Message>
              </MessageScrollerItem>}
              {planLoadError && <p className="inline-error" role="alert">{planLoadError}</p>}
              {nativeResults?.error && <p className="inline-error" role="alert">{nativeResults.error}</p>}
              {proposals.error && <p className="inline-error" role="alert">{proposals.error}</p>}
            </MessageScrollerContent>
          </MessageScrollerViewport>
          {!atBottom && <Button type="button" variant="secondary" size="small" className="chat-jump-bottom" data-slot="message-scroller-button"
            aria-label="Jump to latest message" onClick={() => {
              followBottom.current = true;
              scrollToLatest();
              setAtBottom(true);
            }}><ArrowDown aria-hidden="true"/><span>Latest</span></Button>}
        </MessageScroller>
      </MessageScrollerProvider> : <Empty className="chat-first-prompt">
        <EmptyHeader>
          <EmptyMedia variant="default"><MessageSquare aria-hidden="true"/></EmptyMedia>
          <EmptyTitle role="heading" aria-level={2}>What would you like to investigate?</EmptyTitle>
        </EmptyHeader>
      </Empty>}
      <form className="chat-composer" data-transport={nativeEnabled ? 'native' : guardedEnabled ? 'guarded' : 'loading'} onSubmit={event => {
        event.preventDefault();
        if (nativeEnabled) {
          const key = native?.disclosure_key;
          if (canSendNative && key) {
            if (acknowledgedScope === key) sendNative(key);
            else setCloudReview('send');
          }
        } else if (native?.enabled === false && mode === 'investigate' && canSave && plans.ready && !plans.error) {
          if (activePlan && configurationReady && !activePlanExhausted && context.ready && persistent.ready && !persistent.busy) {
            submitRequest({ id: active.id, investigationId: activePlan.investigation_id, question: chat.draft, mode: 'plan' });
          } else if (!activePlan) {
            followBottom.current = true;
            chat.createPlan(active.id, chat.draft, () => { context.refresh(); plans.refresh(); }, cause => setContextError(conversationError(cause)),
              (context.value?.selected ?? []).map(item => item.label));
          }
        } else if (canSend && mode !== 'investigate') {
          submitRequest({ id: active.id, question: chat.draft, mode });
        }
      }}>
        {replyError && !errorInTranscript && <p className="inline-error" role="alert">{replyError.message}</p>}
        {!pickerOpen && (contextError || guardedEnabled && (context.error || empty && planLoadError)) && <p className="inline-error" role="alert">{contextError || context.error || planLoadError}
          {guardedEnabled && context.error && <Button type="button" variant="ghost" size="small" onClick={context.refresh}>Reload context</Button>}
          {guardedEnabled && empty && planLoadError && <Button type="button" variant="ghost" size="small" onClick={plans.refresh}>Reload investigations</Button>}
        </p>}
        {guardedEnabled && mode === 'analyze' && !hasDatasetContext && <p className="chat-mode-hint">Attach or mention a dataset to request analysis.</p>}
        {guardedEnabled && mode === 'investigate' && activePlanExhausted && <p className="chat-mode-hint">Investigation limit reached. You can still edit the plan.</p>}
        {guardedEnabled && !loading && issue && <p className="chat-mode-hint">{issue}</p>}
        {!native && <div className="chat-transport-status">
          {nativeStatusError ? <>
            <p className="inline-error" role="alert">{nativeStatusError}</p>
            <Button type="button" size="small" variant="secondary" onClick={() => setNativeRefresh(value => value + 1)}>Retry Chat connection</Button>
          </> : <span role="status"><Spinner aria-hidden="true"/>Connecting to Chat…</span>}
        </div>}
        {nativeEnabled && (native?.blocker || nativeStatusError) &&
          <p className="inline-error" role="alert">{nativeStatusError || native?.blocker}</p>}
        {reply?.approval && <Item variant="outline" size="xs" role="group" aria-label="Codex permission request">
          <ItemContent className="min-w-0">
            <strong>Permission request</strong>
            <ItemDescription tabIndex={0} className="line-clamp-none max-h-40 overflow-y-auto whitespace-pre-wrap wrap-anywhere">
              {reply.approval.summary}
            </ItemDescription>
          </ItemContent>
          <ItemActions>
            {reply.approval.allow_once && <Button type="button" size="small" variant="primary"
              disabled={!!reply.decidingApproval || reply.stopping}
              onClick={() => void chat.resolveNativePermission(reply.approval!.approval_id, 'allow_once')}>Allow once</Button>}
            <Button type="button" size="small" variant="secondary" disabled={!!reply.decidingApproval || reply.stopping}
              onClick={() => void chat.resolveNativePermission(reply.approval!.approval_id, 'deny')}>Deny</Button>
          </ItemActions>
        </Item>}
        {native && <InputGroup ref={prompt} className="chat-prompt">
          {guardedEnabled && !!draftAttachments.length && <InputGroupAddon align="block-start" className="chat-persistent-context">
            <ChatContextAttachments items={draftAttachments} disabled={!context.ready || chat.pending || !!reply} onRemove={item => {
              promptActions.current?.focus();
              toggleContext(item);
            }}/>
          </InputGroupAddon>}
          <ChatMentionComposer projectId={active.project_id} id={active.id}
            value={chat.draft} onChange={chat.setDraft} disabled={chat.pending} inputRef={composer}
            missingIds={datasetMentions(chat.draft).filter(item => !datasets.some(source => source.id === item.id)).map(item => item.id)}
            maxLength={guardedEnabled && mode === 'investigate' && !activePlan ? 4000 : 16384}
            placeholder={nativeEnabled ? 'Ask about your data… @ to mention files' : 'Ask about your data… @ to mention sources'}
            onSubmit={() => composer.current?.form?.requestSubmit()} onSave={() => { if (canSave) save(); }}/>
          <InputGroupAddon align="block-end" className="chat-composer-controls">
            <Combobox items={nativeEnabled ? ['Attach dataset', 'Save locally'] : ['Attach context', 'Save locally']} value={null} onValueChange={action => {
              if ((action === 'Attach context' || action === 'Attach dataset') && !reply) {
                setContextError(undefined);
                if (guardedEnabled) context.refresh();
                setPickerOpen(true);
              }
              if (action === 'Save locally' && canSave) save();
            }}>
              <ComboboxTrigger aria-label="Prompt actions" render={<InputGroupButton ref={promptActions} size="icon-sm" variant="outline" className="chat-composer-circle" title="Prompt actions" disabled={chat.pending}/> }>
                <Plus aria-hidden="true"/>
              </ComboboxTrigger>
              <ComboboxContent align="start" className="chat-prompt-actions">
                <ComboboxList>{(action: string) => <ComboboxItem key={action} value={action} disabled={action === 'Save locally' ? !canSave : !!reply}>{action}</ComboboxItem>}</ComboboxList>
              </ComboboxContent>
            </Combobox>
            {guardedEnabled && <ChatPersistentSources projectId={active.project_id} id={active.id} context={persistent.value} anchor={prompt}
              ready={persistent.ready} busy={persistent.busy} disabled={chat.pending || !!reply} error={persistent.error}
              onRetry={persistent.refresh} onChange={(selection, remove) => {
                setDisclosure(null);
                void persistent.change(selection, remove);
              }}/>}
            {nativeEnabled ? <DropdownMenu>
              <DropdownMenuTrigger disabled={chat.pending || !!reply} render={<Button type="button" variant="ghost" size="small"
                className="chat-permission-trigger"/>}>
                <ShieldCheck aria-hidden="true"/>Default permissions{nativeMode === 'plan' && ' · Plan'}<ChevronDown aria-hidden="true"/>
              </DropdownMenuTrigger>
              <DropdownMenuContent side="top" align="start" className="chat-composer-menu">
                <DropdownMenuRadioGroup value="workspace-write">
                  <DropdownMenuRadioItem value="workspace-write" closeOnClick>Workspace writes · Approvals on request</DropdownMenuRadioItem>
                </DropdownMenuRadioGroup>
                <DropdownMenuSeparator/>
                <DropdownMenuItem closeOnClick onClick={() => setNativeMode(nativeMode === 'plan' ? 'ask' : 'plan')}>
                  {nativeMode === 'plan' ? 'Turn off Plan mode' : 'Use Plan mode'}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
              : <ChoiceSelect items={[...chatModes]} value={mode} aria-label="Message mode" size="small" className="chat-mode-select"
              disabled={chat.pending || !!reply} onValueChange={value => {
                const choice = chatModes.find(item => item.value === value);
                if (choice) setMode(choice.value);
              }}/>}
            <div className="chat-composer-actions-right">
            <div className="chat-model-effort-group" role="group" aria-label="Codex configuration">
              <DropdownMenu>
                <DropdownMenuTrigger disabled={nativeEnabled ? !native?.models?.length : loading || !models.length} render={<Button type="button" variant="ghost" size="small"
                  className="chat-composer-model chat-model-trigger"
                  aria-label={(nativeEnabled ? nativeModel : model) ? `Selected model: ${(nativeEnabled ? nativeModel : model)?.display_name}`
                    : (nativeEnabled ? native?.models?.length : models.length) ? 'Choose Codex model' : 'Codex model unavailable'}/>}>
                  <span className="chat-model-label">{(nativeEnabled ? nativeModel : model)?.display_name ?? ((nativeEnabled ? native?.models?.length : models.length) ? 'Choose model' : 'Model unavailable')}</span>
                  <ChevronDown aria-hidden="true"/>
                </DropdownMenuTrigger>
                <DropdownMenuContent side="top" align="end" className="chat-composer-menu">
                  <DropdownMenuRadioGroup value={(nativeEnabled ? nativeModel?.model : configuration?.model) ?? ''}
                    onValueChange={nativeEnabled ? setNativeModelChoice : chooseModel}>
                    {(nativeEnabled ? native?.models ?? [] : models).map(item => <DropdownMenuRadioItem key={item.model} value={item.model} closeOnClick>
                      {item.display_name}
                    </DropdownMenuRadioItem>)}
                  </DropdownMenuRadioGroup>
                </DropdownMenuContent>
              </DropdownMenu>
              <DropdownMenu>
                <DropdownMenuTrigger disabled={nativeEnabled ? !nativeModel : loading || !model?.supported_efforts.length}
                  render={<Button type="button" variant="ghost" size="small" className="chat-effort-trigger"
                    aria-label={`Reasoning effort: ${nativeEnabled ? 'Low' : effortLabel(configuration?.effort ?? '', model)}`}/>}>
                  {nativeEnabled ? 'Low' : effortLabel(configuration?.effort ?? '', model)}<ChevronDown aria-hidden="true"/>
                </DropdownMenuTrigger>
                <DropdownMenuContent side="top" align="end" className="chat-composer-menu">
                  <DropdownMenuRadioGroup value={nativeEnabled ? 'low' : configuration?.effort ?? ''} onValueChange={nativeEnabled ? undefined : chooseEffort}>
                    {nativeEnabled ? <DropdownMenuRadioItem value="low" closeOnClick>Low</DropdownMenuRadioItem>
                    : model?.supported_efforts.map(effort => <DropdownMenuRadioItem key={effort} value={effort} closeOnClick
                      title={model.effort_descriptions?.[effort]} disabled={!model.guarded_efforts.includes(effort)}>
                      {effortLabel(effort, model)}{!model.guarded_efforts.includes(effort) ? ' (unavailable)' : ''}
                    </DropdownMenuRadioItem>)}
                  </DropdownMenuRadioGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
            {guardedEnabled && <ConversationScopeIndicator key={identity} status={scopeStatus} disabled={!!reply || chat.pending}
              accountRoute={route} blocked={blocked}
              changed={scopeChanged} unverifiable={scopeUnverifiable}
              open={authorizationAnchorVisible && (authorizationOpen || hasAuthorizationReview)}
              onOpenChange={closeAuthorization}
              review={hasAuthorizationReview ? authorizationReview : undefined}
              scope={authorizationScope} onScopeChange={selectAuthorizationScope}
              exactOnly={!!exactOnlyReason} requestAvailable={canReviewExact || !!disclosure}
              reviewReason={authorizationReason ?? exactOnlyReason}
              onRefresh={() => { void refreshScope(); persistent.refresh(); void refreshCodexCapabilities(); }}
              onRevoke={() => { if (!scopeStatus) return;
                void invoke('revoke_conversation_scope_v1', { projectId: active.project_id, id: active.id, grantId: scopeStatus.id })
                  .then(() => void refreshScope(), cause => setContextError(conversationError(cause))); }}/>}
            {reply ? <InputGroupButton ref={stopButton} size="icon-sm" className="chat-composer-circle" variant="default" aria-label={reply.stopping ? 'Stopping…' : 'Stop reply'}
              title="Stop reply" disabled={reply.stopping} onClick={() => void chat.stopReply()}>
              <Square aria-hidden="true"/>
            </InputGroupButton> : pendingSend ? <InputGroupButton size="icon-sm" className="chat-composer-circle" type="button" variant="default"
              aria-label="Cancel preparation" title="Cancel preparation" onClick={() => { cancelPreparation(); composer.current?.focus(); }}>
              <Square aria-hidden="true"/>
            </InputGroupButton> : <InputGroupButton size="icon-sm" className="chat-composer-circle" type="submit" variant="default" aria-label={!nativeEnabled && mode === 'investigate' ? activePlan ? 'Review plan disclosure' : 'Start investigation' : 'Send to Codex'}
              title={!nativeEnabled && mode === 'investigate' ? activePlan ? 'Review plan disclosure' : 'Start local investigation' : 'Send to Codex'}
              disabled={!nativeEnabled && mode === 'investigate' ? native?.enabled !== false || !canSave || !plans.ready || !!plans.error || plans.busy || activePlanExhausted || !!activePlan && (!configurationReady || !context.ready || !persistent.ready || persistent.busy) : !canSend}>
              <ArrowUp aria-hidden="true"/>
            </InputGroupButton>}
            </div>
          </InputGroupAddon>
        </InputGroup>}
        {nativeEnabled && <Button type="button" size="xs" variant="ghost" className="chat-cloud-disclosure"
          aria-label="Cloud disclosure" onClick={() => setCloudReview('details')}><Info aria-hidden="true"/>Codex · Cloud inference</Button>}
      </form>
    </div>
    {pickerOpen && native && <ChatContextPicker projectId={active.project_id} id={active.id} datasetsOnly={nativeEnabled}
      context={guardedEnabled ? context.value : undefined} pending={chat.pending} ready={nativeEnabled || context.ready}
      persistentSelections={guardedEnabled ? persistent.value?.selected.map(item => item.selection) : undefined}
      error={contextError || (guardedEnabled ? context.error : undefined)}
      onRetry={guardedEnabled && context.error ? context.refresh : undefined} onToggle={nativeEnabled ? attachNativeDataset : toggleContext}
      returnFocus={promptActions} onClose={() => setPickerOpen(false)}/>}
    {guardedEnabled && !authorizationAnchorVisible && authorizationReview}
    {nativeEnabled && <Dialog open={!!cloudReview} onOpenChange={open => { if (!open) setCloudReview(undefined); }}>
      <DialogContent>
        <DialogHeader><DialogTitle>Cloud inference with Codex</DialogTitle></DialogHeader>
        <DialogBody>
          <p>OpenAI receives your messages and retained thread context. When DataForge replaces a thread, it can include recent messages you sent from the same account. File contents, command output, and the rows and summaries returned by DataForge tools can also be sent to OpenAI. Your provider account manages usage and charges.</p>
          <p>{[native?.provider, native?.account, native?.permission_scope].filter(Boolean).join(' · ')}</p>
          {(nativeStatusError || native?.blocker) && <p className="inline-error" role="alert">{nativeStatusError || native?.blocker}</p>}
          <p>Codex starts in this project folder. Windows workspace permissions normally allow writes in the workspace and may allow reads elsewhere on your computer. NTFS hardlinks can expose another file through a workspace path. Review approval requests before allowing actions that need more access.</p>
        </DialogBody>
        <DialogFooter>
          {cloudReview === 'details' && <Button type="button" variant="ghost" disabled={!!reply}
            onClick={() => setNativeRefresh(value => value + 1)}>Check provider</Button>}
          <Button type="button" variant="secondary" onClick={() => setCloudReview(undefined)}>Close</Button>
          {cloudReview === 'send' && <Button type="button" variant="primary" disabled={!canSendNative} onClick={() => {
            const key = native?.disclosure_key;
            if (!key) return;
            setAcknowledgedScope(key);
            setCloudReview(undefined);
            if (canSendNative) sendNative(key);
          }}>Agree and send</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>}
  </section>;
}
