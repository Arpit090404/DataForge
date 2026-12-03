const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const esbuild = require('esbuild');

const source = fs.readFileSync(path.resolve(__dirname, '../src/notebookAudit.ts'), 'utf8');
const { code } = esbuild.transformSync(source, { loader: 'ts', format: 'cjs' });
const mod = { exports: {} };
new Function('module', 'exports', code)(mod, mod.exports);
const { toggleAuditMark, orderedAuditTargets } = mod.exports;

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
