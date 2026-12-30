import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChevronDown, RefreshCw, SquareTerminal, X } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button, IconButton } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Dialog, DialogBody, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { ChoiceSelect } from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Switch } from '@/components/ui/switch';
import { admissionMessage, auditModels, codexAuthentication, codexRoute, codexStatus, selectedModel,
  storedAuditModel, AUDIT_MODEL_KEY } from './aiProvidersStatus';
import { refreshCodexCapabilities, useCodexCapabilities } from './codexCapabilities';
import type { NativeAgentStatus } from './conversations';

const usageUrl = 'https://chatgpt.com/codex/settings/usage';
const docsUrl = 'https://developers.openai.com/codex/cli';

export default function AIProvidersSettings({ projectId, onClose }: { projectId?: string; onClose: () => void }) {
  const { diagnostic, loading, error, lastSuccessfulRefresh } = useCodexCapabilities();
  const [preference, setPreference] = useState(storedAuditModel);
  const [refresh, setRefresh] = useState(0);
  const [chatStatus, setChatStatus] = useState<{ projectId: string; value?: NativeAgentStatus }>();
  const [override, setOverride] = useState<boolean>();
  const [saving, setSaving] = useState(false);
  const [overrideError, setOverrideError] = useState('');
  const native = chatStatus?.projectId === projectId ? chatStatus?.value : undefined;
  const chatLoading = !!projectId && chatStatus?.projectId !== projectId;
  const checking = loading || chatLoading;

  useEffect(() => { void refreshCodexCapabilities(); }, []);
  useEffect(() => {
    if (!projectId) return;
    let current = true;
    setChatStatus(undefined);
    void invoke<NativeAgentStatus>('native_agent_chat_status_v1', { projectId }).then(value => {
      if (current) setChatStatus({ projectId, value });
    }, () => {
      if (current) setChatStatus({ projectId });
    });
    return () => { current = false; };
  }, [projectId, refresh]);

  useEffect(() => {
    let current = true;
    void invoke<boolean>('get_audit_review_override_v1').then(value => {
      if (current) { setOverride(value); setOverrideError(''); }
    }, () => {
      if (current) {
        setOverride(undefined);
        setOverrideError('The local preference could not be read. Refresh status to try again.');
      }
    });
    return () => { current = false; };
  }, [refresh]);

  async function saveOverride(enabled: boolean) {
    if (saving || override === undefined) return;
    setSaving(true);
    setOverrideError('');
    try {
      setOverride(await invoke<boolean>('set_audit_review_override_v1', { enabled }));
      void refreshCodexCapabilities();
    } catch {
      setOverrideError('The local preference could not be saved. Try again.');
    } finally { setSaving(false); }
  }

  const ready = native?.enabled && !!native.account && !native.blocker;
  const transport = chatLoading ? 'Checking…' : native?.enabled ? 'Codex App Server' : native ? 'Guarded Codex CLI'
    : projectId ? 'Unavailable' : 'Open a project to check';
  const appServer = chatLoading ? 'Checking…' : ready ? 'Ready' : native?.enabled ? 'Needs attention' : native ? 'Inactive' : 'Unavailable';
  const status = loading && !diagnostic ? 'Checking' : error && lastSuccessfulRefresh ? 'Status stale' : codexStatus(diagnostic);
  const health = error ? 'Refresh failed' : checking ? 'Checking…' : native?.blocker ? 'Needs attention'
    : status === 'ChatGPT connected' ? 'Connected' : status === 'Signed out' ? 'Sign-in required' : 'Unavailable';
  const auditBlocker = (diagnostic?.audit_blocking_reasons ?? diagnostic?.blocking_reasons)?.[0];
  const choices = auditModels(diagnostic);
  const model = selectedModel(diagnostic, preference);

  return <Dialog open onOpenChange={next => { if (!next) onClose(); }}>
    <DialogContent className="ai-providers-dialog">
      <DialogHeader><DialogTitle>AI Providers</DialogTitle><IconButton label="Close AI Providers settings" onClick={onClose}><X/></IconButton></DialogHeader>
      <DialogBody>
        <section aria-labelledby="codex-provider-heading" className="ai-provider-section">
          <div className="ai-provider-header">
            <div className="ai-provider-identity">
              <SquareTerminal aria-hidden="true"/>
              <div><h3 id="codex-provider-heading">Codex</h3><p>{diagnostic?.version ? `CLI ${diagnostic.version}` : 'Local CLI'}</p></div>
              <Badge marker variant={status === 'ChatGPT connected' ? 'ready' : checking ? 'outline' : 'changed'}>{status}</Badge>
            </div>
            <Button type="button" size="small" loading={checking} disabled={saving} onClick={() => {
              void refreshCodexCapabilities();
              setRefresh(value => value + 1);
            }}><RefreshCw aria-hidden="true"/>Refresh status</Button>
          </div>
          <dl className="ai-provider-grid">
            <div><dt>Authentication method</dt><dd>{codexAuthentication(diagnostic)}</dd></div>
            <div><dt>Effective inference route</dt><dd>{ready ? 'ChatGPT via Codex' : codexRoute(diagnostic)}</dd></div>
            <div><dt>Active Chat transport</dt><dd>{transport}</dd></div>
            <div><dt>Provider connection health</dt><dd>{health}</dd></div>
          </dl>
          {error && <p className="ai-provider-notice" role="status">{error}</p>}
          {!error && native?.blocker && <p className="ai-provider-notice" role="status">{native.blocker}</p>}
          {!error && !native?.blocker && diagnostic?.authentication === 'signed_out' &&
            <p className="ai-provider-notice" role="status">Run <code>codex login</code> with ChatGPT, then refresh status.</p>}
        </section>
        <Separator/>
        <section aria-labelledby="codex-audit-heading" className="ai-provider-section">
          <h3 id="codex-audit-heading">Audit configuration</h3>
          <div className="ai-provider-grid ai-provider-fields">
            <div><label className="field-label" htmlFor="codex-audit-model">Audit model</label>
              <ChoiceSelect id="codex-audit-model" size="small" value={model} disabled={loading || !choices.length}
                items={choices.map(choice => ({ value: choice.model, label: choice.display_name }))}
                placeholder={choices.length ? 'Choose audit model' : 'Unavailable'} onValueChange={value => {
                  setPreference(value);
                  try { window.localStorage.setItem(AUDIT_MODEL_KEY, value); } catch { /* Keep the selection for this visit. */ }
                }}/>
            </div>
            <div><label className="field-label" htmlFor="codex-audit-effort">Audit reasoning effort</label>
              <ChoiceSelect id="codex-audit-effort" size="small" value={model ? 'low' : ''} disabled
                aria-describedby="codex-audit-effort-description" items={[{ value: 'low', label: 'Low' }]}
                placeholder="Unavailable" onValueChange={() => {}}/>
            </div>
          </div>
          <p id="codex-audit-effort-description">{!loading && !choices.length ? 'Codex model metadata is unavailable for Audit.'
            : preference && !model && choices.length ? 'The saved Audit model is unavailable. Choose a current model.'
              : 'The verified Audit route uses Low effort.'}</p>
        </section>
        <Separator/>
        <section aria-labelledby="codex-controls-heading" className="ai-provider-section">
          <h3 id="codex-controls-heading">Usage and permissions</h3>
          <div className="ai-provider-control">
            <div><strong>Allow agents to use credits</strong>
              <p>Credit use is managed by your ChatGPT account or workspace. The Codex CLI has no local control.</p></div>
            <a className="ai-provider-link" href={usageUrl} target="_blank" rel="noopener noreferrer">Codex Usage &amp; billing</a>
          </div>
          <div className="ai-provider-control">
            <div><label htmlFor="audit-review-override">Bypass DataForge review block</label>
              {override === true && <Badge variant="changed" marker>Override active</Badge>}
              <p id="audit-review-override-description">Skips this installation’s local Audit allowance buffer. Codex quota, entitlement, authentication, and billing restrictions still apply.</p></div>
            <Switch id="audit-review-override" size="sm" checked={override === true} disabled={override === undefined || saving}
              aria-describedby="audit-review-override-description" onCheckedChange={enabled => { void saveOverride(enabled); }}/>
          </div>
          {overrideError && <p className="ai-provider-notice" role="alert">{overrideError}</p>}
        </section>
        <Separator/>
        <Collapsible className="ai-provider-info">
          <CollapsibleTrigger render={<Button variant="ghost" size="small" className="ai-provider-info-trigger"/>}>
            Codex information <ChevronDown aria-hidden="true"/>
          </CollapsibleTrigger>
          <CollapsibleContent>
            <dl className="ai-provider-grid">
              {diagnostic?.version && <div><dt>CLI version</dt><dd>{diagnostic.version}</dd></div>}
              <div><dt>App Server status</dt><dd>{appServer}</dd></div>
              {diagnostic?.executable_path && <div className="ai-provider-path"><dt>Executable</dt><dd>{diagnostic.executable_path}</dd></div>}
              <div><dt>Authentication</dt><dd>{native?.account ?? codexAuthentication(diagnostic)}</dd></div>
              <div><dt>Effective route</dt><dd>{ready ? 'ChatGPT via Codex' : codexRoute(diagnostic)}</dd></div>
              {ready && <div><dt>Native capabilities</dt><dd>Chat, Plan mode, and registered dataset tools. {native?.permission_scope}</dd></div>}
              <div><dt>Last successful refresh</dt><dd>{lastSuccessfulRefresh ? new Date(lastSuccessfulRefresh).toLocaleString() : 'None this session'}</dd></div>
              {auditBlocker && <div className="ai-provider-path"><dt>Audit review status</dt><dd>{auditBlocker === 'allowance_low'
                ? 'The allowance buffer or Codex usage limits are blocking Audit review.' : admissionMessage(auditBlocker)}</dd></div>}
            </dl>
            <a className="ai-provider-link" href={docsUrl} target="_blank" rel="noopener noreferrer">Official Codex documentation</a>
          </CollapsibleContent>
        </Collapsible>
      </DialogBody>
    </DialogContent>
  </Dialog>;
}
