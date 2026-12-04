import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import { NotebookAuditResults } from '../src/NotebookAuditResults';
import type { AdvisoryAttempt, AuditBlock, AuditPackage, AuditReport, AuditRun } from '../src/notebookAudit';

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
const attempt: AdvisoryAttempt | null = state === 'pending' ? null : {
  id: 'synthetic-attempt', status: (state === 'outdated' ? 'completed' : state) as AdvisoryAttempt['status'],
  updated_at: saved, failure_code: state === 'failed' ? 'audit_advisory_invalid_response' : null, outdated: state === 'outdated',
  publication: (state === 'completed' || state === 'outdated') ? {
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
  } : null,
};

Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  invoke: async (command: string) => {
    switch (command) {
      case 'list_audits_for_notebook_v1': return [run];
      case 'get_audit_validation_v1': return report;
      case 'get_audit_context_v1': return scope;
      case 'get_audit_advisory_v1': return attempt;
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
