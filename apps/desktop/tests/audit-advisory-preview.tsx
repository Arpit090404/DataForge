import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import { NotebookAuditResults } from '../src/NotebookAuditResults';
import type { AdvisoryAttempt, AdvisoryProgress, AuditBlock, AuditPackage, AuditReport, AuditRun } from '../src/notebookAudit';

const params = new URLSearchParams(location.search);
const state = params.get('state') ?? 'completed';
const saved = '2026-12-04T15:30:00Z';
const blocks: AuditBlock[] = [
  { id: 'sql', kind: 'code', content: 'SELECT SUM(amount) / COUNT(*) FROM orders' },
  { id: 'metric', kind: 'markdown', content: 'Average the totals of customers whose order amounts are all known.' },
];
const run: AuditRun = {
  id: 'synthetic', investigation_id: 'example', objective: 'Revenue consistency', status: 'completed',
  created_at: saved, confirmed_at: saved, freshness: state === 'outdated' ? 'outdated' : 'current', freshness_reasons: [],
  cells: blocks.map((block, i) => ({ cell_id: block.id, notebook_id: 'notebook', role: i ? 'context' : 'target', reason: null })),
};
const scope: AuditPackage = {
  version: 1, excluded_cell_ids: [], evidence: [],
  cells: run.cells.map((cell, i) => ({ ...cell, kind: blocks[i].kind, language: i ? null : 'sql', content_hash: null,
    saved_revision: blocks[i].content, execution_id: null, execution: null, sources: [], limitations: [] })),
};
const report: AuditReport = {
  version: 1, package_version: 1, package_hash: 'synthetic', audit_id: run.id, finished_at: saved,
  findings: [{ rule: 'output_truncation', rule_version: 1, outcome: 'inconclusive', parameters: {}, observation: {},
    evidence: { cell_id: 'sql' }, limitations: ['saved_output_missing'] }],
};
const flow = params.get('flow');
const completed: NonNullable<AdvisoryAttempt['publication']> = {
    advisory: { version: 1, findings: [
      { statement: 'Customer eligibility', explanation: 'The query includes spend from a customer with an unknown order amount.',
        suggested_correction: 'Review the eligibility filter before aggregating customer totals.', evidence_ids: ['EV-CELL-SQL', 'EV-CELL-METRIC'],
        limitations: ['The amounts are derived from the saved SQL.'] },
      { statement: 'Incorrect denominator', explanation: 'The query divides by order rows and returns 75. Averaging eligible customer totals yields 100.',
        suggested_correction: 'Aggregate eligible orders by customer, then average the resulting totals.', evidence_ids: ['EV-CELL-SQL', 'EV-CELL-METRIC'],
        limitations: [] },
    ] },
    evidence: { 'EV-CELL-SQL': { kind: 'cell', cell_id: 'sql' }, 'EV-CELL-METRIC': { kind: 'cell', cell_id: 'metric' } },
    technical: params.has('legacy') ? undefined : { provider: 'codex', model: 'gpt-6.2-sol', duration_ms: 13947,
      token_usage: { input_tokens: 14395, output_tokens: 499, cached_input_tokens: 0, reasoning_output_tokens: 0 } },
};
let attempt: AdvisoryAttempt | null = state === 'pending' || flow ? null : {
  id: 'synthetic-attempt', status: (state === 'outdated' ? 'completed' : state) as AdvisoryAttempt['status'],
  updated_at: saved, failure_code: state === 'failed' ? 'audit_advisory_invalid_response' : null, outdated: state === 'outdated',
  publication: (state === 'completed' || state === 'outdated') ? completed : null,
};

