import { useLayoutEffect, useRef, useState } from 'react';
import { ArrowUp, ChevronDown, Ellipsis, MessageSquare, Pencil, Plus, Square, Trash2 } from 'lucide-react';
import type { Conversations, ConversationSummary, ConversationTurn } from './conversations';
import { ConversationDisclosureDialog } from './ConversationDisclosureDialog';
import { Badge } from './components/ui/badge';
import { Button, IconButton } from './components/ui/button';
import { ConfirmationDialog, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Input } from './components/ui/input';
import { SidebarMenuButton, SidebarMenuItem, SidebarMenuSub, SidebarMenuSubItem } from './components/ui/sidebar';
import { Textarea } from './components/ui/textarea';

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
        return <SidebarMenuSubItem key={item.id} className={`chat-sidebar-item${current ? ' selected' : ''}`}>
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
        </SidebarMenuSubItem>;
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

export function ChatWorkspace({ chat, onAddSource }: { chat: ChatActions; onAddSource?: () => void }) {
  const active = chat.active;
  const [disclosure, setDisclosure] = useState<{ id: string; question: string } | null>(null);
  const transcript = useRef<HTMLDivElement>(null);
  const composer = useRef<HTMLTextAreaElement>(null);
  const stopButton = useRef<HTMLButtonElement>(null);
  const messages = active?.messages;
  const reply = chat.reply;
  const replyToken = reply?.token;
  useLayoutEffect(() => {
    if (transcript.current) transcript.current.scrollTop = transcript.current.scrollHeight;
  }, [active?.id, messages?.length, replyToken]);
  useLayoutEffect(() => { setDisclosure(null); }, [active?.id]);
  useLayoutEffect(() => {
    if (reply?.ready) stopButton.current?.focus();
  }, [reply?.ready, replyToken]);

  if (!active) return <div className="mode-empty chat-empty">
    <MessageSquare aria-hidden="true"/>
    <h1>{chat.pending ? 'Opening chats…' : chat.loadError ? 'Could not open chats' : 'Start a conversation'}</h1>
    {!chat.pending && <>
      <p>{chat.loadError ? 'Try loading the project’s conversations again.' : 'Keep analytical questions and notes together in this project.'}</p>
      <div className="chat-empty-actions">
        {chat.loadError ? <Button variant="primary" onClick={chat.retryLoad}>Retry</Button>
          : <Button variant="primary" onClick={chat.start}><Plus aria-hidden="true"/> New conversation</Button>}
        {onAddSource && <Button variant="secondary" onClick={onAddSource}>Add CSV source</Button>}
      </div>
    </>}
  </div>;

  function save() {
    void chat.submit()?.then(() => composer.current?.focus());
  }

  return <section className="chat-workspace" aria-labelledby="chat-title">
    <header className="chat-header">
      <h1 id="chat-title" title={active.title}>{active.title}</h1>
    </header>
    <div className="chat-transcript" ref={transcript} tabIndex={0} aria-label="Conversation messages">
      {active.messages.length || reply ? <ol className="chat-thread">
        {active.messages.map(message => {
          const turn = active.turns.find(turn => turn.id === message.turn_id);
          const notice = message.role === 'user' && turn ? turnNotice[turn.status] : undefined;
          return <li key={message.id} className="chat-message" data-role={message.role}>
          <div className="chat-message-meta">
            <strong>{message.role === 'user' ? 'You' : 'Assistant'}</strong>
            <time dateTime={message.created_at} title={new Date(message.created_at).toLocaleString()}>
              {new Date(message.created_at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}
            </time>
          </div>
          <div className="chat-message-body">{message.text}</div>
          {notice && <div className="mt-[var(--space-1)] text-end"><Badge variant={notice.variant}>{notice.label}</Badge></div>}
          </li>;
        })}
        {reply?.text && <li className="chat-message" data-role="assistant">
          <div className="chat-message-meta"><strong>Assistant</strong><span>Draft reply</span></div>
          <div className="chat-message-body">{reply.text}</div>
        </li>}
      </ol> : <div className="mode-empty chat-empty">
        <MessageSquare aria-hidden="true"/>
        <h2>What are you investigating?</h2>
        <p>Save a question or a note to start the conversation.</p>
      </div>}
    </div>
    <form className="chat-composer" onSubmit={event => { event.preventDefault(); save(); }}>
      {chat.replyError && <p className="inline-error" role="alert">{chat.replyError.message}</p>}
      <div className="chat-composer-box">
        <Textarea ref={composer} aria-label="Message" aria-describedby="chat-local-status" rows={3} maxLength={16384} value={chat.draft}
          readOnly={chat.pending} placeholder="Write a question or note…"
          onChange={event => chat.setDraft(event.target.value)}
          onKeyDown={event => {
            if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.nativeEvent.isComposing) {
              event.preventDefault();
              save();
            }
          }}/>
        <div className="chat-composer-actions flex-wrap">
          <span id="chat-local-status" role="status">
            {reply ? reply.stopping ? 'Stop requested. Waiting for Codex.'
              : reply.ready ? 'Codex turn in progress…' : 'Preparing Codex turn…'
              : 'Save to this project or review a Codex send.'}
          </span>
          <div className="flex flex-wrap justify-end gap-[var(--space-2)]">
            {reply ? <Button ref={stopButton} type="button" size="small" disabled={!reply.ready || reply.stopping} onClick={() => void chat.stopReply()}>
              <Square aria-hidden="true"/> {reply.stopping ? 'Stopping…' : 'Stop reply'}
            </Button> : <>
              <Button type="submit" variant="secondary" size="small" loading={chat.pending} disabled={!chat.draft.trim()}>
                Save locally
              </Button>
              <Button type="button" variant="primary" size="small" disabled={chat.pending || !chat.draft.trim()}
                onClick={() => setDisclosure({ id: active.id, question: chat.draft })}>
                <ArrowUp aria-hidden="true"/> Send to Codex
              </Button>
            </>}
          </div>
        </div>
      </div>
    </form>
    {disclosure?.id === active.id && <ConversationDisclosureDialog projectId={active.project_id} id={active.id}
      question={disclosure.question} previousThreadUnavailable={chat.replyError?.code === 'conversation_thread_changed'}
      onClose={() => setDisclosure(null)}
      onAuthorize={(grant, reloadOff) => {
        if (chat.startReply(active.id, disclosure.question, grant, reloadOff)) setDisclosure(null);
      }}/>}
  </section>;
}
