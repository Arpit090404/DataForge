import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChevronDown, Shield, ShieldAlert, ShieldCheck, ShieldX } from 'lucide-react';
import { DEFAULT_CHAT_EFFORT, effortLabel, type ChatConfiguration } from './aiProvidersStatus';
import { conversationError, conversationErrorCode } from './conversations';
import { contextKey, contextKinds, type ContextOption } from './chatContext';
import { Button } from './components/ui/button';
import { Checkbox } from './components/ui/checkbox';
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

function projectionLabel(resource: Resource) {
  if (resource.projection === 'metadata') return 'Metadata';
  if (resource.projection === 'bounded_result') return 'Bounded result';
  return resource.selection.kind === 'dataset' ? 'Source schema and metadata' : 'Bounded preview';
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

export function AuthorizationCheckbox({ children, checked, onCheckedChange, disabled }: {
  children: ReactNode; checked: boolean; onCheckedChange: (checked: boolean) => void; disabled?: boolean;
}) {
  const label = useId();
  return <label className="chat-authorization-checkbox" htmlFor={label}>
    <Checkbox id={label} checked={checked} disabled={disabled} onCheckedChange={onCheckedChange}/>
    <span>{children}</span>
  </label>;
}

function AuthorizationTerms() {
  return <>
    <p>The installed Codex harness runs with your Windows account permissions and may read files beyond the reviewed context.</p>
    <p>DataForge checks subscription allowance and purchased credits before each dispatch. Additional charges are still possible.
      Verify that automatic credit reload is off in your ChatGPT account before authorizing.</p>
  </>;
}

export function ConversationScopeIndicator({ status, changed, unverifiable, blocked, accountRoute, disabled,
  open, onOpenChange, scope, onScopeChange, exactOnly, reviewReason, requestAvailable, onRevoke, onRefresh, review }: {
  status: ScopeStatus | null; changed: boolean; unverifiable: boolean; blocked?: string; accountRoute: string;
  disabled?: boolean; open: boolean; onOpenChange: (open: boolean) => void;
  scope: 'request' | 'conversation'; onScopeChange: (scope: 'request' | 'conversation') => void;
  exactOnly?: boolean; reviewReason?: string; requestAvailable: boolean;
  onRevoke: () => void; onRefresh: () => void;
  review?: ReactNode;
}) {
  const groupLabel = useId();
  const requestId = useId();
  const conversationId = useId();
  const shield = useRef<HTMLButtonElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const active = status?.status === 'active' && status.remaining > 0;
  const state = blocked ? 'Blocked' : unverifiable ? 'Unverifiable'
    : (active && changed) || status?.status === 'scope_changed' ? 'Changed'
    : status?.status === 'expired' ? 'Expired'
    : status?.status === 'exhausted' || status?.status === 'active' && !active ? 'Exhausted'
    : status?.status === 'revoked' ? 'Revoked'
    : active ? 'Authorized' : 'Required';
  const message = blocked || ({
    Unverifiable: 'The saved authorization or a source could not be verified. Check Sources, then refresh authorization.',
    Changed: changed ? 'The current model or effort is outside the saved authorization. Review a new scope or use exact disclosure.'
      : 'A selected source or its revision changed. Review Sources and reselect the current revision before renewing the scope.',
    Expired: 'Review a new scope or authorize the next request separately.',
    Exhausted: 'The conversation has used its request allowance. A fresh review is required.',
    Revoked: 'Review a new scope or authorize the next request separately.',
  } as Record<string, string>)[state];
  const tone = state === 'Authorized' ? 'success' : state === 'Blocked' || state === 'Unverifiable' ? 'error' : 'warning';
  const Icon = tone === 'success' ? ShieldCheck : tone === 'error' ? ShieldX
    : state === 'Required' ? Shield : ShieldAlert;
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
        <p>Codex receives the reviewed context. Its local harness may read other files. Subscription checks run before sending, and additional charges are possible.</p>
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
      {!blocked && <section className="chat-authorization-section">
        <h3 id={groupLabel}>Authorize for</h3>
        <RadioGroup aria-labelledby={groupLabel} value={exactOnly ? 'request' : scope}
          onValueChange={value => { if (value === 'request' || value === 'conversation') onScopeChange(value); }}
          className="chat-authorization-options">
          <label htmlFor={requestId}><RadioGroupItem id={requestId} value="request"/><span>This request only</span></label>
          <label htmlFor={conversationId}><RadioGroupItem id={conversationId} value="conversation" disabled={exactOnly || unverifiable}/>
            <span>This conversation<small>Up to 8 hours or 20 requests</small></span></label>
        </RadioGroup>
        {reviewReason && <p role="status">{reviewReason}</p>}
        {(scope === 'request' || exactOnly) && !requestAvailable && !review && <p>Enter a message to review a single request.</p>}
      </section>}
      {!blocked && review}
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
            {preview.resources.length ? <ul className="chat-authorization-resources" aria-label="Reviewed sources">
              {preview.resources.map(item => <li key={contextKey(item.selection)}>
                <strong>{resourceLabel(item, context)}</strong> · {projectionLabel(item)}
              </li>)}
            </ul> : <p>No saved sources in this scope.</p>}
            <p>Changed source revisions or expanded context require fresh consent. Temporary attachments use exact per-turn disclosure.</p>
          </AuthorizationDetails>
          {!inline && <AuthorizationTerms/>}
          <AuthorizationCheckbox checked={approved} disabled={busy || expired} onCheckedChange={setApproved}>
            I approve this conversation scope and accept the harness permissions and spending risk.
          </AuthorizationCheckbox>
          <AuthorizationCheckbox checked={reloadOff} disabled={busy || expired} onCheckedChange={setReloadOff}>
            I verified that automatic credit reload is off in my ChatGPT account.
          </AuthorizationCheckbox>
        </div> : !error && <p role="status">Preparing authorization…</p>}
  </>;
  const actions = <>
        {inline && <Button type="button" variant="ghost" onClick={onClose} disabled={busy}>Cancel</Button>}
        {!inline && <Button type="button" variant="ghost" onClick={onExact} disabled={busy}>{requestPending ? 'Use exact disclosure' : 'Cancel'}</Button>}
        {(error || expired || !inline) && <Button type="button" variant="ghost" onClick={() => { setPreview(undefined); setRevision(value => value + 1); setError(''); }} disabled={busy}>Refresh review</Button>}
        <Button type="button" variant="primary" className={inline ? 'chat-authorization-primary' : undefined}
          onClick={() => void authorize()} disabled={!preview || !approved || !reloadOff || busy || expired} loading={busy}>{requestPending ? 'Authorize and send' : 'Authorize conversation'}</Button>
  </>;
  if (inline) return <section className="chat-authorization-section">
    <h3>Conversation review</h3>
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
