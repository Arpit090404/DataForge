import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowDown, ArrowUp, Check, ChevronDown, CircleCheck, Copy, Ellipsis, MessageSquare, Pencil, Plus, RotateCcw, Square, Trash2 } from 'lucide-react';
import { ChatContextAttachments, ChatContextPicker } from './ChatContextPicker';
import { CitedMarkdown, type NavigateEvidence } from './ChatCitation';
import { ChatProposal, useChatProposals, type AnalyticalProposal } from './ChatProposal';
import { InvestigationPlan, InvestigationRecommendation, useInvestigationPlan } from './InvestigationPlan';
import { ChatTurnContext } from './ChatTurnContext';
import { contextKey, useChatContext, type ContextOption } from './chatContext';
import { conversationError } from './conversations';
import type { Conversations, ConversationSummary, ConversationTurn } from './conversations';
import { ConversationDisclosureDialog } from './ConversationDisclosureDialog';
import { selectedModel, storedAuditModel, type CodexDiagnostic } from './aiProvidersStatus';
import { Button, IconButton } from './components/ui/button';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Combobox, ComboboxContent, ComboboxItem, ComboboxList, ComboboxTrigger } from './components/ui/combobox';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from './components/ui/context-menu';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from './components/ui/empty';
import { Input } from './components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from './components/ui/prompt-input/input-group';
import { Bubble, BubbleContent } from './components/ui/bubble';
import { Message, MessageContent, MessageFooter } from './components/ui/message';
import { Tooltip, TooltipContent, TooltipTrigger } from './components/ui/tooltip';
import { MessageScroller, MessageScrollerContent, MessageScrollerItem, MessageScrollerProvider, MessageScrollerViewport } from './components/ui/message-scroller';
import { SidebarMenuButton, SidebarMenuItem, SidebarMenuSub, SidebarMenuSubItem } from './components/ui/sidebar';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';

type ChatActions = Conversations & { start: () => void };
type Edit = { kind: 'rename' | 'delete'; item: ConversationSummary };

function MessageAction({ label, disabled, onClick, children }: {
  label: string; disabled?: boolean; onClick: () => void; children: ReactNode;
}) {
  const button = <Button type="button" variant="ghost" size="xs" className="chat-message-action" aria-label={label}
    disabled={disabled} onClick={onClick}>{children}</Button>;
  return <Tooltip>{disabled ? <TooltipTrigger render={<span className="chat-message-action-wrap"/>}>{button}</TooltipTrigger>
    : <TooltipTrigger render={button}/>}<TooltipContent>{label}</TooltipContent></Tooltip>;
}

