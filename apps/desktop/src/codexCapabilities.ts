import { useSyncExternalStore } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { chatSelectionIssue, defaultChatConfiguration, storeChatConfiguration, storedChatConfiguration,
  type ChatConfiguration, type CodexDiagnostic } from './aiProvidersStatus';

type Capabilities = { diagnostic: CodexDiagnostic | null; loading: boolean; error: string; lastSuccessfulRefresh: number | null };
let snapshot: Capabilities = { diagnostic: null, loading: true, error: '', lastSuccessfulRefresh: null };
let preference: ChatConfiguration | null | undefined;
let pending: Promise<void> | undefined;
const listeners = new Set<() => void>();
const notify = () => listeners.forEach(listener => listener());

export function refreshCodexCapabilities() {
  if (pending) return pending;
  snapshot = { ...snapshot, loading: true, error: '' };
  pending = invoke<CodexDiagnostic>('probe_audit_codex_v1').then(diagnostic => {
    snapshot = { diagnostic, loading: false, error: '', lastSuccessfulRefresh: Date.now() };
  }, () => {
    snapshot = { ...snapshot, diagnostic: null, loading: false, error: 'Codex status could not be read. Check the installation and refresh.' };
  }).finally(() => { pending = undefined; notify(); });
  notify();
  return pending;
}

function checkWhenVisible() {
  if (document.visibilityState === 'visible') void refreshCodexCapabilities();
}

let timer: number;
function subscribe(listener: () => void) {
  listeners.add(listener);
  if (listeners.size === 1) {
    window.addEventListener('focus', checkWhenVisible);
    document.addEventListener('visibilitychange', checkWhenVisible);
    timer = window.setInterval(checkWhenVisible, 120_000);
    void refreshCodexCapabilities();
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size) return;
    window.clearInterval(timer);
    window.removeEventListener('focus', checkWhenVisible);
    document.removeEventListener('visibilitychange', checkWhenVisible);
  };
}

export function startCodexCapabilityRefresh() {
  return subscribe(() => {});
}

function getPreference() {
  return preference === undefined ? (preference = storedChatConfiguration()) : preference;
}

function choose(configuration: ChatConfiguration) {
  preference = configuration;
  storeChatConfiguration(configuration);
  notify();
}

export function useCodexCapabilities() {
  const status = useSyncExternalStore(subscribe, () => snapshot);
  const saved = useSyncExternalStore(subscribe, getPreference);
  const models = status.diagnostic?.catalog_status === 'reported' ? status.diagnostic.models : [];
  const configuration = saved ?? defaultChatConfiguration(models);
  const model = models.find(item => item.model === configuration?.model);
  const issue = chatSelectionIssue(models, configuration);
  return { ...status, models, configuration, model, issue,
    configurationReady: !status.loading && !!model && !!configuration && !issue,
    chooseModel(value: string) {
      const next = models.find(item => item.model === value);
      if (!status.loading && next) choose({ model: value, effort: configuration?.effort || next.default_effort || '' });
    },
    chooseEffort(value: string) {
      if (!status.loading && model?.guarded_efforts.includes(value)) choose({ model: model.model, effort: value });
    },
  };
}
