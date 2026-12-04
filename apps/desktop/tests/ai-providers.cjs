const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');

const source = fs.readFileSync(path.join(__dirname, '../src/aiProvidersStatus.ts'), 'utf8');
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText;
const status = { exports: {} };
new Function('module', 'exports', compiled)(status, status.exports);
const { codexStatus, admissionMessage, selectedModel, usageWindowLabel } = status.exports;

const connected = { installed: true, authentication: 'chatgpt', route: 'native_chatgpt',
  models: [{ model: 'codex-low', display_name: 'Codex Low', is_default: true }], blocking_reasons: ['live_inference_disabled'] };
assert.equal(codexStatus(connected), 'ChatGPT connected');
assert.equal(selectedModel(connected, ''), 'codex-low');
assert.equal(selectedModel(connected, 'retired'), 'codex-low');
assert.equal(codexStatus({ ...connected, installed: false }), 'Not installed');
assert.equal(codexStatus({ ...connected, authentication: 'signed_out' }), 'Signed out');
assert.equal(codexStatus({ ...connected, route: 'custom' }), 'Route needs review');
assert.match(admissionMessage('allowance_low'), /less than 15%/);
assert.match(admissionMessage('purchased_credits_available'), /Purchased credits/);
assert.match(admissionMessage('usage_missing'), /incomplete/);
assert.match(admissionMessage('account_unavailable'), /unavailable/);
assert.equal(usageWindowLabel(300, 'primary'), '5h window');
assert.equal(usageWindowLabel(10080, 'secondary'), '7d window');
console.log('AI provider connected, disconnected, depleted, credit, and unavailable states passed.');
