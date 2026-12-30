import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { ChoiceSelect } from './components/ui/select';
import { admissionMessage, advisoryError, auditModels, selectedModel, storedAuditModel, type CodexDiagnostic } from './aiProvidersStatus';
import type { AdvisoryDisclosure } from './notebookAudit';

export function NotebookAdvisoryDialog({ auditId, onClose, onAuthorize }: {
  auditId: string;
  onClose: () => void;
  onAuthorize: (consentId: string, automaticReloadDisabledConfirmed: boolean) => void;
}) {
  const close = useRef<HTMLButtonElement>(null);
  const [revision, setRevision] = useState(0);
  const [provider, setProvider] = useState<{ diagnostic: CodexDiagnostic | null; model: string }>();
  const [disclosure, setDisclosure] = useState<AdvisoryDisclosure>();
  const [error, setError] = useState('');
  const [accepted, setAccepted] = useState(false);
  const [reloadOff, setReloadOff] = useState(false);
  const [expired, setExpired] = useState(false);

  useEffect(() => {
    let current = true;
    invoke<CodexDiagnostic>('probe_audit_codex_v1').then(diagnostic => {
      if (current) setProvider({ diagnostic, model: selectedModel(diagnostic, storedAuditModel()) });
    }, () => {
      if (current) setProvider({ diagnostic: null, model: '' });
    });
    return () => { current = false; };
  }, [revision]);

  useEffect(() => {
    if (!provider) return;
    let current = true;
    let expiry: number;
    invoke<AdvisoryDisclosure>('prepare_audit_advisory_v1', { id: auditId, selectedModel: provider.model || null })
      .then(next => {
        if (!current) return;
        setDisclosure(next);
        if (next.consent_id && next.expires_in_seconds != null) {
          expiry = window.setTimeout(() => setExpired(true), next.expires_in_seconds * 1000);
        }
      }, failure => {
        if (!current) return;
        setError(typeof failure?.message === 'string' ? failure.message : 'The audit preview could not be prepared.');
      });
    return () => { current = false; window.clearTimeout(expiry); };
  }, [auditId, provider]);

  function clearApproval() {
    setDisclosure(undefined);
    setAccepted(false);
    setReloadOff(false);
    setExpired(false);
    setError('');
  }

  const blockers = [...new Set([
    ...(provider?.diagnostic?.audit_blocking_reasons ?? provider?.diagnostic?.blocking_reasons ?? []).map(admissionMessage),
    ...(disclosure?.blocking_reason ? [advisoryError({ code: disclosure.blocking_reason })] : []),
  ])];
  const consent = provider?.diagnostic && !blockers.length && !expired
    && disclosure?.selected_model === provider.model ? disclosure.consent_id : null;
  const models = auditModels(provider?.diagnostic ?? null);

  return <Dialog open onOpenChange={next => { if (!next) onClose(); }}>
    <DialogContent className="audit-disclosure-dialog" initialFocus={close}>
      <DialogHeader><DialogTitle>Review AI disclosure</DialogTitle></DialogHeader>
      <DialogBody>
        <DialogDescription>Inspect exactly what this audit will send before authorizing one cloud review.</DialogDescription>
        <div className="audit-disclosure-model">
          <label htmlFor="audit-review-model">Codex model</label>
          <ChoiceSelect id="audit-review-model" value={provider?.model ?? ''} disabled={!models.length}
            items={models.map(model => ({ value: model.model, label: model.display_name }))}
            placeholder={models.length ? 'Choose a current model' : 'Unavailable'} onValueChange={model => {
              clearApproval();
              if (provider) setProvider({ ...provider, model });
            }}/>
        </div>
        {provider && (provider.diagnostic ? blockers.length > 0 && <ul className="audit-disclosure-blockers">
          {blockers.map(reason => <li key={reason}>{reason}</li>)}
        </ul> : <p role="status">Codex status could not be read.</p>)}
        {error && <p className="inline-error" role="alert">{error}</p>}
        {expired && <p role="status">This preview has expired. Refresh it before authorizing a review.</p>}
        {disclosure ? <section className="audit-disclosure-preview" aria-label="Exact outbound context">
          <h3>Exact outbound context</h3>
          <p>{disclosure.conservative_token_budget.toLocaleString()} UTF-8 bytes · {disclosure.recipient}</p>
          <pre tabIndex={0} aria-label="Outbound Markdown">{disclosure.markdown}</pre>
        </section> : !error && <p role="status">Preparing the saved context and checking Codex…</p>}
        <fieldset className="audit-disclosure-consent" disabled={!consent}>
          <legend>Authorization for this review</legend>
          <p>{disclosure?.trust_notice ?? 'The selected context goes to OpenAI cloud inference through the installed Codex CLI. The harness may read files available to your Windows account.'}</p>
          <p>DataForge checks subscription allowance and purchased credits again at launch. These safeguards reduce spending risk and cannot guarantee zero additional charges.</p>
          {disclosure?.review_override_enabled && <p>The local Audit allowance buffer is bypassed for this review. Codex restrictions still apply.</p>}
          <label className="ai-provider-confirm"><input type="checkbox" checked={accepted} onChange={event => setAccepted(event.target.checked)}/>
            <span>I approve this exact disclosure and accept the harness permissions and residual spending risk.</span></label>
          <label className="ai-provider-confirm"><input type="checkbox" checked={reloadOff} onChange={event => setReloadOff(event.target.checked)}/>
            <span>I verified that automatic credit reload is off in my ChatGPT account.</span></label>
        </fieldset>
      </DialogBody>
      <DialogFooter>
        <Button ref={close} type="button" onClick={onClose}>Close</Button>
        <Button type="button" variant="ghost" disabled={!disclosure && !error} onClick={() => {
          clearApproval();
          setProvider(undefined);
          setRevision(value => value + 1);
        }}>Refresh preview</Button>
        <Button type="button" variant="primary" disabled={!consent || !accepted || !reloadOff}
          onClick={() => { if (consent && accepted && reloadOff) onAuthorize(consent, reloadOff); }}>Authorize and run</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
