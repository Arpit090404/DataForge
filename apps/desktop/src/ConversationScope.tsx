import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ShieldCheck, ShieldAlert } from 'lucide-react';
import { DEFAULT_CHAT_EFFORT, effortLabel, type ChatConfiguration } from './aiProvidersStatus';
import { conversationError, conversationErrorCode } from './conversations';
import { contextKey, contextKinds, type ContextOption } from './chatContext';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';
import { Tooltip, TooltipContent, TooltipTrigger } from './components/ui/tooltip';

type Resource = { selection: ContextOption['selection']; source_revision: string; projection: string };
export type ScopeStatus = { id: string; model: string; effort?: string; status: string; remaining: number; claim_limit: number;
  expires_at: string; purposes: string[]; investigation_id: string | null; history_policy: string; resources: Resource[] };
type ScopePreview = { token: string; model: string; effort?: string; hours: number; request_limit: number; expires_in_seconds: number;
  purposes: string[]; investigation_id: string | null; history_policy: string; resources: Resource[] };

function resourceLabel(resource: Resource, context: ContextOption[]) {
  return context.find(item => contextKey(item.selection) === contextKey(resource.selection))?.label
    ?? contextKinds[resource.selection.kind];
}

export function ConversationScopeIndicator({ status, context, modelLabel, disabled, exactNext, onExact, onRevoke, onReview }: {
  status: ScopeStatus | null; context: ContextOption[]; disabled?: boolean; exactNext: boolean;
  modelLabel?: string;
  onExact: () => void; onRevoke: () => void; onReview: () => void;
}) {
  const active = status?.status === 'active' && status.remaining > 0;
  const label = exactNext ? 'Exact next turn' : active ? `Authorized · ${status.remaining} left` : status ? 'Review consent' : 'Per-turn consent';
  const trigger = <Button type="button" variant="icon" className="chat-scope-trigger" title={label} aria-label={`Conversation authorization: ${label}`}>
    {active ? <ShieldCheck aria-hidden="true"/> : <ShieldAlert aria-hidden="true"/>}
  </Button>;
  return <Popover>
    <PopoverTrigger disabled={disabled} render={trigger}/>
    <PopoverContent align="start" side="top" className="chat-scope-popover">
      <PopoverTitle className="chat-menu-title">Authorization</PopoverTitle>
      {status ? <>
        <p>{status.status === 'active' ? `${status.remaining} of ${status.claim_limit} requests left` : `Status: ${status.status.replace('_', ' ')}`}</p>
        <Tooltip><TooltipTrigger render={<p tabIndex={0}>Expires {new Date(status.expires_at).toLocaleString()}</p>}/>
          <TooltipContent>Authorization also ends when this project closes or the app restarts.</TooltipContent></Tooltip>
        <p>Model: {modelLabel ?? 'Previously authorized model'} · {effortLabel(status.effort ?? DEFAULT_CHAT_EFFORT)} effort · Recent conversation messages</p>
        <p>Modes: {status.purposes.map(purpose => purpose.replace('_', ' ')).join(', ')}</p>
        <p>{status.investigation_id ? 'Current investigation included' : 'Investigation requests need a separate grant'}</p>
        <p>Sources: {status.resources.length ? status.resources.map(item => resourceLabel(item, context)).join(', ') : 'None selected'}</p>
        {active ? <>
          <Button type="button" size="xs" variant="ghost" onClick={onExact}>{exactNext ? 'Use conversation grant next turn' : 'Use exact disclosure next turn'}</Button>
          <Button type="button" size="xs" variant="ghost" onClick={onRevoke}>Revoke authorization</Button>
        </>
          : <Button type="button" size="xs" variant="ghost" onClick={onReview}>Review consent</Button>}
      </> : <><p>Per-turn disclosure</p>
        <Button type="button" size="xs" variant="ghost" onClick={onReview}>Review consent</Button></>}
    </PopoverContent>
  </Popover>;
}

