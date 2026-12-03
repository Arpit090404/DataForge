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
const { Select, SelectRoot, SelectTrigger, SelectValue } = require(path.join(ui, 'select.tsx'));
const { Combobox, ComboboxTrigger } = require(path.join(ui, 'combobox.tsx'));
const { Badge } = require(path.join(ui, 'badge.tsx'));
const h = React.createElement;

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
const language = renderToStaticMarkup(h(Combobox, { items: ['Python', 'SQL'], value: 'SQL' },
  h(ComboboxTrigger, { 'aria-label': 'Code language' }, 'SQL')));
assert.match(language, /aria-label="Code language"/);
assert.match(language, />SQL/);
const badge = renderToStaticMarkup(h(Badge, { variant: 'changed' }, 'Outdated'));
assert.match(badge, /data-slot="badge".*data-variant="changed".*>Outdated<\/span>/);
console.log('Form control prop and accessibility checks passed.');
