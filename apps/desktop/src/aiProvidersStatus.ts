export type CodexDiagnostic = {
  installed: boolean;
  version: string | null;
  executable_path?: string | null;
  authentication: 'chatgpt' | 'api_key' | 'signed_out' | 'unsupported' | 'unknown';
  route: 'native_chatgpt' | 'api_key' | 'custom' | 'unknown';
  restrictive_options_verified: boolean;
  global_instructions_present: boolean;
  usage_safeguards_passed: boolean;
  blocking_reasons: string[];
  audit_blocking_reasons?: string[];
  usage_windows: { limit_id: string; window: 'primary' | 'secondary'; used_percent: number; duration_minutes: number; resets_at: number }[];
  catalog_status: 'reported' | 'unavailable';
  models: CodexModel[];
  harness_id: string | null;
};

export type CodexModel = {
  id?: string;
  model: string;
  display_name: string;
  is_default: boolean;
  supported_efforts: string[];
  guarded_efforts: string[];
  default_effort: string | null;
  effort_labels?: Record<string, string>;
  effort_descriptions?: Record<string, string>;
};
export type ChatConfiguration = { model: string; effort: string };
export const DEFAULT_CHAT_EFFORT = 'low';
const CHAT_CONFIGURATION_KEY = 'dataforge:chat-codex-configuration';
const effortNames: Record<string, string> = {
  xhigh: 'Extra high',
};

export function effortLabel(effort: string, model?: CodexModel) {
  if (model?.effort_labels && Object.hasOwn(model.effort_labels, effort)) return model.effort_labels[effort];
  return Object.hasOwn(effortNames, effort) ? effortNames[effort] :
    effort ? effort[0].toUpperCase() + effort.slice(1) : 'Choose effort';
}

export function defaultChatConfiguration(models: CodexModel[]): ChatConfiguration | null {
  const model = models.find(item => item.is_default);
  return model ? { model: model.model, effort: model.default_effort ?? '' } : null;
}

export function chatSelectionIssue(models: CodexModel[], selection: ChatConfiguration | null): string | undefined {
  if (!models.length) return 'Codex model metadata is unavailable. Refresh status in AI Providers.';
  if (!selection) return 'Choose a Codex model.';
  const model = models.find(item => item.model === selection.model);
  if (!model) return 'The saved model is unavailable. Choose a current Codex model.';
  if (!model.supported_efforts.length) return 'Codex did not report reasoning efforts for this model. Choose another model or refresh.';
  if (!model.supported_efforts.includes(selection.effort)) return 'Choose a reasoning effort supported by this model.';
  if (!model.guarded_efforts.includes(selection.effort)) return 'This effort is unavailable for DataForge’s guarded launch. Choose another effort.';
}

export function auditModels(diagnostic: CodexDiagnostic | null) {
  return diagnostic?.catalog_status === 'reported' ? diagnostic.models.filter(model => model.guarded_efforts.includes('low')) : [];
}

export function storedChatConfiguration(): ChatConfiguration | null {
  try {
    const value = JSON.parse(window.localStorage.getItem(CHAT_CONFIGURATION_KEY) ?? 'null');
    return typeof value?.model === 'string' && value.model && typeof value.effort === 'string'
      ? { model: value.model, effort: value.effort } : null;
  } catch { return null; }
}

export function storeChatConfiguration(configuration: ChatConfiguration) {
  try { window.localStorage.setItem(CHAT_CONFIGURATION_KEY, JSON.stringify(configuration)); } catch { /* Selection remains available for this session. */ }
}

export const AUDIT_MODEL_KEY = 'dataforge:codex-audit-model';
export function storedAuditModel() {
  try { return window.localStorage.getItem(AUDIT_MODEL_KEY) ?? ''; } catch { return ''; }
}