export function ConversationScopeDialog({ projectId, id, investigationId, context, configuration, modelLabel, requestPending, onClose, onExact,
  onAuthorize }: { projectId: string; id: string; investigationId?: string; context: ContextOption[]; requestPending: boolean;
  configuration: ChatConfiguration; modelLabel: string; onClose: () => void; onExact: () => void;
  onAuthorize: (status: ScopeStatus) => void }) {
  const { model, effort } = configuration;
  const [preview, setPreview] = useState<ScopePreview>();
  const [error, setError] = useState('');
  const [approved, setApproved] = useState(false);
  const [reloadOff, setReloadOff] = useState(false);
  const [busy, setBusy] = useState(false);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    setPreview(undefined); setApproved(false); setReloadOff(false);
    let current = true;
    invoke<ScopePreview>('prepare_conversation_scope_v1', { projectId, id, model, effort, investigationId })
      .then(value => {
        if (!current) return;
        if (value.model !== model || (value.effort ?? DEFAULT_CHAT_EFFORT) !== effort) {
          setError('The prepared model or effort differs from the selected settings.');
          return;
        }
        setPreview(value); setError('');
      },
        cause => { if (current) setError(conversationErrorCode(cause) === 'conversation_grant_source_changed'
          ? 'A selected source changed or is unavailable. Review it in Conversation sources, then remove and reselect its current revision before authorizing. You can still use exact disclosure.'
          : conversationError(cause)); });
    return () => { current = false; };
  }, [projectId, id, model, effort, investigationId, revision]);

  async function authorize() {
    if (!preview || !approved || !reloadOff || busy) return;
    setBusy(true); setError('');
    try {
      const status = await invoke<ScopeStatus>('authorize_conversation_scope_v1', {
        projectId, id, token: preview.token, accepted: approved, automaticReloadDisabled: reloadOff,
      });
      onAuthorize(status);
    } catch (cause) { setError(`${conversationError(cause)} Refresh the review and try again.`); }
    finally { setBusy(false); }
  }

  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose(); }}>
    <DialogContent className="audit-disclosure-dialog">
      <DialogHeader><DialogTitle>Authorize this conversation</DialogTitle></DialogHeader>
      <DialogBody>
        <DialogDescription>Review the sources and spending controls for subsequent Chat and Plan requests.</DialogDescription>
        <p><strong>Codex model</strong> {modelLabel} · <strong>Reasoning effort</strong> {effortLabel(effort)}</p>
        {error && <p className="inline-error" role="alert">{error}</p>}
        {preview ? <div className="chat-scope-review">
          <p><strong>Scope</strong> · {preview.request_limit} requests or {preview.hours} hours, whichever comes first.</p>
          <p>Includes recent messages, Ask and Analyze{preview.investigation_id ? ', and this investigation’s Plan requests' : ''}.</p>
          <p><strong>Selected sources</strong> · {preview.resources.length ? preview.resources.map(item => resourceLabel(item, context)).join(', ') : 'None'}</p>
          <p>Changed source revisions or expanded context require fresh consent. Temporary attachments use exact per-turn disclosure.</p>
          <p>The installed Codex harness runs with your Windows account permissions and may read files beyond this preview. DataForge checks subscription allowance and purchased credits before every request. Additional charges are still possible.</p>
          <label className="ai-provider-confirm"><input type="checkbox" checked={approved} onChange={event => setApproved(event.target.checked)}/>
            <span>I approve this conversation scope and accept the harness permissions and spending risk.</span></label>
          <label className="ai-provider-confirm"><input type="checkbox" checked={reloadOff} onChange={event => setReloadOff(event.target.checked)}/>
            <span>I verified that automatic credit reload is off in my ChatGPT account.</span></label>
        </div> : !error && <p role="status">Preparing authorization…</p>}
      </DialogBody>
      <DialogFooter>
        <Button type="button" variant="ghost" onClick={onExact} disabled={busy}>{requestPending ? 'Use exact disclosure' : 'Cancel'}</Button>
        <Button type="button" variant="ghost" onClick={() => { setRevision(value => value + 1); setError(''); }} disabled={busy}>Refresh</Button>
        <Button type="button" variant="primary" onClick={() => void authorize()} disabled={!preview || !approved || !reloadOff || busy} loading={busy}>{requestPending ? 'Authorize and send' : 'Authorize conversation'}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
