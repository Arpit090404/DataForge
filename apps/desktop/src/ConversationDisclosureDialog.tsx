import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { selectedModel, storedAuditModel, type CodexDiagnostic } from './aiProvidersStatus';
import { conversationError, conversationErrorCode, type TurnDisclosure } from './conversations';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { ChoiceSelect } from './components/ui/select';

export function ConversationDisclosureDialog({ projectId, id, question, previousThreadUnavailable, onClose, onAuthorize }: {
  projectId: string;
  id: string;
  question: string;
  previousThreadUnavailable: boolean;
  onClose: () => void;
  onAuthorize: (disclosure: TurnDisclosure, automaticReloadDisabled: boolean) => void;
}) {
  const close = useRef<HTMLButtonElement>(null);
  const [revision, setRevision] = useState(0);
  const [catalog, setCatalog] = useState<CodexDiagnostic['models']>([]);
  const [model, setModel] = useState('');
  const [replaceThread, setReplaceThread] = useState(false);
  const [preview, setPreview] = useState<TurnDisclosure>();
  const [failure, setFailure] = useState<{ code?: string; message: string }>();
  const [approved, setApproved] = useState(false);
  const [reloadOff, setReloadOff] = useState(false);
  const [expired, setExpired] = useState(false);

  useEffect(() => {
    let current = true;
    invoke<CodexDiagnostic>('probe_audit_codex_v1').then(diagnostic => {
      if (!current) return;
      const choice = selectedModel(diagnostic, storedAuditModel());
      setCatalog(diagnostic.models);
      setModel(choice);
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
    if (!model || (previousThreadUnavailable && !replaceThread)) return;
    let current = true;
    let expiry: number | undefined;
    invoke<TurnDisclosure>('prepare_conversation_turn_v1', { projectId, id, text: question, model, replaceThread })
      .then(disclosure => {
        if (!current) return;
        setPreview(disclosure);
        expiry = window.setTimeout(() => setExpired(true), (disclosure.expires_in_seconds ?? 300) * 1000);
      }, cause => {
        if (current) setFailure({ code: conversationErrorCode(cause), message: conversationError(cause) });
      });
    return () => {
      current = false;
      window.clearTimeout(expiry);
    };
  }, [projectId, id, question, model, previousThreadUnavailable, replaceThread]);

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

  const requiresReplacement = previousThreadUnavailable || failure?.code === 'conversation_thread_changed';
  const grant = preview?.model === model && !!preview.token && !expired ? preview : undefined;

  return <Dialog open onOpenChange={open => { if (!open) onClose(); }}>
    <DialogContent className="audit-disclosure-dialog" initialFocus={close}>
      <DialogHeader><DialogTitle>Review Codex disclosure</DialogTitle></DialogHeader>
      <DialogBody>
        <DialogDescription>Review the message and account settings before authorizing a single turn.</DialogDescription>
        <div className="audit-disclosure-model">
          <label htmlFor="conversation-provider-model">Codex model</label>
          <ChoiceSelect id="conversation-provider-model" value={model} disabled={!catalog.length}
            items={catalog.map(choice => ({ value: choice.model, label: choice.display_name }))}
            placeholder="Checking Codex…" onValueChange={value => {
              if (value !== model) { resetPreview(); setModel(value); }
            }}/>
        </div>
        {failure && <p className="inline-error" role="alert">{failure.message}</p>}
        {expired && <p role="status">This preview expired. Refresh it before sending.</p>}
        {preview ? <section className="audit-disclosure-preview" aria-label="Exact outbound message">
          <h3>Exact outbound message</h3>
          <p>{preview.recipient}</p>
          <pre tabIndex={0} aria-label="Message to send">{preview.text}</pre>
          <p>{preview.resumes_thread
            ? 'Codex can use previously disclosed context from this conversation’s provider thread.'
            : 'Codex will start a fresh provider thread with this message. Saved Chat history stays in DataForge.'}</p>
        </section> : !failure && (requiresReplacement && !replaceThread
          ? <p role="status">The previous Codex thread could not resume. Use a fresh thread to review this message again.</p>
          : <p role="status">Preparing disclosure…</p>)}
        {!replaceThread && (requiresReplacement || preview?.resumes_thread) && <div>
          <Button type="button" variant="ghost" onClick={() => { resetPreview(); setReplaceThread(true); }}>
            Use a fresh Codex thread
          </Button>
        </div>}
        <fieldset className="audit-disclosure-consent" disabled={!grant}>
          <legend>Authorization for this turn</legend>
          <p>The installed Codex harness runs with your Windows account permissions and may read files beyond this preview.</p>
          <p>DataForge checks ChatGPT subscription allowance and purchased credits before dispatch. Additional charges are still possible.</p>
          <label className="ai-provider-confirm"><input type="checkbox" checked={approved} onChange={event => setApproved(event.target.checked)}/>
            <span>I approve this disclosure and accept the harness permissions and spending risk.</span></label>
          <label className="ai-provider-confirm"><input type="checkbox" checked={reloadOff} onChange={event => setReloadOff(event.target.checked)}/>
            <span>I verified that automatic credit reload is off in my ChatGPT account.</span></label>
        </fieldset>
      </DialogBody>
      <DialogFooter>
        <Button ref={close} type="button" onClick={onClose}>Cancel</Button>
        <Button type="button" variant="ghost" disabled={!preview && !failure} onClick={refresh}>Refresh preview</Button>
        <Button type="button" variant="primary" disabled={!grant || !approved || !reloadOff}
          onClick={() => { if (grant && approved && reloadOff) onAuthorize(grant, reloadOff); }}>Authorize and send</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
