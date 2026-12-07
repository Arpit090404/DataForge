import { useLayoutEffect, useRef, useState } from 'react';
import { ArrowUp, ChevronDown, CircleCheck, Ellipsis, MessageSquare, Pencil, Plus, Square, Trash2 } from 'lucide-react';
import { ChatContextAttachments, ChatContextPicker } from './ChatContextPicker';
import { CitedMarkdown, type NavigateEvidence } from './ChatCitation';
import { ChatProposal, useChatProposals } from './ChatProposal';
import { contextKey, useChatContext, type ContextOption } from './chatContext';
import { conversationError } from './conversations';
import type { Conversations, ConversationSummary, ConversationTurn } from './conversations';
import { ConversationDisclosureDialog } from './ConversationDisclosureDialog';
import { Badge } from './components/ui/badge';
import { Button, IconButton } from './components/ui/button';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Combobox, ComboboxContent, ComboboxItem, ComboboxList, ComboboxTrigger } from './components/ui/combobox';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from './components/ui/context-menu';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from './components/ui/empty';
import { Input } from './components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from './components/ui/prompt-input/input-group';
import { Bubble, BubbleContent } from './components/ui/bubble';
import { Message, MessageContent, MessageHeader } from './components/ui/message';
import { MessageScroller, MessageScrollerButton, MessageScrollerContent, MessageScrollerItem, MessageScrollerProvider, MessageScrollerViewport } from './components/ui/message-scroller';
import { SidebarMenuButton, SidebarMenuItem, SidebarMenuSub, SidebarMenuSubItem } from './components/ui/sidebar';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';

type ChatActions = Conversations & { start: () => void };
type Edit = { kind: 'rename' | 'delete'; item: ConversationSummary };

const turnNotice: Partial<Record<ConversationTurn['status'], { label: string; variant: 'outline' | 'changed' | 'missing' }>> = {
  cancelled: { label: 'Stopped', variant: 'outline' },
  failed: { label: 'Codex reply failed', variant: 'missing' },
  interrupted: { label: 'Codex turn interrupted', variant: 'changed' },
  outcome_unknown: { label: 'Codex turn outcome unknown', variant: 'changed' },
};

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

