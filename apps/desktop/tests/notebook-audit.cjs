const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const esbuild = require('esbuild');

const source = fs.readFileSync(path.resolve(__dirname, '../src/notebookAudit.ts'), 'utf8');
const { code } = esbuild.transformSync(source, { loader: 'ts', format: 'cjs' });
const mod = { exports: {} };
new Function('module', 'exports', code)(mod, mod.exports);
const { toggleAuditMark, orderedAuditTargets, groupAuditFindings } = mod.exports;

const cells = [
  { id: 'first', kind: 'code', content: 'SELECT 1' },
  { id: 'context', kind: 'markdown', content: 'Notes' },
  { id: 'last', kind: 'result', content: '' },
];
const marked = toggleAuditMark(toggleAuditMark([], 'last'), 'first');
assert.deepEqual(marked, ['last', 'first']);
assert.deepEqual(orderedAuditTargets(cells, marked), ['first', 'last']);
assert.deepEqual(orderedAuditTargets([cells[2], cells[1], cells[0]], marked), ['last', 'first']);
assert.deepEqual(toggleAuditMark(marked, 'last'), ['first']);
assert.deepEqual(orderedAuditTargets(cells.slice(1), marked), ['last']);
console.log('Audit target marking, reordering, and removal passed.');

const findings = [
  { rule: 'first', outcome: 'passed' },
  { rule: 'second', outcome: 'failed' },
  { rule: 'third', outcome: 'inconclusive' },
  { rule: 'fourth', outcome: 'failed' },
];
const groups = groupAuditFindings(findings);
assert.deepEqual(Object.keys(groups), ['failed', 'inconclusive', 'passed']);
assert.deepEqual(groups.failed.map(item => item.rule), ['second', 'fourth']);
assert.deepEqual(groups.inconclusive.map(item => item.rule), ['third']);
assert.deepEqual(groups.passed.map(item => item.rule), ['first']);
console.log('Audit findings grouped in report order.');

const presentationSource = fs.readFileSync(path.resolve(__dirname, '../src/auditPresentation.ts'), 'utf8');
const presentation = { exports: {} };
const compiledPresentation = esbuild.transformSync(presentationSource, { loader: 'ts', format: 'cjs' }).code;
new Function('module', 'exports', 'require', compiledPresentation)(presentation, presentation.exports, () => mod.exports);
const { auditTitle, presentAdvisory, presentAudit, resolveAdvisoryEvidence } = presentation.exports;
assert.equal(auditTitle('data consistency for NASA'), 'Data consistency for NASA');
assert.equal(auditTitle('“échantillon”'), '“Échantillon”');
assert.equal(auditTitle('2026: SQL'), '2026: SQL');
assert.equal(auditTitle('123'), '123');
const check = (rule, outcome, observation = {}, limitations = [], cell_id = 'first') =>
  ({ rule, outcome, observation, limitations, parameters: {}, evidence: { cell_id } });
const missing = check('missing_values', 'failed', { null_values: 93 });
const truncation = check('output_truncation', 'failed', { partial: true }, ['saved_output_partial']);
const lineage = check('provenance', 'inconclusive', {}, ['python_lineage_incomplete']);
const passing = check('data_types', 'passed');
const review = presentAudit([missing, truncation, lineage, passing], ['saved_output_partial']);
assert.equal(review.headline, 'One analytical concern identified');
assert.equal(review.concerns[0].measurements[0], '93 null values in retained output');
assert.deepEqual(review.outcomes.failed, [missing, truncation]);
assert.deepEqual(review.outcomes.inconclusive, [lineage]);
assert.deepEqual(review.outcomes.passed, [passing]);
assert.deepEqual(review.coverage.filter(note => note.topic === 'retained output').map(note => note.text), ['The audit recorded truncated output.']);
assert.ok(review.coverage.some(note => note.text.includes('Python lineage is incomplete.')));
const repeated = { ...missing, evidence: { cell_id: 'last' } };
const multiple = presentAudit([missing, repeated, check('duplicate_records', 'failed', { duplicate_rows: 2 })]);
assert.equal(multiple.headline, '2 analytical concerns identified');
assert.deepEqual(multiple.concerns[0].entries, [missing, repeated]);
assert.deepEqual(multiple.concerns[0].cellIds, ['first', 'last']);
assert.equal(presentAudit([passing]).headline, 'No analytical concerns detected');
assert.equal(presentAudit([lineage]).headline, 'The review was inconclusive');
assert.equal(presentAudit([]).headline, 'No checks were recorded');
console.log('Executive audit summary, coverage, and original evidence checks passed.');

const advisoryResult = {
  advisory: { version: 1, findings: [
    { statement: 'Incorrect denominator.', explanation: 'The query counts order rows.', suggested_correction: 'Average customer totals.',
      limitations: ['Saved SQL only'], evidence_ids: ['target'] },
    { statement: ' incorrect denominator ', explanation: 'The query counts order rows.', suggested_correction: 'Average customer totals.',
      limitations: ['No execution output'], evidence_ids: ['target', 'check', 'record'] },
    { statement: 'Incorrect denominator.', explanation: 'A separate filter changes the population.', suggested_correction: null,
      limitations: [], evidence_ids: ['target'] },
  ] },
  evidence: { target: { kind: 'cell', cell_id: 'first' }, check: { kind: 'check', index: 0, report_hash: 'synthetic' },
    record: { kind: 'record', evidence_id: 'saved-record' } },
};
const completed = { status: 'completed', outdated: false, publication: advisoryResult };
const merged = presentAdvisory(completed);
assert.equal(merged.headline, '2 advisory findings');
assert.deepEqual(merged.findings[0].evidence_ids, ['target', 'check', 'record']);
assert.deepEqual(merged.findings[0].limitations, ['Saved SQL only', 'No execution output']);
assert.equal(presentAdvisory(null).status, 'pending');
for (const [status, label] of Object.entries({ running: 'Running', cancel_requested: 'Cancelling', failed: 'Failed',
  cancelled: 'Cancelled', interrupted: 'Interrupted', outdated: 'Outdated' })) {
  const review = presentAdvisory({ status, outdated: false, publication: null });
  assert.equal(review.label, label);
  assert.deepEqual(review.findings, []);
}
assert.equal(presentAdvisory({ ...completed, outdated: true }).label, 'Outdated');
assert.equal(presentAdvisory({ ...completed, outdated: true }).findings.length, 2);
const refs = resolveAdvisoryEvidence(advisoryResult, ['target', 'check', 'record', 'record', 'unknown'], {
  cells: [{ cell_id: 'last', execution_id: 'run-1' }],
  evidence: [{ id: 'saved-record', execution_id: 'run-1' }],
}, { findings: [check('row_count', 'failed', {}, [], 'first')] });
assert.deepEqual(refs.map(item => [item.id, item.cellIds]), [['target', ['first']], ['check', ['first']], ['record', ['last']]]);
assert.deepEqual(resolveAdvisoryEvidence(advisoryResult, ['check', 'record']).map(item => item.cellIds), [[], []]);
console.log('Persisted advisory states, deduplication, and pinned citation navigation passed.');
