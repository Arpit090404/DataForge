const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

let vite;
async function ensureFixtureServer() {
  const url = 'http://127.0.0.1:1420/tests/conversation-provider-preview.html';
  try { if ((await fetch(url)).ok) return; } catch { /* Start the local fixture server. */ }
  vite = spawn(process.execPath, [path.join(path.dirname(require.resolve('vite/package.json')), 'bin/vite.js'), '--host', '127.0.0.1',
    '--port', '1420', '--strictPort', '--configLoader', 'runner'],
  { cwd: path.resolve(__dirname, '..'), stdio: 'ignore', windowsHide: true });
  for (let attempt = 0; attempt < 150; attempt++) {
    if (vite.exitCode !== null) break;
    try { if ((await fetch(url)).ok) return; } catch { /* Wait for Vite. */ }
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  throw Error('The local Chat fixture server did not become ready on 127.0.0.1:1420');
}

const chromePath = process.env.PROGRAMFILES + '/Google/Chrome/Application/chrome.exe';
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-chat-'));
const chrome = spawn(chromePath, [
  '--headless=new', '--no-sandbox', '--disable-gpu', '--disable-gpu-sandbox', '--disable-software-rasterizer',
  '--disable-features=Vulkan', '--no-first-run', '--disable-extensions',
  '--window-size=1440,900', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank',
], { stdio: 'ignore', windowsHide: true });
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

async function inspect() {
  await ensureFixtureServer();
  let port;
  for (let attempt = 0; attempt < 80; attempt++) {
    const activePort = path.join(profile, 'DevToolsActivePort');
    if (fs.existsSync(activePort)) {
      port = Number(fs.readFileSync(activePort, 'utf8').split('\n')[0]);
      break;
    }
    await pause(100);
  }
  if (!port) throw Error('Headless Chrome did not start');

  const tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  if (!tabs[0]?.webSocketDebuggerUrl) throw Error('Headless Chrome returned no debuggable tab');
  const socket = new WebSocket(tabs[0].webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, { once: true });
    socket.addEventListener('error', reject, { once: true });
    socket.addEventListener('close', () => reject(Error('DevTools socket closed before opening')), { once: true });
  });
  let id = 0;
  const pending = new Map();
  const browserErrors = [];
  socket.addEventListener('message', event => {
    const response = JSON.parse(event.data);
    if (response.method === 'Runtime.exceptionThrown') {
      const details = response.params.exceptionDetails;
      browserErrors.push(details.exception?.description ?? details.text);
    }
    if (response.method === 'Log.entryAdded' && response.params.entry.level === 'error') browserErrors.push(response.params.entry.text);
    const resolve = pending.get(response.id);
    if (resolve) {
      pending.delete(response.id);
      resolve(response);
    }
  });
  const call = (method, params = {}) => new Promise((resolve, reject) => {
    const requestId = ++id;
    const timeout = setTimeout(() => { pending.delete(requestId); reject(Error(`DevTools ${method} timed out`)); }, 5000);
    pending.set(requestId, response => { clearTimeout(timeout); resolve(response); });
    socket.send(JSON.stringify({ id: requestId, method, params }));
  });
  await call('Page.enable');
  await call('Runtime.enable');
  await call('Log.enable');

  for (const mode of (process.env.CHAT_FIXTURE_MODE ? process.env.CHAT_FIXTURE_MODE.split(',') : ['send-responsive', 'analysis-handoff', 'analysis-handoff&scope-chat', 'analysis-handoff&handoff-unavailable', 'chat-naming', 'scope-chat&preauthorize', 'lifecycle&investigate&trace', 'lifecycle&analyze&trace&no-summary', 'lifecycle&trace&failed', 'lifecycle&trace&cancel', 'lifecycle', 'lifecycle&analyze', 'lifecycle&investigate', 'lifecycle&cancel', 'lifecycle&analyze&cancel', 'lifecycle&investigate&cancel', 'lifecycle&failed', 'lifecycle&investigate&failed', 'lifecycle&preflight-failed', 'lifecycle&reduced-motion', 'lifecycle&regenerate', 'lifecycle&analyze&regenerate', 'lifecycle&investigate&regenerate', 'plan-tool&sidebar-lifecycle', 'mentions', 'mentions&mentions-removed', 'scope-chat', 'scope-chat&scope-change', 'scope-chat&scope-expired', 'scope-chat&scope-admission', 'scope-chat&scope-race', 'scope-chat&scope-review-race', 'scope-plan&plan-tool', 'empty', 'analyze', 'bigmart', 'analyze-invalid', 'citations', 'attachment-wrap', 'attachments&actions-menu', 'attachments&tile', 'attachments', 'persistent-context', 'persistent-context&persistent-changed', 'persistent-race', 'sent-attachment', 'blocked', 'disclosure', 'replace', 'cancel', 'failed', 'preflight', 'long', 'proposals', 'proposal-run', 'proposal-cancel', 'proposal-fail', 'proposal-reopen', 'proposal-recover-approval', 'proposal-stale', 'result-delivery', 'result-historical', 'result-partial', 'chart-result', 'chart-time', 'message-actions', 'plan', 'plan-step', 'plan-step&cancel-run', 'plan-step&failed-run', 'plan-continuous', 'plan-progress', 'plan-tool&plan-progress', 'synthesis', 'synthesis&incomplete', 'synthesis&insufficient', 'synthesis&exhausted', 'plan-create', 'plan-create&create-failed', 'plan-create&create-uncertain', 'plan-timeline', 'plan-history', 'plan-disclosure', 'plan-switch', 'plan-tool', 'plan-error-recovery', 'model-selection'])) {
    const markdown = mode.startsWith('native-agent&markdown');
    const narrow = mode.startsWith('persistent-') || mode.startsWith('scope-chat') || mode.startsWith('mentions') || mode.startsWith('lifecycle') || mode === 'model-selection' || mode === 'chat-naming' || mode.startsWith('analysis-handoff') || mode.includes('&narrow') || mode === 'native-agent&markdown';
    if (mode === 'provider-settings&narrow') await call('Emulation.setDeviceMetricsOverride', { width: 760, height: 520, deviceScaleFactor: 1, mobile: false });
    else if (narrow) await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    else if (markdown || mode.includes('&native-charts')) await call('Emulation.clearDeviceMetricsOverride');
    await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: mode.includes('reduced-motion') ? 'reduce' : 'no-preference' }] });
    const fixture = mode.startsWith('codex-usage') ? 'codex-usage' : 'conversation-provider';
    const url = `http://127.0.0.1:1420/tests/${fixture}-preview.html?${mode}&verify${process.env.CHAT_INSPECT_INITIAL ? '&inspect-initial' : ''}${process.env.CHAT_INSPECT_EDITOR ? '&inspect-editor' : ''}`;
    browserErrors.length = 0;
    await call('Page.navigate', { url });
    let result;
    for (let attempt = 0; attempt < 150; attempt++) {
      await pause(100);
      const response = await call('Runtime.evaluate', {
        expression: '({status:document.documentElement.dataset.verification, failure:document.documentElement.dataset.failure})',
        returnByValue: true,
      });
      result = response.result?.result?.value;
      if (result?.status) break;
    }
    if (result?.status !== 'passed') {
      const detail = await call('Runtime.evaluate', { expression: 'document.body.innerText.slice(0, 1800)', returnByValue: true });
      throw Error(`${mode}: ${result?.failure ?? 'timed out'}\n${detail.result?.result?.value ?? ''}\n${browserErrors.slice(-5).join('\n')}`);
    }
    process.stdout.write(`${mode}: passed\n`);
    if (mode.startsWith('provider-settings') || mode.startsWith('codex-usage')) {
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), `dataforge-${mode.replace('&', '-')}.png`);
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
    }
    if (mode.includes('&native-charts')) {
      await pause(250);
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), `dataforge-native-charts-${narrow ? 'narrow' : 'normal'}.png`);
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
      process.stdout.write(`Native chart screenshot: ${imagePath}\n`);
    }
    if (markdown) {
      await pause(350);
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), narrow ? 'dataforge-chat-markdown.png' : 'dataforge-chat-markdown-wide.png');
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
      process.stdout.write(`Markdown screenshot: ${imagePath}\n`);
    }
    if (mode.includes('&timing')) {
      const timing = await call('Runtime.evaluate', { expression: 'document.documentElement.dataset.sendTiming', returnByValue: true });
      const samples = JSON.parse(timing.result.result.value);
      for (const metric of ['domMs', 'twoFrameMs']) {
        const values = samples.map(sample => sample[metric]).sort((a, b) => a - b);
        const middle = Math.floor(values.length / 2);
        const median = (values[middle] + values[Math.ceil(values.length / 2) - 1]) / 2;
        process.stdout.write(`${metric}: ${values.length} samples, ${median.toFixed(1)} ms median (${values[0].toFixed(1)}–${values.at(-1).toFixed(1)} ms)\n`);
      }
    }
    if (mode === 'lifecycle&investigate' || mode === 'plan-tool&sidebar-lifecycle') {
      await pause(350);
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), mode === 'lifecycle&investigate' ? 'dataforge-investigate-lifecycle.png' : 'dataforge-plan-activity.png');
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
    }
    if (mode === 'mentions' || mode === 'mentions&mentions-menu') {
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), mode === 'mentions' ? 'dataforge-chat-mentions.png' : 'dataforge-chat-mention-menu.png');
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
      process.stdout.write(`Mentions screenshot: ${imagePath}\n`);
      if (mode === 'mentions&mentions-menu') {
        async function press(key, windowsVirtualKeyCode) {
          for (const type of ['keyDown', 'keyUp']) await call('Input.dispatchKeyEvent', { type, key, code: key, windowsVirtualKeyCode });
        }
        for (const [key, code, expected] of [['ArrowDown', 40, 1], ['ArrowUp', 38, 0]]) {
          await press(key, code);
          const active = await call('Runtime.evaluate', { expression: 'document.activeElement?.getAttribute("aria-activedescendant")', returnByValue: true });
          if (active.result?.result?.value !== `chat-mention-option-${expected}`) throw Error(`${key} did not move the selected mention`);
        }
        await press('Backspace', 8);
        const result = await call('Runtime.evaluate', { expression: `(() => {
          const editor = document.querySelector('textarea[aria-label="Message"]');
          return document.activeElement === editor && editor.value === 'Compare ' && !document.querySelector('.chat-mention-menu');
        })()`, returnByValue: true });
        if (!result.result?.result?.value) throw Error('Backspace did not remove @ and close the menu while retaining composer focus');
      }
    }
    if (mode === 'mentions&caret' || mode === 'mentions') {
      if (mode === 'mentions') {
        // Run the caret check on its own draft to avoid changing the send fixture above.
        await call('Page.navigate', { url: url.replace('?mentions&verify', '?mentions&caret&verify') });
        for (let attempt = 0; attempt < 150; attempt++) {
          await pause(100);
          const loaded = await call('Runtime.evaluate', {
            expression: 'new URLSearchParams(location.search).has("caret") && document.documentElement.dataset.verification === "passed"',
            returnByValue: true,
          });
          if (loaded.result?.result?.value) break;
          if (attempt === 149) throw Error('Caret fixture did not restore two mentions');
        }
      }
      const { verifyChatCaret } = require('./chat-caret-assertions.cjs');
      await verifyChatCaret(async (method, parameters) => {
        const response = await call(method, parameters);
        if (response.error) throw Error(response.error.message);
        return response.result;
      });
      await call('Emulation.setDeviceMetricsOverride', { width: 900, height: 600, deviceScaleFactor: 1, mobile: false });
    }
    if (mode === 'persistent-context&sources-menu') {
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(path.join(os.tmpdir(), 'dataforge-chat-sources-menu.png'), Buffer.from(capture.result.data, 'base64'));
      await call('Runtime.evaluate', { expression: 'document.querySelector(".chat-sources-search input").focus()' });
      let reachedNotebook = false;
      for (let attempt = 0; attempt < 4 && !reachedNotebook; attempt++) {
        for (const type of ['keyDown', 'keyUp']) await call('Input.dispatchKeyEvent', { type, key: 'ArrowDown', code: 'ArrowDown', windowsVirtualKeyCode: 40 });
        const active = await call('Runtime.evaluate', { expression: 'document.getElementById(document.activeElement.getAttribute("aria-activedescendant"))?.textContent', returnByValue: true });
        reachedNotebook = active.result?.result?.value === 'Forecast cell';
      }
      if (!reachedNotebook) throw Error('ArrowDown could not navigate between source groups');
    }
    if (narrow) await call('Emulation.clearDeviceMetricsOverride');
    if (mode === 'synthesis' || mode === 'synthesis&incomplete' || mode === 'plan-tool' || mode === 'plan-tool&plan-progress' || mode === 'bigmart' || mode === 'proposal-run' || mode === 'proposal-fail' || mode === 'proposal-reopen' || mode === 'result-delivery' || mode === 'chart-result' || mode === 'chart-time' || mode === 'message-actions' || mode === 'plan' || mode === 'plan-step' || mode.startsWith('plan-step&inspect-') || mode === 'plan-progress') {
      if (mode === 'plan') {
        await call('Runtime.evaluate', { expression: '(() => { const viewport = document.querySelector(".chat-transcript"); viewport.dispatchEvent(new WheelEvent("wheel", { bubbles: true })); viewport.scrollTop = 0; })()' });
        await pause(300);
      }
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), `dataforge-${mode}.png`);
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
      process.stdout.write(`${mode} screenshot: ${imagePath}\n`);
    }
    if (mode === 'citations') {
      const capture = await call('Page.captureScreenshot', { format: 'png' });
      const imagePath = path.join(os.tmpdir(), 'dataforge-chat-citations.png');
      fs.writeFileSync(imagePath, Buffer.from(capture.result.data, 'base64'));
      process.stdout.write(`Citation screenshot: ${imagePath}\n`);
    }
    if (mode === 'attachments&tile' || mode === 'attachments&actions-menu') {
      const image = await call('Page.captureScreenshot', { format: 'png' });
      const screenshot = path.join(os.tmpdir(), mode === 'attachments&tile' ? 'dataforge-chat-attachment.png' : 'dataforge-chat-actions-menu.png');
      fs.writeFileSync(screenshot, Buffer.from(image.result.data, 'base64'));
      process.stdout.write(`Attachment screenshot: ${screenshot}\n`);
    }
  }
  await call('Page.navigate', { url: 'http://127.0.0.1:1420/tests/audit-advisory-preview.html?sidebar' });
  let auditHistory;
  for (let attempt = 0; attempt < 100; attempt++) {
    await pause(100);
    const response = await call('Runtime.evaluate', {
      expression: `(() => {
        const trigger = document.querySelector('button[aria-label="Audit history"]');
        if (!trigger) return null;
        if (!document.querySelector('input[aria-label="Search audit history"]')) trigger.click();
        const search = document.querySelector('input[aria-label="Search audit history"]');
        if (!search) return null;
        const group = search.closest('.search-input-group');
        const sidebar = document.createElement('div');
        sidebar.className = 'input-group search-input-group';
        sidebar.innerHTML = '<input class="input-group-input" aria-label="Synthetic sidebar search">';
        document.body.append(sidebar);
        const sidebarBefore = getComputedStyle(sidebar).backgroundColor;
        const sidebarInput = sidebar.querySelector('input');
        sidebarInput.focus();
        const sidebarAfter = getComputedStyle(sidebar).backgroundColor;
        const sidebarField = getComputedStyle(sidebarInput).backgroundColor;
        sidebar.remove();
        const before = getComputedStyle(group).backgroundColor;
        search.focus();
        const after = getComputedStyle(group).backgroundColor;
        const option = document.querySelector('.audit-history-option');
        if (!option) return null;
        option.setAttribute('data-highlighted', '');
        return { before, after, field: getComputedStyle(search).backgroundColor,
          sidebarBefore, sidebarAfter, sidebarField,
          option: getComputedStyle(option).backgroundColor };
      })()`,
      returnByValue: true,
    });
    auditHistory = response.result?.result?.value;
    if (auditHistory) break;
  }
  if (!auditHistory || auditHistory.before !== auditHistory.after ||
      auditHistory.sidebarBefore !== auditHistory.sidebarAfter ||
      auditHistory.sidebarField !== 'rgba(0, 0, 0, 0)' ||
      auditHistory.field !== 'rgba(0, 0, 0, 0)' || auditHistory.option !== 'rgba(0, 0, 0, 0)') {
    throw Error(`Audit focus or selection painted a fill: ${JSON.stringify(auditHistory)}`);
  }
  process.stdout.write('audit focus and history highlight: passed\n');
  const auditImage = await call('Page.captureScreenshot', { format: 'png' });
  const auditScreenshot = path.join(os.tmpdir(), 'dataforge-audit-history-focus.png');
  fs.writeFileSync(auditScreenshot, Buffer.from(auditImage.result.data, 'base64'));
  process.stdout.write(`Audit screenshot: ${auditScreenshot}\n`);

  await call('Page.navigate', { url: 'http://127.0.0.1:1420/tests/mode-tabs-preview.html' });
  let tabResult;
  for (let attempt = 0; attempt < 100; attempt++) {
    await pause(100);
    const response = await call('Runtime.evaluate', {
      expression: `(() => {
        const list = document.querySelector('.mode-switch[data-variant="line"]');
        const tabs = [...(list?.querySelectorAll('[role="tab"]') ?? [])];
        if (tabs.length !== 3) return null;
        const chat = tabs.find(tab => tab.textContent === 'Chat');
        const notebook = tabs.find(tab => tab.textContent === 'Notebook');
        const dashboard = tabs.find(tab => tab.textContent === 'Dashboard');
        const input = document.querySelector('input[aria-label="Chat draft"]');
        if (!chat || !notebook || !dashboard || !input) return null;
        input.value = 'Edited draft';
        const underline = getComputedStyle(chat, '::after').opacity;
        const surface = getComputedStyle(chat).backgroundColor;
        notebook.click();
        return { underline, surface, icons: tabs.every(tab => !!tab.querySelector('svg[aria-hidden="true"]')),
          notebookActive: notebook.hasAttribute('data-active'),
          notebookVisible: !document.querySelector('[data-slot="tabs-content"][data-active]')?.hidden,
          chatMounted: document.contains(input), dashboardExists: !!dashboard };
      })()`,
      returnByValue: true,
    });
    tabResult = response.result?.result?.value;
    if (tabResult) break;
  }
  if (!tabResult || tabResult.underline !== '1' || !tabResult.icons ||
      tabResult.surface !== 'rgba(0, 0, 0, 0)' || !tabResult.chatMounted || !tabResult.dashboardExists) {
    throw Error(`Mode tabs did not render the line variant: ${JSON.stringify(tabResult)}`);
  }
  const modeState = await call('Runtime.evaluate', {
    expression: `(() => {
      const tabs = [...document.querySelectorAll('.mode-switch [role="tab"]')];
      const notebook = tabs.find(tab => tab.textContent === 'Notebook');
      const chat = tabs.find(tab => tab.textContent === 'Chat');
      const switched = notebook?.hasAttribute('data-active');
      chat?.click();
      return { switched, draft: document.querySelector('input[aria-label="Chat draft"]')?.value };
    })()`,
    returnByValue: true,
  });
  if (!modeState.result?.result?.value?.switched || modeState.result.result.value.draft !== 'Edited draft') {
    throw Error(`Mode switching lost panel state: ${JSON.stringify(modeState.result?.result?.value)}`);
  }
  process.stdout.write('shadcn line tabs and mounted panel state: passed\n');
  const tabImage = await call('Page.captureScreenshot', { format: 'png' });
  const tabScreenshot = path.join(os.tmpdir(), 'dataforge-mode-tabs.png');
  fs.writeFileSync(tabScreenshot, Buffer.from(tabImage.result.data, 'base64'));
  process.stdout.write(`Mode tabs screenshot: ${tabScreenshot}\n`);
  await call('Page.navigate', { url: 'http://127.0.0.1:1420/tests/typography-surfaces-preview.html' });
  for (let attempt = 0; attempt < 100; attempt++) {
    await pause(100);
    const ready = await call('Runtime.evaluate', { expression: 'Boolean(document.querySelector(".data-table"))', returnByValue: true });
    if (ready.result?.result?.value) break;
    if (attempt === 99) throw Error('Explorer typography surface did not render');
  }
  const explorerImage = await call('Page.captureScreenshot', { format: 'png' });
  const explorerScreenshot = path.join(os.tmpdir(), 'dataforge-type-explorer.png');
  fs.writeFileSync(explorerScreenshot, Buffer.from(explorerImage.result.data, 'base64'));
  process.stdout.write(`Explorer screenshot: ${explorerScreenshot}\n`);
  await call('Page.navigate', { url: 'http://127.0.0.1:1420/tests/typography-surfaces-preview.html?settings' });
  let typography;
  for (let attempt = 0; attempt < 100; attempt++) {
    await pause(100);
    const response = await call('Runtime.evaluate', {
      expression: `(() => {
        if (!document.querySelector('#codex-audit-effort-description')) return null;
        const root = getComputedStyle(document.documentElement);
        const role = name => root.getPropertyValue('--color-text' + name).trim();
        const sample = selector => {
          const style = getComputedStyle(document.querySelector(selector));
          return { color: style.color, weight: style.fontWeight, opacity: style.opacity };
        };
        const button = document.querySelector('.sidebar-menu-button').cloneNode(true);
        button.disabled = true;
        document.body.append(button);
        const disabled = sample('body > .sidebar-menu-button');
        button.remove();
        return { roles: ['','-secondary','-muted','-subtle'].map(role),
          nav: sample('.sidebar-menu-button'), selected: sample('.source-item.selected .source-name'),
          metadata: sample('.source-meta'), subtitle: sample('.dataset-subtitle'),
          head: sample('[data-slot=table-head]'), cell: sample('[data-slot=table-cell]'),
          inspector: sample('.inspector-group dd'), settingsLabel: sample('.ai-provider-control strong'),
          hint: sample('#codex-audit-effort-description'), disabled,
          overflow: document.documentElement.scrollWidth > innerWidth };
      })()`,
      returnByValue: true,
    });
    typography = response.result?.result?.value;
    if (typography) break;
  }
  if (!typography) throw Error('Typography surfaces did not render');
  const [primary, secondary, muted] = typography.roles.map(value => {
    const parts = value.match(/[\da-f]{2}/gi);
    return `rgb(${parts.map(part => parseInt(part, 16)).join(', ')})`;
  });
  if (typography.nav.color !== secondary || typography.nav.weight !== '600' ||
      typography.selected.color !== primary || typography.selected.weight !== '600' ||
      typography.metadata.color !== muted || typography.subtitle.color !== muted ||
      typography.head.color !== secondary || typography.head.weight !== '600' ||
      typography.cell.color !== primary || typography.cell.weight !== '400' ||
      typography.inspector.color !== muted || typography.settingsLabel.color !== secondary ||
      typography.settingsLabel.weight !== '600' || typography.hint.color !== muted ||
      typography.disabled.color !== muted || typography.disabled.opacity !== '1' || typography.overflow) {
    throw Error(`Typography roles or state contrast drifted: ${JSON.stringify(typography)}`);
  }
  process.stdout.write('shell, explorer, inspector, settings, table, and disabled type roles: passed\n');
  const typeImage = await call('Page.captureScreenshot', { format: 'png' });
  const typeScreenshot = path.join(os.tmpdir(), 'dataforge-type-surfaces.png');
  fs.writeFileSync(typeScreenshot, Buffer.from(typeImage.result.data, 'base64'));
  process.stdout.write(`Typography screenshot: ${typeScreenshot}\n`);
  socket.close();
}

inspect().catch(error => {
  process.stderr.write(`${error}\n`);
  process.exitCode = 1;
}).finally(() => { chrome.kill(); vite?.kill(); });
