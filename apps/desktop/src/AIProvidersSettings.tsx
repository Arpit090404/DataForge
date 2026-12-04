import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { CircleAlert, RefreshCw, Settings2, X } from 'lucide-react';
import { Badge } from './components/ui/badge';
import { Button, IconButton } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Select } from './components/ui/select';
import { admissionMessage, codexStatus, selectedModel, usageWindowLabel, type CodexDiagnostic } from './aiProvidersStatus';

const MODEL_KEY = 'dataforge:codex-audit-model';

function storedModel(): string {
  try { return window.localStorage.getItem(MODEL_KEY) ?? ''; } catch { return ''; }
}

export default function AIProvidersSettings({ onClose }: { onClose: () => void }) {
  const [diagnostic, setDiagnostic] = useState<CodexDiagnostic | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [preference, setPreference] = useState(storedModel);
  const [reloadConfirmed, setReloadConfirmed] = useState(false);
  const request = useRef(0);

  async function refresh() {
    const current = ++request.current;
    setLoading(true);
    setError('');
    try {
      const next = await invoke<CodexDiagnostic>('probe_audit_codex_v1');
      if (request.current === current) setDiagnostic(next);
    } catch {
      if (request.current === current) { setDiagnostic(null); setError('Codex status could not be read. Check the installation and refresh.'); }
    } finally {
      if (request.current === current) setLoading(false);
    }
  }
  useEffect(() => { void refresh(); return () => { request.current++; }; }, []);

  const model = selectedModel(diagnostic, preference);
  const blockers = diagnostic?.blocking_reasons ?? [];
  const installationHelp = !!diagnostic && (!diagnostic.installed || diagnostic.authentication === 'signed_out');
  const status = codexStatus(diagnostic);
  const statusVariant = status === 'ChatGPT connected' ? 'ready' : status === 'Not installed' || status === 'Signed out' ? 'changed' : 'missing';
  function chooseModel(value: string) {
    setPreference(value);
    try { window.localStorage.setItem(MODEL_KEY, value); } catch { /* Selection remains available for this session. */ }
  }

  return <Dialog open onOpenChange={next => { if (!next) onClose(); }}>
    <DialogContent className="ai-providers-dialog">
      <DialogHeader><div><span className="eyebrow">SETTINGS / AI PROVIDERS</span><DialogTitle>AI Providers</DialogTitle></div><IconButton label="Close AI Providers settings" onClick={onClose}><X/></IconButton></DialogHeader>
      <DialogBody>
        <div className="ai-providers-layout">
          <div className="ai-provider-list" aria-label="Configured providers"><div className="ai-provider-item" aria-current="page"><strong>Codex</strong><span>{diagnostic?.version ? `CLI ${diagnostic.version}` : 'Local CLI'}</span></div></div>
          <div className="ai-provider-detail">
            <div className="ai-provider-heading"><div><h3>Codex</h3><p>Standalone analytical audit harness</p></div><Button size="small" onClick={() => void refresh()} loading={loading}><RefreshCw aria-hidden="true"/>Refresh status</Button></div>
            <div className="ai-provider-row"><span>Installation</span><strong>{!diagnostic && loading ? 'Checking…' : diagnostic?.installed ? `Codex CLI ${diagnostic.version ?? 'version unknown'}` : 'Not found'}</strong></div>
            <div className="ai-provider-row"><span>Authentication</span><Badge variant={statusVariant}>{loading && !diagnostic ? 'Checking' : status}</Badge></div>
            <div className="ai-provider-row"><span>Effective route</span><strong>{diagnostic?.route === 'native_chatgpt' ? 'Native ChatGPT subscription' : diagnostic?.route === 'api_key' ? 'API key' : diagnostic?.route === 'custom' ? 'Custom provider' : 'Unavailable'}</strong></div>
            <div className="ai-provider-row ai-provider-model"><label htmlFor="codex-audit-model">Audit model</label><div><Select id="codex-audit-model" value={model} onChange={event => chooseModel(event.target.value)} disabled={!diagnostic?.models.length || loading}><option value="">No supported models reported</option>{diagnostic?.models.map(choice => <option key={choice.model} value={choice.model}>{choice.display_name}</option>)}</Select><small>Codex catalog entry with low reasoning effort; listing does not prove account access.</small></div></div>
            <section className="ai-provider-section" aria-label="Usage windows"><h4>Usage windows</h4>{diagnostic?.usage_windows.length ? <div className="ai-provider-windows">{diagnostic.usage_windows.map((window, index) => <div key={`${window.limit_id}-${window.window}-${index}`}><span>{window.limit_id} · {usageWindowLabel(window.duration_minutes, window.window)}</span><strong>{Math.max(0, 100 - window.used_percent).toFixed(0)}% remaining</strong><small>Resets {new Date(window.resets_at * 1000).toLocaleString()}</small></div>)}</div> : <p>Usage windows are unavailable.</p>}</section>
            <section className="ai-provider-section" aria-label="Subscription safeguards"><h4>Subscription safeguards</h4><p>DataForge requires at least 15% remaining in every reported window and blocks when purchased credits are available or usage data is incomplete. These checks reduce risk; they cannot guarantee included-only billing.</p><label className="ai-provider-confirm"><input type="checkbox" checked={reloadConfirmed} onChange={event => setReloadConfirmed(event.target.checked)}/><span>I checked my ChatGPT account and automatic credit reload is disabled.</span></label><p className="ai-provider-note">This confirmation is kept for this settings visit. Each future review will require confirmation again.</p></section>
            <section className="ai-provider-section" aria-label="Admission status"><h4>Admission status</h4>{error && <p className="ai-provider-error" role="alert"><CircleAlert aria-hidden="true"/>{error}</p>}{blockers.length ? <ul className="ai-provider-blocks">{blockers.map(reason => <li key={reason}><CircleAlert aria-hidden="true"/>{admissionMessage(reason)}</li>)}</ul> : <p>{loading ? 'Checking Codex status…' : 'No adapter block reported.'}</p>}</section>
            {installationHelp && <section className="ai-provider-section" aria-label="Codex setup"><h4>Set up Codex</h4><p>Install the official Codex CLI with <code>npm install -g @openai/codex</code>, then run <code>codex login</code> and choose ChatGPT sign-in. Return here and refresh status. See the official Codex CLI documentation for other installation methods.</p></section>}
            <div className="ai-provider-disclosure"><Settings2 aria-hidden="true"/><p>Codex sends approved audit context to OpenAI cloud inference. The trusted local harness runs with your Windows account permissions and may read files beyond the approved package. AI advisory review is disabled in this build; local deterministic audits remain available.</p></div>
          </div>
        </div>
      </DialogBody>
      <DialogFooter><Button size="small" onClick={onClose}>Close</Button></DialogFooter>
    </DialogContent>
  </Dialog>;
}
