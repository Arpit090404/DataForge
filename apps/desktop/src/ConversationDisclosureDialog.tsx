import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { History, MessageSquare, Paperclip, Send } from 'lucide-react';
import { contextKey, contextKinds, contextNotices, type ContextOption } from './chatContext';
import { DEFAULT_CHAT_EFFORT, effortLabel, type ChatConfiguration } from './aiProvidersStatus';
import { conversationError, recordChatTiming, type TurnDisclosure } from './conversations';
import { AuthorizationCheckbox, AuthorizationDetails } from './ConversationScope';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Item, ItemActions, ItemContent, ItemMedia, ItemTitle } from './components/ui/item';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';

export type DisclosureMode = 'ask' | 'analyze' | 'plan' | 'step_proposal' | 'progress' | 'synthesis';

export function ConversationDisclosureDialog({ projectId, id, investigationId, question, mode, targetStepId, handoffTurnId, requestOrigin = 'analyst', regeneration, contextItems, configuration, modelLabel, inline, onClose, onAuthorize }: {
  projectId: string;
  id: string;
  investigationId?: string;
  question: string;
  mode: DisclosureMode;
  targetStepId?: string;
  handoffTurnId?: string;
  requestOrigin?: 'analyst' | 'plan_tool';
  regeneration?: boolean;
  contextItems: ContextOption[];
  configuration: ChatConfiguration;
  modelLabel: string;
  inline?: boolean;
  onClose: () => void;
  onAuthorize: (disclosure: TurnDisclosure, automaticReloadDisabled: boolean) => void;
}) {
  const close = useRef<HTMLButtonElement>(null);
  const [revision, setRevision] = useState(0);
  const { model, effort } = configuration;
  const [replaceThread, setReplaceThread] = useState(false);
  const [preview, setPreview] = useState<TurnDisclosure>();
  const [failure, setFailure] = useState<{ message: string }>();
  const [approved, setApproved] = useState(false);
  const [reloadOff, setReloadOff] = useState(false);
  const [expired, setExpired] = useState(false);

  useEffect(() => {
    resetPreview();
    const isPlannedMode = mode !== 'ask' && mode !== 'analyze';
    if (isPlannedMode && !investigationId) {
      setFailure({ message: 'Select an active investigation before preparing a planned request.' });
      return;
    }
    let current = true;
    let expiry: number | undefined;
    const command = isPlannedMode ? 'prepare_conversation_turn_v2' : 'prepare_conversation_turn_v1';
    const args = isPlannedMode
      ? { projectId, id, investigationId, text: question, model, effort, replaceThread, mode, targetStepId, requestOrigin }
      : { projectId, id, text: question, model, effort, replaceThread, mode, targetStepId, handoffTurnId };
    invoke<TurnDisclosure>(command, args)
      .then(disclosure => {
        if (!current) return;
        recordChatTiming('preparation', disclosure.preparation_ms);
        recordChatTiming('evidence_preparation', disclosure.evidence_preparation_ms);
        if (disclosure.model !== model || (disclosure.effort ?? DEFAULT_CHAT_EFFORT) !== effort) {
          setFailure({ message: 'The prepared model or effort differs from the selected settings.' });
          return;
        }
        setPreview(disclosure);
        expiry = window.setTimeout(() => setExpired(true), (disclosure.expires_in_seconds ?? 300) * 1000);
      }, cause => {
        if (current) setFailure({ message: conversationError(cause) });
      });
    return () => {
      current = false;
      window.clearTimeout(expiry);
    };
  }, [projectId, id, investigationId, question, model, effort, replaceThread, mode, targetStepId, handoffTurnId, requestOrigin, revision]);

  function resetPreview() {
    setPreview(undefined);
    setFailure(undefined);
    setApproved(false);
    setReloadOff(false);
    setExpired(false);
  }

  function refresh() {
    resetPreview();
    setRevision(value => value + 1);
  }

  const grant = preview?.model === model && (preview.effort ?? DEFAULT_CHAT_EFFORT) === effort && !!preview.token && !expired ? preview : undefined;
  const context = (preview?.evidence ?? []).map(item => ({
    key: contextKey(item.selection),
    label: contextItems.find(option => contextKey(option.selection) === contextKey(item.selection))?.label ?? contextKinds[item.selection.kind],
    notices: contextNotices(item),
  }));

  const outbound = preview && <section className="audit-disclosure-preview" aria-label="Exact outbound context">
          {!inline && <h3>Exact outbound context</h3>}
          <p>{preview.recipient}</p>
          <pre tabIndex={0} aria-label="Message to send">{preview.text}</pre>
          {context.some(item => item.notices.length) && <p>Some attached context is limited. Review the exact context and source statuses before sending.</p>}
          <Trace>
            <TraceCollapsible>
              <TraceCollapsibleTrigger>
                <TraceLine><TraceTitle>Context sources{context.length > 0 ? ` · ${context.length} attached` : ''}</TraceTitle></TraceLine>
              </TraceCollapsibleTrigger>
              <TraceCollapsibleContent>
                <Trace>
                  <TraceLine><TraceIcon><MessageSquare/></TraceIcon><TraceTitle>New message</TraceTitle></TraceLine>
                  {preview.includes_history && <TraceLine>
                    <TraceIcon><History/></TraceIcon><TraceTitle>Recent saved messages from this conversation</TraceTitle>
                  </TraceLine>}
                  {context.map(item => <TraceLine key={item.key} title={item.label}>
                    <TraceIcon><Paperclip/></TraceIcon>
                    <TraceTitle>{item.label}{item.notices.length > 0 ? ` · ${item.notices.join(', ')}` : ''}</TraceTitle>
                  </TraceLine>)}
                </Trace>
              </TraceCollapsibleContent>
            </TraceCollapsible>
          </Trace>
          {!preview.includes_history && <p>{context.length
            ? 'No saved conversation messages are included.' : 'This request includes the new message only.'}</p>}
        </section>;
  const body = <>
        {!inline && <DialogDescription>{regeneration
          ? 'This sends the earlier question as a new turn. The saved answer and analytical results remain. Review the exact context before authorizing.'
          : 'Review the context and account settings before authorizing a single turn.'}</DialogDescription>}
        {!inline && <p><strong>Codex model</strong> {modelLabel} · <strong>Reasoning effort</strong> {effortLabel(effort)}</p>}
        {failure && <p className="inline-error" role="alert">{failure.message}</p>}
        {expired && <p role="status">This preview expired. Refresh it before sending.</p>}
        {outbound ? (inline ? <AuthorizationDetails label="Exact outbound context" defaultOpen>{outbound}</AuthorizationDetails> : outbound)
          : !failure && <p role="status">Preparing disclosure…</p>}
        {!replaceThread && preview?.includes_history && <div>
          <Button type="button" variant="ghost" onClick={() => { resetPreview(); setReplaceThread(true); }}>
            Omit saved messages
          </Button>
        </div>}
  </>;
  const confirmations = <fieldset className="audit-disclosure-consent" aria-label="Confirm disclosure and spending controls" disabled={!grant}>
              {!inline && <>
                <p>The installed Codex harness runs with your Windows account permissions and may read files beyond this preview.</p>
                <p>DataForge checks ChatGPT subscription allowance and purchased credits before dispatch. Additional charges are still possible.</p>
              </>}
              <AuthorizationCheckbox checked={approved} disabled={!grant} onCheckedChange={setApproved}>
                I approve this disclosure and accept the harness permissions and spending risk.
              </AuthorizationCheckbox>
              <AuthorizationCheckbox checked={reloadOff} disabled={!grant} onCheckedChange={setReloadOff}>
                I verified that automatic credit reload is off in my ChatGPT account.
              </AuthorizationCheckbox>
  </fieldset>;
  const actions = <>
            {(failure || expired || !inline) && <Button type="button" variant="ghost" disabled={!preview && !failure} onClick={refresh}>Refresh preview</Button>}
            <Button ref={close} type="button" variant={inline ? 'ghost' : undefined} onClick={onClose}>Cancel</Button>
            <Button type="button" variant="primary" className={inline ? 'chat-authorization-primary' : undefined} disabled={!grant || !approved || !reloadOff}
              onClick={() => { if (grant && approved && reloadOff) onAuthorize(grant, reloadOff); }}>Authorize and send</Button>
  </>;
  if (inline) return <section className="chat-authorization-section">
    <h3>Request review</h3>
    {regeneration && <p>This sends the earlier question as a new turn. The saved answer and results remain.</p>}
    {body}
    {confirmations}
    <div className="chat-authorization-actions">{actions}</div>
  </section>;
  return <Dialog open onOpenChange={open => { if (!open) onClose(); }}>
    <DialogContent className="audit-disclosure-dialog" initialFocus={close}>
      <DialogHeader><DialogTitle>Review Codex disclosure</DialogTitle></DialogHeader>
      <DialogBody>
        {body}
        <Item variant="outline" size="sm" className="chat-disclosure-confirmation">
          <ItemMedia variant="icon"><Send aria-hidden="true"/></ItemMedia>
          <ItemContent>
            <ItemTitle>Authorization for this turn</ItemTitle>
            {confirmations}
          </ItemContent>
          <ItemActions className="chat-disclosure-actions">{actions}</ItemActions>
        </Item>
      </DialogBody>
    </DialogContent>
  </Dialog>;
}
