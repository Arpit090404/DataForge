const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const esbuild = require('esbuild');
const React = require('react');
const { renderToStaticMarkup } = require('react-dom/server');

function load(file) {
  const filename = path.resolve(__dirname, `../src/${file}`);
  const code = esbuild.buildSync({ entryPoints: [filename], bundle: true, platform: 'node', format: 'cjs', write: false,
    external: ['react', 'react-dom', '@base-ui/react', '@tauri-apps/api/core', 'lucide-react'] }).outputFiles[0].text;
  const compiled = new Module(filename, module);
  compiled.filename = filename;
  compiled.paths = Module._nodeModulePaths(path.dirname(filename));
  compiled._compile(code, filename);
  return compiled.exports;
}

const { resultAccessName, sqlReference, pythonReference } = load('notebookDataRefs.ts');
const { default: NotebookSessionResults, SessionResultItem, matchesResult, resultSource } = load('NotebookSessionResults.tsx');
const result = { id: '33333333-3333-3333-3333-333333333333', name: 'totals', execution_id: 'execution', created_at: '2026-11-27',
  available: true, stale: false, columns: [{ name: 'amount', data_type: 'decimal' }], row_count: 2,
  operation_type: 'python', provenance: { inputs: [{ kind: 'dataset', id: 'dataset' }] } };
const unavailable = { ...result, id: '55555555-5555-5555-5555-555555555555', name: null, available: false, stale: true, row_count: null, columns: [] };
assert.equal(matchesResult('DECIMAL', result), true);
assert.equal(matchesResult('missing', result), false);
assert.equal(matchesResult('5555', unavailable), true);
assert.equal(matchesResult('orders.csv', result, 'orders.csv'), true);
assert.equal(resultAccessName(result, [{ id: 'other', name: 'TOTALS' }]), 'result_33333333333333333333333333333333');
assert.equal(sqlReference('totals'), '"totals"');
assert.equal(pythonReference('result', 'totals'), 'dataforge.result("totals")');
assert.equal(resultSource(result, [{ id: 'dataset', name: 'orders.csv' }]), 'orders.csv');
assert.equal(resultSource({ ...result, provenance: { inputs: [{ dataset_id: 'dataset', names: ['orders.csv'] }], result_inputs: [{ result_id: '123', name: 'totals' }] } }, [{ id: 'dataset', name: 'orders.csv' }]), 'orders.csv · totals');
assert.equal(resultSource({ ...result, provenance: null }, []), 'Source unavailable');

const shell = renderToStaticMarkup(React.createElement(NotebookSessionResults, { projectId: 'project', datasets: [], revision: 0, search: '', onReleased() {} }));
assert.match(shell, /Session Results/);
assert.match(shell, /aria-expanded="false"/);
assert.doesNotMatch(shell, /Registered Datasets|Persisted Named Results/);
const rendered = renderToStaticMarkup(React.createElement(SessionResultItem, { item: result, source: 'orders.csv', selected: true, onSelect() {}, onCopy() {}, onRelease() {} }));
assert.match(rendered, /2 complete rows/);
assert.match(rendered, /orders.csv/);
assert.match(rendered, /aria-expanded="true"/);
assert.doesNotMatch(rendered, /session-result-types/);
assert.match(rendered, /Copy SQL/);
assert.match(rendered, /Copy Python/);
assert.match(rendered, /Release/);
assert.match(rendered, /Execution ID/);
assert.match(rendered, /title="Python DataFrame"/);
assert.match(rendered, /lucide-braces/);
assert.doesNotMatch(rendered, /truncated|sampled/i);
const sqlMarkup = renderToStaticMarkup(React.createElement(SessionResultItem, { item: { ...result, operation_type: 'sql' }, source: 'orders.csv', selected: false, onSelect() {}, onCopy() {}, onRelease() {} }));
assert.match(sqlMarkup, /title="SQL table"/);
assert.match(sqlMarkup, /lucide-database/);
assert.doesNotMatch(sqlMarkup, /complete rows|amount.*decimal/);
assert.doesNotMatch(sqlMarkup, /title="Python DataFrame"/);
const unavailableMarkup = renderToStaticMarkup(React.createElement(SessionResultItem, { item: unavailable, source: 'orders.csv', selected: true, onSelect() {}, onCopy() {}, onRelease() {} }));
assert.match(unavailableMarkup, /Unavailable/);
assert.match(unavailableMarkup, /Rows unavailable/);
assert.match(unavailableMarkup, /disabled/);
assert.doesNotMatch(unavailableMarkup, />Release</);

const app = fs.readFileSync(path.resolve(__dirname, '../src/App.tsx'), 'utf8');
const sessionSource = fs.readFileSync(path.resolve(__dirname, '../src/NotebookSessionResults.tsx'), 'utf8');
const styles = fs.readFileSync(path.resolve(__dirname, '../src/styles.css'), 'utf8');
assert.match(app, /<NotebookSessionResults key=\{projectSession\}/);
assert.match(app, /const inspectorAvailable = inspectorCanShow && !auditInspectorHidden/);
assert.match(app, /<DropdownMenuItem onClick=\{openDataExplorer\}>/);
assert.doesNotMatch(app, /<IconButton label="Open Data Explorer"/);
assert.match(app, /const auditInspectorHidden = notebookMode && auditReportOpen && inspectorTool === 'audit'/);
assert.doesNotMatch(app, /sources-footer|NotebookDataExplorer/);
assert.match(app, /<InputGroupInput aria-label="Search conversations"/);
assert.doesNotMatch(app.match(/<Sidebar aria-label="Conversation navigation">[\s\S]*?<\/Sidebar>/)?.[0] ?? '', /NotebookSessionResults|Registered sources/);
assert.match(app, /const dataExplorer = [\s\S]*?<NotebookSessionResults/);
assert.match(app, /<DialogTitle>Data Explorer<\/DialogTitle>/);
assert.doesNotMatch(app, /sidebarSearchOpen/);
assert.match(sessionSource, /setSelectedId\(current => current === item.id \? null : item.id\)/);
assert.match(app, /<SidebarResizeHandle side="right"/);
assert.match(sessionSource, /<CollapsibleContent keepMounted render=\{<SidebarMenuSub className="session-results-list"\/>\}>/);
assert.equal((shell.match(/aria-expanded="false"/g) ?? []).length, 1);
assert.doesNotMatch(sessionSource, /Popover/);
assert.match(styles, /\.session-results-list\{[^}]*max-height:calc\(3 \* var\(--space-12\)\);overflow-y:auto/);
assert.match(styles, /\.session-result-glyph--sql\{color:var\(--color-accent\)\}/);
assert.match(styles, /\.session-result-glyph--python\{color:var\(--color-warning\)\}/);
assert.match(styles, /\.session-result-name\{[^}]*color:var\(--color-text-secondary\)/);
assert.match(styles, /\.session-result-meta\{[^}]*color:var\(--color-text-muted\)/);
assert.match(styles, /\.session-result-select:hover \.session-result-name,\.session-result-select\[aria-expanded="true"\] \.session-result-name\{color:var\(--color-text\)\}/);
assert.match(styles, /\.session-result-select:hover \.session-result-meta,\.session-result-select\[aria-expanded="true"\] \.session-result-meta\{color:var\(--color-text-secondary\)\}/);
console.log('Data Explorer session results, source glyphs, and conversation search checks passed.');