const callbacks = new Map<number, (message: unknown) => void>();
let nextCallback = 0;
let validConsent = '';
let attempts = 0;
const wait = (ms: number) => new Promise(resolve => window.setTimeout(resolve, ms));
Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  transformCallback: (callback: (message: unknown) => void) => {
    callbacks.set(++nextCallback, callback);
    return nextCallback;
  },
  unregisterCallback: (id: number) => callbacks.delete(id),
  invoke: async (command: string, args: { id: string; consentId?: string; selectedModel?: string; automaticReloadDisabledConfirmed?: boolean; progress?: { id: number } }) => {
    switch (command) {
      case 'list_audits_for_notebook_v1': return [run];
      case 'get_audit_validation_v1': return report;
      case 'get_audit_context_v1': return scope;
      case 'get_audit_advisory_v1': return attempt;
      case 'probe_audit_codex_v1': return {
        installed: true, version: '0.172.0', authentication: 'chatgpt', route: 'native_chatgpt',
        usage_safeguards_passed: flow !== 'blocked', blocking_reasons: flow === 'blocked' ? ['allowance_low'] : [],
        catalog_status: 'reported', harness_id: 'fixture',
        models: [{ model: 'gpt-6.2-sol', display_name: 'GPT-6.2-Sol', is_default: true,
          default_effort: 'low', supported_efforts: ['low'], guarded_efforts: ['low'] }],
      };
      case 'prepare_audit_advisory_v1': {
        const markdown = '# Revenue consistency\n\n> SELECT SUM(amount) / COUNT(*) FROM orders\n';
        validConsent = flow === 'blocked' ? '' : crypto.randomUUID();
        return { markdown, conservative_token_budget: new TextEncoder().encode(markdown).length,
          recipient: 'OpenAI ChatGPT through the installed Codex CLI', trust_notice: 'The local harness may read files available to your Windows account.',
          consent_id: validConsent || null, expires_in_seconds: validConsent ? 300 : null, selected_model: args.selectedModel,
          blocking_reason: flow === 'blocked' ? 'audit_provider_allowance_low' : null };
      }
      case 'run_audit_advisory_v1': {
        if (attempts++ || !validConsent || args.consentId !== validConsent || !args.automaticReloadDisabledConfirmed) {
          throw new Error('Fixture rejected invalid or duplicate authorization');
        }
        validConsent = '';
        const channel = callbacks.get(args.progress?.id ?? -1);
        let index = 0;
        const emit = (message: AdvisoryProgress) => channel?.({ index: index++, message });
        emit('preflight');
        await wait(350);
        if (flow === 'admission') throw { code: 'audit_provider_allowance_low' };
        attempt = { id: 'synthetic-attempt', status: 'running', updated_at: saved, failure_code: null, outdated: false, publication: null };
        emit('claimed');
        emit('connected');
        emit('reviewing');
        await wait(flow === 'cancel' ? 7500 : 1400);
        if (attempt.status === 'cancel_requested') attempt = { ...attempt, status: 'cancelled' };
        else if (flow === 'failure') attempt = { ...attempt, status: 'failed', failure_code: 'audit_advisory_invalid_response' };
        else {
          emit('response_received');
          emit('finishing');
          attempt = { ...attempt, status: 'completed', publication: completed };
        }
        channel?.({ index, end: true });
        return attempt;
      }
      case 'cancel_audit_advisory_v1':
        if (attempt?.status === 'running') attempt = { ...attempt, status: 'cancel_requested' };
        return attempt;
      default: throw new Error(`Unsupported fixture command: ${command}`);
    }
  },
} });

function Preview() {
  const [inspector, setInspector] = useState<HTMLElement | null>(null);
  const [open, setOpen] = useState(!params.has('sidebar'));
  const [selected, setSelected] = useState('');
  return <div style={{ height: '100vh', display: 'flex', flexDirection: 'column' }}>
    {!open && <aside ref={setInspector} style={{ width: 'min(100%, 320px)' }}/>}
    {selected && <p role="status">Opened cell: {selected}</p>}
    <NotebookAuditResults notebookId="notebook" blocks={blocks} active inspectorTarget={inspector}
      reportOpen={open} confirmed={null} onExpand={() => setOpen(true)} onBack={() => setOpen(false)}
      onCell={id => { setSelected(id); setOpen(false); }}/>
  </div>;
}

createRoot(document.getElementById('root')!).render(<Preview/>);
