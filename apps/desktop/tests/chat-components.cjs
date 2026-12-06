const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const chromePath = process.env.PROGRAMFILES + '/Google/Chrome/Application/chrome.exe';
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-chat-'));
const chrome = spawn(chromePath, [
  '--headless=new', '--disable-gpu', '--no-first-run', '--disable-extensions',
  '--window-size=1440,900', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
], { stdio: 'ignore', windowsHide: true });
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

async function inspect() {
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
  const socket = new WebSocket(tabs[0].webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, { once: true });
    socket.addEventListener('error', reject, { once: true });
  });
  let id = 0;
  const pending = new Map();
  socket.addEventListener('message', event => {
    const response = JSON.parse(event.data);
    const resolve = pending.get(response.id);
    if (resolve) {
      pending.delete(response.id);
      resolve(response);
    }
  });
  const call = (method, params = {}) => new Promise(resolve => {
    const requestId = ++id;
    pending.set(requestId, resolve);
    socket.send(JSON.stringify({ id: requestId, method, params }));
  });
  await call('Page.enable');

  for (const mode of ['empty', 'attachments&actions-menu', 'attachments&tile', 'attachments', 'blocked', 'disclosure', 'replace', 'cancel', 'failed', 'preflight']) {
    const url = `http://127.0.0.1:1420/tests/conversation-provider-preview.html?${mode}&verify`;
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
    if (result?.status !== 'passed') throw Error(`${mode}: ${result?.failure ?? 'timed out'}`);
    process.stdout.write(`${mode}: passed\n`);
    if (mode === 'attachments&tile' || mode === 'attachments&actions-menu') {
      const image = await call('Page.captureScreenshot', { format: 'png' });
      const screenshot = path.join(os.tmpdir(), mode === 'attachments&tile' ? 'dataforge-chat-attachment.png' : 'dataforge-chat-actions-menu.png');
      fs.writeFileSync(screenshot, Buffer.from(image.result.data, 'base64'));
      process.stdout.write(`Attachment screenshot: ${screenshot}\n`);
    }
  }
  socket.close();
}

inspect().catch(error => {
  process.stderr.write(`${error}\n`);
  process.exitCode = 1;
}).finally(() => chrome.kill());
