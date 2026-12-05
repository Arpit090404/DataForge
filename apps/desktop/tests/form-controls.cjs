const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const React = require('react');
const { renderToStaticMarkup } = require('react-dom/server');
const ts = require('typescript');

for (const extension of ['.ts', '.tsx']) {
  require.extensions[extension] = (module, filename) => module._compile(
    ts.transpileModule(fs.readFileSync(filename, 'utf8'), {
      compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX },
      fileName: filename,
    }).outputText,
    filename,
  );
}

const ui = path.resolve(__dirname, '../src/components/ui');
const { Input } = require(path.join(ui, 'input.tsx'));
const { Textarea } = require(path.join(ui, 'textarea.tsx'));
const { ChoiceSelect, Select, SelectRoot, SelectTrigger, SelectValue } = require(path.join(ui, 'select.tsx'));
const { Badge } = require(path.join(ui, 'badge.tsx'));
const { Button } = require(path.join(ui, 'button.tsx'));
const { Accordion, AccordionItem, AccordionTrigger, AccordionContent } = require(path.join(ui, 'accordion.tsx'));
const { Combobox, ComboboxInput, ComboboxTrigger } = require(path.join(ui, 'combobox.tsx'));
const { SearchInputGroup } = require(path.join(ui, 'input-group.tsx'));
const { NotebookAdvisoryTrace } = require(path.resolve(__dirname, '../src/NotebookAdvisoryTrace.tsx'));
const h = React.createElement;

const compactButton = renderToStaticMarkup(h(Button, { size: 'xs', variant: 'primary', loading: true }, 'Creating project'));
assert.match(compactButton, /data-slot="button"/);
assert.match(compactButton, /h-\[var\(--control-height-xs\)\]/);
assert.match(compactButton, /aria-busy="true"/);
assert.match(compactButton, /disabled=""/);
assert.match(compactButton, /items-center justify-center/);
assert.match(compactButton, /\bpy-0 text-center\b/);

const auditAccordion = h(Accordion, { multiple: true },
  h(AccordionItem, { value: 'scope' }, h(AccordionTrigger, null, 'Reviewed scope'), h(AccordionContent, null, 'Pinned revision')),
  h(AccordionItem, { value: 'passed' }, h(AccordionTrigger, null, 'Passed checks'), h(AccordionContent, null, 'Check results')));
const collapsedAudit = renderToStaticMarkup(auditAccordion);
assert.equal((collapsedAudit.match(/aria-expanded="false"/g) ?? []).length, 2);
assert.doesNotMatch(collapsedAudit, /Pinned revision|Check results/);
const expandedAudit = renderToStaticMarkup(React.cloneElement(auditAccordion, { defaultValue: ['scope', 'passed'] }));
assert.equal((expandedAudit.match(/aria-expanded="true"/g) ?? []).length, 2);
assert.match(expandedAudit, /Pinned revision/);
assert.match(expandedAudit, /Check results/);

const auditCombobox = renderToStaticMarkup(h(Combobox, { items: ['Revenue review'], value: 'Revenue review' },
  h(ComboboxTrigger, { 'aria-label': 'Audit history', render: h(Button, { size: 'xs' }) }, 'History')));
assert.match(auditCombobox, /aria-label="Audit history"/);
assert.match(auditCombobox, /role="combobox"/);
assert.match(auditCombobox, /aria-haspopup="dialog"/);
assert.match(auditCombobox, /aria-expanded="false"/);
const historySearch = renderToStaticMarkup(h(Combobox, { items: [] },
  h(SearchInputGroup, { borderless: true }, h(ComboboxInput, { 'aria-label': 'Search audit history' }))));
assert.match(historySearch, /aria-label="Search audit history"/);
assert.match(historySearch, /data-borderless="true"/);
assert.match(historySearch, /input-group-input/);
assert.match(historySearch, /input-group-addon/);

