import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChevronDown, Shield, ShieldAlert, ShieldCheck, ShieldX } from 'lucide-react';
import { DEFAULT_CHAT_EFFORT, effortLabel, type ChatConfiguration } from './aiProvidersStatus';
import { conversationError, conversationErrorCode } from './conversations';
import { contextKey, contextKinds, type ContextOption } from './chatContext';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { Progress } from './components/ui/progress';
import { RadioGroup, RadioGroupItem } from './components/ui/radio-group';

type Resource = { selection: ContextOption['selection']; source_revision: string; projection: string };
export type ScopeStatus = { id: string; model: string; effort?: string; status: string; remaining: number; claim_limit: number;
  expires_at: string; purposes: string[]; investigation_id: string | null; history_policy: string; resources: Resource[] };
type ScopePreview = { token: string; model: string; effort?: string; hours: number; request_limit: number; expires_in_seconds: number;
  purposes: string[]; investigation_id: string | null; history_policy: string; resources: Resource[] };

function resourceLabel(resource: Resource, context: ContextOption[]) {
  return context.find(item => contextKey(item.selection) === contextKey(resource.selection))?.label
    ?? contextKinds[resource.selection.kind];
}

export function AuthorizationDetails({ children, label = 'Full disclosure', defaultOpen }: {
  children: ReactNode; label?: string; defaultOpen?: boolean;
}) {
  return <Collapsible defaultOpen={defaultOpen}>
    <CollapsibleTrigger render={<Button type="button" variant="ghost" size="small" className="chat-authorization-details"/>}>
      <span>{label}</span><ChevronDown aria-hidden="true"/>
    </CollapsibleTrigger>
    <CollapsibleContent className="chat-authorization-details-copy">{children}</CollapsibleContent>
  </Collapsible>;
}

function AuthorizationTerms() {
  return <>
    <p>The installed Codex harness runs with your Windows account permissions and may read files beyond the reviewed context.</p>
    <p>DataForge checks subscription allowance and purchased credits before each dispatch. Additional charges are still possible.
      Verify that automatic credit reload is off in your ChatGPT account before authorizing.</p>
  </>;
}

