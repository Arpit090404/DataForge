// Run on Windows after building the release executable. All project data is disposable.
const assert = require('node:assert/strict');
const { spawn, execFileSync } = require('node:child_process');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');

function seedOrdinaryProposal() {
  const output = execFileSync('cargo.exe', ['test', '--locked', '--lib', 'native_ordinary_approve_and_run_fixture',
    '--', '--ignored', '--nocapture'], { cwd: path.resolve(__dirname, '../src-tauri'), encoding: 'utf8', windowsHide: true });
  const record = output.match(/^APPROVE_RUN_FIXTURE (\{.+\})\r?$/m)?.[1];
  assert.ok(record, 'Rust did not emit the native proposal fixture');
  return JSON.parse(record);
}

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(read, label) {
  for (let attempt = 0; attempt < 300; attempt++) {
    const value = await read();
    if (value) return value;
    await sleep(50);
  }
  throw Error('Timed out waiting for ' + label);
}

// Exercise the packaged consent controls without contacting a provider.
function authorizationFixture() {
  const config = { model: 'fixture-model', effort: 'low' };
  const reviews = new Map();
  const scopes = new Map();
  const methods = {
    probe_audit_codex_v1: () => ({ installed: true, authentication: 'chatgpt', route: 'native_chatgpt',
      catalog_status: 'reported', blocking_reasons: [], usage_windows: [], models: [{ model: config.model,
        display_name: 'Fixture model', is_default: true, default_effort: config.effort,
        supported_efforts: [config.effort], guarded_efforts: [config.effort] }] }),
    get_conversation_scope_v1: ({ id }) => scopes.get(id) ?? null,
    prepare_conversation_scope_v1: ({ id, model, effort }) => {
      const review = { model, effort, token: crypto.randomUUID(), hours: 8, request_limit: 20,
        expires_in_seconds: 300, purposes: ['ask', 'analyze'], history_policy: 'bounded_conversation',
        investigation_id: null, resources: [] };
      reviews.set(id, review);
      return review;
    },
    authorize_conversation_scope_v1: ({ id, token, accepted, automaticReloadDisabled }) => {
      const review = reviews.get(id);
      if (review?.token !== token || !accepted || !automaticReloadDisabled) return null;
      const scope = { ...review, id: crypto.randomUUID(), status: 'active', remaining: 20, claim_limit: 20,
        expires_at: new Date(Date.now() + 8 * 3600000).toISOString() };
      scopes.set(id, scope);
      return scope;
    },
    revoke_conversation_scope_v1: ({ id, grantId }) => {
      const scope = scopes.get(id);
      if (scope?.id === grantId) scopes.set(id, { ...scope, status: 'revoked' });
      return null;
    },
    start_conversation_turn_v1: () => { throw Error('Provider dispatch is disabled in the native consent fixture'); },
  };
  return methods;
}

function sendTimingFixture(projectPath, nativeInvoke, auth) {
  const api = window.__TAURI_INTERNALS__;
  const state = window.sendFixture = { mode: 'hold', starts: 0, prepares: 0, scopeChecks: 0 };
  const response = (args) => ({
    token: crypto.randomUUID(), model: args.model, effort: args.effort, text: args.text,
    recipient: 'Local fixture', includes_history: false, evidence: [], expires_in_seconds: 300,
  });
  const methods = {
    ...auth,
    'plugin:dialog|open': () => projectPath,
    get_conversation_scope_v1: () => {
      state.scopeChecks++;
      return state.mode === 'review' ? null : {
        id: 'standing', status: 'active', remaining: 20, model: 'fixture-model', effort: 'low',
        expires_at: new Date(Date.now() + 300000).toISOString(), request_limit: 20,
        purposes: ['ask', 'analyze'], history_policy: 'bounded_conversation', resources: [],
      };
    },
    prepare_scoped_conversation_turn_v1: (args) => {
      state.prepares++;
      state.prepareEntered = performance.now();
      if (state.mode !== 'hold') {
        state.question = args.text;
        return response(args);
      }
      return new Promise((resolve, reject) => {
        state.releasePrepare = () => {
          state.releasePrepare = null;
          reject({ code: 'fixture_prepare_failure', message: 'Fixture preparation failed' });
        };
      });
    },
    prepare_conversation_turn_v1: response,
    start_conversation_turn_v1: async ({ projectId, id, token, events }) => {
      state.starts++;
      state.admissionEntered = performance.now();
      const callback = typeof events === 'string' ? Number(events.split(':').at(-1)) : events.id;
      let index = 0;
      const emit = message => api.runCallback(callback, { index: index++, message });
      emit({ kind: 'waiting' });
      // Explicit fixture gates stand in for asynchronous host stages without inference.
      await new Promise(resolve => { state.releaseAdmission = resolve; });
      state.admissionReleased = performance.now();
      emit({ kind: 'stage', stage: 'subscription_admitted' });
      emit({ kind: 'stage', stage: 'provider_starting' });
      await new Promise(resolve => { state.releaseProvider = resolve; });
      state.providerEvent = performance.now();
      emit({ kind: 'activity', activity: { kind: 'provider_started' } });
      await new Promise(resolve => { state.releaseFinish = resolve; });
      api.runCallback(callback, { index, end: true });
      const detail = await nativeInvoke('open_conversation_v1', { projectId, id });
      const at = new Date().toISOString();
      return { ...detail,
        turns: [{ id: token, conversation_id: id, sequence: 1, schema_version: 1, status: 'completed',
          created_at: at, updated_at: at, request_origin: 'analyst', purpose: 'ask' }],
        messages: [{ id: crypto.randomUUID(), turn_id: token, conversation_id: id, sequence: 1,
          schema_version: 1, text: state.question, status: 'saved', role: 'user', created_at: at, citations: [] }],
      };
    },
  };
  const webview = window.chrome.webview;
  const post = webview.postMessage.bind(webview);
  webview.postMessage = message => {
    const ipc = JSON.parse(message);
    if (!Object.hasOwn(methods, ipc.cmd)) return post(message);
    Promise.resolve().then(() => methods[ipc.cmd](ipc.payload)).then(
      value => api.runCallback(ipc.callback, value), error => api.runCallback(ipc.error, error),
    );
  };
  const fetchNative = window.fetch.bind(window);
  const urls = new Map(Object.entries(methods).map(([command, mock]) => [api.convertFileSrc(command, 'ipc'), mock]));
  window.fetch = async (url, options) => {
    if (!urls.has(url)) return fetchNative(url, options);
    let kind = 'ok';
    let result;
    try { result = await urls.get(url)(JSON.parse(options.body)); }
    catch (error) { result = error; kind = 'error'; }
    return new Response(JSON.stringify(result), { headers: { 'Tauri-Response': kind, 'Content-Type': 'application/json' } });
  };
}

