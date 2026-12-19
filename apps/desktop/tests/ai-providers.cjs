const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');

const source = fs.readFileSync(path.join(__dirname, '../src/aiProvidersStatus.ts'), 'utf8');
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText;
const status = { exports: {} };
new Function('module', 'exports', compiled)(status, status.exports);
const { codexStatus, admissionMessage, selectedModel, usageWindowLabel, defaultChatConfiguration, chatSelectionIssue, auditModels, effortLabel } = status.exports;

const connected = { installed: true, authentication: 'chatgpt', route: 'native_chatgpt',
  catalog_status: 'reported', blocking_reasons: [],
  models: [{ model: 'codex-low', display_name: 'Codex Low', is_default: true, default_effort: 'max',
    supported_efforts: ['max', 'low', 'ultra'], guarded_efforts: ['max', 'low'] }] };
assert.equal(codexStatus(connected), 'ChatGPT connected');
assert.equal(selectedModel(connected, ''), 'codex-low');
assert.equal(selectedModel(connected, 'retired'), '');
assert.deepEqual(defaultChatConfiguration(connected.models), { model: 'codex-low', effort: 'max' });
assert.equal(defaultChatConfiguration([{ ...connected.models[0], is_default: false }]), null);
assert.equal(chatSelectionIssue(connected.models, { model: 'codex-low', effort: 'max' }), undefined);
assert.match(chatSelectionIssue(connected.models, { model: 'codex-low', effort: 'instant' }), /supported by this model/);
assert.match(chatSelectionIssue(connected.models, { model: 'codex-low', effort: 'ultra' }), /guarded launch/);
assert.match(chatSelectionIssue(connected.models, { model: 'retired', effort: 'low' }), /saved model is unavailable/);
assert.deepEqual(auditModels({ ...connected, catalog_status: 'unavailable' }), []);
assert.deepEqual(auditModels({ ...connected, blocking_reasons: ['allowance_low'] }), connected.models);
assert.equal(effortLabel('provider-value', { effort_labels: { 'provider-value': 'Provider name' } }), 'Provider name');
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
