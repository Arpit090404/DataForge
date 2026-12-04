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
const { presentAudit } = presentation.exports;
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
