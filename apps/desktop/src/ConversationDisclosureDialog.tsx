import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { History, MessageSquare, Paperclip, Send } from 'lucide-react';
import { contextKey, contextKinds, contextNotices, type ContextOption } from './chatContext';
import { selectedModel, storedAuditModel, type CodexDiagnostic } from './aiProvidersStatus';
import { conversationError, type TurnDisclosure } from './conversations';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Item, ItemActions, ItemContent, ItemMedia, ItemTitle } from './components/ui/item';
import { ChoiceSelect } from './components/ui/select';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';

export type DisclosureMode = 'ask' | 'analyze' | 'plan' | 'step_proposal' | 'progress' | 'synthesis';

export function ConversationDisclosureDialog({ projectId, id, investigationId, question, mode, targetStepId, requestOrigin = 'analyst', regeneration, contextItems, preferredModel, onModelSelected, onClose, onAuthorize }: {
  projectId: string;
  id: string;
  investigationId?: string;
  question: string;
  mode: DisclosureMode;
  targetStepId?: string;
  requestOrigin?: 'analyst' | 'plan_tool';
  regeneration?: boolean;
  contextItems: ContextOption[];
  preferredModel?: string;
  onModelSelected?: (model: string, label: string) => void;
  onClose: () => void;
  onAuthorize: (disclosure: TurnDisclosure, automaticReloadDisabled: boolean) => void;
}) {
  const close = useRef<HTMLButtonElement>(null);
  const [revision, setRevision] = useState(0);
  const [catalog, setCatalog] = useState<CodexDiagnostic['models']>([]);
  const [model, setModel] = useState('');
  const [replaceThread, setReplaceThread] = useState(false);
  const [preview, setPreview] = useState<TurnDisclosure>();
  const [failure, setFailure] = useState<{ message: string }>();
  const [approved, setApproved] = useState(false);
  const [reloadOff, setReloadOff] = useState(false);
  const [expired, setExpired] = useState(false);

  useEffect(() => {
    let current = true;
    invoke<CodexDiagnostic>('probe_audit_codex_v1').then(diagnostic => {
      if (!current) return;
      const choice = selectedModel(diagnostic, preferredModel || storedAuditModel());
      setCatalog(diagnostic.models);
      setModel(choice);
      if (choice) onModelSelected?.(choice, diagnostic.models.find(item => item.model === choice)?.display_name ?? choice);
      if (!choice) setFailure({
        message: diagnostic.installed ? 'Codex did not report a supported model. Check AI Providers settings and refresh.'
          : 'Install the Codex CLI, then refresh this preview.',
      });
    }, () => {
      if (current) setFailure({ message: 'Codex status could not be read. Check AI Providers settings and refresh.' });
    });
    return () => { current = false; };
  }, [revision]);

  useEffect(() => {
    resetPreview();
    if (!model) return;
    const isPlannedMode = mode !== 'ask' && mode !== 'analyze';
    if (isPlannedMode && !investigationId) {
      setFailure({ message: 'Select an active investigation before preparing a planned request.' });
      return;
    }
    let current = true;
    let expiry: number | undefined;
    const command = isPlannedMode ? 'prepare_conversation_turn_v2' : 'prepare_conversation_turn_v1';
    const args = isPlannedMode
      ? { projectId, id, investigationId, text: question, model, replaceThread, mode, targetStepId, requestOrigin }
      : { projectId, id, text: question, model, replaceThread, mode, targetStepId };
    invoke<TurnDisclosure>(command, args)
      .then(disclosure => {
        if (!current) return;
        setPreview(disclosure);
        expiry = window.setTimeout(() => setExpired(true), (disclosure.expires_in_seconds ?? 300) * 1000);
      }, cause => {
        if (current) setFailure({ message: conversationError(cause) });
      });
    return () => {
      current = false;
      window.clearTimeout(expiry);
    };
  }, [projectId, id, investigationId, question, model, replaceThread, mode, targetStepId, requestOrigin]);

  function resetPreview() {
    setPreview(undefined);
    setFailure(undefined);
    setApproved(false);
    setReloadOff(false);
    setExpired(false);
  }

  function refresh() {
    resetPreview();
    setModel('');
    setCatalog([]);
    setRevision(value => value + 1);
  }

  const grant = preview?.model === model && !!preview.token && !expired ? preview : undefined;
  const context = (preview?.evidence ?? []).map(item => ({
    key: contextKey(item.selection),
    label: contextItems.find(option => contextKey(option.selection) === contextKey(item.selection))?.label ?? contextKinds[item.selection.kind],
    notices: contextNotices(item),
  }));

  return <Dialog open onOpenChange={open => { if (!open) onClose(); }}>
    <DialogContent className="audit-disclosure-dialog" initialFocus={close}>
      <DialogHeader><DialogTitle>Review Codex disclosure</DialogTitle></DialogHeader>
      <DialogBody>
        <DialogDescription>{regeneration
          ? 'This sends the earlier question as a new turn. The saved answer and analytical results remain. Review the exact context before authorizing.'
          : 'Review the context and account settings before authorizing a single turn.'}</DialogDescription>
        <div className="audit-disclosure-model">
          <label htmlFor="conversation-provider-model">Codex model</label>
          <ChoiceSelect id="conversation-provider-model" value={model} disabled={!catalog.length}
            items={catalog.map(choice => ({ value: choice.model, label: choice.display_name }))}
            placeholder="Checking Codex…" onValueChange={value => {
              if (value !== model) {
                resetPreview(); setModel(value);
                onModelSelected?.(value, catalog.find(item => item.model === value)?.display_name ?? value);
              }
            }}/>
        </div>
        {failure && <p className="inline-error" role="alert">{failure.message}</p>}
        {expired && <p role="status">This preview expired. Refresh it before sending.</p>}
        {preview ? <section className="audit-disclosure-preview" aria-label="Exact outbound context">
          <h3>Exact outbound context</h3>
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
        </section> : !failure && <p role="status">Preparing disclosure…</p>}
        {!replaceThread && preview?.includes_history && <div>
          <Button type="button" variant="ghost" onClick={() => { resetPreview(); setReplaceThread(true); }}>
            Omit saved messages
          </Button>
        </div>}
        <Item variant="outline" size="sm" className="chat-disclosure-confirmation">
          <ItemMedia variant="icon"><Send aria-hidden="true"/></ItemMedia>
          <ItemContent>
            <ItemTitle>Authorization for this turn</ItemTitle>
            <fieldset className="audit-disclosure-consent" aria-label="Confirm disclosure and spending controls" disabled={!grant}>
              <p>The installed Codex harness runs with your Windows account permissions and may read files beyond this preview.</p>
              <p>DataForge checks ChatGPT subscription allowance and purchased credits before dispatch. Additional charges are still possible.</p>
              <label className="ai-provider-confirm"><input type="checkbox" checked={approved} onChange={event => setApproved(event.target.checked)}/>
                <span>I approve this disclosure and accept the harness permissions and spending risk.</span></label>
              <label className="ai-provider-confirm"><input type="checkbox" checked={reloadOff} onChange={event => setReloadOff(event.target.checked)}/>
                <span>I verified that automatic credit reload is off in my ChatGPT account.</span></label>
            </fieldset>
          </ItemContent>
          <ItemActions className="chat-disclosure-actions">
            <Button type="button" variant="ghost" disabled={!preview && !failure} onClick={refresh}>Refresh preview</Button>
            <Button ref={close} type="button" onClick={onClose}>Cancel</Button>
            <Button type="button" variant="primary" disabled={!grant || !approved || !reloadOff}
              onClick={() => { if (grant && approved && reloadOff) onAuthorize(grant, reloadOff); }}>Authorize and send</Button>
          </ItemActions>
        </Item>
      </DialogBody>
    </DialogContent>
  </Dialog>;
}