const blockCopy: Record<string, string> = {
  cli_unavailable: 'Install the official Codex CLI, then refresh status.',
  authentication_required: 'Sign in with ChatGPT using codex login. API-key sign-in is not supported.',
  subscription_route_required: 'Codex must use its native ChatGPT subscription route. Remove custom providers or API-key overrides.',
  configuration_unsupported: 'Codex settings or global instructions conflict with the restricted audit launch. Review your Codex configuration.',
  account_unavailable: 'Codex account information is unavailable. Check the installation and connection, then refresh.',
  usage_missing: 'Current usage or credit information is incomplete. Refresh status before reviewing.',
  usage_stale: 'A usage window has expired. Refresh status before reviewing.',
  allowance_low: 'At least one usage window has less than 15% allowance remaining, or ordinary usage is blocked.',
  purchased_credits_available: 'Purchased credits are available. Advisory review is blocked to reduce paid-use risk.',
  model_catalog_unavailable: 'Codex did not return usable model metadata. Refresh status.',
  model_selection_required: 'Select a current Codex model that supports low reasoning effort.',
  reload_confirmation_required: 'Confirm that automatic credit reload is disabled in your ChatGPT account.',
  review_in_progress: 'Another advisory review is already active.',
};

export function codexStatus(diagnostic: CodexDiagnostic | null): string {
  if (!diagnostic) return 'Status unavailable';
  if (!diagnostic.installed) return 'Not installed';
  if (diagnostic.authentication === 'signed_out') return 'Signed out';
  if (diagnostic.authentication === 'api_key') return 'API-key sign-in';
  if (diagnostic.authentication !== 'chatgpt') return 'Account unavailable';
  return diagnostic.route === 'native_chatgpt' ? 'ChatGPT connected' : 'Route needs review';
}

export function codexAuthentication(diagnostic: CodexDiagnostic | null): string {
  switch (diagnostic?.authentication) {
    case 'chatgpt': return 'ChatGPT sign-in';
    case 'api_key': return 'API key';
    case 'signed_out': return 'Signed out';
    case 'unsupported': return 'Unsupported';
    default: return 'Unavailable';
  }
}

export function codexRoute(diagnostic: CodexDiagnostic | null): string {
  if (!diagnostic || diagnostic.authentication === 'signed_out') return 'Unavailable';
  switch (diagnostic.route) {
    case 'native_chatgpt': return 'ChatGPT via Codex';
    case 'api_key': return 'API key';
    case 'custom': return 'Custom provider';
    default: return 'Unavailable';
  }
}

export function admissionMessage(reason: string): string {
  return blockCopy[reason] ?? 'Codex reported an unsupported admission state. Refresh status.';
}

export function advisoryError(failure: unknown): string {
  if (failure && typeof failure === 'object' && 'code' in failure && typeof failure.code === 'string') {
    const code = failure.code;
    if (code.startsWith('audit_provider_')) return admissionMessage(code.slice('audit_provider_'.length));
    if (code === 'audit_advisory_account_changed') return 'The ChatGPT account changed. Reopen the preview and verify the credit reload setting for this account.';
    if (code === 'audit_advisory_consent_required') return 'Authorization expired or was already used. Reopen the preview to review it again.';
    if ('message' in failure && typeof failure.message === 'string') return failure.message;
    if (code === 'audit_advisory_timeout') return 'Codex did not finish before the review deadline.';
    if (code === 'audit_advisory_model_rerouted') return 'Codex attempted to switch to an unapproved model.';
    if (code === 'audit_advisory_invalid_response') return 'Codex returned findings or progress that DataForge could not validate.';
  }
  return 'The AI review could not be completed.';
}

export function selectedModel(diagnostic: CodexDiagnostic | null, preference: string): string {
  const choices = auditModels(diagnostic);
  return preference ? choices.find(choice => choice.model === preference)?.model ?? ''
    : choices.find(choice => choice.is_default)?.model ?? '';
}

export function usageWindowLabel(minutes: number, fallback: string): string {
  if (!Number.isFinite(minutes) || minutes <= 0) return fallback;
  if (minutes % (24 * 60) === 0) return `${minutes / (24 * 60)}d window`;
  if (minutes % 60 === 0) return `${minutes / 60}h window`;
  return `${minutes}m window`;
}