export function ChatWorkspace({ chat, datasets, onAddSource, onNavigateEvidence }: { chat: ChatActions; datasets: { id: string; name: string }[]; onAddSource?: () => void; onNavigateEvidence: NavigateEvidence }) {
  const active = chat.active;
  const proposals = useChatProposals(active?.project_id, active?.id, active?.updated_at);
  const context = useChatContext(active?.project_id, active?.id);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [contextError, setContextError] = useState<string>();
  const [disclosure, setDisclosure] = useState<{ id: string; question: string } | null>(null);
  const composer = useRef<HTMLTextAreaElement>(null);
  const stopButton = useRef<HTMLButtonElement>(null);
  const promptActions = useRef<HTMLButtonElement>(null);
  const reply = chat.reply;
  const replyToken = reply?.token;
  useLayoutEffect(() => {
    setDisclosure(null);
    setPickerOpen(false);
    setContextError(undefined);
  }, [active?.project_id, active?.id]);
  useLayoutEffect(() => {
    if (reply?.ready) stopButton.current?.focus();
  }, [reply?.ready, replyToken]);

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
    void chat.submit()?.then(() => composer.current?.focus());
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

  const empty = active.messages.length === 0 && !reply;
  const canSave = !chat.pending && !reply && !!chat.draft.trim();
  const canSend = canSave && context.ready;
  const replyStatus = reply?.stopping ? 'Stop requested. Waiting for Codex.'
    : reply?.ready ? 'Codex turn in progress…' : 'Preparing Codex turn…';

  return <section className="chat-workspace" aria-labelledby="chat-title">
    <header className="chat-header">
      <h1 id="chat-title" title={active.title}>{active.title}</h1>
    </header>
    <div className="chat-conversation" data-empty={empty}>
      {!empty ? <MessageScrollerProvider key={active.id} autoScroll defaultScrollPosition="end">
        <MessageScroller className="chat-transcript-frame">
          <MessageScrollerViewport className="chat-transcript" tabIndex={0} aria-label="Conversation messages">
            <MessageScrollerContent className="chat-thread">
              {active.messages.map(message => {
                const turn = active.turns.find(turn => turn.id === message.turn_id);
                const user = message.role === 'user';
                const notice = user && turn ? turnNotice[turn.status] : undefined;
                return <MessageScrollerItem key={message.id} messageId={message.id}>
                  <Message align={user ? 'end' : 'start'} className="chat-message" data-role={message.role}>
                    <MessageContent>
                      <MessageHeader className="chat-message-meta">
                        <strong>{user ? 'You' : 'Assistant'}</strong>
                        <time dateTime={message.created_at} title={new Date(message.created_at).toLocaleString()}>
                          {new Date(message.created_at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}
                        </time>
                      </MessageHeader>
                      {user ? <Bubble align="end" variant="muted" className="chat-user-bubble">
                        <BubbleContent className="chat-message-body">{message.text}</BubbleContent>
                      </Bubble> : <div className="chat-response"><CitedMarkdown message={message} projectId={active.project_id} conversationId={active.id} onNavigate={onNavigateEvidence}/></div>}
                      {notice && <div data-slot="chat-turn-notice"><Badge variant={notice.variant}>{notice.label}</Badge></div>}
                      {!user && turn?.status === 'completed' && <CompletedTurnTrace/>}
                      {!user && proposals.items.filter(item => item.turn_id === message.turn_id).map(item =>
                        <ChatProposal key={item.id} proposal={item} datasetName={datasets.find(dataset => dataset.id === item.dataset_id)?.name ?? item.dataset_id}
                          busy={proposals.busy} starting={proposals.runningId === item.id} cancelling={proposals.cancellingId === item.id}
                          onDecide={(proposal, approve) => void proposals.decide(proposal, approve)}
                          onRun={proposal => void proposals.run(proposal)} onCancel={proposal => void proposals.cancel(proposal)}/>)}
                    </MessageContent>
                  </Message>
                </MessageScrollerItem>;
              })}
              {proposals.error && <p className="inline-error" role="alert">{proposals.error}</p>}
              {reply && <MessageScrollerItem messageId={`pending-${reply.token}`}>
                <Message className="chat-message" data-role="assistant"><MessageContent>
                  <Trace><TraceLine status="running" role="status"><TraceTitle>{replyStatus}</TraceTitle></TraceLine></Trace>
                  {reply.text && <>
                    <MessageHeader className="chat-message-meta"><strong>Assistant</strong><span>Draft reply</span></MessageHeader>
                    <div className="chat-message-body">{reply.text}</div>
                  </>}
                </MessageContent></Message>
              </MessageScrollerItem>}
            </MessageScrollerContent>
          </MessageScrollerViewport>
          <MessageScrollerButton aria-label="Jump to latest message"/>
        </MessageScroller>
      </MessageScrollerProvider> : <Empty className="chat-first-prompt">
        <EmptyHeader>
          <EmptyMedia variant="default"><MessageSquare aria-hidden="true"/></EmptyMedia>
          <EmptyTitle role="heading" aria-level={2}>What would you like to investigate?</EmptyTitle>
        </EmptyHeader>
      </Empty>}
      <form className="chat-composer" onSubmit={event => {
        event.preventDefault();
        if (canSend) setDisclosure({ id: active.id, question: chat.draft });
      }}>
        {chat.replyError && <p className="inline-error" role="alert">{chat.replyError.message}</p>}
        {!pickerOpen && (contextError || context.error) && <p className="inline-error" role="alert">{contextError || context.error}
          {context.error && <Button type="button" variant="ghost" size="small" onClick={context.refresh}>Reload context</Button>}
        </p>}
        <InputGroup>
          {!!context.value?.selected.length && <InputGroupAddon align="block-start">
            <ChatContextAttachments items={context.value.selected} disabled={!context.ready || chat.pending || !!reply} onRemove={item => {
              promptActions.current?.focus();
              toggleContext(item);
            }}/>
          </InputGroupAddon>}
          <InputGroupTextarea ref={composer} aria-label="Message" className="p-3" maxLength={16384} value={chat.draft}
            readOnly={chat.pending} placeholder="Ask a question or write a note…"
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
            <InputGroupButton size="sm" variant="outline" className="ml-auto" aria-label="Model selection unavailable in composer" disabled>
              Model <ChevronDown aria-hidden="true"/>
            </InputGroupButton>
            <InputGroupButton size="sm" variant="outline" aria-label="Effort: Low, selection unavailable" disabled>
              <span className="text-muted-foreground">Effort</span> Low <ChevronDown aria-hidden="true"/>
            </InputGroupButton>
            {reply ? <InputGroupButton ref={stopButton} size="icon-sm" className="rounded-full" variant="default" aria-label={reply.stopping ? 'Stopping…' : 'Stop reply'}
              title="Stop reply" disabled={!reply.ready || reply.stopping} onClick={() => void chat.stopReply()}>
              <Square aria-hidden="true"/>
            </InputGroupButton> : <InputGroupButton size="icon-sm" className="rounded-full" type="submit" variant="default" aria-label="Send to Codex"
              title="Review and send to Codex" disabled={!canSend}>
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
      question={disclosure.question}
      contextItems={context.value?.selected ?? []}
      onClose={() => setDisclosure(null)}
      onAuthorize={(grant, reloadOff) => {
        if (chat.startReply(active.id, disclosure.question, grant, reloadOff)) setDisclosure(null);
      }}/>}
  </section>;
}

function CompletedTurnTrace() {
  return <Trace>
    <TraceCollapsible>
      <TraceCollapsibleTrigger>
        <TraceLine><TraceIcon><CircleCheck/></TraceIcon><TraceTitle>Turn activity</TraceTitle></TraceLine>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        <Trace>
          <TraceLine><TraceTitle>Question saved to this conversation</TraceTitle></TraceLine>
          <TraceLine><TraceTitle>Codex reply received and saved</TraceTitle></TraceLine>
        </Trace>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  </Trace>;
}