const activeTrace = renderToStaticMarkup(h(NotebookAdvisoryTrace, { phase: 'reviewing' }));
assert.equal((activeTrace.match(/data-slot="trace-line"/g) ?? []).length, 4);
assert.match(activeTrace, /Checked account and subscription[\s\S]*Connected to Codex[\s\S]*Reviewing approved context/);
assert.doesNotMatch(activeTrace, /Received the response|Validated findings/);
const sidebarTrace = renderToStaticMarkup(h(NotebookAdvisoryTrace, { phase: 'reviewing', compact: true }));
assert.equal((sidebarTrace.match(/data-slot="trace-line"/g) ?? []).length, 1);
assert.match(sidebarTrace, /data-status="running"[\s\S]*Reviewing approved context/);
const completedTrace = renderToStaticMarkup(h(NotebookAdvisoryTrace, { completed: true, durationMs: 61_900 }));
assert.match(completedTrace, /aria-expanded="false"/);
assert.match(completedTrace, /Worked for 1m 1s/);
assert.doesNotMatch(completedTrace, /Validated findings and evidence/);
const historicTrace = renderToStaticMarkup(h(NotebookAdvisoryTrace, { completed: true }));
assert.match(historicTrace, /Review completed/);
assert.doesNotMatch(historicTrace, /Worked for/);

const input = renderToStaticMarkup(h(Input, { defaultValue: 'draft', required: true, 'aria-invalid': true, 'aria-describedby': 'name-error' }));
assert.match(input, /<input\b[^>]*value="draft"/);
assert.match(input, /required=""/);
assert.match(input, /aria-invalid="true"/);
assert.match(input, /aria-describedby="name-error"/);
assert.match(renderToStaticMarkup(h(Input, { value: 'chosen', readOnly: true, disabled: true })), /<input\b[^>]*value="chosen"[^>]*\/>/);

const textarea = renderToStaticMarkup(h(Textarea, { defaultValue: 'first\nsecond', rows: 3, readOnly: true, 'aria-label': 'Cell editor' }));
assert.match(textarea, /<textarea\b[^>]*rows="3"[^>]*readonly=""/i);
assert.match(textarea, />first\nsecond<\/textarea>/);
assert.match(renderToStaticMarkup(h(Textarea, { value: 'edited', readOnly: true })), />edited<\/textarea>/);

const select = renderToStaticMarkup(h(Select, { defaultValue: 'sql', 'aria-label': 'Language' },
  h('option', { value: 'python' }, 'Python'), h('option', { value: 'sql' }, 'SQL'), h('option', { value: 'disabled', disabled: true }, 'Unavailable')));
assert.match(select, /<select\b[^>]*aria-label="Language"/);
assert.match(select, /<option value="sql" selected="">SQL<\/option>/);
assert.match(select, /<option value="disabled" disabled="">Unavailable<\/option>/);
assert.match(renderToStaticMarkup(h(Select, { value: 'python', onChange: () => {} },
  h('option', { value: 'python' }, 'Python'), h('option', { value: 'sql' }, 'SQL'))), /<option value="python" selected="">Python<\/option>/);
const history = renderToStaticMarkup(h(SelectRoot, { items: [{ label: 'Revenue review', value: 'audit-1' }], value: 'audit-1' },
  h(SelectTrigger, { 'aria-label': 'Audit history' }, h(SelectValue))));
assert.match(history, /aria-label="Audit history"/);
assert.match(history, /Revenue review/);
const choices = [{ label: 'Python', value: 'python' }, { label: 'SQL', value: 'sql' }];
const labeledChoice = renderToStaticMarkup(h(ChoiceSelect, { size: 'small', items: choices, value: 'sql', 'aria-label': 'Code language', onValueChange: () => {} }));
assert.match(labeledChoice, /role="combobox"/);
assert.match(labeledChoice, /aria-label="Code language"/);
assert.match(labeledChoice, />SQL<\/span>/);
assert.match(labeledChoice, /h-\[var\(--control-height-small\)\]/);
const unavailableChoice = renderToStaticMarkup(h(ChoiceSelect, { disabled: true, items: [], value: '', placeholder: 'Unavailable', onValueChange: () => {} }));
assert.match(unavailableChoice, /disabled=""/);
assert.match(unavailableChoice, />Unavailable<\/span>/);
const badge = renderToStaticMarkup(h(Badge, { variant: 'changed' }, 'Outdated'));
assert.match(badge, /data-slot="badge".*data-variant="changed".*>Outdated<\/span>/);
const markedBadge = renderToStaticMarkup(h(Badge, { marker: true, variant: 'ready' }, 'Completed'));
assert.match(markedBadge, /data-slot="status-marker" aria-hidden="true"[^>]*><\/span>Completed/);
const sources = path.resolve(ui, '../..');
for (const file of fs.readdirSync(sources, { recursive: true }).filter(name => /\.tsx?$/.test(name))) {
  assert.doesNotMatch(fs.readFileSync(path.join(sources, file), 'utf8'), /<button\b/, `${file} must use the shared Button for action buttons`);
}
console.log('Form control prop and accessibility checks passed.');
