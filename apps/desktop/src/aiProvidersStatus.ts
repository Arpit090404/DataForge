export type CodexDiagnostic = {
  installed: boolean;
  version: string | null;
  authentication: 'chatgpt' | 'api_key' | 'signed_out' | 'unsupported' | 'unknown';
  route: 'native_chatgpt' | 'api_key' | 'custom' | 'unknown';
  restrictive_options_verified: boolean;
  global_instructions_present: boolean;
  usage_safeguards_passed: boolean;
  blocking_reasons: string[];
  usage_windows: { limit_id: string; window: 'primary' | 'secondary'; used_percent: number; duration_minutes: number; resets_at: number }[];
  models: { model: string; display_name: string; is_default: boolean }[];
  harness_id: string | null;
};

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
  model_catalog_unavailable: 'Codex did not return a usable low-effort model catalog. Refresh status.',
  model_selection_required: 'Select a current Codex model that supports low reasoning effort.',
  reload_confirmation_required: 'Confirm that automatic credit reload is disabled in your ChatGPT account.',
  review_in_progress: 'Another advisory review is already active.',
  live_inference_disabled: 'AI advisory review remains disabled in this build.',
};

export function codexStatus(diagnostic: CodexDiagnostic | null): string {
  if (!diagnostic) return 'Status unavailable';
  if (!diagnostic.installed) return 'Not installed';
  if (diagnostic.authentication === 'signed_out') return 'Signed out';
  if (diagnostic.authentication === 'api_key') return 'API-key sign-in';
  if (diagnostic.authentication !== 'chatgpt') return 'Account unavailable';
  return diagnostic.route === 'native_chatgpt' ? 'ChatGPT connected' : 'Route needs review';
}

export function admissionMessage(reason: string): string {
  return blockCopy[reason] ?? 'Codex reported an unsupported admission state. Refresh status.';
}

export function selectedModel(diagnostic: CodexDiagnostic | null, preference: string): string {
  if (!diagnostic?.models.length) return '';
  if (diagnostic.models.some(choice => choice.model === preference)) return preference;
  return diagnostic.models.find(choice => choice.is_default)?.model ?? diagnostic.models[0].model;
}

export function usageWindowLabel(minutes: number, fallback: string): string {
  if (!Number.isFinite(minutes) || minutes <= 0) return fallback;
  if (minutes % (24 * 60) === 0) return `${minutes / (24 * 60)}d window`;
  if (minutes % 60 === 0) return `${minutes / 60}h window`;
  return `${minutes}m window`;
}