export function ConversationScopeIndicator({ status, changed, unverifiable, blocked, accountRoute, disabled,
  open, onOpenChange, exactNext, canReviewExact, onExact, onRevoke, onReview, onRefresh, review }: {
  status: ScopeStatus | null; changed: boolean; unverifiable: boolean; blocked?: string; accountRoute: string;
  disabled?: boolean; open: boolean; onOpenChange: (open: boolean) => void; exactNext: boolean; canReviewExact: boolean;
  onExact: (exact: boolean) => void; onRevoke: () => void; onReview: () => void; onRefresh: () => void;
  review?: ReactNode;
}) {
  const groupLabel = useId();
  const requestId = useId();
  const conversationId = useId();
  const shield = useRef<HTMLButtonElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const [selected, setSelected] = useState('conversation');
  const active = status?.status === 'active' && status.remaining > 0;
  const state = blocked ? 'Blocked' : unverifiable ? 'Unverifiable'
    : (active && changed) || status?.status === 'scope_changed' ? 'Changed'
    : status?.status === 'expired' ? 'Expired'
    : status?.status === 'exhausted' || status?.status === 'active' && !active ? 'Exhausted'
    : status?.status === 'revoked' ? 'Revoked'
    : exactNext ? 'This request only' : active ? 'Authorized' : 'Required';
  const message = blocked || ({
    Unverifiable: 'The saved authorization or a source could not be verified. Check Sources, then refresh authorization.',
    Changed: changed ? 'The current model or effort is outside the saved authorization. Review a new scope or use exact disclosure.'
      : 'A selected source or its revision changed. Review Sources and reselect the current revision before renewing the scope.',
    Expired: 'Review a new scope or authorize the next request separately.',
    Exhausted: 'The conversation has used its request allowance. A fresh review is required.',
    Revoked: 'Review a new scope or authorize the next request separately.',
  } as Record<string, string>)[state];
  useEffect(() => { if (!open) setSelected(exactNext ? 'request' : 'conversation'); }, [open, exactNext]);
  const tone = state === 'Authorized' ? 'success' : state === 'Blocked' || state === 'Unverifiable' ? 'error'
    : state === 'This request only' ? 'neutral' : 'warning';
  const Icon = tone === 'success' ? ShieldCheck : tone === 'error' ? ShieldX
    : state === 'Required' || tone === 'neutral' ? Shield : ShieldAlert;
  const label = state === 'Authorized' ? `Authorized · ${status?.remaining} left` : state;
  const reviewing = !!review;
  useLayoutEffect(() => {
    if (open && document.activeElement === document.body) title.current?.focus({ preventScroll: true });
  }, [open, reviewing, state]);

  return <Popover open={open} onOpenChange={onOpenChange}>
    <PopoverTrigger disabled={disabled} render={<Button ref={shield} type="button" variant="icon" data-tone={tone}
      className="chat-scope-trigger" title={label} aria-label={`Conversation authorization: ${label}`}/>}>
      <Icon aria-hidden="true"/>
    </PopoverTrigger>
    <PopoverContent align="end" side="top" className="chat-scope-popover"
      finalFocus={interaction => interaction === 'keyboard' ? shield.current : false}>
      <header className="chat-authorization-header">
        <PopoverTitle ref={title} tabIndex={-1} className="chat-menu-title"><Icon aria-hidden="true"/> Authorization</PopoverTitle>
        <span className="chat-authorization-state" data-tone={tone} role="status">{state}</span>
      </header>
      <dl className="chat-authorization-meta">
        <div><dt>Provider</dt><dd>Codex</dd></div>
        <div><dt>Account</dt><dd>{accountRoute}</dd></div>
      </dl>
      <section className="chat-authorization-section">
        <h3>Disclosure</h3>
        <p>Selected data and conversation context are sent to Codex for inference using your existing account and local harness permissions.</p>
        <AuthorizationDetails><AuthorizationTerms/></AuthorizationDetails>
      </section>
      {message && <div className="chat-authorization-section" data-tone={tone}>
        <p>{message}</p>
        {(blocked || state === 'Unverifiable' || state === 'Changed' && !changed) &&
          <Button type="button" size="small" onClick={onRefresh}>Check again</Button>}
      </div>}
      {active && <section className="chat-authorization-section">
        <h3>Scope</h3>
        <p>Ask and Analyze{status.investigation_id ? ' and this investigation’s Plan requests' : ''}.
          {status.history_policy === 'bounded_conversation' ? ' Includes recent messages.' : ''}</p>
        <p>Expires {new Date(status.expires_at).toLocaleString()}. Ends sooner if the project closes or the app restarts.</p>
        <p>{status.remaining} of {status.claim_limit} requests left</p>
        <Progress aria-label="Requests remaining" value={status.remaining} max={status.claim_limit}/>
        <Button type="button" size="small" onClick={onRevoke}>Revoke authorization</Button>
      </section>}
      {review || <section className="chat-authorization-section">
        <h3 id={groupLabel}>Authorize for</h3>
        <RadioGroup aria-labelledby={groupLabel} value={selected} onValueChange={setSelected} className="chat-authorization-options">
          <label htmlFor={requestId}><RadioGroupItem id={requestId} value="request"/><span>This request only</span></label>
          <label htmlFor={conversationId}><RadioGroupItem id={conversationId} value="conversation"/>
            <span>This conversation<small>Up to 8 hours or 20 requests</small></span></label>
        </RadioGroup>
        <Button type="button" variant="primary" className="chat-authorization-primary"
          disabled={!!blocked || (selected === 'conversation' && unverifiable)} onClick={() => {
            if (selected === 'request' || active && state === 'Authorized') onExact(selected === 'request');
            else onReview();
          }}>
          {selected === 'request' ? canReviewExact ? 'Review this request' : 'Use exact disclosure next turn'
            : active && state === 'Authorized' ? 'Use conversation grant next turn' : 'Authorize'}
        </Button>
      </section>}
    </PopoverContent>
  </Popover>;
}
export function ConversationScopeDialog({ projectId, id, investigationId, context, configuration, modelLabel, requestPending, inline, onBusyChange, onClose, onExact,
  onAuthorize }: { projectId: string; id: string; investigationId?: string; context: ContextOption[]; requestPending: boolean;
  inline?: boolean; onBusyChange?: (busy: boolean) => void;
  configuration: ChatConfiguration; modelLabel: string; onClose: () => void; onExact: () => void;
  onAuthorize: (status: ScopeStatus) => void }) {
  const { model, effort } = configuration;
  const [preview, setPreview] = useState<ScopePreview>();
  const [error, setError] = useState('');
  const [approved, setApproved] = useState(false);
  const [reloadOff, setReloadOff] = useState(false);
  const [busy, setBusy] = useState(false);
  const [expired, setExpired] = useState(false);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    setPreview(undefined); setApproved(false); setReloadOff(false); setExpired(false);
    let current = true;
    let expiry: number | undefined;
    invoke<ScopePreview>('prepare_conversation_scope_v1', { projectId, id, model, effort, investigationId })
      .then(value => {
        if (!current) return;
        if (value.model !== model || (value.effort ?? DEFAULT_CHAT_EFFORT) !== effort) {
          setError('The prepared model or effort differs from the selected settings.');
          return;
        }
        setPreview(value); setError('');
        expiry = window.setTimeout(() => setExpired(true), (value.expires_in_seconds ?? 300) * 1000);
      },
        cause => { if (current) setError(conversationErrorCode(cause) === 'conversation_grant_source_changed'
          ? 'A selected source changed or is unavailable. Review it in Conversation sources, then remove and reselect its current revision before authorizing. You can still use exact disclosure.'
          : conversationError(cause)); });
    return () => { current = false; window.clearTimeout(expiry); };
  }, [projectId, id, model, effort, investigationId, revision]);

  async function authorize() {
    if (!preview || !approved || !reloadOff || busy || expired) return;
    setBusy(true); onBusyChange?.(true); setError('');
    try {
      const status = await invoke<ScopeStatus>('authorize_conversation_scope_v1', {
        projectId, id, token: preview.token, accepted: approved, automaticReloadDisabled: reloadOff,
      });
      onAuthorize(status);
    } catch (cause) { setError(`${conversationError(cause)} Refresh the review and try again.`); }
    finally { onBusyChange?.(false); setBusy(false); }
  }

  const body = <>
        {!inline && <><DialogDescription>Review the sources and spending controls for subsequent Chat and Plan requests.</DialogDescription>
          <p><strong>Codex model</strong> {modelLabel} · <strong>Reasoning effort</strong> {effortLabel(effort)}</p></>}
        {error && <p className="inline-error" role="alert">{error}</p>}
        {expired && <p role="status">This review expired. Refresh it before authorizing.</p>}
        {preview ? <div className="chat-scope-review">
          <p><strong>Scope</strong> · {preview.request_limit} requests or {preview.hours} hours, whichever comes first.</p>
          <p>Includes recent messages, Ask and Analyze{preview.investigation_id ? ', and this investigation’s Plan requests' : ''}.</p>
          <AuthorizationDetails label="Reviewed context">
            <p><strong>Selected sources</strong> · {preview.resources.length ? preview.resources.map(item => resourceLabel(item, context)).join(', ') : 'None'}</p>
            <p>Changed source revisions or expanded context require fresh consent. Temporary attachments use exact per-turn disclosure.</p>
          </AuthorizationDetails>
          {inline ? <p>Codex may read files beyond the reviewed context. DataForge checks your subscription before each request. Additional charges are possible.</p>
            : <AuthorizationTerms/>}
          <label className="ai-provider-confirm"><input type="checkbox" checked={approved} disabled={busy || expired} onChange={event => setApproved(event.target.checked)}/>
            <span>I approve this conversation scope and accept the harness permissions and spending risk.</span></label>
          <label className="ai-provider-confirm"><input type="checkbox" checked={reloadOff} disabled={busy || expired} onChange={event => setReloadOff(event.target.checked)}/>
            <span>I verified that automatic credit reload is off in my ChatGPT account.</span></label>
        </div> : !error && <p role="status">Preparing authorization…</p>}
  </>;
  const actions = <>
        <Button type="button" variant="ghost" onClick={onExact} disabled={busy}>{requestPending ? 'Use exact disclosure' : 'Cancel'}</Button>
        <Button type="button" variant="ghost" onClick={() => { setPreview(undefined); setRevision(value => value + 1); setError(''); }} disabled={busy}>Refresh</Button>
        <Button type="button" variant="primary" className={inline ? 'chat-authorization-primary' : undefined}
          onClick={() => void authorize()} disabled={!preview || !approved || !reloadOff || busy || expired} loading={busy}>{requestPending ? 'Authorize and send' : 'Authorize conversation'}</Button>
  </>;
  if (inline) return <section className="chat-authorization-section">
    <h3>Authorize this conversation</h3>
    {body}
    <div className="chat-authorization-actions">{actions}</div>
  </section>;
  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose(); }}>
    <DialogContent className="audit-disclosure-dialog">
      <DialogHeader><DialogTitle>Authorize this conversation</DialogTitle></DialogHeader>
      <DialogBody>{body}</DialogBody>
      <DialogFooter>{actions}</DialogFooter>
    </DialogContent>
  </Dialog>;
}