async function main() {
  const proposals = [];
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-files-ui-'));
  const server = net.createServer();
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  const exe = path.resolve(__dirname, '../src-tauri/target/release/dataforge.exe');
  const guardedAgentStatus = process.argv.includes('--guarded-agent-status');
  const nativeComposer = process.argv.includes('--native-composer');
  const nativeAgentStatus = guardedAgentStatus || nativeComposer || process.argv.includes('--native-agent-status');
  const nativeCodexHome = path.join(directory, 'installed-codex-home');
  if (nativeAgentStatus) {
    fs.mkdirSync(nativeCodexHome);
    fs.writeFileSync(path.join(nativeCodexHome, 'config.toml'), 'cli_auth_credentials_store = "file"\n');
  }
  const appEnv = {
    ...process.env,
    ...(nativeAgentStatus ? { CODEX_HOME: nativeCodexHome } : {}),
    WEBVIEW2_USER_DATA_FOLDER: path.join(directory, 'webview'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=' + port,
  };
  if (guardedAgentStatus) appEnv.DATAFORGE_CODEX_CHAT_TRANSPORT = 'guarded-exec';
  else if (nativeAgentStatus) delete appEnv.DATAFORGE_CODEX_CHAT_TRANSPORT;
  const app = spawn(exe, [], { windowsHide: true, env: appEnv });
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
    const invoke = (command, args) => evaluate('window.__TAURI_INTERNALS__.invoke(' +
      JSON.stringify(command) + ', ' + JSON.stringify(args) + ')');
    const rejected = (command, args) => evaluate('window.__TAURI_INTERNALS__.invoke(' +
      JSON.stringify(command) + ', ' + JSON.stringify(args) + ').then(() => null, error => typeof error === "string" ? JSON.parse(error) : error)');
    const dialogRoot = '[role="dialog"], [role="alertdialog"]';
    const dialogAction = async name => {
      const action = '[...document.querySelectorAll(' + JSON.stringify(dialogRoot) + ')].flatMap(dialog => [...dialog.querySelectorAll("button")]).find(button => button.getClientRects().length && button.textContent.trim() === ' + JSON.stringify(name) + ')';
      await until(() => evaluate('!!' + action), name + ' dialog action');
      await evaluate(action + '.click()');
    };
    const enterName = async name => {
      const input = '[role="dialog"] input';
      await waitFor(input);
      await evaluate(query(input) + '.focus(); ' + query(input) + '.select()');
      await cdp('Input.insertText', { text: name });
    };
    const key = async (name, modifiers = 0) => {
      const code = { ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, Home: 36, End: 35, Enter: 13, Escape: 27, F10: 121, Space: 32 }[name];
      const key = name === 'Space' ? ' ' : name;
      await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key, code: name, windowsVirtualKeyCode: code, modifiers });
      await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key, code: name, windowsVirtualKeyCode: code, modifiers });
    };
    const resize = (width, height) => execFileSync('powershell.exe', ['-NoProfile', '-Command', [
      'Add-Type \'using System; using System.Runtime.InteropServices; public static class Native { [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr w, int x, int y, int width, int height, bool repaint); }\'',
      '$p=Get-Process -Id ' + app.pid,
      'if (![Native]::MoveWindow($p.MainWindowHandle, 12, 12, ' + width + ', ' + height + ', $true)) { exit 1 }',
    ].join('; ')], { windowsHide: true });

    if (nativeAgentStatus) {
      await waitFor(button('Open project'));
      const result = await invoke('create_project', { name: 'Native Chat Fixture', location: directory });
      const projectId = result.project.id;
      const status = await invoke('native_agent_chat_status_v1', { projectId });
      if (guardedAgentStatus) {
        assert.equal(status.enabled, false);
        console.log('Packaged guarded exec rollback disables native Chat.');
        return;
      }
      assert.equal(status.enabled, true);
      assert.equal(status.disclosure_key, null);
      assert.match(status.permission_scope, /Workspace writes, broader local reads/);
      assert.match(status.blocker, /Sign in with ChatGPT using the installed Codex CLI/);
      assert.equal(fs.existsSync(path.join(result.project.path, '.dataforge-codex')), false);
      const foreign = await rejected('native_agent_chat_status_v1', { projectId: 'foreign' });
      assert.equal(foreign.code, 'project_changed');
      if (!nativeComposer) {
        const override = await invoke('get_audit_review_override_v1', {});
        assert.equal(typeof override, 'boolean');
        for (const [width, height] of [[1440, 850], [970, 680]]) {
          resize(width, height);
          await until(() => evaluate(width === 1440 ? 'innerWidth > 1100' : 'innerWidth < 1000'), 'settings viewport');
          const fits = selector => until(() => evaluate(`(() => {
            const element = ${query(selector)};
            const rect = element?.getBoundingClientRect();
            return rect?.height > 0 && rect.left >= 0 && rect.top >= 0 && rect.right <= innerWidth &&
              rect.bottom <= innerHeight && element.scrollWidth <= element.clientWidth;
          })()`), 'visible ' + selector);
          await click(button('Settings'));
          await menu('Chat');
          await waitForText('New conversation defaults');
          await fits('#default-chat-model');
          await fits('#default-chat-effort');
          await click(button('Close Chat settings'));
          await until(() => evaluate('!' + query('#default-chat-model')), 'Chat settings closed');
          await click(button('Codex usage'));
          await waitForText('Codex disconnected');
          await fits('.codex-usage');
          assert.equal(await evaluate('document.querySelectorAll(".codex-usage [role=progressbar]").length'), 0);
          await click(button('Codex usage'));
          await until(() => evaluate('!' + query('.codex-usage')), 'usage closed');
          console.log('Packaged Chat defaults and disconnected Codex usage passed at', await evaluate('innerWidth'), 'CSS px.');
        }
        await click(button('Settings'));
        await menu('AI Providers');
        await waitFor('.ai-providers-dialog');
        await waitForText('Signed out');
        const reviewSwitch = query('.ai-providers-dialog [role="switch"]:not([aria-disabled="true"])');
        await until(() => evaluate(reviewSwitch + '?.getAttribute("aria-checked") === ' + JSON.stringify(String(override))), 'loaded Audit preference');
        assert.equal(await evaluate('document.querySelectorAll(".ai-providers-dialog [role=switch]").length'), 1);
        assert.equal(await evaluate('!!document.querySelector(\'.ai-providers-dialog a[href="https://chatgpt.com/codex/settings/usage"]\')'), true);
        await click(button('Close AI Providers settings'));
        console.log('Packaged provider settings read signed-out status and the current Audit preference. No settings changed.');
      }
      if (nativeComposer) {
        const projectPath = result.project.path;
        const dataset = path.join(projectPath, 'native-fixture.csv');
        const attachment = path.join(projectPath, 'attach-fixture.csv');
        const relationships = process.argv.includes('--relationships');
        fs.writeFileSync(dataset, relationships ? 'region,revenue\nwest,5\neast,7\nwest,8\n' : 'region,revenue\nwest,5\n');
        fs.writeFileSync(attachment, relationships ? 'region,code\nwest,A\neast,B\n' : 'region,revenue\neast,7\n');
        await invoke('register_csv', { projectId, path: dataset });
        await invoke('register_csv', { projectId, path: attachment });
        const { id } = await invoke('create_conversation_v1', { projectId });
        await invoke('rename_conversation_v1', { projectId, id, title: 'Saved composer fixture' });
        await invoke('save_conversation_message_v1', { projectId, id, messageId: require('node:crypto').randomUUID(),
          text: 'Saved project conversation marker' });
        const configuration = { model: 'fixture-retired', effort: 'high' };
        await invoke('set_conversation_configuration_v1', { projectId, id, configuration });
        // Seed only this run's disposable project. No provider call or real user project.
        const db = new (require('node:sqlite').DatabaseSync)(path.join(projectPath, 'project.sqlite'));
        try {
          const trace = [{ kind: 'native_turn' }, ...['completed', 'denied'].map((status, i) => ({
            kind: 'operation', operation: { itemId: 'saved-' + i, kind: i ? 'permission' : 'analytics',
              title: i ? 'Edit file' : 'Execute DuckDB analysis', status, durationMs: i ? null : 73,
              detail: i ? null : '16 saved rows' },
          }))];
          assert.equal(db.prepare("UPDATE conversation_turns SET status='completed',trace_json=? WHERE conversation_id=?")
            .run(JSON.stringify(trace), id).changes, 1);
          db.prepare("INSERT INTO conversation_messages(id,conversation_id,turn_id,sequence,role,status,body,created_at) " +
            "SELECT ?,conversation_id,id,2,'assistant','saved','Saved answer fixture',updated_at FROM conversation_turns WHERE conversation_id=?")
            .run(require('node:crypto').randomUUID(), id);
        } finally { db.close(); }

        const open = async () => {
          await waitFor(button('Open project'));
          // Keep actual native status and conversation IPC; supply a disposable folder
          // instead of the system picker and hold status until pending UI is inspected.
          await evaluate(`((projectPath) => {
            const api = window.__TAURI_INTERNALS__;
            const webview = window.chrome.webview;
            const post = webview.postMessage.bind(webview);
            const gate = new Promise(resolve => { window.releaseComposerStatus = resolve; });
            const seen = window.legacyComposerSeen = new Set();
            const inspect = () => {
              for (const node of document.querySelectorAll('.chat-composer button')) {
                const label = (node.getAttribute('aria-label') || node.textContent).trim();
                if (/^(?:message mode|sources(?:\\b|$)|conversation authorization|ask$|analyze$|investigate$)/i.test(label)) seen.add(label);
              }
              if ([...document.querySelectorAll('button')].some(button => button.textContent.trim() === 'Analyze this question')) {
                seen.add('Analyze this question');
              }
            };
            new MutationObserver(inspect).observe(document.body, { attributes: true, childList: true, subtree: true, characterData: true });
            const guarded = new Set(['start_conversation_turn_v1', 'start_native_conversation_turn_v1']);
            webview.postMessage = message => {
              const ipc = JSON.parse(message);
              if (ipc.cmd === 'plugin:dialog|open') api.runCallback(ipc.callback, projectPath);
              else if (ipc.cmd === 'native_agent_chat_status_v1') gate.then(() => post(message));
              else if (guarded.has(ipc.cmd)) throw Error('Provider dispatch is disabled in the composer fixture');
              else post(message);
            };
            const fetchNative = window.fetch.bind(window);
            const urlFor = cmd => api.convertFileSrc(cmd, 'ipc');
            const pickerUrl = urlFor('plugin:dialog|open');
            const statusUrl = urlFor('native_agent_chat_status_v1');
            const guardedUrls = new Set([...guarded].map(urlFor));
            window.fetch = async (url, options) => {
              if (url === pickerUrl) return new Response(JSON.stringify(projectPath), {
                headers: { 'Tauri-Response': 'ok', 'Content-Type': 'application/json' },
              });
              if (guardedUrls.has(url)) throw Error('Provider dispatch is disabled in the composer fixture');
              if (url === statusUrl) await gate;
              return fetchNative(url, options);
            };
          })(${JSON.stringify(projectPath)})`);
          await click(button('Open project'));
          const title = 'Saved composer fixture';
          await waitForText(title);
          if (!await evaluate('document.body.innerText.includes("Saved project conversation marker")')) await textButton(title);
          await until(() => evaluate(`document.body.innerText.includes('Connecting to Chat') ||
            window.legacyComposerSeen.size > 0`), 'transport initialization or legacy composer');
          assert.deepEqual(await evaluate('[...window.legacyComposerSeen]'), [], 'legacy controls flashed during Chat startup');
          assert.ok(await evaluate('document.body.innerText.includes("Connecting to Chat")'), 'startup shows neutral Chat status');
          await evaluate('window.releaseComposerStatus()');
          await waitFor(button('Cloud disclosure'));
          await waitForText('Saved project conversation marker');
          assert.deepEqual((await invoke('open_conversation_v1', { projectId, id })).configuration, configuration);
          const toggle = '[data-activity-turn] button[aria-label^="Worked for"]';
          await waitFor(toggle);
          assert.equal(await evaluate(query(toggle) + '.getAttribute("aria-expanded")'), 'false');
          await click(toggle);
          await waitFor('[data-operation-status="denied"]');
          assert.equal(await evaluate('document.querySelectorAll("[data-operation-status]").length'), 2);
          await click('[data-operation-status="completed"] button');
          await waitForText('16 saved rows');
          await waitForText('Saved answer fixture');
          await until(() => evaluate(`(() => {
            const group = document.querySelector('[data-activity-turn]');
            const rows = group.querySelectorAll('[data-operation-status]');
            return !group.getAnimations({subtree:true}).some(animation => animation.playState === 'running')
              && rows[0].getBoundingClientRect().bottom <= rows[1].getBoundingClientRect().top + 1
              && rows[1].getBoundingClientRect().bottom <= group.getBoundingClientRect().bottom + 1;
          })()`), 'expanded activity fits above the answer');
          if (process.argv.includes('--native-composer-screenshots')) {
            const width = await evaluate('innerWidth');
            const capture = await cdp('Page.captureScreenshot', { format: 'png' });
            fs.writeFileSync(path.join(os.tmpdir(), 'dataforge-activity-' + width + '.png'), Buffer.from(capture.data, 'base64'));
          }
          await click(toggle);
        };

        const composer = 'textarea[aria-label="Message"]';
        const permissions = '.chat-composer button.chat-permission-trigger';
        const popupFits = selector => evaluate(`(() => {
          const rect = ${query(selector)}.getBoundingClientRect();
          return rect.width > 0 && rect.height > 0 && rect.left >= 0 && rect.top >= 0 &&
            rect.right <= innerWidth + 1 && rect.bottom <= innerHeight + 1;
        })()`);
        const screenshot = async width => {
          if (!process.argv.includes('--native-composer-screenshots')) return;
          const imagePath = path.join(os.tmpdir(), 'dataforge-native-composer-' + width + '.png');
          const capture = await cdp('Page.captureScreenshot', { format: 'png' });
          fs.writeFileSync(imagePath, Buffer.from(capture.data, 'base64'));
          console.log('Native composer screenshot:', imagePath);
        };
        const verifyComposer = async () => {
          await waitFor(composer);
          await waitFor(permissions);
          assert.equal(await evaluate('document.querySelectorAll(".chat-model-effort-group button").length'), 2, 'separate model and effort controls');
          assert.ok(await evaluate('parseFloat(getComputedStyle(document.querySelector(".chat-effort-trigger"), "::before").borderInlineStartWidth) > 0'),
            'model and effort are separated by a visible divider');
          assert.ok(await evaluate(`(() => {
            const input = getComputedStyle(${query(composer)});
            const mirror = getComputedStyle(document.querySelector('.chat-mention-mirror'));
            return ['paddingTop', 'paddingLeft', 'lineHeight', 'fontFamily', 'fontSize'].every(property => input[property] === mirror[property]);
          })()`), 'mention mirror and textarea use the same caret geometry');
          assert.ok(await popupFits('.chat-composer'), 'composer stays inside the viewport');
          assert.ok(await popupFits(button('Send to Codex')), 'circular Send control stays inside the viewport');
          assert.ok(await evaluate(query(button('Send to Codex')) + '.disabled'), 'signed-out fixture cannot send');
          await click(permissions);
          await waitForText('Workspace writes');
          const visibleMenu = '[data-slot="menu-content"][data-open]';
          await waitFor(visibleMenu);
          assert.ok(await popupFits(visibleMenu), 'permission dropdown fits the viewport');
          await menu('Use Plan mode');
          await until(() => evaluate(query(permissions) + '.textContent.includes("Plan")'), 'selected Plan mode');
          await click(permissions);
          await menu('Turn off Plan mode');
          await until(() => evaluate('!' + query(permissions) + '.textContent.includes("Plan")'), 'default permission label');
          await click(button('Cloud disclosure'));
          await waitFor(dialogRoot);
          assert.ok(await evaluate('document.querySelector("[role=dialog]")?.textContent.includes("NTFS hardlinks")'),
            'compact disclosure retains native scope limitations');
          await dialogAction('Close');
          await until(() => evaluate('!document.querySelector("[role=dialog]")'), 'closed cloud disclosure');
          await evaluate(query(composer) + '.focus()');
          await until(() => evaluate('document.activeElement === ' + query(composer)), 'focused composer');
          await cdp('Input.insertText', { text: '@native' });
          await waitFor('#chat-mention-options [role="option"]');
          assert.ok(await popupFits('.chat-mention-menu'), 'mention list fits the viewport');
          await key('Enter');
          await until(() => evaluate(query(composer) + '.value.includes("@native-fixture.csv")'), 'inserted dataset mention');
          await click(button('Prompt actions'));
          await until(() => evaluate(`(() => {
            const action = [...document.querySelectorAll('[role="option"], [role="menuitem"]')]
              .find(node => node.textContent.trim() === 'Attach dataset');
            if (!action) return false;
            action.click();
            return true;
          })()`), 'Attach dataset action');
          await waitFor(dialogRoot);
          await until(() => evaluate(`(() => {
            const choice = [...document.querySelectorAll('[role="dialog"] button, [role="dialog"] [role="option"]')]
              .find(node => node.textContent.includes('attach-fixture.csv'));
            if (!choice) return false;
            choice.click();
            return true;
          })()`), 'dataset attachment');
          await until(() => evaluate(query(composer) + '.value.includes("@attach-fixture.csv")'), 'attached dataset reference');
          assert.deepEqual(await evaluate('[...window.legacyComposerSeen]'), [], 'legacy controls did not render');
          return evaluate('innerWidth');
        };
        resize(1440, 850);
        await until(() => evaluate('innerWidth > 1100'), 'normal WebView');
        await open();
        const normal = await verifyComposer();
        await screenshot('normal');
        await cdp('Page.reload');
        resize(970, 680);
        await until(() => evaluate('innerWidth < 1000'), 'narrow WebView');
        await open();
        const narrow = await verifyComposer();
        await screenshot('narrow');
        if (relationships) {
          await click(button('Open sidebar tool'));
          await menu('Data Explorer');
          const actions = button('Actions for native-fixture.csv');
          await waitFor(actions);
          await click(actions);
          await menu('Open preview');
          await waitForText('Column profile');
          await textButton('Relationships');
          await waitForText('No saved matches');
          await textButton('Discover matches');
          const stateVisible = state => until(() => evaluate('document.querySelector("[role=dialog]")?.innerText.toLowerCase().includes(' + JSON.stringify(state) + ')'), state);
          await stateVisible('candidate');
          await textButton('Validate');
          await waitForText('3 matching row pairs');
          await textButton('Confirm');
          await stateVisible('user confirmed');
          await textButton('Reject');
          await stateVisible('rejected');
          await textButton('Clear decision');
          await until(() => evaluate('document.querySelector("[role=dialog]")?.innerText.toLowerCase().includes("validated") && !document.body.innerText.includes("Clear decision")'), 'user decision cleared');
          for (const width of [970, 1440]) {
            resize(width, 760);
            await until(() => evaluate('Math.abs(innerWidth - ' + width + ') < 50'), 'relationship window size');
            assert.ok(await popupFits('[role=dialog]'));
            const capture = await cdp('Page.captureScreenshot', { format: 'png' });
            fs.writeFileSync(path.join(os.tmpdir(), 'dataforge-relationships-' + width + '.png'), Buffer.from(capture.data, 'base64'));
          }
          await click(button('Close relationships'));
          console.log('Relationship discovery, validation, confirmation, rejection and clear passed.');
        }
        console.log('Packaged WebView2 native Chat cold startup and saved conversation reopen passed at', normal, 'and', narrow, 'CSS px. No inference.');
      }
      console.log('Packaged native Chat status verified project ownership, workspace scope, and managed CLI sign-in.');
      return;
    }

    if (process.argv.includes('--send-diagnostics')) {
      await waitFor(button('Open project'));
      const samples = [];
      for (let i = 0; i < 7; i++) {
        const started = performance.now();
        const diagnostic = await invoke('probe_audit_codex_v1', {});
        assert.equal(diagnostic.installed, true);
        samples.push(performance.now() - started);
      }
      const ordered = samples.slice().sort((a, b) => a - b);
      console.log('Read-only native diagnostic durations (ms):', samples.map(value => value.toFixed(1)).join(', '),
        'median', ordered[Math.floor(ordered.length / 2)].toFixed(1));
      return;
    }

    if (process.argv.includes('--send-latency') || process.argv.includes('--send-baseline')) {
      const baseline = process.argv.includes('--send-baseline');
      await waitFor(button('Open project'));
      const project = await invoke('create_project', { name: 'Chat Send', location: directory });
      await evaluate(`(${sendTimingFixture.toString()})(${JSON.stringify(project.project.path)},
        window.__TAURI_INTERNALS__.invoke.bind(window.__TAURI_INTERNALS__), (${authorizationFixture.toString()})())`);
      await click(button('Open project'));
      await waitFor(button('New conversation') + ':enabled');
      await click(button('New conversation') + ':enabled');
      await waitFor('textarea[aria-label="Message"]');
      const chat = (await invoke('list_conversations_v1', { projectId: project.project.id }))[0];
      const readConversation = () => invoke('open_conversation_v1', { projectId: project.project.id, id: chat.id });
      const model = 'button[aria-label="Selected model: Fixture model"]';
      const diagnostic = await invoke('probe_audit_codex_v1', {});
      assert.equal(diagnostic.models[0]?.model, 'fixture-model', 'native fixture intercepts capability IPC');
      await evaluate('window.dispatchEvent(new Event("focus"))');
      if (!await evaluate('!!' + query(model))) {
        const shield = 'button[aria-label^="Conversation authorization:"]';
        await waitFor(shield + ':enabled');
        await click(shield);
        await waitFor('.chat-scope-popover');
        await until(() => evaluate(`(() => {
          if (${query(model)}) return true;
          if (${query('button[aria-label="Choose Codex model"]')}) return true;
          [...${query('.chat-scope-popover')}.querySelectorAll('button')]
            .find(button => button.textContent.trim() === 'Check again')?.click();
          window.dispatchEvent(new Event('focus'));
          return false;
        })()`), 'fixture capability refresh');
        await key('Escape');
        await until(() => evaluate('!' + query('.chat-scope-popover')), 'initial popover dismissal');
        if (!await evaluate('!!' + query(model))) {
          await click(button('Choose Codex model'));
          await until(() => evaluate('!!' + menuItem('Fixture model').replaceAll('menuitem', 'menuitemradio')), 'fixture model option');
          await evaluate(menuItem('Fixture model').replaceAll('menuitem', 'menuitemradio') + '.click()');
        }
        await waitFor(model);
      }
      const input = 'textarea[aria-label="Message"]';
      const send = button('Send to Codex') + ':enabled';
      const bubbles = '.chat-message[data-role="user"]';
      const setPrompt = async text => {
        await evaluate(query(input) + '.focus();' + query(input) + '.select()');
        await cdp('Input.insertText', { text });
        await waitFor(send);
      };
      const startTimed = () => evaluate(`(() => {
        sendFixture.clicked = performance.now(); sendFixture.painted = null;
        const observer = new MutationObserver(() => {
          const bubble = document.querySelector(${JSON.stringify(bubbles)});
          if (!bubble) return;
          sendFixture.bubble = bubble;
          sendFixture.rendered = performance.now();
          requestAnimationFrame(() => requestAnimationFrame(() => { sendFixture.painted = performance.now(); }));
          observer.disconnect();
        });
        observer.observe(document.body, {subtree:true, childList:true});
        ${query(send)}.click();
      })()`);
      const assertDraft = text => until(() => evaluate(`${query(input)}?.value === ${JSON.stringify(text)}`), 'retained draft');
      const assertNoSavedTurns = async () => assert.deepEqual((await readConversation()).turns, []);
      if (!baseline) {
        const draft = 'Hold evidence preparation.';
        await setPrompt(draft);
        await startTimed();
        await until(() => evaluate('!!sendFixture.releasePrepare'), 'held preparation');
        await waitFor(bubbles);
        await waitForText('Preparing');
        assert.equal(await evaluate('sendFixture.starts'), 0);
        await assertNoSavedTurns();
        await evaluate('sendFixture.releasePrepare()');
        await waitForText('Fixture preparation failed');
        await assertDraft(draft);
        await until(() => evaluate('!' + query(bubbles)), 'failed pending bubble cleared');
        await assertNoSavedTurns();
        await evaluate('sendFixture.mode = "review"');
        await setPrompt('Wait for authorization review.');
        await startTimed();
        await waitFor('.chat-scope-popover');
        await waitFor(bubbles);
        assert.equal(await evaluate('sendFixture.starts'), 0);
        await key('Escape');
        await assertDraft('Wait for authorization review.');
        await until(() => evaluate('!' + query(bubbles)), 'cancelled pending bubble cleared');
        await assertNoSavedTurns();
      }

      await evaluate('sendFixture.mode = "normal"');
      await setPrompt('Time a disposable fixture turn.');
      await startTimed();
      await until(() => evaluate('!!sendFixture.releaseAdmission'), 'fixture subscription check');
      await waitFor(bubbles);
      if (!baseline) {
        await waitForText('Preparing');
        assert.equal(await evaluate('!!document.querySelector(\'[data-slot="chat-turn-trace"][data-state="working"]\')'), false);
      }
      await evaluate('sendFixture.releaseAdmission()');
      await until(() => evaluate('!!sendFixture.releaseProvider'), 'fixture provider launch');
      if (!baseline) assert.equal(await evaluate('!!document.querySelector(\'[data-slot="chat-turn-trace"][data-state="working"]\')'), false);
      await evaluate('sendFixture.releaseProvider()');
      await until(() => evaluate('!!sendFixture.releaseFinish'), 'fixture observed provider start');
      if (!baseline) {
        await waitFor('[data-slot="chat-turn-trace"][data-state="working"]');
        assert.equal(await evaluate(`sendFixture.bubble === ${query(bubbles)}`), true, 'pending bubble kept its DOM identity');
      }
      await evaluate('sendFixture.releaseFinish()');
      await until(() => evaluate(`!!${query(send.split(':enabled')[0])}`), 'fixture completion');
      assert.equal(await evaluate(`document.querySelectorAll(${JSON.stringify(bubbles)}).length`), 1, 'exactly one user bubble');
      assert.equal(await evaluate('sendFixture.starts'), 1);
      const timings = await evaluate(`Object.fromEntries(Object.entries(sendFixture).filter(([key]) =>
        ['clicked', 'rendered', 'painted', 'prepareEntered', 'admissionEntered', 'admissionReleased', 'providerEvent'].includes(key)))`);
      console.log('Packaged WebView2 synthetic Send timing marks in ms', JSON.stringify(timings));
      console.log('Packaged WebView2 Chat Send checks passed at', await evaluate('innerWidth'), 'CSS px.', await evaluate('navigator.userAgent'));
      return;
    }

    if (process.argv.includes('--approve-run')) {
      proposals.push(seedOrdinaryProposal());
      proposals.push(seedOrdinaryProposal());
      const [ready, stale] = proposals;
      await waitFor(button('Open project'));
      // Supply only the disposable project path in lieu of the system folder picker.
      // Proposal listing, approval, claiming and DuckDB all use the real host.
      await evaluate(`(() => {
        const api = window.__TAURI_INTERNALS__;
        const webview = window.chrome.webview;
        const post = webview.postMessage.bind(webview);
        webview.postMessage = message => {
          const ipc = JSON.parse(message);
          if (ipc.cmd === 'plugin:dialog|open') api.runCallback(ipc.callback, window.fixtureProjectPath);
          else post(message);
        };
        const fetchNative = window.fetch.bind(window);
        const dialogUrl = api.convertFileSrc('plugin:dialog|open', 'ipc');
        window.fetch = (url, options) => url === dialogUrl ? Promise.resolve(new Response(JSON.stringify(window.fixtureProjectPath), {
          headers: { 'Tauri-Response': 'ok', 'Content-Type': 'application/json' },
        })) : fetchNative(url, options);
      })()`);
      const card = item => `[data-slot="chat-analytical-proposal"][data-proposal-id="${item.proposalId}"]`;
      const submit = item => `[...${query(card(item))}.querySelectorAll('button')].find(button => button.textContent.trim() === 'Approve & run')`;
      const openProject = async item => {
        await evaluate('window.fixtureProjectPath = ' + JSON.stringify(item.path));
        await click(button('Open project'));
        await waitFor(card(item));
      };
      const list = item => invoke('list_conversation_proposals_v1', { projectId: item.projectId, id: item.conversationId });
      const runArgs = item => ({ projectId: item.projectId, id: item.conversationId,
        turnId: item.turnId, proposalId: item.proposalId, binding: item.binding });

      resize(1440, 850);
      const normalWidth = await until(async () => {
        const width = await evaluate('innerWidth');
        return width > 1100 && width;
      }, 'normal WebView');
      await openProject(ready);
      await until(() => evaluate(`!!${submit(ready)} && !${submit(ready)}.disabled`), 'enabled combined action');
      assert.equal(await evaluate(`[...${query(card(ready))}.querySelectorAll('button')].some(button => ['Approve', 'Run analysis'].includes(button.textContent.trim()))`), false);
      await evaluate(`(() => { const approve = ${submit(ready)}; approve.click(); approve.click(); })()`);
      await waitFor(card(ready) + ' [aria-label="Analytical result"]');
      await until(() => evaluate(`(() => {
        const cells = [...${query(card(ready))}.querySelectorAll('td')].map(cell => cell.textContent.trim());
        const values = cells.map(Number);
        return cells.includes('A') && cells.includes('B') && values.includes(18) && values.includes(2);
      })()`), 'DuckDB group sums in the result table');
      const completed = (await list(ready)).find(item => item.id === ready.proposalId);
      assert.equal(completed.status, 'approved');
      assert.equal(completed.run_status, 'succeeded');
      assert.ok(completed.execution_id && completed.evidence_id && completed.decided_at);
      await rejected('approve_and_run_conversation_proposal_v1', runArgs(ready));
      const readCount = item => {
        const db = new DatabaseSync(path.join(item.path, 'project.sqlite'), { readOnly: true });
        try { return db.prepare('SELECT COUNT(*) AS n FROM executions').get().n; }
        finally { db.close(); }
      };
      assert.equal(readCount(ready), 1, 'repeated requests must not add an execution');

      resize(970, 680);
      const narrowWidth = await until(async () => {
        const width = await evaluate('innerWidth');
        return width < 1101 && width;
      }, 'narrow WebView');
      await openProject(stale);
      await until(() => evaluate(`!!${submit(stale)} && !${submit(stale)}.disabled`), 'pending proposal before source change');
      fs.appendFileSync(stale.sourcePath, '\n');
      await evaluate(`${submit(stale)}.click()`);
      await until(() => evaluate(`${query(card(stale))}.innerText.includes('Invalidated')`), 'stale proposal rejected in Chat');
      assert.equal((await list(stale)).find(item => item.id === stale.proposalId).run_status, null);
      assert.equal(readCount(stale), 0, 'a stale source cannot produce an execution');

      await openProject(ready);
      await waitFor(card(ready) + ' [aria-label="Analytical result"]');
      assert.equal((await list(ready)).find(item => item.id === ready.proposalId).execution_id, completed.execution_id);
      assert.equal(readCount(ready), 1, 'reopening the project does not replay execution');
      console.log('Packaged WebView2 Approve & run checks passed at CSS widths', normalWidth, 'and', narrowWidth, await evaluate('navigator.userAgent'));
      return;
    }

    await waitFor(button('Open project'));
    const setup = await evaluate('(async () => {' +
      'const api = window.__TAURI_INTERNALS__; const invoke = api.invoke.bind(api);' +
      'const location = ' + JSON.stringify(directory) + ';' +
      'const a = await invoke("create_project", { name: "Files A", location });' +
      'const b = await invoke("create_project", { name: "Files B", location });' +
      'window.filesTest = { path: a.project.path, calls: [], held: false };' +
      'const chatMethods = (' + authorizationFixture.toString() + ')();' +
      'const webview = window.chrome.webview;' +
      'const postNative = webview.postMessage.bind(webview);' +
      'webview.postMessage = message => {' +
      ' const ipc = JSON.parse(message);' +
      ' if (ipc.cmd === "plugin:dialog|open") { api.runCallback(ipc.callback, window.filesTest.path); return; }' +
      ' if (Object.hasOwn(chatMethods, ipc.cmd)) { api.runCallback(ipc.callback, chatMethods[ipc.cmd](ipc.payload)); return; }' +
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
      'const chatUrls = new Map(Object.entries(chatMethods).map(([command, mock]) => [api.convertFileSrc(command, "ipc"), mock]));' +
      'window.fetch = async (url, options) => {' +
      ' if (url === dialogUrl) return new Response(JSON.stringify(window.filesTest.path), { headers: { "Tauri-Response": "ok", "Content-Type": "application/json" } });' +
      ' if (chatUrls.has(url)) return new Response(JSON.stringify(chatUrls.get(url)(JSON.parse(options.body))), { headers: { "Tauri-Response": "ok", "Content-Type": "application/json" } });' +
      ' const relativePath = url === listUrl ? JSON.parse(options.body).directory.relative_path : undefined;' +
      ' if (relativePath) window.filesTest.calls.push(relativePath);' +
      ' const response = await fetchNative(url, options);' +
      ' if (relativePath?.[0] === "Deferred") {' +
      '   await new Promise(resolve => { window.filesTest.release = resolve; window.filesTest.held = true; });' +
      ' } return response;' +
      '};' +
      'return [a.project.path, b.project.path, a.project.id]; })()');
    const [first, second, firstId] = setup;
    for (const name of ['Deep', 'Deferred', 'Empty', 'Large', 'Oversize', 'NestedProject', 'Paged']) fs.mkdirSync(path.join(first, name));
    const outside = path.join(directory, 'outside-project');
    fs.mkdirSync(outside);
    fs.symlinkSync(outside, path.join(first, 'Junction'), 'junction');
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

    const firstFiles = await invoke('files_workspace_v1', { projectId: firstId });
    const mutationError = mutation => rejected('files_mutate_v1', { scope: firstFiles.scope, mutation });
    assert.equal((await mutationError({ type: 'create_file', parent: firstFiles.root, name: '..\\escaped.txt' })).code, 'invalid_path');
    assert.equal((await mutationError({ type: 'create_file', parent: firstFiles.root, name: 'project.sqlite' })).code, 'protected_entry');
    const fakeParent = name => ({ relative_path: [name], stamp: firstFiles.root.stamp });
    assert.equal((await mutationError({ type: 'create_file', parent: fakeParent('Junction'), name: 'escaped.txt' })).code, 'reparse_point');
    assert.equal((await mutationError({ type: 'create_file', parent: fakeParent('NestedProject'), name: 'escaped.txt' })).code, 'nested_project');
    assert.deepEqual(fs.readdirSync(outside), []);

    await click(button('New File'));
    await enterName('mutation-candidate.txt');
    if (process.env.DATAFORGE_FILES_SCREENSHOT) {
      const capture = await cdp('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(process.env.DATAFORGE_FILES_SCREENSHOT.replace(/\.png$/, '-create.png'), Buffer.from(capture.data, 'base64'));
    }
    await dialogAction('Create');
    await waitFor(row('mutation-candidate.txt'));
    assert.equal(fs.statSync(path.join(first, 'mutation-candidate.txt')).size, 0);
    await click(button('New File'));
    await enterName('mutation-candidate.txt');
    await dialogAction('Create');
    await until(() => evaluate('/already|exist/i.test(document.querySelector("[role=dialog]").innerText)'), 'overwrite error');
    await dialogAction('Cancel');
    await click(button('New Folder'));
    await enterName('Move target');
    await dialogAction('Create');
    await waitFor(row('Move target'));
    await clickRow('mutation-candidate.txt');
    await clickRow('mutation-candidate.txt', 'right');
    await menu('Rename');
    await enterName('renamed-candidate.txt');
    await dialogAction('Rename');
    await waitFor(row('renamed-candidate.txt'));
    assert.equal(fs.existsSync(path.join(first, 'mutation-candidate.txt')), false);
    await until(() => evaluate(query(row('renamed-candidate.txt')) + '.getAttribute("aria-selected") === "true"'), 'selection after rename');
    await clickRow('renamed-candidate.txt', 'right');
    await menu('Move');
    await dialogAction('Move target');
    await dialogAction('Move');
    await until(() => fs.existsSync(path.join(first, 'Move target', 'renamed-candidate.txt')), 'moved file');
    assert.equal(fs.existsSync(path.join(first, 'renamed-candidate.txt')), false);
    const movedRow = row('renamed-candidate.txt');
    if (!await evaluate('!!' + query(movedRow))) await clickRow('Move target');
    await waitFor(movedRow);
    await clickRow('renamed-candidate.txt', 'right');
    await menu('Delete');
    await waitFor('[role="alertdialog"]');
    assert.match(await evaluate(query('[role="alertdialog"]') + '.innerText'), /Move target.*renamed-candidate\.txt|renamed-candidate\.txt.*Move target/s);
    if (process.env.DATAFORGE_FILES_SCREENSHOT) {
      const capture = await cdp('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(process.env.DATAFORGE_FILES_SCREENSHOT.replace(/\.png$/, '-delete.png'), Buffer.from(capture.data, 'base64'));
    }
    await dialogAction('Cancel');
    assert.equal(fs.existsSync(path.join(first, 'Move target', 'renamed-candidate.txt')), true);
    await until(() => evaluate('document.activeElement.getAttribute("role") === "tree"'), 'tree focus after canceling delete');
    await clickRow('renamed-candidate.txt', 'right');
    await menu('Delete');
    await waitFor('[role="alertdialog"]');
    await dialogAction('Delete');
    await until(() => !fs.existsSync(path.join(first, 'Move target', 'renamed-candidate.txt')), 'confirmed deletion');
    await until(() => evaluate('!' + query(movedRow)), 'removed tree row');
    await clickRow('Move target', 'right');
    await menu('Delete');
    await waitFor('[role="alertdialog"]');
    await dialogAction('Delete');
    await until(() => !fs.existsSync(path.join(first, 'Move target')), 'confirmed empty folder deletion');
    await until(() => evaluate('!document.querySelector("[role=alertdialog]")'), 'delete dialog closure');
    await click(button('Collapse all folders'));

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
    const rootPage = await invoke('files_list_v1', { scope: firstFiles.scope, directory: firstFiles.root });
    const registeredAncestor = rootPage.entries.find(file => file.name === 'OrdinaryMarker').entry;
    assert.equal((await mutationError({
      type: 'move', source: registeredAncestor, parent: firstFiles.root, name: 'Blocked rename',
    })).code, 'source_registered');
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
    const externalRegistration = registeredSources.find(source => source.name === 'external-registry.csv');
    const catalogDb = new DatabaseSync(path.join(first, 'project.sqlite'));
    try {
      const seeded = catalogDb.prepare('SELECT dataset_id, schema_json FROM dataset_source_schemas');
      const schemas = new Map(seeded.all().map(row => [row.dataset_id, JSON.parse(row.schema_json)]));
      assert.deepEqual(schemas.get(firstRegistration.id).map(column => column.name), ['local_measure', 'crop']);
      assert.deepEqual(schemas.get(externalRegistration.id).map(column => column.name), ['external_measure', 'crop']);
      catalogDb.prepare('DELETE FROM dataset_source_schemas WHERE dataset_id = ?').run(externalRegistration.id);
    } finally {
      catalogDb.close();
    }
    const chat = await invoke('create_conversation_v1', { projectId: firstId });
    const chatKey = { projectId: firstId, id: chat.id };
    await invoke('set_conversation_context_v1', {
      ...chatKey,
      selections: registeredSources.map(({ id }) => ({ kind: 'dataset', id })),
    });
    const readChatSources = () => invoke('get_conversation_context_state_v1', chatKey);
    const chatSources = (await readChatSources()).selected;
    assert.equal(chatSources.length, 2);
    for (const source of chatSources) {
      assert.equal(source.status, 'current');
      assert.ok(!source.limitations.some(item => item.includes('schema')), JSON.stringify(source));
    }
    const recoveredDb = new DatabaseSync(path.join(first, 'project.sqlite'), { readOnly: true });
    try {
      const recovered = recoveredDb.prepare('SELECT source_fingerprint, schema_json FROM dataset_source_schemas WHERE dataset_id = ?').get(externalRegistration.id);
      assert.equal(recovered.source_fingerprint, externalRegistration.fingerprint);
      assert.deepEqual(JSON.parse(recovered.schema_json).map(column => column.name), ['external_measure', 'crop']);
    } finally {
      recoveredDb.close();
    }
    const result = await invoke('run_analytics', { datasetId: firstRegistration.id, request: { kind: 'rows', limit: 10 } });
    assert.deepEqual(result.columns.map(column => column.name), ['local_measure', 'crop']);
    assert.deepEqual(result.rows, [['711', 'wheat']]);
    assert.equal(result.execution.source_fingerprint, firstRegistration.fingerprint);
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
    fs.writeFileSync(externalCsv, 'external_measure,crop\n833,barley\n');
    assert.equal((await readChatSources()).selected.find(source => source.label === 'external-registry.csv').status, 'stale');
    fs.renameSync(externalCsv, externalCsv + '.moved');
    assert.equal((await readChatSources()).selected.find(source => source.label === 'external-registry.csv').status, 'missing');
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
    assert.equal((await mutationError({ type: 'create_file', parent: firstFiles.root, name: 'wrong-project.txt' })).code, 'project_closed');
    assert.equal(fs.existsSync(path.join(second, 'wrong-project.txt')), false);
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
    await click('[role="dialog"] ' + button('New File'));
    await enterName('narrow-created.txt');
    await dialogAction('Create');
    await waitFor('[role="dialog"] ' + row('narrow-created.txt'));
    await until(() => evaluate('document.querySelectorAll("[role=dialog]").length === 1'), 'narrow create dialog closure');
    assert.equal(fs.statSync(path.join(second, 'narrow-created.txt')).size, 0);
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
    await waitFor(button('New conversation') + ':enabled');
    await click(button('New conversation') + ':enabled');
    const shield = 'button[aria-label^="Conversation authorization:"]';
    await until(() => evaluate(`!!${query(shield + ':enabled')}?.getClientRects().length`), 'visible authorization shield');
    await click(shield);
    try {
      await waitFor('.chat-scope-popover');
    } catch (error) {
      throw Error(error.message + ': ' + await evaluate(`JSON.stringify({ button: ${query(shield)}?.outerHTML, focus: document.activeElement?.outerHTML.slice(0, 240), text: document.body.innerText.slice(-1200) })`));
    }
    await waitForText('Full disclosure');
    const fixtureDiagnostic = await invoke('probe_audit_codex_v1', {});
    assert.equal(fixtureDiagnostic.models[0]?.model, 'fixture-model', 'native fixture intercepts capability IPC');
    await evaluate(`[...${query('.chat-scope-popover')}.querySelectorAll('button')]
      .find(button => button.textContent.trim() === 'Check again')?.click()`);
    await until(() => evaluate(`!!${query('.chat-scope-popover [role="radio"]')}`), 'available fixture authorization');
    assert.equal(await evaluate(`(() => {
      const bounds = ${query('.chat-scope-popover')}.getBoundingClientRect();
      return bounds.width >= 300 && bounds.width <= 320 && bounds.left >= 0 && bounds.right <= innerWidth;
    })()`), true, 'packaged authorization stays inside the narrow WebView');
    await key('Escape');
    await until(() => evaluate('!' + query('.chat-scope-popover')), 'authorization dismissal');
    await until(() => evaluate('document.activeElement === ' + query(shield)), 'authorization focus restoration');
    await click(shield);
    const confirm = '.chat-scope-popover .chat-authorization-primary';
    try {
      await waitFor(confirm + ':disabled');
    } catch (error) {
      throw Error(error.message + ': ' + await evaluate(`(${query('.chat-scope-popover')}?.innerText ?? document.body.innerText).slice(-1400)`));
    }
    const checks = '.chat-scope-popover [role="checkbox"]';
    await until(() => evaluate('document.querySelectorAll(' + JSON.stringify(checks) + ').length === 2'), 'separate consent checkboxes');
    for (const index of [0, 1]) {
      await evaluate(`document.querySelectorAll(${JSON.stringify(checks)})[${index}].focus()`);
      await key('Space');
      await until(() => evaluate(`document.querySelectorAll(${JSON.stringify(checks)})[${index}]?.getAttribute('aria-checked') === 'true'`), 'keyboard consent');
      if (index === 0) await waitFor(confirm + ':disabled');
    }
    await click(confirm + ':enabled');
    await waitForText('20 of 20 requests left');
    await textButton('Revoke authorization');
    await waitFor(button('Conversation authorization: Revoked'));
    console.log('Packaged Windows viewport widths:', normalWidth, narrowWidth, await evaluate('navigator.userAgent'));
    console.log('Project Files, registered Chat schema, and authorization popover native checks passed.');
  } finally {
    socket?.close();
    app.kill();
    await sleep(300);
    if (process.argv.includes('--keep-fixtures')) console.log('Retained test profile:', directory);
    else try { fs.rmSync(directory, { recursive: true, force: true, maxRetries: 4, retryDelay: 200 }); } catch { /* WebView2 may still be leaving its isolated profile. */ }
    for (const fixture of proposals) {
      if (process.argv.includes('--keep-fixtures')) break;
      const root = path.resolve(fixture.root);
      if (!/^dataforge-proposal-[\da-f-]{36}$/i.test(path.basename(root)) || path.dirname(root) !== path.resolve(os.tmpdir()) ||
          path.dirname(path.resolve(fixture.path)) !== root) continue;
      try { fs.rmSync(root, { recursive: true, force: true, maxRetries: 4, retryDelay: 200 }); } catch { /* Disposable fixture. */ }
    }
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
