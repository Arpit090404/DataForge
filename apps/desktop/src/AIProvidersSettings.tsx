import { useEffect, useState } from 'react';
import { CircleAlert, RefreshCw, Settings2, X } from 'lucide-react';
import { Badge } from './components/ui/badge';
import { Button, IconButton } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { ChoiceSelect } from './components/ui/select';
import { admissionMessage, auditModels, codexStatus, effortLabel, selectedModel, storedAuditModel, AUDIT_MODEL_KEY, usageWindowLabel } from './aiProvidersStatus';
import { refreshCodexCapabilities, useCodexCapabilities } from './codexCapabilities';

export default function AIProvidersSettings({ onClose }: { onClose: () => void }) {
  const { diagnostic, loading, error, models, configuration, model: chatModel, issue, chooseModel: chooseChatModel,
    chooseEffort } = useCodexCapabilities();
  const [preference, setPreference] = useState(storedAuditModel);
  const [reloadConfirmed, setReloadConfirmed] = useState(false);
  useEffect(() => { void refreshCodexCapabilities(); }, []);
  const model = selectedModel(diagnostic, preference);
  const auditChoices = auditModels(diagnostic);
  const blockers = diagnostic?.blocking_reasons ?? [];
  const installationHelp = !!diagnostic && (!diagnostic.installed || diagnostic.authentication === 'signed_out');
  const status = codexStatus(diagnostic);
  const statusVariant = status === 'ChatGPT connected' ? 'ready' : status === 'Not installed' || status === 'Signed out' ? 'changed' : 'missing';
  function chooseModel(value: string) {
    setPreference(value);
    try { window.localStorage.setItem(AUDIT_MODEL_KEY, value); } catch { /* Selection remains available for this session. */ }
  }

  return <Dialog open onOpenChange={next => { if (!next) onClose(); }}>
    <DialogContent className="ai-providers-dialog">
      <DialogHeader><div><span className="eyebrow">SETTINGS / AI PROVIDERS</span><DialogTitle>AI Providers</DialogTitle></div><IconButton label="Close AI Providers settings" onClick={onClose}><X/></IconButton></DialogHeader>
      <DialogBody>
        <div className="ai-providers-layout">
          <div className="ai-provider-list" aria-label="Configured providers"><div className="ai-provider-item" aria-current="page"><strong>Codex</strong><span>{diagnostic?.version ? `CLI ${diagnostic.version}` : 'Local CLI'}</span></div></div>
          <div className="ai-provider-detail">
            <div className="ai-provider-heading"><div><h3>Codex</h3><p>Chat and analytical audit harness</p></div><Button size="small" onClick={() => { setReloadConfirmed(false); void refreshCodexCapabilities(); }} loading={loading}><RefreshCw aria-hidden="true"/>Refresh status</Button></div>
            <div className="ai-provider-row"><span>Installation</span><strong>{!diagnostic && loading ? 'Checking…' : diagnostic?.installed ? `Codex CLI ${diagnostic.version ?? 'version unknown'}` : 'Not found'}</strong></div>
            <div className="ai-provider-row"><span>Authentication</span><Badge marker variant={statusVariant}>{loading && !diagnostic ? 'Checking' : status}</Badge></div>
            <div className="ai-provider-row"><span>Effective route</span><strong>{diagnostic?.route === 'native_chatgpt' ? 'Native ChatGPT subscription' : diagnostic?.route === 'api_key' ? 'API key' : diagnostic?.route === 'custom' ? 'Custom provider' : 'Unavailable'}</strong></div>
            <div className="ai-provider-row ai-provider-model"><label htmlFor="codex-chat-model">Chat model</label><div>
              <ChoiceSelect id="codex-chat-model" value={chatModel?.model ?? ''} onValueChange={chooseChatModel} disabled={!models.length || loading}
                items={models.map(choice => ({ value: choice.model, label: choice.display_name }))} placeholder="Choose model"/>
              <small>From the installed Codex catalog. Account access is checked separately.</small>
            </div></div>
            <div className="ai-provider-row ai-provider-model"><label htmlFor="codex-chat-effort">Reasoning effort</label><div>
              <ChoiceSelect id="codex-chat-effort" value={configuration?.effort ?? ''} onValueChange={chooseEffort} disabled={!chatModel?.supported_efforts.length || loading}
                items={chatModel?.supported_efforts.map(effort => ({
                  value: effort, label: effortLabel(effort, chatModel) + (chatModel.guarded_efforts.includes(effort) ? '' : ' (unavailable)'),
                  disabled: !chatModel.guarded_efforts.includes(effort),
                })) ?? []} placeholder="Choose effort"/>
              {!loading && issue && <small>{issue}</small>}
            </div></div>
            <div className="ai-provider-row ai-provider-model"><label htmlFor="codex-audit-model">Audit model</label><div><ChoiceSelect id="codex-audit-model" value={model} onValueChange={chooseModel} disabled={!auditChoices.length || loading} items={auditChoices.map(choice => ({ value: choice.model, label: choice.display_name }))} placeholder="Choose audit model"/><small>{preference && !model && !loading ? 'The saved Audit model is unavailable. Choose a current low-effort model.' : 'Audits use low reasoning effort and the standard service tier.'}</small></div></div>
            <section className="ai-provider-section" aria-label="Usage windows"><h4>Usage windows</h4>{diagnostic?.usage_windows?.length ? <div className="ai-provider-windows">{diagnostic.usage_windows.map((window, index) => <div key={`${window.limit_id}-${window.window}-${index}`}><span>{window.limit_id} · {usageWindowLabel(window.duration_minutes, window.window)}</span><strong>{Math.max(0, 100 - window.used_percent).toFixed(0)}% remaining</strong><small>Resets {new Date(window.resets_at * 1000).toLocaleString()}</small></div>)}</div> : <p>Usage windows are unavailable.</p>}</section>
            <section className="ai-provider-section" aria-label="Subscription safeguards"><h4>Subscription safeguards</h4><p>DataForge requires at least 15% remaining in every reported window and blocks when purchased credits are available or usage data is incomplete. These safeguards reduce spending risk and cannot guarantee zero additional charges.</p><label className="ai-provider-confirm"><input type="checkbox" checked={reloadConfirmed} onChange={event => setReloadConfirmed(event.target.checked)}/><span>I checked my ChatGPT account and automatic credit reload is disabled.</span></label><p className="ai-provider-note">This confirmation applies to this settings visit. Confirm it again when you authorize a review.</p></section>
            <section className="ai-provider-section" aria-label="Admission status"><h4>Admission status</h4>{error && <p className="ai-provider-error" role="alert"><CircleAlert aria-hidden="true"/>{error}</p>}{blockers.length ? <ul className="ai-provider-blocks">{blockers.map(reason => <li key={reason}><CircleAlert aria-hidden="true"/>{admissionMessage(reason)}</li>)}</ul> : <p>{loading ? 'Checking Codex status…' : diagnostic ? 'No subscription admission block reported. Codex determines model access at request time.' : 'Subscription status is unavailable.'}</p>}</section>
            {installationHelp && <section className="ai-provider-section" aria-label="Codex setup"><h4>Set up Codex</h4><p>Install the official Codex CLI with <code>npm install -g @openai/codex</code>, then run <code>codex login</code> and choose ChatGPT sign-in. Return here and refresh status. See the official Codex CLI documentation for other installation methods.</p></section>}
            <div className="ai-provider-disclosure"><Settings2 aria-hidden="true"/><p>Codex sends approved Chat or Audit context to OpenAI cloud inference after the applicable authorization and DataForge admission checks. The trusted local harness runs with your Windows account permissions and may read files beyond the approved package. Local audits work independently of Codex.</p></div>
          </div>
        </div>
      </DialogBody>
      <DialogFooter><Button size="small" onClick={onClose}>Close</Button></DialogFooter>
    </DialogContent>
  </Dialog>;
}
