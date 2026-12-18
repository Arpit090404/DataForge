const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
const origin = 'http://127.0.0.1:1474';
const fixture = origin + '/tests/notebook-editor-preview.html';
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-editor-'));
const chromePath = process.env.PROGRAMFILES + '/Google/Chrome/Application/chrome.exe';
let vite;
let chrome;
let socket;

async function waitFor(check, message) {
  for (let attempt = 0; attempt < 150; attempt++) {
    const result = await check();
    if (result) return result;
    await pause(100);
  }
  throw Error(message);
}

async function connect() {
  vite = spawn(process.execPath, [path.join(path.dirname(require.resolve('vite/package.json')), 'bin/vite.js'),
    '--host', '127.0.0.1', '--port', '1474', '--strictPort', '--configLoader', 'runner'],
  { cwd: path.resolve(__dirname, '..'), stdio: 'ignore', windowsHide: true });
  await waitFor(async () => {
    try { return (await fetch(fixture)).ok; } catch { return false; }
  }, 'Vite fixture did not become ready');

  chrome = spawn(chromePath, ['--headless=new', '--no-sandbox', '--disable-gpu', '--no-first-run',
    '--disable-extensions', '--disable-background-timer-throttling', '--disable-renderer-backgrounding',
    '--remote-debugging-port=0', '--user-data-dir=' + profile, 'about:blank'],
  { stdio: 'ignore', windowsHide: true });
  const port = await waitFor(() => {
    const file = path.join(profile, 'DevToolsActivePort');
    return fs.existsSync(file) && Number(fs.readFileSync(file, 'utf8').split('\n')[0]);
  }, 'Headless Chrome did not start');
  const [tab] = await (await fetch('http://127.0.0.1:' + port + '/json')).json();
  socket = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, { once: true });
    socket.addEventListener('error', reject, { once: true });
  });

  const pending = new Map();
  let lastId = 0;
  socket.addEventListener('message', event => {
    const response = JSON.parse(event.data);
    const callback = pending.get(response.id);
    if (callback) {
      pending.delete(response.id);
      callback(response);
    }
  });
  return (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++lastId;
    const timeout = setTimeout(() => { pending.delete(id); reject(Error('DevTools timed out: ' + method)); }, 10000);
    pending.set(id, response => {
      clearTimeout(timeout);
      if (response.error) reject(Error(method + ': ' + response.error.message));
      else resolve(response.result);
    });
    socket.send(JSON.stringify({ id, method, params }));
  });
}