function MessageActions({ text, createdAt, user, canEdit, canRegenerate, onEdit, onRegenerate }: {
  text: string; createdAt: string; user: boolean; canEdit: boolean; canRegenerate: boolean;
  onEdit: () => void; onRegenerate: () => void;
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
    <span className="chat-message-actions">
      <MessageAction label={copyFailed ? 'Copy failed' : copied ? 'Copied' : 'Copy message'} onClick={() => void copy()}>
        {copied ? <Check aria-hidden="true"/> : <Copy aria-hidden="true"/>}
      </MessageAction>
      {user ? <MessageAction label={canEdit ? 'Edit message in composer' : 'Finish the current draft to edit'}
        disabled={!canEdit} onClick={onEdit}><Pencil aria-hidden="true"/></MessageAction>
        : <MessageAction label={canRegenerate ? 'Regenerate as a new turn' : 'Finish the current draft to regenerate'}
          disabled={!canRegenerate} onClick={onRegenerate}><RotateCcw aria-hidden="true"/></MessageAction>}
    </span>
    <span className="sr-only" role="status">{copied ? 'Copied to clipboard' : copyFailed ? 'Copy failed' : ''}</span>
  </MessageFooter>;
}

export function ChatSidebar({ chat, enabled, visible, onOpen, errorMessage }: {
  chat: ChatActions;
  enabled: boolean;
  visible: boolean;
  onOpen: (id: string) => void;
  errorMessage: (error: unknown) => string;
}) {
  const [expanded, setExpanded] = useState(true);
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

  return <SidebarMenuItem>
    <div className="sidebar-menu-row">
      <SidebarMenuButton aria-expanded={expanded} aria-controls="sidebar-chats" onClick={() => setExpanded(value => !value)}>
        <MessageSquare aria-hidden="true"/><span>Chats</span>
      </SidebarMenuButton>
      <IconButton label="New conversation" disabled={!enabled || chat.pending} onClick={() => { setExpanded(true); chat.start(); }}><Plus aria-hidden="true"/></IconButton>
      <IconButton label={expanded ? 'Collapse chats' : 'Expand chats'} aria-expanded={expanded} aria-controls="sidebar-chats" onClick={() => setExpanded(value => !value)}>
        <ChevronDown aria-hidden="true" className={`sidebar-chevron${expanded ? ' open' : ''}`}/>
      </IconButton>
    </div>
    <SidebarMenuSub id="sidebar-chats" hidden={!expanded}>
      {chat.list.map(item => {
        const current = visible && item.id === chat.active?.id;
        return <ContextMenu key={item.id}><ContextMenuTrigger render={<SidebarMenuSubItem/>} className={`chat-sidebar-item${current ? ' selected' : ''}`}>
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
      {!chat.list.length && <SidebarMenuSubItem className="sidebar-menu-empty">
        {chat.pending ? 'Loading chats…' : chat.loadError ? 'Chats unavailable' : 'No conversations yet'}
      </SidebarMenuSubItem>}
    </SidebarMenuSub>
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
  </SidebarMenuItem>;
}

export function ChatWorkspace({ chat, datasets, onAddSource, onNavigateEvidence, onNotebookResult,
  onOpenSessionResult, onSessionResultPublished }: { chat: ChatActions; datasets: { id: string; name: string }[];
  onAddSource?: () => void; onNavigateEvidence: NavigateEvidence;
  onNotebookResult: (notebookId: string, blockId: string) => void;
  onOpenSessionResult: (id: string) => void; onSessionResultPublished: (id: string) => void;
}) {
  const active = chat.active;
  const proposals = useChatProposals(active?.project_id, active?.id, active?.updated_at);
  const plan = useInvestigationPlan(active?.project_id, active?.id,
    `${active?.updated_at ?? ''}/${proposals.items.map(item => `${item.id}:${item.run_status ?? item.status}`).join(',')}`);
  const context = useChatContext(active?.project_id, active?.id);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [contextError, setContextError] = useState<string>();
  const [disclosure, setDisclosure] = useState<{ id: string; question: string; mode: 'ask' | 'analyze' | 'plan' | 'step_proposal' | 'progress'; targetStepId?: string; regenerateFrom?: string; originalDraft?: string } | null>(null);
  const [mode, setMode] = useState<'ask' | 'analyze' | 'investigate'>('ask');
  const [atBottom, setAtBottom] = useState(true);
  const [model, setModel] = useState<{ id: string; label: string }>();
  const composer = useRef<HTMLTextAreaElement>(null);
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
  const replyToken = reply?.token;
  const empty = active?.messages.length === 0 && !reply && !plan.state;
  useEffect(() => { setMode('ask'); }, [active?.id]);
  useEffect(() => { if (plan.state?.conversation_id === active?.id) setMode('investigate'); }, [active?.id, plan.state?.conversation_id]);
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
  const draftAttachments = hiddenDraftToken ? [] : context.value?.selected ?? [];
  function scrollToLatest(instant = false) {
    const node = viewport.current;
    if (!node) return;
    if (scrollAnimation.current !== null) cancelAnimationFrame(scrollAnimation.current);
    scrollAnimation.current = null;
    if (instant || window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      node.scrollTop = node.scrollHeight;
      return;
    }
    const start = performance.now();
    const from = node.scrollTop;
    if (node.scrollHeight - node.clientHeight - from < 1) return;
    const step = (time: number) => {
      const progress = Math.min(1, (time - start) / 280);
      const ease = 1 - (1 - progress) ** 3;
      node.scrollTop = from + (node.scrollHeight - node.clientHeight - from) * ease;
      if (progress < 1 && followBottom.current) scrollAnimation.current = requestAnimationFrame(step);
      else { scrollAnimation.current = null; node.scrollTop = node.scrollHeight; }
    };
    scrollAnimation.current = requestAnimationFrame(step);
  }
  useEffect(() => {
    let live = true;
    void invoke<CodexDiagnostic>('probe_audit_codex_v1').then(diagnostic => {
      if (!live) return;
      const id = selectedModel(diagnostic, storedAuditModel());
      setModel(id ? { id, label: diagnostic.models.find(item => item.model === id)?.display_name ?? id } : undefined);
    }, () => { if (live) setModel(undefined); });
    return () => { live = false; };
  }, []);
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
    const resize = new ResizeObserver(() => { if (followBottom.current) scrollToLatest(); });
    node.addEventListener('scroll', onScroll, { passive: true });
    node.addEventListener('wheel', cancelFollow, { passive: true });
    node.addEventListener('touchstart', cancelFollow, { passive: true });
    resize.observe(content);
    scrollToLatest(true);
    return () => { node.removeEventListener('scroll', onScroll); node.removeEventListener('wheel', cancelFollow);
      node.removeEventListener('touchstart', cancelFollow);
      resize.disconnect(); if (scrollAnimation.current !== null) cancelAnimationFrame(scrollAnimation.current);
      scrollAnimation.current = null; };
  }, [active?.id, empty]);
  useLayoutEffect(() => {
    if (followBottom.current) scrollToLatest();
  }, [active?.messages.length, replyToken, reply?.stage, proposals.items]);
  useLayoutEffect(() => {
    setDisclosure(null);
    setPickerOpen(false);
    setContextError(undefined);
  }, [active?.project_id, active?.id]);
  useLayoutEffect(() => {
    if (reply?.ready) stopButton.current?.focus();
    if (!reply && priorReply.current) composer.current?.focus();
    priorReply.current = !!reply;
  }, [reply?.ready, replyToken]);
  useLayoutEffect(() => {
    const field = composer.current;
    if (!field) return;
    field.style.height = 'auto';
    field.style.height = `${Math.min(field.scrollHeight, window.innerHeight * 0.3)}px`;
  }, [chat.draft, active?.id]);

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
    if (!attached && selection.length >= context.value.limit) return;
    setContextError(undefined);
    setDisclosure(null);
    void chat.setContext(active.id, attached ? selection.filter(option => contextKey(option) !== key) : [...selection, item.selection],
      context.refresh, cause => setContextError(conversationError(cause)));
  }

  function discussResult(proposal: AnalyticalProposal) {
    if (!active || proposal.conversation_id !== active.id || proposal.run_status !== 'succeeded' ||
      !proposal.execution_id || !proposal.preview || !context.ready || !context.value || chat.pending || reply) return;
    const selection = { kind: 'analytical_result' as const, id: proposal.execution_id };
    const selected = context.value.selected.map(item => item.selection);
    if (selected.some(item => contextKey(item) === contextKey(selection))) { composer.current?.focus(); return; }
    if (selected.length >= context.value.limit) {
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
    setDisclosure({ id: active.id, question: source.text, mode: 'ask', regenerateFrom: messageId });
  }

  const canSave = !chat.pending && !reply && !!chat.draft.trim();
  const hasDatasetContext = !!context.value?.selected.some(item => item.selection.kind === 'dataset');
  const canSend = canSave && context.ready && (mode === 'ask' || mode === 'analyze' && hasDatasetContext);
  const pendingVisible = !!reply && !active.messages.some(message => message.role === 'user' && message.turn_id === reply.token);

  return <section className="chat-workspace" aria-labelledby="chat-title">
    <header className="chat-header">
      <h1 id="chat-title" title={active.title}>{active.title}</h1>
    </header>
    <div className="chat-conversation" data-empty={empty}>
      {!empty ? <MessageScrollerProvider key={active.id} autoScroll={false} defaultScrollPosition="end">
        <MessageScroller className="chat-transcript-frame">
          <MessageScrollerViewport ref={viewport} className="chat-transcript" tabIndex={0} aria-label="Conversation messages">
            <MessageScrollerContent ref={thread} className="chat-thread">
              {plan.state && <MessageScrollerItem messageId={`plan-${plan.state.investigation_id}`}>
                <InvestigationPlan plan={plan} resultStepIds={proposals.items.filter(item => item.run_status === 'succeeded' && item.preview && item.step_id).map(item => item.step_id!)} onGenerate={plan.state && !reply && !chat.pending ? () => setDisclosure({ id: active.id, question: chat.draft.trim() ? chat.draft : 'Propose an ordered plan for the current investigation objective.', originalDraft: chat.draft, mode: 'plan' }) : undefined} onSuggestStep={plan.state && !reply && !chat.pending ? (stepId, title) => setDisclosure({ id: active.id, question: chat.draft.trim() ? chat.draft : `Suggest a typed analytical operation for “${title}”.`, originalDraft: chat.draft, mode: 'step_proposal', targetStepId: stepId }) : undefined} hasSelectedResult={!!context.value?.selected.some(item => item.selection.kind === 'analytical_result')} onEvaluate={plan.state && !reply && !chat.pending ? () => setDisclosure({ id: active.id, question: chat.draft.trim() ? chat.draft : 'Evaluate the completed investigation steps and recommend the next action.', originalDraft: chat.draft, mode: 'progress' }) : undefined} onViewResult={stepId => {
                  document.querySelector(`[data-plan-step-id="${stepId}"]`)?.scrollIntoView({ behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth', block: 'center' });
                }}/>
              </MessageScrollerItem>}
              {active.messages.map(message => {
                const turn = active.turns.find(turn => turn.id === message.turn_id);
                const user = message.role === 'user';
                return <MessageScrollerItem key={message.id} messageId={message.id}>
                  <Message align={user ? 'end' : 'start'} className="chat-message" data-role={message.role} data-arrival={arriving.current.responses.has(message.id) ? 'response' : undefined}>
                    <MessageContent>
                      {user && turn && <ChatTurnContext projectId={active.project_id} conversationId={active.id}
                        turnId={turn.id} pendingLabels={reply?.token === turn.id ? reply.attachments : []}/>}
                      {!user && turn && <TurnActivityTrace turn={turn}/>}
                      {user ? <Bubble align="end" variant="muted" className="chat-user-bubble">
                        <BubbleContent className="chat-message-body">{message.text}</BubbleContent>
                      </Bubble> : <div className="chat-response"><CitedMarkdown message={message} projectId={active.project_id} conversationId={active.id} onNavigate={onNavigateEvidence}/></div>}
                      <MessageActions text={message.text} createdAt={message.created_at} user={user}
                        canEdit={!chat.pending && !reply && !chat.draft} canRegenerate={!chat.pending && !reply && !chat.draft && context.ready &&
                          !!active.messages.find(item => item.role === 'user' && item.turn_id === message.turn_id)}
                        onEdit={() => { chat.setDraft(message.text); composer.current?.focus(); }}
                        onRegenerate={() => regenerate(message.id, message.turn_id)}/>
                      {!user && plan.state?.recommendations?.filter(item => item.turn_id === message.turn_id).map(item =>
                        <InvestigationRecommendation key={item.id} item={item} plan={plan} onDecision={proposals.refresh}
                          rationale={<CitedMarkdown message={{ ...message, text: item.rationale }} projectId={active.project_id}
                            conversationId={active.id} onNavigate={onNavigateEvidence}/>}/>)}
                      {!user && proposals.items.filter(item => item.turn_id === message.turn_id).map(item =>
                        <ChatProposal key={item.id} proposal={item} projectId={active.project_id} datasetName={datasets.find(dataset => dataset.id === item.dataset_id)?.name ?? item.dataset_id} planStepTitle={plan.state?.revisions.at(-1)?.steps.find(step => step.step_id === item.planned_step_id)?.title} recommendationStatus={plan.state?.recommendations?.find(recommendation => recommendation.proposal_id === item.id)?.status}
                          arrival={arriving.current.proposals.has(item.id)} resultArrival={arriving.current.results.has(item.id)}
                          busy={proposals.busy} starting={proposals.runningId === item.id} cancelling={proposals.cancellingId === item.id}
                          onDecide={(proposal, approve) => void proposals.decide(proposal, approve)}
                          onRun={proposal => void proposals.run(proposal)} onCancel={proposal => void proposals.cancel(proposal)}
                          onDiscuss={discussResult} onPublished={id => { proposals.refresh(); onSessionResultPublished(id); }}
                          onNotebook={onNotebookResult} onOpenSessionResult={onOpenSessionResult} onPreviewLoaded={proposals.refresh}/>)}
                    </MessageContent>
                  </Message>
                  {user && turn && turn.status !== 'local_only' && !active.messages.some(other => other.role === 'assistant' && other.turn_id === turn.id) &&
                    <Message align="start" className="chat-message chat-activity-message" data-role="activity"><MessageContent>
                      <TurnActivityTrace turn={turn} reply={reply?.token === turn.id ? reply : null}/>
                    </MessageContent></Message>}
                </MessageScrollerItem>;
              })}
              {proposals.error && <p className="inline-error" role="alert">{proposals.error}</p>}
              {pendingVisible && reply && <MessageScrollerItem messageId={`pending-${reply.token}`}>
                <Message align="end" className="chat-message" data-role="user"><MessageContent>
                  {reply.attachments.length > 0 && <ChatTurnContext projectId={active.project_id} conversationId={active.id}
                    turnId={reply.token} pendingLabels={reply.attachments} pendingOnly/>}
                  <Bubble align="end" variant="muted" className="chat-user-bubble"><BubbleContent className="chat-message-body">{reply.question}</BubbleContent></Bubble>
                  <MessageFooter className="chat-message-footer"><time dateTime={new Date(reply.startedAt).toISOString()}>
                    {new Date(reply.startedAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}
                  </time></MessageFooter>
                </MessageContent></Message>
                <Message align="start" className="chat-message chat-activity-message" data-role="activity"><MessageContent>
                  <TurnActivityTrace reply={reply}/>
                </MessageContent></Message>
              </MessageScrollerItem>}
            </MessageScrollerContent>
          </MessageScrollerViewport>
          {!atBottom && <Button type="button" variant="secondary" size="small" className="chat-jump-bottom" data-slot="message-scroller-button"
            aria-label="Jump to latest message" onClick={() => {
              followBottom.current = true;
              scrollToLatest();
              setAtBottom(true);
            }}><ArrowDown aria-hidden="true"/> Latest</Button>}
        </MessageScroller>
      </MessageScrollerProvider> : <Empty className="chat-first-prompt">
        <EmptyHeader>
          <EmptyMedia variant="default"><MessageSquare aria-hidden="true"/></EmptyMedia>
          <EmptyTitle role="heading" aria-level={2}>What would you like to investigate?</EmptyTitle>
        </EmptyHeader>
      </Empty>}
      <form className="chat-composer" onSubmit={event => {
        event.preventDefault();
        if (mode === 'investigate' && canSave) {
          if (plan.state) setDisclosure({ id: active.id, question: chat.draft, mode: 'plan' });
          else chat.createPlan(chat.draft, () => chat.setDraft(''), cause => setContextError(conversationError(cause)));
        } else if (canSend) {
          setDisclosure({ id: active.id, question: chat.draft, mode });
        }
      }}>
        {chat.replyError && <p className="inline-error" role="alert">{chat.replyError.message}</p>}
        {!pickerOpen && (contextError || context.error) && <p className="inline-error" role="alert">{contextError || context.error}
          {context.error && <Button type="button" variant="ghost" size="small" onClick={context.refresh}>Reload context</Button>}
        </p>}
        {mode === 'analyze' && <p className="chat-mode-hint">{hasDatasetContext
          ? 'Analyze requests a typed rows or grouped summary proposal. You approve and run it separately.'
          : 'Attach a dataset as selected context to request a typed analytical proposal.'}</p>}
        {mode === 'investigate' && <p className="chat-mode-hint">{plan.state
          ? 'Ask Codex to suggest an inert plan from the objective and selected context. Review the exact disclosure before sending.'
          : draftAttachments.length ? 'Describe an objective to start a local investigation. Current attachments stay in this conversation.'
            : 'Describe an objective to start a local investigation. No model request or analysis will run.'}</p>}
        <InputGroup>
          {!!draftAttachments.length && <InputGroupAddon align="block-start" className="chat-persistent-context">
            <ChatContextAttachments items={draftAttachments} disabled={!context.ready || chat.pending || !!reply} onRemove={item => {
              promptActions.current?.focus();
              toggleContext(item);
            }}/>
          </InputGroupAddon>}
          <InputGroupTextarea ref={composer} aria-label="Message" className="p-3" maxLength={mode === 'investigate' && !plan.state ? 4000 : 16384} value={chat.draft}
            readOnly={chat.pending} placeholder={mode === 'investigate' ? plan.state ? 'Ask for an investigation plan…' : 'Describe your investigation objective…' : mode === 'analyze' ? 'Ask for a typed analysis using selected context…' : 'Ask a question or write a note…'}
            onChange={event => chat.setDraft(event.target.value)}
            onKeyDown={event => {
              if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing) return;
              event.preventDefault();
              if ((event.ctrlKey || event.metaKey) && canSave) save();
              else event.currentTarget.form?.requestSubmit();
            }}/>
          <InputGroupAddon align="block-end">
            <Combobox items={['Attach context', 'Save locally']} value={null} onValueChange={action => {
              if (action === 'Attach context' && !reply) {
                setContextError(undefined);
                context.refresh();
                setPickerOpen(true);
              }
              if (action === 'Save locally' && canSave) save();
            }}>
              <ComboboxTrigger aria-label="Prompt actions" render={<InputGroupButton ref={promptActions} size="icon-sm" variant="outline" className="rounded-full" title="Prompt actions" disabled={chat.pending}/> }>
                <Plus aria-hidden="true"/>
              </ComboboxTrigger>
              <ComboboxContent align="start" className="chat-prompt-actions">
                <ComboboxList>{(action: string) => <ComboboxItem key={action} value={action} disabled={(action === 'Attach context' && !!reply) || (action === 'Save locally' && !canSave)}>{action}</ComboboxItem>}</ComboboxList>
              </ComboboxContent>
            </Combobox>
            <div className="chat-mode-selector" role="group" aria-label="Message mode">
              <InputGroupButton size="sm" variant={mode === 'ask' ? 'default' : 'outline'} aria-pressed={mode === 'ask'} disabled={!!reply} onClick={() => setMode('ask')}>Ask</InputGroupButton>
              <InputGroupButton size="sm" variant={mode === 'analyze' ? 'default' : 'outline'} aria-pressed={mode === 'analyze'} disabled={!!reply} onClick={() => setMode('analyze')}>Analyze</InputGroupButton>
              <InputGroupButton size="sm" variant={mode === 'investigate' ? 'default' : 'outline'} aria-pressed={mode === 'investigate'} disabled={!!reply} onClick={() => setMode('investigate')}>Investigate</InputGroupButton>
            </div>
            <InputGroupButton size="sm" variant="outline" className="ml-auto" aria-label={model ? `Selected model: ${model.label}` : 'Codex model unavailable'} title="Model can be changed during disclosure review" disabled>
              {model?.label ?? 'Model unavailable'}
            </InputGroupButton>
            <InputGroupButton size="sm" variant="outline" aria-label="Effort: Low, selection unavailable" disabled>
              <span className="text-muted-foreground">Effort</span> Low <ChevronDown aria-hidden="true"/>
            </InputGroupButton>
            {reply ? <InputGroupButton ref={stopButton} size="icon-sm" className="rounded-full" variant="default" aria-label={reply.stopping ? 'Stopping…' : 'Stop reply'}
              title="Stop reply" disabled={!reply.ready || reply.stopping} onClick={() => void chat.stopReply()}>
              <Square aria-hidden="true"/>
            </InputGroupButton> : <InputGroupButton size="icon-sm" className="rounded-full" type="submit" variant="default" aria-label={mode === 'investigate' ? plan.state ? 'Review plan disclosure' : 'Start investigation' : 'Send to Codex'}
              title={mode === 'investigate' ? plan.state ? 'Review plan disclosure' : 'Start local investigation' : 'Review and send to Codex'} disabled={mode === 'investigate' ? !canSave || !!plan.state && (plan.state.model_requests_used >= plan.state.model_requests_limit || plan.state.revisions.length >= plan.state.revisions_limit) : !canSend}>
              <ArrowUp aria-hidden="true"/>
            </InputGroupButton>}
          </InputGroupAddon>
        </InputGroup>
      </form>
    </div>
    {pickerOpen && <ChatContextPicker projectId={active.project_id} id={active.id} context={context.value} pending={chat.pending} ready={context.ready}
      error={contextError || context.error} onRetry={context.error ? context.refresh : undefined} onToggle={toggleContext}
      returnFocus={promptActions} onClose={() => setPickerOpen(false)}/>}
    {disclosure?.id === active.id && <ConversationDisclosureDialog projectId={active.project_id} id={active.id}
      question={disclosure.question} mode={disclosure.mode} targetStepId={disclosure.targetStepId} regeneration={!!disclosure.regenerateFrom} preferredModel={model?.id}
      onModelSelected={(id, label) => setModel({ id, label })}
      contextItems={context.value?.selected ?? []}
      onClose={() => setDisclosure(null)}
      onAuthorize={(grant, reloadOff) => {
        if (chat.startReply(active.id, disclosure.question, grant, reloadOff,
          (grant.evidence ?? []).map(evidence => context.value?.selected.find(item => contextKey(item.selection) === contextKey(evidence.selection))?.label ?? evidence.selection.kind),
          disclosure.originalDraft ?? (disclosure.regenerateFrom ? '' : disclosure.question), context.refresh)) {
          followBottom.current = true;
          setHiddenDraftToken(grant.token);
          setDisclosure(null);
        }
      }}/>}
  </section>;
}

type ActiveTurn = NonNullable<Conversations['reply']>;
function TurnActivityTrace({ turn, reply }: { turn?: ConversationTurn; reply?: ActiveTurn | null }) {
  const [clock, setClock] = useState(Date.now());
  const active = !!reply;
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [active]);
  const start = reply?.startedAt ?? Date.parse(turn?.created_at ?? '');
  const end = reply ? clock : Date.parse(turn?.updated_at ?? '');
  const elapsed = Number.isFinite(start) && Number.isFinite(end) ? `${Math.max(0, Math.floor((end - start) / 1000))}s` : '';
  const status = turn?.status;
  const title = reply?.stopping ? 'Stopping' : active ? 'Working'
    : status === 'completed' ? `Worked for ${elapsed}` : status === 'cancelled' ? `Stopped after ${elapsed}`
    : status === 'failed' ? `Failed after ${elapsed}` : status === 'outcome_unknown' ? `Outcome unknown after ${elapsed}`
    : status === 'interrupted' ? `Interrupted after ${elapsed}` : 'Working';
  const failed = status === 'failed' || status === 'outcome_unknown' || status === 'interrupted';
  const stage = reply?.stage;
  return <Trace className="chat-turn-trace" data-slot="chat-turn-trace" aria-live={active ? 'polite' : 'off'}>
    <TraceCollapsible key={active ? 'active' : status} defaultOpen={active}>
      <TraceCollapsibleTrigger aria-label={title}>
        <TraceLine status={failed ? 'error' : active ? 'running' : undefined}>
          {!active && status === 'completed' && <TraceIcon><CircleCheck/></TraceIcon>}
          <TraceTitle>{title}</TraceTitle>{active && <TraceDescription>{elapsed}</TraceDescription>}
        </TraceLine>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        <Trace>
          {active && <TraceLine status={stage === 'subscription_check' ? 'running' : undefined}><TraceTitle>{stage === 'subscription_check' ? 'Checking subscription and account' : 'Subscription and account checked'}</TraceTitle></TraceLine>}
          {active && stage !== 'subscription_check' && <TraceLine><TraceTitle>Context prepared for disclosure</TraceTitle></TraceLine>}
          {(stage === 'context_saved' || stage === 'provider_starting' || !!turn) && <TraceLine><TraceTitle>Question saved to this conversation</TraceTitle></TraceLine>}
          {stage === 'provider_starting' && <TraceLine status="running"><TraceTitle>Codex request in progress</TraceTitle></TraceLine>}
          {reply?.stopping && <TraceLine status="running"><TraceTitle>Stop requested</TraceTitle></TraceLine>}
          {status === 'completed' && <TraceLine><TraceTitle>Codex reply received and saved</TraceTitle></TraceLine>}
          {status && status !== 'completed' && status !== 'local_only' && !active && <TraceLine status={failed ? 'error' : undefined}><TraceTitle>{title}</TraceTitle></TraceLine>}
        </Trace>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  </Trace>;
}
