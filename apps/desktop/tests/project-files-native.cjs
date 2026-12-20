// Run on Windows after building the release executable. All project data is disposable.
const assert = require('node:assert/strict');
const { spawn, execFileSync } = require('node:child_process');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(read, label) {
  for (let attempt = 0; attempt < 300; attempt++) {
    const value = await read();
    if (value) return value;
    await sleep(50);
  }
  throw Error('Timed out waiting for ' + label);
}

async function main() {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-files-ui-'));
  const server = net.createServer();
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  const exe = path.resolve(__dirname, '../src-tauri/target/release/dataforge.exe');
  const app = spawn(exe, [], { windowsHide: true, env: {
    ...process.env,
    WEBVIEW2_USER_DATA_FOLDER: path.join(directory, 'webview'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=' + port,
  } });
  let socket;
  try {
    const endpoint = await until(async () => {
      try {
        const response = await fetch('http://127.0.0.1:' + port + '/json/list');
        return (await response.json()).find(target => target.type === 'page')?.webSocketDebuggerUrl;
      } catch { return null; }
    }, 'WebView2 debugger');
    socket = new WebSocket(endpoint);
    await new Promise((resolve, reject) => {
      socket.addEventListener('open', resolve, { once: true });
      socket.addEventListener('error', reject, { once: true });
    });
    const requests = new Map();
    let nextId = 0;
    socket.addEventListener('message', event => {
      const message = JSON.parse(event.data);
      if (!requests.has(message.id)) return;
      const { resolve, reject } = requests.get(message.id);
      requests.delete(message.id);
      if (message.error) reject(Error(message.error.message));
      else resolve(message.result);
    });
    const cdp = (method, params = {}) => new Promise((resolve, reject) => {
      const id = ++nextId;
      requests.set(id, { resolve, reject });
      socket.send(JSON.stringify({ id, method, params }));
    });
    const evaluate = async expression => {
      const result = await cdp('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
      return result.result.value;
    };
    const query = selector => 'document.querySelector(' + JSON.stringify(selector) + ')';
    const click = selector => evaluate(query(selector) + '.click()');
    const waitFor = selector => until(() => evaluate('!!' + query(selector)), selector);
    const waitForText = label => until(() => evaluate('document.body.innerText.includes(' + JSON.stringify(label) + ')'), label);
    const row = name => '[role="treeitem"][aria-label="' + name + '"]';
    const clickRow = async (name, button = 'left') => {
      const selector = row(name) + ' > [data-files-row]';
      await evaluate(query(selector) + '.scrollIntoView({ block: "nearest", behavior: "instant" })');
      const { x, y } = await until(() => evaluate('(() => { const row = ' + query(selector) + '; const bounds = row.getBoundingClientRect();' +
        'const x = bounds.x + bounds.width / 2, y = bounds.y + bounds.height / 2; return row.contains(document.elementFromPoint(x, y)) && {x,y}; })()'), 'pointer target for ' + name);
      await cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
      await cdp('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button, clickCount: 1 });
      await cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button, clickCount: 1 });
    };
    const button = name => 'button[aria-label="' + name + '"]';
    const textButton = text => evaluate('[...document.querySelectorAll("button")].find(button => button.getClientRects().length && button.textContent.trim() === ' + JSON.stringify(text) + ').click()');
    const menuItem = name => '[...document.querySelectorAll("[role=menuitem]")].find(item => item.getClientRects().length && item.textContent.trim() === ' + JSON.stringify(name) + ')';
    const menu = async name => {
      await until(() => evaluate('!!' + menuItem(name)), name);
      await evaluate(menuItem(name) + '.click()');
    };
    const key = async (name, modifiers = 0) => {
      const code = { ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, Home: 36, End: 35, Enter: 13, Escape: 27, F10: 121 }[name];
      await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: name, code: name, windowsVirtualKeyCode: code, modifiers });
      await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: name, code: name, windowsVirtualKeyCode: code, modifiers });
    };
    const resize = (width, height) => execFileSync('powershell.exe', ['-NoProfile', '-Command', [
      'Add-Type \'using System; using System.Runtime.InteropServices; public static class Native { [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr w, int x, int y, int width, int height, bool repaint); }\'',
      '$p=Get-Process -Id ' + app.pid,
      'if (![Native]::MoveWindow($p.MainWindowHandle, 12, 12, ' + width + ', ' + height + ', $true)) { exit 1 }',
    ].join('; ')], { windowsHide: true });

    await waitFor(button('Open project'));
    const setup = await evaluate('(async () => {' +
      'const api = window.__TAURI_INTERNALS__; const invoke = api.invoke.bind(api);' +
      'const location = ' + JSON.stringify(directory) + ';' +
      'const a = await invoke("create_project", { name: "Files A", location });' +
      'const b = await invoke("create_project", { name: "Files B", location });' +
      'window.filesTest = { path: a.project.path, calls: [], held: false };' +
      'const webview = window.chrome.webview;' +
      'const postNative = webview.postMessage.bind(webview);' +
      'webview.postMessage = message => {' +
      ' const ipc = JSON.parse(message);' +
      ' if (ipc.cmd === "plugin:dialog|open") { api.runCallback(ipc.callback, window.filesTest.path); return; }' +
      ' if (ipc.cmd === "files_list_v1") {' +
      '   const relativePath = ipc.payload.directory.relative_path; window.filesTest.calls.push(relativePath);' +
      '   if (relativePath[0] === "Deferred") {' +
      '     const original = api.callbacks.get(ipc.callback);' +
      '     api.callbacks.set(ipc.callback, result => { window.filesTest.release = () => original(result); window.filesTest.held = true; });' +
      '   }' +
      ' } postNative(message);' +
      '};' +
      'const fetchNative = window.fetch.bind(window);' +
      'const dialogUrl = api.convertFileSrc("plugin:dialog|open", "ipc");' +
      'const listUrl = api.convertFileSrc("files_list_v1", "ipc");' +
      'window.fetch = async (url, options) => {' +
      ' if (url === dialogUrl) return new Response(JSON.stringify(window.filesTest.path), { headers: { "Tauri-Response": "ok", "Content-Type": "application/json" } });' +
      ' const relativePath = url === listUrl ? JSON.parse(options.body).directory.relative_path : undefined;' +
      ' if (relativePath) window.filesTest.calls.push(relativePath);' +
      ' const response = await fetchNative(url, options);' +
      ' if (relativePath?.[0] === "Deferred") {' +
      '   await new Promise(resolve => { window.filesTest.release = resolve; window.filesTest.held = true; });' +
      ' } return response;' +
      '};' +
      'return [a.project.path, b.project.path]; })()');
    const [first, second] = setup;
    for (const name of ['Deep', 'Deferred', 'Empty', 'Large', 'Oversize', 'NestedProject', 'Paged']) fs.mkdirSync(path.join(first, name));
    for (let i = 0; i < 201; i++) fs.mkdirSync(path.join(first, 'Paged', 'Branch ' + String(i).padStart(3, '0')));
    const pagedBranch = path.join(first, 'Paged', 'Branch 200');
    fs.writeFileSync(path.join(pagedBranch, 'keep-selected.txt'), '');
    fs.writeFileSync(path.join(first, 'Deferred', 'old-response.txt'), '');
    fs.copyFileSync(path.join(second, 'project.sqlite'), path.join(first, 'NestedProject', 'project.sqlite'));
    fs.mkdirSync(path.join(first, 'OrdinaryMarker', 'OrdinaryChild'), { recursive: true });
    fs.writeFileSync(path.join(first, 'OrdinaryMarker', 'project.sqlite'), 'Ordinary file');
    fs.writeFileSync(path.join(first, 'OrdinaryMarker', 'OrdinaryChild', 'ordinary-child.txt'), '');
    const localCsv = path.join(first, 'OrdinaryMarker', 'OrdinaryChild', 'local-registry.csv');
    const externalCsv = path.join(directory, 'external-registry.csv');
    fs.writeFileSync(localCsv, 'local_measure,crop\n711,wheat\n');
    fs.writeFileSync(externalCsv, 'external_measure,crop\n832,barley\n');
    fs.writeFileSync(path.join(second, 'only-project-b.txt'), '');
    for (let i = 0; i < 205; i++) fs.writeFileSync(path.join(first, 'Large', 'file-' + String(i).padStart(3, '0') + '.csv'), '');
    for (let i = 0; i < 5001; i++) fs.writeFileSync(path.join(first, 'Oversize', String(i)), '');
    let deep = path.join(first, 'Deep');
    for (let i = 1; i <= 14; i++) {
      deep = path.join(deep, 'Level ' + i);
      fs.mkdirSync(deep);
    }
    const longName = 'résumé-' + 'long-file-name-'.repeat(12) + 'नोट.ipynb';
    fs.writeFileSync(path.join(deep, longName), '');
    fs.mkdirSync(path.join(first, 'Deep', 'Level 1', 'Sibling'));
    fs.writeFileSync(path.join(first, 'Deep', 'Level 1', 'Sibling', 'sibling.txt'), '');

    resize(1440, 850);
    const normalWidth = await until(async () => {
      const width = await evaluate('innerWidth');
      return width > 1100 && width;
    }, 'normal viewport');
    await click(button('Open project'));
    try {
      await waitFor(button('Switch project: Files A'));
    } catch (error) {
      throw Error(error.message + '\n' + await evaluate('document.body.innerText'));
    }
    assert.equal(await evaluate('!!' + query(button('Open Data Explorer'))), false, 'Data Explorer uses the tool picker');
    await click(button('Show inspector'));
    await textButton('Files');
    await waitFor(row('Deep'));
    assert.deepEqual(await evaluate('filesTest.calls'), [[]]);
    assert.equal(await evaluate('document.querySelector("[role=tree]").getAttribute("aria-label")'), 'Project files');
    assert.equal(await evaluate('!!document.querySelector(' + JSON.stringify(row('NestedProject, Open this project separately') + '[aria-disabled="true"]') + ')'), true);
    assert.equal(await evaluate('!!document.querySelector(' + JSON.stringify(row('project.sqlite')) + ')'), false);

    await evaluate('document.querySelector("[role=tree]").focus()');
    await key('Home');
    await key('ArrowRight');
    await waitFor(row('Level 1'));
    await key('ArrowRight');
    assert.equal(await evaluate('document.getElementById(document.querySelector("[role=tree]").getAttribute("aria-activedescendant")).getAttribute("aria-label")'), 'Level 1');
    await key('ArrowLeft');
    assert.equal(await evaluate('document.getElementById(document.querySelector("[role=tree]").getAttribute("aria-activedescendant")).getAttribute("aria-label")'), 'Deep');
    for (let i = 1; i <= 14; i++) {
      await waitFor(row('Level ' + i));
      await clickRow('Level ' + i);
    }
    await waitFor(row(longName));
    await key('ArrowRight');
    await key('Enter');
    assert.equal(await evaluate(query(row(longName)) + '.getAttribute("aria-selected")'), 'true');
    assert.equal(await evaluate('(() => { const name = ' + query(row(longName) + ' .project-files-name') + '; return name.scrollWidth > name.clientWidth; })()'), true);
    const selectedUsesTheme = await evaluate('(() => { const root = document.documentElement; ' +
      'const button = ' + query(row(longName) + ' > [data-files-row]') + '; button.style.transition = "none"; ' +
      'root.style.setProperty("--color-selected", "rgb(47, 58, 69)"); ' +
      'const color = getComputedStyle(button).backgroundColor; ' +
      'root.style.removeProperty("--color-selected"); button.style.transition = ""; return color; })()');
    assert.equal(selectedUsesTheme, 'rgb(47, 58, 69)');
    if (process.env.DATAFORGE_FILES_SCREENSHOT) {
      const capture = await cdp('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(process.env.DATAFORGE_FILES_SCREENSHOT.replace(/\.png$/, '-wide.png'), Buffer.from(capture.data, 'base64'));
    }

    await click(button('Open sidebar tool'));
    await menu('Data Explorer');
    await waitFor('[role="tab"][aria-label="Files"]');
    await click('[role="tab"][aria-label="Files"]');
    assert.equal(await evaluate(query(row(longName)) + '.getAttribute("aria-selected")'), 'true');
    for (const mode of ['Notebook', 'Dashboard', 'Chat']) {
      await evaluate('[...document.querySelectorAll(".mode-switch [role=tab]")].find(tab => tab.textContent.trim() === ' + JSON.stringify(mode) + ').click()');
      assert.equal(await evaluate(query(row(longName)) + '.getAttribute("aria-selected")'), 'true');
    }
    assert.equal(await evaluate('filesTest.calls.some(path => path.includes("Sibling"))'), false);
    await clickRow('Sibling');
    await waitFor(row('sibling.txt'));
    assert.equal(await evaluate(query(row('sibling.txt')) + '.getAttribute("aria-level")'), '4');
    assert.ok(await evaluate('!!' + query(row(longName))));
    await clickRow('Sibling');
    assert.equal(await evaluate('!!' + query(row('sibling.txt'))), false);
    await clickRow('OrdinaryMarker');
    await waitFor(row('OrdinaryChild'));
    await clickRow('OrdinaryChild');
    await waitFor(row('ordinary-child.txt'));
    await waitFor(row('local-registry.csv'));
    const toolTab = name => '[role="tab"][aria-label="' + name + '"]';
    const showTool = async name => {
      await waitFor(toolTab(name));
      await click(toolTab(name));
    };
    const registry = () => evaluate('window.__TAURI_INTERNALS__.invoke("list_datasets")');
    assert.deepEqual(await registry(), [], 'discovering a CSV in Files does not register it');
    await clickRow('local-registry.csv', 'right');
    await until(() => evaluate('!!' + menuItem('Register as source')), 'Files registration action');
    await evaluate(menuItem('Register as source') + '.focus()');
    await key('Enter');
    const firstRegistration = await until(async () => (await registry()).find(source => source.name === 'local-registry.csv'), 'registered project CSV');
    await waitFor(toolTab('Data Explorer') + '[aria-selected="true"]');
    await showTool('Files');
    await waitFor(row('local-registry.csv') + ' [data-files-registered]');
    await evaluate('document.querySelector("[role=tree]").focus()');
    await key('Home');
    for (let step = 0; step < 80; step++) {
      const active = await evaluate('document.getElementById(document.querySelector("[role=tree]").getAttribute("aria-activedescendant"))?.getAttribute("aria-label")');
      if (active === 'local-registry.csv') break;
      await key('ArrowDown');
    }
    assert.equal(await evaluate('document.getElementById(document.querySelector("[role=tree]").getAttribute("aria-activedescendant"))?.getAttribute("aria-label")'), 'local-registry.csv');
    await key('F10', 8);
    await until(() => evaluate('!!' + menuItem('View registered source')), 'registered Files action');
    assert.equal(await evaluate('!!' + menuItem('Register as source')), false, 'registered row offers access without re-registration');
    await menu('View registered source');
    await showTool('Data Explorer');
    await waitFor(button('local-registry.csv'));
    const origin = name => evaluate(query(button(name)) + '.closest("[data-slot=item]").textContent');
    assert.match(await origin('local-registry.csv'), /Project-local/);
    await evaluate(query(button('local-registry.csv')) + '.focus()');
    await key('Enter');
    await waitForText('local_measure');
    await textButton('Open preview');
    await waitForText('wheat');

    await evaluate('filesTest.path = ' + JSON.stringify(externalCsv));
    await click(button('Add CSV source'));
    await until(async () => (await registry()).find(source => source.name === 'external-registry.csv'), 'external CSV registration');
    await waitFor(button('external-registry.csv'));
    assert.match(await origin('external-registry.csv'), /External/);
    await evaluate('filesTest.path = ' + JSON.stringify(localCsv));
    await waitFor(button('Add CSV source') + ':enabled');
    await click(button('Add CSV source'));
    const duplicateNotice = /already registered/i;
    await until(() => evaluate(duplicateNotice + '.test(document.body.innerText)'), 'duplicate registration feedback');
    assert.equal(await evaluate(duplicateNotice + '.test(document.querySelector(".error-banner")?.innerText ?? "")'), false, 'source errors stay in Data Explorer');
    assert.equal(await evaluate('(() => { const label = document.querySelector(".notebook-tool-tabs [data-active] span"); return label.scrollWidth <= label.clientWidth; })()'), true, 'the active label fits with two tabs');
    const registeredSources = await registry();
    assert.equal(registeredSources.length, 2);
    assert.equal(registeredSources.find(source => source.name === 'local-registry.csv').id, firstRegistration.id);
    assert.equal(registeredSources.find(source => source.name === 'local-registry.csv').fingerprint, firstRegistration.fingerprint);
    if (process.env.DATAFORGE_FILES_SCREENSHOT) {
      const capture = await cdp('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(process.env.DATAFORGE_FILES_SCREENSHOT.replace(/\.png$/, '-explorer.png'), Buffer.from(capture.data, 'base64'));
    }

    const search = 'input[aria-label="Search sources"]';
    await waitFor(search);
    await evaluate(query(search) + '.focus()');
    await cdp('Input.insertText', { text: 'external-registry' });
    await until(() => evaluate('!' + query(button('local-registry.csv'))), 'source search filters project-local CSV');
    await evaluate(query(button('external-registry.csv')) + '.focus()');
    await key('Enter');
    await waitForText('external_measure');
    fs.renameSync(externalCsv, externalCsv + '.moved');
    await waitFor(button('Refresh source status') + ':enabled');
    await click(button('Refresh source status'));
    await until(async () => (await origin('external-registry.csv')).includes('Missing'), 'missing source status');
    for (const tool of ['Audit', 'Plan']) {
      await click(button('Open sidebar tool'));
      await menu(tool);
      await waitFor(toolTab(tool));
    }
    await showTool('Data Explorer');
    assert.equal(await evaluate('(() => { const bar = document.querySelector(".notebook-tool-bar"); return bar.scrollWidth <= bar.clientWidth; })()'), true, 'four tabs retain room for the picker and close control');
    await showTool('Files');
    await click(button('Collapse all folders'));
    assert.equal(await evaluate('!!' + query(row(longName))), false);
    await clickRow('Empty');
    await waitForText('This folder is empty.');
    await clickRow('Paged');
    await waitFor(row('Branch 199'));
    await textButton('Load more');
    await waitFor(row('Branch 200'));
    await clickRow('Branch 200');
    await waitFor(row('keep-selected.txt'));
    await clickRow('keep-selected.txt');
    await clickRow('Paged');
    assert.equal(await evaluate('!!' + query(row('keep-selected.txt'))), false);
    await clickRow('Paged');
    await waitFor(row('keep-selected.txt'));
    const selectionAfterReopen = await evaluate(query(row('keep-selected.txt')) + '.getAttribute("aria-selected")');
    fs.writeFileSync(path.join(pagedBranch, 'updated-nested.txt'), '');
    const callsBeforeRefresh = await evaluate('filesTest.calls.length');
    await click(button('Refresh files'));
    await waitFor(row('updated-nested.txt'));
    assert.equal(selectionAfterReopen, 'true', 'collapse and reopen preserve descendant selection');
    assert.equal(await evaluate(query(row('keep-selected.txt')) + '.getAttribute("aria-selected")'), 'true');
    const refreshPaths = await evaluate('filesTest.calls.slice(' + callsBeforeRefresh + ')');
    assert.equal(refreshPaths.filter(path => path.length === 1 && path[0] === 'Paged').length, 2);
    assert.ok(refreshPaths.some(path => path.join('/') === 'Paged/Branch 200'));
    assert.ok(!refreshPaths.some(path => path[0] === 'Deep' || path[0] === 'Large'));
    await clickRow('Paged');
    await clickRow('Large');
    await waitFor(row('file-199.csv'));
    assert.equal(await evaluate('!!' + query(row('file-200.csv'))), false);
    await textButton('Load more');
    await waitFor(row('file-204.csv'));
    assert.equal(await evaluate('(() => { const view = document.querySelector(".project-files [data-slot=scroll-area-viewport]"); return view.scrollHeight > view.clientHeight; })()'), true);
    await clickRow('Oversize');
    await waitForText('5,000-entry limit');
    await clickRow('Deferred');
    await until(() => evaluate('filesTest.held'), 'pending response');
    await evaluate('filesTest.path = ' + JSON.stringify(second));
    await click(button('Open project'));
    await waitFor(button('Switch project: Files B'));
    await waitFor(row('only-project-b.txt'));
    assert.deepEqual(await registry(), [], 'registrations are scoped to the original project');
    await evaluate('filesTest.release()');
    await sleep(100);
    assert.equal(await evaluate('!!' + query(row('old-response.txt'))), false);
    await clickRow('only-project-b.txt');
    fs.writeFileSync(path.join(second, 'refresh-found.txt'), '');
    await click(button('Refresh files'));
    await waitFor(row('refresh-found.txt'));
    assert.equal(await evaluate(query(row('only-project-b.txt')) + '.getAttribute("aria-selected")'), 'true');
    if (process.env.DATAFORGE_FILES_AFFECTED_PROJECT) {
      const affected = path.resolve(process.env.DATAFORGE_FILES_AFFECTED_PROJECT);
      const nested = path.join(affected, 'datasets');
      const openFixture = async folder => {
        await evaluate('filesTest.path = ' + JSON.stringify(folder));
        await click(button('Open project'));
      };
      await openFixture(affected);
      await waitFor(row('datasets, Open this project separately') + '[aria-disabled="true"]');
      await clickRow('datasets, Open this project separately');
      assert.equal(await evaluate('filesTest.calls.some(path => path[0] === "datasets")'), false);
      await openFixture(nested);
      const expectedFiles = fs.readdirSync(nested).filter(name => /\.csv$/i.test(name)).length;
      assert.ok(expectedFiles > 0);
      await until(() => evaluate('[...document.querySelectorAll("[role=treeitem][aria-level=\\"1\\"]")].filter(row => /\\.csv$/i.test(row.getAttribute("aria-label"))).length === ' + expectedFiles), 'affected CSV entries');
      assert.equal(await evaluate('!!' + query(row('project.sqlite'))), false);

      // The original nested root has no deeper folders. Exercise recursion on a disposable copy of its metadata.
      const copied = path.join(directory, 'Affected project copy');
      const deepFixture = path.join(copied, 'Verify A', 'Verify B', 'Verify C', 'Verify D');
      fs.mkdirSync(deepFixture, { recursive: true });
      fs.copyFileSync(path.join(nested, 'project.sqlite'), path.join(copied, 'project.sqlite'));
      fs.writeFileSync(path.join(deepFixture, 'deep-verification.txt'), '');
      await openFixture(copied);
      for (const name of ['Verify A', 'Verify B', 'Verify C', 'Verify D']) {
        await waitFor(row(name));
        await clickRow(name);
      }
      await waitFor(row('deep-verification.txt'));
      await openFixture(second);
      await waitFor(row('only-project-b.txt'));
      console.log('Affected project stayed isolated in its parent and listed', expectedFiles, 'CSV files when opened directly. Four-level navigation passed on its disposable copy.');
    }
    await click(button('Close active sidebar tab'));
    await until(() => evaluate('!' + query('[role=tab][aria-label="Files"]')), 'Files tab closure');

    resize(970, 680);
    const narrowWidth = await until(async () => {
      const width = await evaluate('innerWidth');
      return width < 1101 && width;
    }, 'narrow viewport');
    await click(button('Open sidebar tool'));
    await menu('Files');
    await waitFor('[role="dialog"] ' + row('only-project-b.txt'));
    assert.equal(await evaluate('!!document.querySelector("aside[aria-label=\\"Context inspector\\"]")'), false);
    if (process.env.DATAFORGE_FILES_SCREENSHOT) {
      const capture = await cdp('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(process.env.DATAFORGE_FILES_SCREENSHOT, Buffer.from(capture.data, 'base64'));
    }
    try {
      await until(() => evaluate('document.querySelector("[role=dialog]").contains(document.activeElement)'), 'dialog focus');
    } catch (error) {
      throw Error(error.message + ': ' + await evaluate('document.activeElement.outerHTML.slice(0, 500)'));
    }
    await key('Escape');
    await until(() => evaluate('!document.querySelector("[role=dialog]")'), 'Files dialog dismissal');
    await until(() => evaluate('document.activeElement.getAttribute("aria-label") === "Open sidebar tool"'), 'tool picker focus restoration');
    await click(button('Open sidebar tool'));
    await menu('Data Explorer');
    await waitFor('[role="dialog"] ' + button('Add CSV source'));
    assert.equal(await evaluate('!!' + query('[role="dialog"] ' + button('local-registry.csv'))), false, 'narrow explorer has no stale project data');
    if (process.env.DATAFORGE_FILES_SCREENSHOT) {
      const capture = await cdp('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(process.env.DATAFORGE_FILES_SCREENSHOT.replace(/\.png$/, '-explorer-narrow.png'), Buffer.from(capture.data, 'base64'));
    }
    await evaluate(query('[role="dialog"] ' + search) + '.focus()');
    await key('Escape');
    await until(() => evaluate('!document.querySelector("[role=dialog]")'), 'Data Explorer dialog dismissal');
    console.log('Packaged Windows viewport widths:', normalWidth, narrowWidth, await evaluate('navigator.userAgent'));
    console.log('Project Files native checks passed.');
  } finally {
    socket?.close();
    app.kill();
    await sleep(300);
    try { fs.rmSync(directory, { recursive: true, force: true, maxRetries: 4, retryDelay: 200 }); } catch { /* WebView2 may still be leaving its isolated profile. */ }
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