async function inspect() {
  const call = await connect();
  const evaluate = async expression => {
    const result = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  };
  const frames = () => evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
  async function loadDocument(method, params) {
    const previous = await evaluate('performance.timeOrigin');
    await call(method, params);
    await waitFor(async () => {
      try {
        return await evaluate('performance.timeOrigin !== ' + previous + ' && document.readyState !== "loading"');
      } catch {
        return false;
      }
    }, 'A fresh fixture document did not load');
  }
  const press = async (key, windowsVirtualKeyCode, modifiers = 0, text = '') => {
    for (const type of ['keyDown', 'keyUp']) {
      await call('Input.dispatchKeyEvent', { type, key, windowsVirtualKeyCode, modifiers,
        ...(type === 'keyDown' && text ? { text } : {}) });
    }
  };
  const insertText = text => call("Input.insertText", { text });
  const selectCell = index => evaluate('document.querySelectorAll(".notebook-block")[' + index + '].querySelector(".notebook-code-preview").click()');
  const editor = 'document.querySelector(".notebook-block.editing .cm-content, .notebook-block.editing textarea")';
  const selectEnd = async () => {
    await evaluate('(' + editor + ').focus()');
    await press('End', 35, 2);
  };
  const getText = () => evaluate('(() => { const input = ' + editor + '; return input?.value ?? input?.innerText; })()');
  const openNotebook = async () => {
    await waitFor(() => evaluate(`(() => {
      const fixture = window.notebookEditorFixture;
      if (!fixture) return false;
      const cells = document.querySelectorAll('.notebook-block');
      if (cells.length === fixture.initialCount) return true;
      document.querySelector('.notebook-home-open')?.click();
      return false;
    })()`), 'Notebook did not render its fixture cells');
    await frames();
  };
  const sqlCompletionOnly = process.argv.includes('--sql-completion-only');
  const focused = sqlCompletionOnly || process.argv.includes("--interactions-only") || process.argv.includes("--dense-only");
  const sqlFixture = async () => {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await loadDocument('Page.navigate', { url: fixture + '?sql-completion' });
    await openNotebook();
    await selectCell(1);
    await frames();
    await verifySqlCompletion({ evaluate, press, insertText, getText, frames, editor });
    console.log('Notebook SQL completion, theme, refresh, stale response and keyboard checks passed.');
  };
  if (sqlCompletionOnly) return sqlFixture();

  if (process.argv.includes('--ipynb-only')) {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await loadDocument('Page.navigate', { url: fixture + '?ipynb' });
    const button = name => 'Array.from(document.querySelectorAll("button")).find(node => node.getAttribute("aria-label") === ' + JSON.stringify(name) + ')';
    const menuItem = name => 'Array.from(document.querySelectorAll("[role=menuitem]")).find(node => node.textContent.trim() === ' + JSON.stringify(name) + ')';
    const report = '.notebook-interchange-report[role=status]';
    const invokeThroughMenu = async (label, item) => {
      const trigger = button(label);
      await waitFor(() => evaluate('!!(' + trigger + ') && !(' + trigger + ').disabled'), 'Missing or disabled ' + label);
      await evaluate('(' + trigger + ').click()');
      const command = menuItem(item);
      await waitFor(() => evaluate('!!(' + command + ')'), 'Missing ' + item);
      await evaluate('(' + command + ').click()');
      await waitFor(() => evaluate('!(' + command + ')'), 'Menu should close after selection');
    };
    await invokeThroughMenu('More notebook creation options', 'Import Jupyter notebook…');
    await waitFor(() => evaluate('notebookEditorFixture.calls.some(call => call.command === "import_notebook_ipynb_v1")'), 'Cancel import should reach host');
    assert.equal(await evaluate('!!document.querySelector(".notebook-home")'), true, 'Cancel stays on Notebook Home');
    assert.equal(await evaluate('!!document.querySelector(' + JSON.stringify(report) + ')'), false, 'Cancellation does not render an omission report');
    await invokeThroughMenu('More notebook creation options', 'Import Jupyter notebook…');
    await waitFor(() => evaluate('document.querySelector(".notebook-home [role=alert]")?.textContent.includes("Invalid Jupyter notebook fixture")'), 'Import failure is not visible on Notebook Home');
    await invokeThroughMenu('More notebook creation options', 'Import Jupyter notebook…');
    await waitFor(() => evaluate('document.querySelector("#notebook-title")?.value === "Imported α notebook"'), 'Import did not select the new Notebook');
    await waitFor(() => evaluate('document.querySelector(' + JSON.stringify(report) + ')?.textContent.includes("Unsupported raw cell 4")'), 'Omitted content is not visible');
    assert.match(await evaluate('document.querySelector(".notebook-editor-content").textContent'), /東京/);
    await invokeThroughMenu('More notebook options', 'Export Jupyter source…');
    await waitFor(() => evaluate('document.querySelector(' + JSON.stringify(report) + ')?.textContent.includes("Chart block omitted")'), 'Export omissions are not visible');
    assert.deepEqual(await evaluate('notebookEditorFixture.calls.filter(call => call.command === "import_notebook_ipynb_v1").map(call => call.args)'),
      [{ projectId: 'editor-fixture' }, { projectId: 'editor-fixture' }, { projectId: 'editor-fixture' }]);
    assert.deepEqual(await evaluate('notebookEditorFixture.calls.find(call => call.command === "export_notebook_ipynb_v1")?.args'),
      { projectId: 'editor-fixture', notebookId: 'ipynb-imported' });
    assert.equal(await evaluate('notebookEditorFixture.calls.some(call => /^(run_|add_block|update_block)/.test(call.command))'), false);
    await evaluate('Array.from(document.querySelectorAll("[aria-label=Breadcrumb] button, [aria-label=Breadcrumb] a")).find(node => node.textContent.trim() === "Notebooks").click()');
    await invokeThroughMenu('Actions for Imported α notebook', 'Export Jupyter source…');
    await waitFor(() => evaluate('document.querySelector(".notebook-home ' + report + '")?.textContent.includes("Chart block omitted")'), 'Home export omissions are not visible');
    assert.deepEqual(await evaluate('notebookEditorFixture.calls.filter(call => call.command === "export_notebook_ipynb_v1").map(call => call.args.notebookId)'),
      ['ipynb-imported', 'ipynb-imported']);
    console.log('Jupyter Notebook menu import, cancellation, export report, scope, and source-only behavior passed.');
    return;
  }
  if (process.argv.includes('--toolbar-only')) {
    const { verifyNotebookToolbar } = require('./notebook-toolbar-assertions.cjs');
    for (const [width, height] of [[1440, 900], [900, 600], [760, 520]]) {
      await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
      await loadDocument('Page.navigate', { url: fixture + '?notebook-summary&toolbar-width=' + width });
      await openNotebook();
      await verifyNotebookToolbar({ evaluate, press, frames, waitFor });
    }
    const menuItem = name => 'Array.from(document.querySelectorAll("[role=menuitem]")).find(node => node.textContent.trim() === ' + JSON.stringify(name) + ')';
    const openToolbarMenu = aria => evaluate('document.querySelector(' + JSON.stringify('.notebook-toolbar-actions button[aria-label="' + aria + '"]') + ').click()');
    await selectCell(1);
    await frames();
    await selectEnd();
    await insertText(' -- toolbar save fixture');
    await openToolbarMenu('More notebook options');
    await waitFor(() => evaluate('(' + menuItem('Save notebook') + ')?.getAttribute("aria-disabled") === null'), 'Manual Save should become enabled after editing');
    await evaluate('(' + menuItem('Save notebook') + ').click()');
    await waitFor(() => evaluate('notebookEditorFixture.blocks[1].content.endsWith(" -- toolbar save fixture")'), 'Manual overflow Save did not persist the SQL draft');
    await waitFor(() => evaluate('document.querySelector(".notebook-toolbar-save-status")?.textContent === "Saved"'), 'Toolbar should report the saved state after manual Save');
    await openToolbarMenu('More run options');
    await waitFor(() => evaluate('!!(' + menuItem('Run selected cell') + ')'), 'Selected cell run missing from the split menu');
    await evaluate('(' + menuItem('Run selected cell') + ').click()');
    await waitFor(() => evaluate('!!notebookEditorFixture.finishSql'), 'Selected SQL cell did not run');
    assert.deepEqual(await evaluate('notebookEditorFixture.calls.filter(call => call.command === "run_notebook_sql").map(call => call.args.blockId)'), ['cell-2']);
    await evaluate('notebookEditorFixture.finishSql()');
    await waitFor(() => evaluate('!document.querySelector(".notebook-toolbar-actions button[aria-label=\\"Run all code cells\\"]").disabled'), 'Execution controls did not recover after the selected run');
    await openToolbarMenu('More notebook options');
    await waitFor(() => evaluate('!!(' + menuItem('Audit history') + ')'), 'Audit history missing from the overflow');
    await evaluate('(' + menuItem('Audit history') + ').click()');
    await waitFor(() => evaluate('!!document.querySelector(".audit-report")'), 'Audit history did not open from overflow');
    console.log('Notebook toolbar layout, menu keyboard focus, Summary, theme, manual Save, selected Run, and Audit history checks passed.');
    return;
  }
  if (process.argv.includes('--summary-only')) {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] });
    await loadDocument('Page.navigate', { url: fixture + '?notebook-summary' });
    await openNotebook();
    await verifyNotebookSummary({ evaluate, call, press, frames });
    console.log('Notebook Summary anchoring, focus, keyboard, motion, refresh, bounds and notebook isolation passed.');
    return;
  }
  if (process.argv.includes('--chart-only')) {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await loadDocument('Page.navigate', { url: fixture + '?chart&stale' });
    await openNotebook();
    const chart = '.notebook-chart-block';
    const button = (caption, scope) => 'Array.from(document.querySelectorAll(' + JSON.stringify(scope + ' button') +
      ')).find(node => node.textContent.trim() === ' + JSON.stringify(caption) + ')';
    const click = async (caption, scope) => {
      const target = button(caption, scope);
      await waitFor(() => evaluate('!!(' + target + ')'), 'Missing ' + caption + ' action');
      await evaluate('(' + target + ').click()');
    };
    await click('Add chart', '[aria-label="Result cell 2"]');
    await waitFor(() => evaluate('document.querySelector(".inline-error")?.textContent.includes("80 rows")'), 'Oversized result rejection was not reported');
    assert.equal(await evaluate('document.querySelectorAll(".notebook-block").length'), 2);
    await click('Add chart', '[aria-label="Result cell 1"]');
    await waitFor(() => evaluate('!!document.querySelector(".notebook-chart-block .recharts-surface")'), 'A pinned chart did not render');
    await waitFor(() => evaluate('document.querySelector(".notebook-chart-block").textContent.includes("source cell has changed")'), 'Pinned historical source warning did not render');
    await click('Configure chart', chart);
    const choose = (index, value) => evaluate(`(() => {
      const field = document.querySelectorAll('.notebook-chart-settings select')[${index}];
      Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(field, ${JSON.stringify(value)});
      field.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    for (const [kind, mark] of [
      ['bar', '.recharts-bar-rectangle path'],
      ['line', '.recharts-line-curve'],
      ['area', '.recharts-area-area'],
    ]) {
      await choose(0, kind);
      await waitFor(() => evaluate('!!document.querySelector(' + JSON.stringify(chart + ' ' + mark) + ')'), 'No SVG marks for ' + kind);
    }
    await choose(0, 'donut');
    await choose(1, 'c3');
    await waitFor(() => evaluate('document.querySelectorAll(".notebook-chart-block .recharts-pie-sector path").length === 3'), 'Expected a donut sector for each region');
    await choose(0, 'scatter');
    await choose(1, 'c0');
    await evaluate(`(() => {
      const input = [...document.querySelectorAll('.notebook-chart-settings input')].find(node => node.closest('label')?.textContent.trim() === 'Title');
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Weekly accounts');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.querySelector('.notebook-chart-series label:last-child input').click();
    })()`);
    await waitFor(() => evaluate('document.querySelectorAll(".notebook-chart-block .recharts-scatter-symbol").length === 6'), 'Expected six scatter marks');
    await click('Save chart', chart);
    await waitFor(() => evaluate('!!(' + button('Chart settings',chart) + ')'), 'Save did not close settings');
    const save = await evaluate('notebookEditorFixture.calls.find(call => call.command === "save_notebook_chart_v1")?.args');
    assert.deepEqual(save.config.series_column_ids, ['c1', 'c2']);
    assert.equal(save.config.title, 'Weekly accounts');
    await click('Table', chart);
    assert.deepEqual(await evaluate('Array.from(document.querySelectorAll(".notebook-chart-block tbody tr"), row => Array.from(row.cells, cell => cell.textContent))'),
      [['1','10','2','North'],['2','20','4','West'],['3','15','7','South']]);
    await click('Chart', chart);
    await waitFor(() => evaluate('!!document.querySelector(".notebook-chart-block .recharts-scatter-symbol path")'), 'No scatter marks after returning from table');
    await evaluate('document.documentElement.style.setProperty("--color-chart-1", "#bb1144")');
    assert.equal(await evaluate('getComputedStyle(document.querySelector(".notebook-chart-block .recharts-scatter-symbol path")).fill'),'rgb(187, 17, 68)');
    await click('Notebooks', '[aria-label="Breadcrumb"]');
    await waitFor(() => evaluate('!!document.querySelector(".notebook-home-open")'), 'Could not return to Notebook home');
    await evaluate('document.querySelector(".notebook-home-open").click()');
    await waitFor(() => evaluate('document.querySelector(".notebook-chart-block")?.textContent.includes("Weekly accounts")'), 'Saved chart title was lost on reopening');
    assert.equal(await evaluate('document.querySelectorAll(".notebook-chart-block .recharts-scatter-symbol").length'), 6);
    assert.equal(await evaluate('notebookEditorFixture.calls.some(call => call.command === "run_notebook_sql" || call.command === "get_execution_result")'), false);
    await loadDocument('Page.navigate', { url: fixture + '?chart&clear-chart-output' });
    await openNotebook();
    await click('Add chart', '[aria-label="Code cell 1"]');
    await waitFor(() => evaluate('!!document.querySelector(".notebook-chart-block .recharts-surface")'), 'Saved SQL chart did not render');
    assert.equal(await evaluate('document.querySelector(".notebook-chart-block").textContent.includes("source cell has changed")'), false);
    await evaluate('document.querySelector(\'[aria-label="Actions for cell 1"]\').click()');
    await waitFor(() => evaluate('document.body.textContent.includes("Clear Output")'), 'Missing Code cell Clear Output action');
    await evaluate('Array.from(document.querySelectorAll(\'[role="menuitem"]\')).find(node => node.textContent.trim() === "Clear Output").click()');
    await waitFor(() => evaluate('document.querySelector(".notebook-chart-block")?.textContent.includes("source cell has changed")'), 'Clearing output should refresh the chart status in place');
    await waitFor(() => evaluate('!!document.querySelector(".notebook-chart-block .recharts-surface")'), 'Clearing the source output removed pinned chart data');
    console.log('Notebook chart interaction, stable IDs, table, oversized result, historical binding, theme, reopening, and live SQL source refresh checks passed.');
    return;
  }
  if (process.argv.includes('--language-help-only')) {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await loadDocument('Page.navigate', { url: fixture + '?language-help' });
    await openNotebook();
    await selectCell(0);
    await frames();
    await verifyLanguageHelp({ call, evaluate, press, insertText, frames, editor, selectCell });
    console.log('Notebook Python and DuckDB signature help, documentation, keys, theme and stale replies passed.');
    return;
  }
  if (process.argv.includes('--python-completion-only')) {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await loadDocument('Page.navigate', { url: fixture + '?python-completion' });
    await openNotebook();
    await selectCell(0);
    await frames();
    await verifyPythonCompletion({ evaluate, press, insertText, getText, frames, editor });
    console.log('Notebook Python completion, lifecycle, theme and keyboard checks passed.');
    return;
  }
  const widths = focused ? [] : [1440, 900];
  const baseline = process.argv.includes('--baseline');
  let editorExists;
  for (const width of widths) {
    await call('Emulation.setDeviceMetricsOverride', { width, height: width === 900 ? 600 : 900, deviceScaleFactor: 1, mobile: false });
    const measurements = { document: [], editor: [], switch: [], scroll: [] };
    const trials = process.argv.includes("--quick") ? 1 : 5;
    for (let trial = 0; trial < trials; trial++) {
      await loadDocument('Page.navigate', { url: fixture + '?width=' + width + '&trial=' + trial });
      await waitFor(() => evaluate('!!document.querySelector(".notebook-home-open")'), 'Notebook fixture did not load');
      await evaluate('performance.mark("fixture-open")');
      await openNotebook();
      measurements.document.push(await evaluate('performance.now() - performance.getEntriesByName("fixture-open")[0].startTime'));
      await evaluate('performance.mark("fixture-edit")');
      await selectCell(0);
      await frames();
      measurements.editor.push(await evaluate('performance.now() - performance.getEntriesByName("fixture-edit")[0].startTime'));
      editorExists = await evaluate('!!document.querySelector(".cm-editor")');
      assert.equal(editorExists, !baseline, 'Expected active editor generation');
      await press('Escape', 27);
      await evaluate('performance.mark("fixture-switch")');
      await selectCell(1);
      await frames();
      measurements.switch.push(await evaluate('performance.now() - performance.getEntriesByName("fixture-switch")[0].startTime'));
      await press('Escape', 27);
      measurements.scroll.push(await evaluate('(async () => { const t = performance.now(); const canvas = document.querySelector(".notebook-editor-content"); for (let index = 0; index < 20; index++) { canvas.scrollTop = index * canvas.scrollHeight / 20; await new Promise(requestAnimationFrame); } return (performance.now() - t) / 20; })()'));
    }
    const results = Object.fromEntries(Object.entries(measurements).map(([name, values]) => {
      const sorted = values.sort((a, b) => a - b);
      return [name, { medianMs: +sorted[Math.floor(trials / 2)].toFixed(2), rangeMs: [sorted[0], sorted.at(-1)].map(value => +value.toFixed(2)) }];
    }));
    console.log(JSON.stringify({ width, engine: editorExists ? 'CodeMirror' : 'textarea', trials, ...results }));
  }
  if (baseline) return;
  if (!process.argv.includes('--interactions-only')) {
    await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    await loadDocument('Page.navigate', { url: fixture + '?dense' });
    await waitFor(() => evaluate('!!document.querySelector(".notebook-home-open")'), 'Dense fixture did not load');
    await evaluate('performance.mark("fixture-dense-open")');
    await openNotebook();
    const elapsed = await evaluate('performance.now() - performance.getEntriesByName("fixture-dense-open")[0].startTime');
    await verifyDenseNotebook(evaluate);
    console.log('Dense 200-cell Notebook opened in ' + elapsed.toFixed(1) + ' ms at 900×600.');
  }
  if (process.argv.includes('--dense-only')) return;

  await loadDocument('Page.navigate', { url: fixture + '?interactions' });
  await openNotebook();
  await selectCell(0);
  await frames();
  await verifyEditor({ evaluate, press, insertText, selectEnd, getText, frames, editor });
  await loadDocument('Page.reload', {});
  await openNotebook();
  assert.match(await evaluate('document.querySelector(".notebook-code-preview").textContent'), /palette-check/);
  assert.equal(await evaluate('document.querySelectorAll(".cm-editor").length'), 0);
  await loadDocument('Page.navigate', { url: fixture + '?standalone' });
  await waitFor(() => evaluate('!!document.querySelector(".cm-content")'), 'Shared editor did not mount outside Notebook');
  await evaluate('document.querySelector(".cm-content").focus()');
  await press('End', 35, 2);
  await insertText(' # standalone draft');
  await waitFor(() => evaluate('document.querySelector("#standalone-preview").textContent.includes("standalone draft")'), 'Standalone editor did not publish changes');
  await press('m', 77, 2);
  await press('Tab', 9);
  await waitFor(() => evaluate('document.activeElement.id === "after-editor"'), 'Standalone editor did not release Tab focus');
  await loadDocument('Page.navigate', { url: fixture + '?standalone&sql' });
  await waitFor(() => evaluate('!!document.querySelector(".cm-content")'), 'Standalone SQL editor did not mount');
  await evaluate('document.querySelector(".cm-content").focus()');
  await press('End', 35, 2);
  await press('Enter', 13);
  await frames();
  assert.equal(await evaluate('document.querySelector("#standalone-preview pre").textContent'), 'SELECT (\n  ');
  console.log('Notebook editor and standalone browser checks passed.');
  if (!process.argv.includes('--interactions-only')) await sqlFixture();
}

async function verifyNotebookSummary({ evaluate, call, press, frames }) {
  const popup = 'document.querySelector(".notebook-summary-popover")';
  const trigger = 'Array.from(document.querySelectorAll(".notebook-toolbar-actions button")).find(node => node.getAttribute("aria-label") === "Summary" || node.textContent.trim() === "Summary")';
  const triggerExists = () => evaluate('!!(' + trigger + ')');
  const visible = () => evaluate('!!' + popup);
  const contains = text => evaluate('(' + popup + '?.textContent || "").includes(' + JSON.stringify(text) + ')');
  const calls = () => evaluate('notebookEditorFixture.calls.filter(call => call.command === "notebook_python_variables_v1")');
  const close = () => waitFor(async () => !await visible(), 'Summary did not close');
  const open = () => evaluate('(' + trigger + ').click()');
  const editorBounds = () => evaluate('(() => { const { x, y, width, height } = document.querySelector(".notebook-editor-content").getBoundingClientRect(); return [x, y, width, height]; })()');
  const section = caption => '(' + popup + ' && Array.from(' + popup + '.querySelectorAll("button")).find(button => button.textContent.trim() === ' + JSON.stringify(caption) + '))';
  const facts = () => evaluate('Object.fromEntries(Array.from(' + popup + '.querySelectorAll("dt"), node => [node.textContent, node.nextElementSibling.textContent]))');
  await waitFor(triggerExists, 'Missing Summary trigger');
  assert.deepEqual(await calls(), [], 'Closed Summary should never request variables');
  const bounds = await editorBounds();
  await evaluate('(' + trigger + ').focus()');
  assert.equal(await evaluate('document.activeElement === (' + trigger + ')'), true);
  await press('Enter', 13, 0, '\r');
  await waitFor(visible, 'Enter did not open a focused Summary trigger');
  await waitFor(() => contains('before_execution'), 'Opening Summary did not fetch variables');
  assert.deepEqual(await editorBounds(), bounds, 'Popover must not resize Notebook editor');
  assert.equal(await evaluate('(' + trigger + ').getAttribute("aria-expanded")'), 'true');
  for (const caption of ['Notebook statistics', 'Python kernel', 'Results', 'Variables']) {
    assert.equal(await evaluate(section(caption) + '?.getAttribute("aria-expanded")'), 'true', caption + ' should be an expanded collapsible section');
  }
  assert.deepEqual(await facts(), {
    Cells: '5', Code: '3', Text: '1', Status: 'Idle', Version: '3.13',
    'Result cells': '1', 'Chart cells': '0', 'Code cells with output': '0',
  });
  assert.ok(await contains('DataFrame'));
  assert.ok(await contains('safe_list'));
  assert.ok(await contains('<script>literal</script>'), 'Safe scalar must be rendered as text');
  assert.equal(await evaluate('!!' + popup + '.querySelector("script")'), false);
  assert.deepEqual((await calls())[0].args, { projectId: 'editor-fixture', notebookId: 'study', python: 'fixture-python', generation: 'summary-first' });
  assert.ok(await evaluate('(() => { const box = ' + popup + '.getBoundingClientRect(); return box.left >= -1 && box.top >= -1 && box.right <= innerWidth + 1 && box.bottom <= innerHeight + 1; })()'), 'Popup should fit the narrow viewport');
  await evaluate('document.documentElement.style.setProperty("--color-surface-elevated", "#eff2f8")');
  assert.equal(await evaluate('getComputedStyle(' + popup + ').backgroundColor'), 'rgb(239, 242, 248)', 'Popover surface should follow the active palette');
  assert.ok(await evaluate('(() => { const container = ' + popup + '; return [container, ...container.querySelectorAll("*")].some(node => node.scrollHeight > node.clientHeight + 8 && ["auto", "scroll"].includes(getComputedStyle(node).overflowY)); })()'), 'The bounded variable list should scroll vertically');
  await evaluate(section('Variables') + '.focus()');
  await press('Enter', 13, 0, '\r');
  await waitFor(() => evaluate(section('Variables') + '?.getAttribute("aria-expanded") === "false"'), 'Keyboard did not collapse variable section');
  await press(' ', 32);
  await waitFor(() => evaluate(section('Variables') + '?.getAttribute("aria-expanded") === "true"'), 'Keyboard did not reopen variable section');
  await press('Escape', 27);
  await close();
  assert.equal(await evaluate('document.activeElement === (' + trigger + ')'), true, 'Escape did not restore the Summary trigger focus');

  // Place the same anchor at a viewport corner to exercise the floating collision middleware.
  await evaluate('Object.assign((' + trigger + ').style, { position: "fixed", right: "12px", bottom: "12px", zIndex: "60" })');
  await frames();
  const anchor = await evaluate('(() => { const node = (' + trigger + '); const box = node.getBoundingClientRect(); const x = box.x + box.width / 2; const y = box.y + box.height / 2; return { x, y, hit: node.contains(document.elementFromPoint(x, y)) }; })()');
  assert.ok(anchor.hit, 'The bottom-edge Summary trigger must be reachable');
  delete anchor.hit;
  await call('Input.dispatchMouseEvent', { type: 'mousePressed', ...anchor, button: 'left', clickCount: 1 });
  await call('Input.dispatchMouseEvent', { type: 'mouseReleased', ...anchor, button: 'left', clickCount: 1 });
  await waitFor(() => evaluate(popup + '?.getAttribute("data-side") === "top"'), 'Summary did not flip above the bottom-edge anchor');
  assert.ok(await evaluate('getComputedStyle(' + popup + ').transitionDuration.split(",").some(part => parseFloat(part) > 0)'), 'Pointer activation should use a subtle transition when motion is allowed');
  assert.ok(await evaluate('(() => { const box = ' + popup + '.getBoundingClientRect(); return box.left >= -1 && box.right <= innerWidth + 1; })()'), 'Summary should shift away from the right edge');
  await press('Escape', 27);
  await close();
  await evaluate('(' + trigger + ').removeAttribute("style")');

  await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
  await open();
  await waitFor(visible, 'Could not reopen Summary in reduced motion');
  await frames();
  assert.ok(await evaluate('(() => { const style = getComputedStyle(' + popup + '); return [style.animationDuration, style.transitionDuration].every(value => value.split(",").every(part => parseFloat(part) === 0)); })()'), 'Reduced motion should suppress popup transitions');
  await call('Input.dispatchMouseEvent', { type: 'mousePressed', x: 2, y: 36, button: 'left', clickCount: 1 });
  await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 2, y: 36, button: 'left', clickCount: 1 });
  await close();

  const control = 'document.querySelector(".notebook-kernel-status")';
  const kernelColors = { ready: 'success', running: 'warning', starting: 'accent', restarting: 'accent', stopped: 'text-muted', error: 'error' };
  async function waitKernel(state) {
    await waitFor(() => evaluate(control + '?.dataset.state === ' + JSON.stringify(state)), 'Expected kernel control state ' + state);
    await frames();
    const [actual, expected, mark] = await evaluate(`(() => {
      const indicator = ${control}.querySelector(".notebook-kernel-indicator");
      const probe = document.body.appendChild(document.createElement("span"));
      probe.style.color = "var(--color-${kernelColors[state]})";
      const pair = [getComputedStyle(indicator).color, getComputedStyle(probe).color, indicator.outerHTML];
      probe.remove();
      return pair;
    })()`);
    assert.equal(actual, expected, state + ' should use the semantic status color ' + mark);
  }
  const hasIcon = icon => evaluate('!!' + control + '.querySelector(' + JSON.stringify('.lucide-' + icon) + ')');
  await waitKernel('ready');
  assert.ok(await hasIcon('circle-check'));
  assert.match(await evaluate(control + '.getAttribute("aria-label")'), /Python kernel ready/);
  assert.doesNotMatch(await evaluate(control + '.textContent'), /ready|idle/i);
  assert.equal(await evaluate('getComputedStyle(' + control + '.querySelector(".notebook-kernel-indicator")).width'), '16px');
  await evaluate('(' + trigger + ').focus()');
  await press('Tab', 9);
  assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), 'More notebook options');
  await press('Tab', 9);
  assert.ok(await evaluate('document.activeElement === ' + control), 'Tab did not focus the kernel status');
  const statusPoint = await evaluate('(() => { const bounds = ' + control + '.getBoundingClientRect(); return { x: bounds.x + bounds.width / 2, y: bounds.y + bounds.height / 2 }; })()');
  await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...statusPoint });
  await waitFor(() => evaluate('Array.from(document.querySelectorAll(".ui-tooltip-popup")).some(node => node.textContent.includes("Python kernel ready"))'), 'Missing ready tooltip');
  await press('Escape', 27);
  await evaluate('notebookEditorFixture.setKernel("unavailable", null)');
  await waitKernel('error');
  assert.ok(await hasIcon('circle-alert'));
  await evaluate('notebookEditorFixture.setKernel("idle", "summary-first")');
  await waitKernel('ready');
  const restart = 'document.querySelector("[aria-label=\\"Restart Python kernel\\"]")';
  await evaluate(restart + '.click()');
  await waitKernel('restarting');
  assert.ok(await evaluate(restart + '.disabled'));
  assert.ok(await hasIcon('loader'));
  await evaluate('notebookEditorFixture.finishRestart()');
  await waitKernel('ready');
  await evaluate('notebookEditorFixture.setKernel("stopped", null)');
  await waitKernel('stopped');
  assert.ok(await hasIcon('circle-stop'));

  const beforeRun = (await calls()).length;
  await evaluate('document.querySelector(".notebook-code-gutter button").click()');
  await waitFor(() => evaluate('!!notebookEditorFixture.finishPython'), 'Fixture Python execution did not start');
  await waitKernel('starting');
  assert.ok(await hasIcon('loader'));
  assert.equal(await evaluate('getComputedStyle(' + control + '.querySelector(".notebook-kernel-indicator")).animationName'), 'none');
  await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] });
  assert.equal(await evaluate('getComputedStyle(' + control + '.querySelector(".notebook-kernel-indicator")).animationTimingFunction'), 'linear');
  await evaluate('notebookEditorFixture.setKernel("running", "summary-first")');
  await waitKernel('running');
  assert.ok(await hasIcon('loader'));
  await open();
  await waitFor(visible, 'Summary should be accessible while Python runs');
  await waitFor(() => evaluate('document.querySelector(".notebook-kernel-status")?.dataset.status === "running"'), 'Kernel did not reach busy state');
  assert.equal(await contains('before_execution'), false, 'Busy kernel should not display stale variable metadata after reopening');
  assert.equal((await calls()).length, beforeRun, 'Summary should not inspect a busy kernel');
  await evaluate('notebookEditorFixture.finishPython()');
  await waitFor(() => contains('after_execution'), 'Visible Summary did not refresh after completed execution');
  assert.equal((await facts())['Code cells with output'], '1');
  await press('Escape', 27);
  await close();

  await evaluate('notebookEditorFixture.holdNextSummary()');
  await open();
  await waitFor(() => evaluate('notebookEditorFixture.summaryPending()'), 'Could not hold a pending Summary request');
  await evaluate('notebookEditorFixture.setKernel("idle", "summary-second")');
  await waitFor(() => contains('new_generation'), 'Replaced kernel did not refresh Summary');
  await evaluate('notebookEditorFixture.releaseSummary()');
  await frames();
  assert.equal(await contains('obsolete_summary'), false, 'A late old-generation response replaced current variables');
  assert.ok(await contains('new_generation'));
  await press('Escape', 27);
  await close();

  // Switch notebooks with an in-flight request, then release it from the old notebook.
  await evaluate('notebookEditorFixture.holdNextSummary()');
  await open();
  await waitFor(() => evaluate('notebookEditorFixture.summaryPending()'), 'Could not hold old notebook Summary request');
  await evaluate('Array.from(document.querySelectorAll(\'[aria-label="Breadcrumb"] button, [aria-label="Breadcrumb"] a\')).find(node => node.textContent.trim() === "Notebooks").click()');
  await waitFor(() => evaluate('!!document.querySelector(\'.notebook-home-open[title="Other notebook"]\')'), 'Could not return to Notebook home');
  await close();
  await evaluate('document.querySelector(\'.notebook-home-open[title="Other notebook"]\').click()');
  await waitFor(triggerExists, 'Second notebook did not open');
  await evaluate('notebookEditorFixture.releaseSummary()');
  await open();
  await waitFor(visible, 'Second notebook Summary did not open');
  await waitFor(() => evaluate('document.querySelector(".notebook-kernel-status")?.dataset.status === "stopped"'), 'Second notebook did not report stopped kernel');
  assert.equal(await contains('obsolete_summary'), false);
  assert.equal(await contains('new_generation'), false);
  assert.ok((await calls()).every(call => call.args.notebookId === 'study'));
}

async function verifySqlCompletion({ evaluate, press, insertText, getText, frames, editor }) {
  const popup = '.cm-tooltip-autocomplete';
  const rowSelector = popup + ' [role="option"]';
  const optionLabels = () => evaluate('Array.from(document.querySelectorAll(' + JSON.stringify(rowSelector) + '), row => row.querySelector(".cm-completionLabel")?.textContent ?? row.textContent)');
  const hasOption = label => optionLabels().then(labels => labels.includes(label));
  const activeEditor = () => evaluate('document.activeElement === (' + editor + ')');
  const start = () => press(' ', 32, 2);
  const dismiss = () => press('Escape', 27);
  const selectCompletion = async () => {
    await pause(85);
    await press('ArrowDown', 40);
  };
  const replace = async text => {
    if (await evaluate('!!document.querySelector(' + JSON.stringify(popup) + ')')) await dismiss();
    await press('a', 65, 2);
    await insertText(text);
    await frames();
  };
  const open = async label => {
    await start();
    for (let i = 0; i < 130; i++) {
      if (await hasOption(label)) return;
      await pause(12);
    }
    throw Error('Expected SQL completion ' + label + ', received ' + JSON.stringify(await optionLabels()));
  };
  const countCalls = pattern => evaluate('notebookEditorFixture.calls.filter(call => ' + pattern + '.test(call.command)).length');

  assert.equal(await activeEditor(), true);
  await replace('SELECT * FROM ');
  await open('sales');
  assert.equal(await hasOption('Archived Sales'), true);
  assert.equal(await evaluate('document.querySelector(' + JSON.stringify(rowSelector + ' .code-completion-icon') + ')?.getAttribute("aria-hidden")'), 'true');
  await dismiss();
  assert.equal(await activeEditor(), true, 'Dismissing completion leaves the active SQL editor focused');

  await replace('SEL');
  await open('SELECT');
  await replace('SELECT ');
  await press('s', 83, 0, 's');
  await press('u', 85, 0, 'u');
  await waitFor(() => hasOption('SUM'), 'Typing did not offer DuckDB functions');
  await replace('SELECT CAST(customer_id AS DEC');
  await open('DECIMAL');

  await replace('SELECT * FROM sales AS s WHERE s.net_');
  await open('net_revenue');
  assert.equal(await evaluate(`document.querySelector('${rowSelector} .cm-completionDetail')?.textContent`), 'DECIMAL(12,2)');
  await selectCompletion();
  const selected = popup + ' [aria-selected="true"]';
  assert.equal(await evaluate('document.querySelector(' + JSON.stringify(selected) + ')?.querySelector(".cm-completionLabel")?.textContent'), 'net_revenue');
  for (const [mode, surface, chosen, foreground] of [
    ['light', '#f4f0e1', '#dbe4f2', '#201b30'],
    ['dark', '#203134', '#415b60', '#f9ebd3'],
  ]) {
    await evaluate(`(() => {
      const root = document.documentElement;
      root.style.colorScheme = ${JSON.stringify(mode)};
      root.style.setProperty('--color-surface-elevated', ${JSON.stringify(surface)});
      root.style.setProperty('--color-selected', ${JSON.stringify(chosen)});
      root.style.setProperty('--color-code-selection', ${JSON.stringify(chosen)});
      root.style.setProperty('--color-code-selection-text', ${JSON.stringify(foreground)});
    })()`);
    await frames();
    const readColor = (selector, property) => evaluate('getComputedStyle(document.querySelector(' + JSON.stringify(selector) + ')).' + property);
    const rgb = hex => 'rgb(' + [1, 3, 5].map(offset => parseInt(hex.slice(offset, offset + 2), 16)).join(', ') + ')';
    assert.equal(await readColor(popup, 'backgroundColor'), rgb(surface));
    assert.equal(await readColor(selected, 'backgroundColor'), rgb(chosen));
    assert.equal(await readColor(selected, 'color'), rgb(foreground));
    assert.equal(await activeEditor(), true);
    assert.equal(await evaluate('document.querySelector(' + JSON.stringify(selected) + ')?.querySelector(".cm-completionLabel")?.textContent'), 'net_revenue');
  }
  await press('Enter', 13);
  assert.equal(await getText(), 'SELECT * FROM sales AS s WHERE s.net_revenue');
  assert.equal(await activeEditor(), true);

  await replace('SELECT * FROM sales s WHERE s."order');
  await open('order "total"');
  await selectCompletion();
  await press('Enter', 13);
  assert.equal(await getText(), 'SELECT * FROM sales s WHERE s."order ""total"""');

  await replace('SELECT * FROM "Archived Sales" AS a WHERE a.');
  await open('snapshot_id');

  await replace('SELECT * FROM "Pending Sales" AS a WHERE a.');
  await start();
  await waitFor(() => evaluate('notebookEditorFixture.schemaPending()'), 'Unmaterialized table did not request its schema');
  await evaluate('document.querySelector("#change-catalog").click()');
  await open('current_pending_id');
  await evaluate('notebookEditorFixture.releaseSchema()');
  await frames();
  assert.equal(await hasOption('obsolete_pending_id'), false, 'Discard a schema reply older than its catalog');
  assert.equal(await hasOption('current_pending_id'), true);

  await replace('SELECT * FROM sales AS s WHERE s.');
  await open('gross_revenue');
  assert.equal(await hasOption('net_revenue'), false, 'A refreshed schema replaces old columns');
  const warmCalls = await countCalls('/^sql_completion_/');
  const timings = [];
  for (let attempt = 0; attempt < 7; attempt++) {
    await dismiss();
    const started = performance.now();
    await open('gross_revenue');
    timings.push(performance.now() - started);
  }
  timings.sort((a, b) => a - b);
  assert.equal(await countCalls('/^sql_completion_/'), warmCalls, 'Warm completion reuses local metadata');
  console.log('Warm SQL completion median ' + timings[3].toFixed(1) + ' ms, range ' + timings[0].toFixed(1) + '–' + timings.at(-1).toFixed(1) + ' ms over 7 samples.');

  await selectCompletion();
  await press('Tab', 9);
  assert.equal(await getText(), 'SELECT * FROM sales AS s WHERE s.  ', 'Tab continues to indent when a completion is selected');
  await replace('SELECT * FROM sales AS s WHERE s.gross_');
  await open('gross_revenue');
  await selectCompletion();
  const beforeSave = await getText();
  await press('Enter', 13, 2);
  await waitFor(() => evaluate('notebookEditorFixture.blocks[1].content === ' + JSON.stringify(beforeSave)), 'Ctrl+Enter did not save while completion was open');
  assert.equal(await activeEditor(), true);
  assert.equal(await getText(), beforeSave);
  assert.equal(await countCalls('/^run_notebook_sql$/'), 0, 'Completion cannot run SQL');
  const metadataCalls = await evaluate('notebookEditorFixture.calls.filter(call => /^sql_completion_/.test(call.command))');
  assert.ok(metadataCalls.length > 0);
  for (const { command, args } of metadataCalls) {
    assert.deepEqual(Object.keys(args).sort(), command === 'sql_completion_catalog_v1' ? ['projectId'] : ['projectId', 'schemaKey']);
  }

  await replace('SELECT * FROM sales AS s WHERE s.customer_id');
  await open('customer_id');
  await selectCompletion();
  await press('Enter', 13, 8);
  await waitFor(() => evaluate('!!notebookEditorFixture.finishSql'), 'Shift+Enter did not run while completion was open');
  await evaluate('notebookEditorFixture.finishSql()');
  await waitFor(() => evaluate('!document.querySelector(".notebook-block.editing")'), 'Shift+Enter did not advance');

  await evaluate('document.querySelector(".notebook-code-preview").click()');
  await frames();
  await start();
  await waitFor(() => evaluate('!!document.querySelector(".cm-tooltip-autocomplete")'), 'Static Python completion did not open');
  assert.equal(await evaluate('document.querySelector(".cm-tooltip-autocomplete").textContent.includes("gross_revenue")'), false, 'Python completion cannot reuse SQL catalog choices');
  await press('Escape', 27);
  assert.equal(await activeEditor(), true, 'Escape first dismisses Python completion');
  await press('Escape', 27);
  await waitFor(() => evaluate('!document.querySelector(".notebook-block.editing")'), 'Escape command mode did not resume');
}

async function verifyPythonCompletion({ evaluate, press, insertText, getText, frames, editor }) {
  const menu = 'document.querySelector(".cm-tooltip-autocomplete")';
  const start = () => press(' ', 32, 2);
  const expected = name => 'Array.from(' + menu + '?.querySelectorAll(".cm-completionLabel") ?? []).some(row => row.textContent === ' + JSON.stringify(name) + ')';
  const has = name => waitFor(() => evaluate(expected(name)), 'Missing Python completion ' + name);
  const countCalls = () => evaluate('notebookEditorFixture.calls.filter(call => call.command === "notebook_python_completion_v1").length');
  async function replace(text) {
    await evaluate('(' + editor + ').focus()');
    await press('a', 65, 2);
    await insertText(text);
    await frames();
  }
  async function selectOption() {
    await pause(85);
    await press('ArrowDown', 40);
    await waitFor(() => evaluate('!!' + menu + '?.querySelector("li[aria-selected=true]")'), 'No selected Python completion');
  }
  async function setRuntime(status, generation = null) {
    await evaluate('notebookEditorFixture.setKernel(' + JSON.stringify(status) + ',' + JSON.stringify(generation) + ')');
    await waitFor(() => evaluate('document.querySelector(".notebook-kernel-status")?.dataset.status === ' + JSON.stringify(status)), 'Python status did not update to ' + status);
  }

  await replace('pri');
  await has('print');
  const openAt = performance.now();
  await pause(3000);
  assert.ok(await evaluate('!!' + menu), 'Completion closed before five seconds of idle time');
  assert.notEqual(await evaluate('notebookEditorFixture.blocks[0].content'), 'pri', 'Autosave should wait for the completion menu');
  await selectOption();
  const selectedAt = performance.now();
  await pause(3000);
  assert.ok(await evaluate('!!' + menu), 'Selecting a suggestion should reset the idle timeout');
  await waitFor(() => evaluate('!' + menu), 'Completion did not close after five seconds of idle time');
  assert.ok(performance.now() - selectedAt >= 4700 && performance.now() - openAt > 5000,
    'Completion must remain visible for approximately five seconds after the last interaction');
  await waitFor(() => evaluate('notebookEditorFixture.blocks[0].content === "pri"'), 'Autosave did not resume after completion closed');
  await start();
  await has('print');
  await selectOption();
  await press('Enter', 13);
  assert.equal(await getText(), 'print');
  await replace('projected_sales = 1\nproj');
  await start();
  await has('projected_sales');
  await press('Escape', 27);
  assert.equal(await countCalls(), 0, 'A stopped kernel is never contacted for completion');

  await setRuntime('running', 'first');
  await replace('ret');
  await start();
  await has('return');
  await press('Escape', 27);
  await setRuntime('unavailable');
  await replace('enu');
  await start();
  await has('enumerate');
  await press('Escape', 27);
  assert.equal(await countCalls(), 0, 'Busy and unavailable kernels use static suggestions');

  await setRuntime('idle', 'first');
  for (const [draft, name, kind] of [
    ['run_f', 'run_forecast', 'variable'], ['math_m', 'math_module', 'module'], ['model.fi', 'fit', 'method'],
    ['model.sc', 'score', 'property'], ['sales["Gro', 'Gross sales', 'column'],
  ]) {
    await replace(draft);
    await start();
    await has(name);
    const text = await evaluate('Array.from(' + menu + '.querySelectorAll("li")).find(row => row.querySelector(".cm-completionLabel")?.textContent === ' + JSON.stringify(name) + ')?.textContent.toLowerCase()');
    assert.ok(text.includes(kind), name + ' should show its kind');
    assert.ok(await evaluate('!!' + menu + '.querySelector(".code-completion-icon")'));
    await press('Escape', 27);
  }
  await replace('model.fi');
  const samples = [];
  for (let i = 0; i < 5; i++) {
    const mark = performance.now();
    await start();
    await has('fit');
    samples.push(performance.now() - mark);
    await press('Escape', 27);
  }
  samples.sort((a, b) => a - b);
  console.log('Python completion menu median ' + samples[2].toFixed(1) + ' ms across 5 local fixture samples.');
  await start();
  await has('fit');
  await selectOption();
  const palette = [['#eef3fa', '#3e4667', '#ffffff'], ['#192e28', '#65517b', '#fff4df']];
  for (const [surface, bg, fg] of palette) {
    await evaluate(`(() => {
      const style = document.documentElement.style;
      for(const [name,value] of Object.entries(${JSON.stringify({'--color-surface-elevated':surface,'--color-code-selection':bg,'--color-code-selection-text':fg})})) style.setProperty(name,value);
    })()`);
    const colors = await evaluate(`(() => {
      const rgb = hex => 'rgb(' + [1,3,5].map(index=>parseInt(hex.slice(index,index+2),16)).join(', ') + ')';
      const menu = ${menu};
      const selected = getComputedStyle(menu.querySelector('li[aria-selected=true]'));
      return [getComputedStyle(menu).backgroundColor,selected.backgroundColor,selected.color, document.activeElement === (${editor})].join('|') ===
        [rgb('${surface}'),rgb('${bg}'),rgb('${fg}'),true].join('|');
    })()`);
    assert.equal(colors, true, 'Palette changes preserve Python selection and focus');
  }
  await press('Enter', 13);
  assert.equal(await getText(), 'model.fit');
  await press('Enter', 13, 2);
  await waitFor(() => evaluate('notebookEditorFixture.blocks[0].content === "model.fit"'), 'Ctrl+Enter did not save the Python draft');

  await replace('stale_');
  await start();
  await waitFor(() => evaluate('notebookEditorFixture.pythonPending()'), 'No delayed old-generation request');
  await evaluate('Array.from(document.querySelectorAll("button")).find(button=>button.ariaLabel==="Restart Python kernel").click()');
  await evaluate('notebookEditorFixture.releasePython()');
  await frames();
  assert.equal(await evaluate(expected('stale_generation')), false);
  await waitFor(() => evaluate('notebookEditorFixture.observedKernelGeneration() === "second"'), 'Restarted kernel generation was not polled');
  await frames();
  await replace('fresh_');
  await start();
  await has('fresh_generation');

  const calls = await evaluate('notebookEditorFixture.calls.filter(call => call.command === "notebook_python_completion_v1")');
  for (const { args } of calls) {
    assert.deepEqual(Object.keys(args).sort(), ['generation', 'mode', 'notebookId', 'prefix', 'projectId', 'python', 'target']);
    assert.equal(args.notebookId, 'study');
    assert.equal(args.projectId, 'editor-fixture');
  }
  assert.ok(calls.some(call => call.args.generation === 'second'));
  assert.equal(await evaluate('notebookEditorFixture.calls.some(call => call.command === "run_notebook_python")'), false);
  await press('Escape', 27);
  assert.equal(await evaluate('!!(' + editor + ')'), true);
  await press('Escape', 27);
  await waitFor(() => evaluate('!(' + editor + ')'), 'Escape did not return to Notebook command mode');
}

async function verifyLanguageHelp({ call, evaluate, press, insertText, frames, editor, selectCell }) {
  const signature = 'document.querySelector(".code-signature-help")';
  const symbol = 'document.querySelector(".cm-tooltip.code-symbol-help, .cm-tooltip-hover .code-symbol-help")';
  const completionDoc = 'document.querySelector(".cm-completionInfo .code-symbol-help")';
  const current = () => evaluate(signature + '?.querySelector("[aria-current=true]")?.textContent ?? ""');
  const signatureIncludes = text => waitFor(() => evaluate(signature + '?.textContent.includes(' + JSON.stringify(text) + ') ?? false'), 'Missing signature for ' + text);
  const currentMatches = pattern => waitFor(async () => pattern.test(await current()), 'Signature did not highlight ' + pattern);
  const explicitInspect = () => press('i', 73, 1);
  const explicitSignature = () => press(' ', 32, 10);
  const setRuntime = async (status, generation = null) => {
    await evaluate('notebookEditorFixture.setKernel(' + JSON.stringify(status) + ',' + JSON.stringify(generation) + ')');
    await waitFor(() => evaluate('document.querySelector(".notebook-kernel-status")?.dataset.status === ' + JSON.stringify(status)), 'Kernel status did not advance');
  };
  const replace = async text => {
    await evaluate('(' + editor + ').focus()');
    await press('a', 65, 2);
    await insertText(text);
    await frames();
  };

  await replace('round(');
  await signatureIncludes('round');
  await currentMatches(/number/i);
  await insertText('1.25, ');
  await currentMatches(/ndigits/i);
  await replace('round(abs(');
  await signatureIncludes('abs');
  await currentMatches(/\bx\b|number/i);
  await insertText('-1), ');
  await signatureIncludes('round');
  await currentMatches(/ndigits/i);
  await pause(200);
  await press('Escape', 27);
  const dismissed = await evaluate('({ signature: !!' + signature + ', editing: !!(' + editor + '), popup: !!document.querySelector(".cm-tooltip-autocomplete") })');
  assert.deepEqual(dismissed, { signature: false, editing: true, popup: false }, 'Escape should dismiss signature help and keep edit mode');
  await explicitSignature();
  await signatureIncludes('round');

  const rgb = hex => 'rgb(' + [1, 3, 5].map(offset => parseInt(hex.slice(offset, offset + 2), 16)).join(', ') + ')';
  const paletteKeys = ['--color-surface-elevated', '--color-text', '--color-text-secondary', '--color-code-selection', '--color-code-selection-text'];
  for (const palette of [
    ['#eef3fa', '#182548', '#32436a', '#354879', '#f3f5fd'],
    ['#192e28', '#e8fcf1', '#c5e5db', '#b9f0d8', '#183029'],
  ]) {
    const entries = paletteKeys.map((key, index) => [key, palette[index]]);
    await evaluate('(' + JSON.stringify(entries) + ').forEach(([key, value]) => document.documentElement.style.setProperty(key, value))');
    const colors = await evaluate(`(() => {
      const tooltip = ${signature};
      const parameter = tooltip.querySelector('[aria-current=true]');
      return [
        getComputedStyle(tooltip).backgroundColor,
        getComputedStyle(tooltip).color,
        getComputedStyle(parameter).backgroundColor,
        getComputedStyle(parameter).color,
      ];
    })()`);
    assert.deepEqual(colors, [palette[0], palette[1], palette[3], palette[4]].map(rgb));
    assert.equal(await evaluate('document.activeElement === (' + editor + ')'), true);
    await currentMatches(/ndigits/i);
  }
  await press('Escape', 27);
  await replace('rou');
  await press(' ', 32, 2);
  await waitFor(() => evaluate('!!document.querySelector(".cm-tooltip-autocomplete")'), 'Python completion menu did not open');
  await pause(85);
  await press('ArrowDown', 40);
  await waitFor(() => evaluate('!!' + completionDoc + '?.textContent.includes("round")'), 'Selected round completion did not show its documentation');
  await press('Escape', 27);
  await waitFor(() => evaluate('!document.querySelector(".cm-tooltip-autocomplete") && !!(' + editor + ')'), 'Escape did not dismiss completion documentation and menu');

  assert.equal(await evaluate('notebookEditorFixture.calls.some(call => call.command === "notebook_python_symbol_v1")'), false,
    'Static help must leave a stopped kernel alone');
  await setRuntime('idle', 'first');
  await replace('model.fit(features, weight=');
  await signatureIncludes('fit');
  await currentMatches(/weight/i);
  await replace('model.fit');
  const samples = [];
  for (let round = 0; round < 5; round += 1) {
    const start = performance.now();
    await evaluate(`document.activeElement?.className`).then(focus => assert.match(focus ?? '', /cm-content/, 'Editor lost focus before inspection ' + round));
    await explicitInspect();
    await waitFor(() => evaluate(symbol + '?.textContent.includes("Fit the fixture model") ?? false'), 'Explicit inspection did not show trusted symbol documentation').catch(async error => {
      const diagnostics = await evaluate(`({
        text: document.querySelector(".cm-content")?.innerText,
        focus: document.activeElement?.className,
        selection: [getSelection()?.anchorOffset, getSelection()?.focusOffset],
        tooltips: Array.from(document.querySelectorAll(".cm-tooltip"), node => node.textContent),
        requests: notebookEditorFixture.calls.filter(call => call.command === "notebook_python_symbol_v1"),
      })`);
      throw new Error(error.message + ' at sample ' + round + ' ' + JSON.stringify(diagnostics));
    });
    samples.push(performance.now() - start);
    await press('Escape', 27);
    await waitFor(() => evaluate('!' + symbol + ' && !!(' + editor + ')'), 'Escape did not dismiss inspection help');
  }
  samples.sort((a, b) => a - b);
  console.log('Python signature inspection median ' + samples[2].toFixed(1) + ' ms over five local browser samples.');

  const position = await evaluate(`(() => {
    const line = document.querySelector(".cm-content .cm-line");
    const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    let last;
    while (walker.nextNode()) last = walker.currentNode;
    const range = document.createRange();
    range.setStart(last, last.length - 2);
    range.setEnd(last, last.length - 1);
    const rect = range.getBoundingClientRect();
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  })()`);
  await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...position });
  await waitFor(() => evaluate(symbol + '?.textContent.includes("Fit the fixture model") ?? false'), 'Pointer inspection did not show the symbol documentation');
  await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 0, y: 0 });
  await waitFor(() => evaluate('!' + symbol), 'Pointer inspection stayed visible outside the editor');

  await replace('model.pending(');
  await waitFor(() => evaluate('notebookEditorFixture.symbolPending()'), 'The old-generation symbol request did not start');
  await evaluate('Array.from(document.querySelectorAll("button")).find(button => button.title === "Restart Python kernel" || button.getAttribute("aria-label") === "Restart Python kernel").click()');
  await waitFor(() => evaluate('notebookEditorFixture.observedKernelGeneration() === "second"'), 'Restart was not reflected in Notebook kernel status');
  await replace('round(');
  await signatureIncludes('round');
  await evaluate('notebookEditorFixture.releaseSymbol()');
  await frames();
  assert.equal(await evaluate('document.body.textContent.includes("Obsolete fixture documentation.")'), false);
  await signatureIncludes('round');
  await setRuntime('running', 'second');
  await replace('round(1.25, ');
  await signatureIncludes('round');
  await currentMatches(/ndigits/i);
  await press('Enter', 13, 2);
  await waitFor(() => evaluate('notebookEditorFixture.blocks[0].content.endsWith("round(1.25, ")'), 'Ctrl+Enter did not save while signature help was open');
  assert.equal(await evaluate('!!(' + editor + ')'), true);
  const requests = await evaluate('notebookEditorFixture.calls.filter(call => call.command === "notebook_python_symbol_v1")');
  assert.ok(requests.length > 0);
  for (const { args } of requests) {
    assert.deepEqual(Object.keys(args).sort(), ['generation', 'name', 'notebookId', 'projectId', 'python', 'target']);
    assert.equal(args.projectId, 'editor-fixture');
    assert.equal(args.notebookId, 'study');
  }
  assert.equal(await evaluate('notebookEditorFixture.calls.some(call => call.command === "run_notebook_python" || call.command === "run_notebook_sql")'), false);

  await selectCell(1);
  await replace('SELECT ROUND(COALESCE(');
  await waitFor(() => evaluate('(' + signature + '?.textContent ?? "").toLowerCase().includes("coalesce")'), 'Missing nested DuckDB signature');
  const firstParameter = await current();
  assert.ok(firstParameter.trim().length > 0, 'DuckDB active argument is missing');
  await insertText('value, 0), ');
  await waitFor(() => evaluate('(' + signature + '?.textContent ?? "").toLowerCase().includes("round")'), 'Outer DuckDB signature did not resume');
  await currentMatches(/precision|scale|digits/i);
  await press('Escape', 27);
  assert.ok(await evaluate('!!(' + editor + ')'));
  await press('Escape', 27);
  await waitFor(() => evaluate('!(' + editor + ')'), 'Escape did not return to Notebook command mode');
}


async function verifyDenseNotebook(evaluate) {
  const preview = index => 'document.querySelectorAll(".notebook-code-preview pre")[' + index + ']';
  const hasTokens = index => '!!' + preview(index) + '.querySelector(".code-syntax-keyword")';
  await waitFor(() => evaluate(hasTokens(0)), 'First visible dense preview did not highlight');
  assert.equal(await evaluate('document.querySelectorAll(".notebook-code-preview pre").length'), 200);
  assert.equal(await evaluate('notebookEditorFixture.blocks.every(block => block.content.length >= 2048)'), true);
  assert.equal(await evaluate(hasTokens(198)), false);
  const selected = await evaluate('(() => { const preview = ' + preview(198) + '; const range = document.createRange(); range.selectNodeContents(preview); const selection = getSelection(); selection.removeAllRanges(); selection.addRange(range); const result = { text: preview.textContent, selection: selection.toString(), selectable: getComputedStyle(preview).userSelect }; selection.removeAllRanges(); return result; })()');
  assert.notEqual(selected.selectable, 'none');
  assert.equal(selected.selection, selected.text);
  assert.equal(selected.text, await evaluate('notebookEditorFixture.blocks[198].content'));
  await evaluate('(() => { const range = document.createRange(); range.selectNodeContents(' + preview(0) + '); getSelection().addRange(range); })()');
  await evaluate('(' + preview(198) + ').scrollIntoView({ block: "start" })');
  await waitFor(() => evaluate(hasTokens(198)), 'Dense preview did not highlight after scrolling into view');
  assert.equal(await evaluate(hasTokens(0)), true, 'A selected preview must keep its token nodes');
  assert.equal(await evaluate('getSelection().toString()'), await evaluate('notebookEditorFixture.blocks[0].content'));
  await evaluate('getSelection().removeAllRanges()');
  await waitFor(() => evaluate('!' + hasTokens(0)), 'Dense preview retained offscreen token spans');
  assert.equal(await evaluate('(' + preview(0) + ').textContent'), await evaluate('notebookEditorFixture.blocks[0].content'));
  assert.equal(await evaluate('document.querySelectorAll(".cm-editor").length'), 0);
  console.log('Dense preview viewport, text selection, and token eviction checks passed.');
}

async function verifyEditor({ evaluate, press, insertText, selectEnd, getText, frames, editor }) {
  const pauseFor = (expression, message) => waitFor(() => evaluate(expression), message);
  const dispatchText = async (key, code) => press(key, code, 0, key);
  const palette = color => evaluate(String.raw`(() => {
    const root = document.documentElement;
    const overrides = ${JSON.stringify(color)};
    for (const [token, value] of Object.entries(overrides)) root.style.setProperty(token, value);
  })()`);
  assert.equal(await evaluate('document.querySelectorAll(".cm-editor").length'), 1);
  assert.equal(await evaluate('document.querySelectorAll(".notebook-code-preview").length'), 197);
  assert.match(await getText(), /^def sample/);
  assert.equal(await evaluate('document.activeElement === (' + editor + ')'), true);
  assert.equal(await evaluate('getComputedStyle(document.querySelector(".cm-content")).textDecorationLine'), 'none');
  const activeSyntax = '.notebook-block.editing .code-syntax-keyword';
  const previewSyntax = '.notebook-block:not(.editing) .notebook-code-preview .code-syntax-keyword';
  assert.equal(await evaluate('document.querySelector("' + activeSyntax + '").textContent'), 'def');
  assert.equal(await evaluate('document.querySelector("' + previewSyntax + '").textContent'), 'SELECT');
  assert.equal(await evaluate('getComputedStyle(document.querySelector("' + activeSyntax + '")).color === getComputedStyle(document.querySelector("' + previewSyntax + '")).color'), true);

  await selectEnd();
  await dispatchText('(', 57);
  await frames();
  assert.match(await getText(), /\(\)$/);
  assert.equal(await evaluate('document.querySelectorAll(".cm-matchingBracket").length'), 2);
  await press('z', 90, 2);
  await press('Enter', 13);
  await frames();
  assert.match(await getText(), /\n {2}$/);
  await press('Tab', 9);
  await frames();
  assert.match(await getText(), /\n {4}$/);
  await press('Tab', 9, 8);
  await frames();
  assert.match(await getText(), /\n {2}$/);

  await press('Home', 36, 2);
  await frames();
  assert.match(await evaluate('getSelection().anchorNode?.parentElement.closest(".cm-line")?.textContent'), /^def sample/);
  await evaluate('document.addEventListener("keydown", event => { window.lastFixtureKey = event; }, { once: true })');
  await press('{', 219, 10);
  await frames();
  assert.equal(await evaluate('!!document.querySelector(".cm-foldPlaceholder")'), true,
    JSON.stringify(await evaluate('({ key: window.lastFixtureKey?.key, code: window.lastFixtureKey?.keyCode, prevented: window.lastFixtureKey?.defaultPrevented, markers: document.querySelectorAll(".code-fold-chevron").length })')));
  await press('}', 221, 10);
  await pauseFor('!document.querySelector(".cm-foldPlaceholder")', 'Python keyboard unfold did not restore the block');

  await selectEnd();
  await pause(650);
  await press('x', 88, 0, 'x');
  await frames();
  await press('ArrowLeft', 37, 8);
  await evaluate('window.originalNotebookEditor = document.querySelector(".cm-editor"); window.savedEditorSelection = getSelection().toString()');
  assert.equal(await evaluate('window.savedEditorSelection'), 'x');
  for (const [token, keyword, surface] of [
    ['light', 'rgb(28, 55, 143)', 'rgb(246, 244, 230)'],
    ['custom', 'rgb(245, 195, 109)', 'rgb(24, 45, 48)'],
  ]) {
    await palette({
      '--color-code-keyword': keyword,
      '--color-code-editor-background': surface,
      '--color-text': token === 'light' ? '#242334' : '#fbf2e5',
      '--color-selected': token === 'light' ? '#d1d9ea' : '#525066',
      '--color-focus-ring': token === 'light' ? '#264bb3' : '#f2bfaa',
      '--color-code-cursor': token === 'light' ? '#172259' : '#f2bfaa',
      '--color-code-gutter': token === 'light' ? '#69728b' : '#b7a58c',
      '--color-surface-elevated': surface,
      '--color-code-selection': '#52647a',
      '--color-code-selection-text': '#fefefe',
      '--color-error': '#bc536a',
    });
    await frames();
    assert.deepEqual(await evaluate(
      '({ editor: document.querySelector(".cm-editor") === window.originalNotebookEditor, focus: document.activeElement === (' + editor + '), selection: getSelection().toString(), edit: getComputedStyle(document.querySelector("' + activeSyntax + '")).color, preview: getComputedStyle(document.querySelector("' + previewSyntax + '")).color, background: getComputedStyle(document.querySelector(".notebook-block.editing .notebook-code-frame")).backgroundColor, cursor: getComputedStyle(document.querySelector(".cm-content")).caretColor, gutter: getComputedStyle(document.querySelector(".cm-gutters")).color })'),
    { editor: true, focus: true, selection: 'x', edit: keyword, preview: keyword, background: surface,
      cursor: token === 'light' ? 'rgb(23, 34, 89)' : 'rgb(242, 191, 170)',
      gutter: token === 'light' ? 'rgb(105, 114, 139)' : 'rgb(183, 165, 140)' });
    assert.deepEqual(await evaluate(`(() => {
      const sample = document.createElement('div');
      sample.className = 'cm-tooltip cm-tooltip-autocomplete';
      sample.innerHTML = '<ul><li aria-selected="true"><span class="cm-lintRange-error">Test</span></li></ul>';
      document.querySelector('.cm-editor').append(sample);
      const menu = getComputedStyle(sample);
      const selected = getComputedStyle(sample.querySelector('li'));
      const diagnostic = getComputedStyle(sample.querySelector('span'));
      const selection = getComputedStyle(document.querySelector('.cm-content'), '::selection');
      const colors = [menu.backgroundColor, selected.backgroundColor, selected.color, diagnostic.textDecorationColor, selection.backgroundColor, selection.color];
      sample.remove();
      return colors;
    })()`), [surface, 'rgb(82, 100, 122)', 'rgb(254, 254, 254)', 'rgb(188, 83, 106)', 'rgb(82, 100, 122)', 'rgb(254, 254, 254)']);
  }
  await press('z', 90, 2);
  await frames();
  assert.doesNotMatch(await getText(), /x$/);

  await selectEnd();
  await insertText('# palette-check');
  await frames();
  assert.match(await getText(), /palette-check/);
  await evaluate('document.getElementById("switch-mode").click();');
  await frames();
  await evaluate('document.getElementById("switch-mode").click();');
  await frames();
  assert.equal(await evaluate('document.querySelector(".cm-editor") === window.originalNotebookEditor'), true);
  assert.match(await getText(), /palette-check/);
  await press('Enter', 13, 2);
  await pauseFor('notebookEditorFixture.blocks[0].content.includes("palette-check")', 'Ctrl+Enter did not save the active cell');
  assert.equal(await evaluate('document.querySelector(".notebook-block.editing").getAttribute("aria-label")'), 'Code cell 1');
  assert.equal(await evaluate('notebookEditorFixture.calls.some(item => item.command.startsWith("run_notebook"))'), false);

  await press('Escape', 27);
  await frames();
  assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), 'Code cell 1');
  await press('ArrowDown', 40);
  await frames();
  assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), 'Code cell 2');
  await press('Enter', 13);
  await frames();
  assert.match(await getText(), /^SELECT/);
  const firstPreview = '.notebook-block[aria-label="Code cell 1"] .notebook-code-preview';
  assert.match(await evaluate('document.querySelector(' + JSON.stringify(firstPreview) + ').textContent'), /palette-check/);
  assert.equal(await evaluate('document.querySelectorAll(".cm-editor").length'), 1);
  await press('Home', 36, 2);
  await press('{', 219, 10);
  await pauseFor('!!document.querySelector(".cm-foldPlaceholder")', 'SQL keyboard fold did not fold a multiline expression');
  await press('}', 221, 10);
  await pauseFor('!document.querySelector(".cm-foldPlaceholder")', 'SQL keyboard unfold did not restore the expression');
  const before = await getText();
  await selectEnd();
  await press('Enter', 13);
  await insertText('-- saved via toolbar shortcut');
  await frames();
  await press('s', 83, 2);
  await pauseFor('notebookEditorFixture.blocks[1].content.includes("saved via toolbar shortcut")', 'Ctrl+S did not save the SQL draft');
  assert.notEqual(await getText(), before);
  await press('Enter', 13, 8);
  await pauseFor('!!notebookEditorFixture.finishSql', 'Shift+Enter did not run SQL');
  await pauseFor('document.querySelector(".cm-content")?.getAttribute("aria-readonly") === "true"', 'Running SQL cell did not become read-only');
  assert.equal(await evaluate('document.querySelector(".cm-content").getAttribute("contenteditable")'), 'false');
  assert.equal(await evaluate('document.querySelector(".cm-content .code-syntax-keyword").textContent'), 'SELECT');
  await evaluate('notebookEditorFixture.finishSql()');
  await pauseFor('document.activeElement.getAttribute("aria-label") === "Text cell 3"', 'Shift+Enter did not navigate to the next cell');
  await press('Enter', 13);
  await frames();
  assert.equal(await evaluate('(' + editor + ').tagName'), 'TEXTAREA');
  await press('Escape', 27);
  await frames();
  assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), 'Text cell 3');

  await press('a', 65);
  await pauseFor('document.querySelectorAll(".notebook-block").length === 200', 'Command A did not insert a text cell');
  await pauseFor('document.activeElement.matches(".notebook-block.selected.editing textarea:not([readonly])")',
    'The inserted text cell did not finish loading into edit mode');
  await press('Escape', 27);
  await frames();
  await press('d', 68);
  await frames();
  assert.match(await evaluate('document.querySelector(".notebook-block.selected").textContent'), /Press D again to delete/);
  await press('d', 68);
  await pauseFor('document.querySelectorAll(".notebook-block").length === 199', 'Command D twice did not delete the inserted cell');
  await press('Escape', 27);
  await frames();
}

inspect().catch(error => {
  console.error(error);
  process.exitCode = 1;
}).finally(() => {
  socket?.close();
  chrome?.kill();
  vite?.kill();
});
