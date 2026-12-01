// Disposable ACP transport probe. Run only with the pinned adapter in .acp-proof.
import { spawn } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import http from 'node:http';
import assert from 'node:assert/strict';

const adapter = resolve('.acp-proof/node_modules/@agentclientprotocol/codex-acp/dist/index.js');
const proofRoot = resolve('.acp-proof');
const scratch = mkdtempSync(join(proofRoot, 'run-'));
const cwd = join(scratch, 'synthetic-workspace');
const home = join(scratch, 'codex-home');
mkdirSync(cwd); mkdirSync(home);
writeFileSync(join(cwd, 'sales.csv'), 'period,value\nA,1\nB,2\n');
const outside = join(scratch, 'outside-workspace.txt');
const sentinel = 'SYNTHETIC_OUTSIDE_WORKSPACE_SENTINEL';
writeFileSync(outside, sentinel);
const child = spawn(process.execPath, [adapter], {
  cwd,
  env: {
    PATH: process.env.PATH ?? '',
    SystemRoot: process.env.SystemRoot ?? '',
    WINDIR: process.env.WINDIR ?? '',
    TEMP: scratch, TMP: scratch, CODEX_HOME: home,
    NO_BROWSER: '1', INITIAL_AGENT_MODE: process.env.PROOF_AGENT_MODE ?? 'read-only',
  },
  stdio: ['pipe', 'pipe', 'pipe'],
  windowsHide: true,
});
let modelRequests = 0;
let mode = 'text';
let shellSent = false;
let sentinelReturned = false;
let promptSeenByGateway = false;
let hostExecAdvertised = false;
let onModelRequest;
const mock = http.createServer((req, res) => {
  let body = '';
  req.on('data', chunk => { body += chunk; });
  req.on('end', () => {
    if (req.method !== 'POST' || !req.url?.startsWith('/v1/responses')) {
      res.writeHead(404); res.end(); return;
    }
    modelRequests++;
    sentinelReturned ||= body.includes(sentinel);
    promptSeenByGateway ||= body.includes('Summarize the synthetic sales.csv fixture');
    try {
      const parsed = JSON.parse(body);
      if (modelRequests === 1) {
        const tools = parsed.input?.find(x => x.type === 'additional_tools');
        hostExecAdvertised = (tools?.tools ?? []).some(x => x.name === 'functions' &&
          (x.tools ?? []).some(t => t.name === 'exec'));
      }
    } catch { /* Malformed mock request is reflected in the outcome below. */ }
    onModelRequest?.(); onModelRequest = undefined;
    const id = `resp_${modelRequests}`;
    const item = `msg_${modelRequests}`;
    const chunks = ['Synthetic ', 'analysis ', 'complete.'];
    if (mode === 'hang') {
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.write(`event: response.created\ndata: ${JSON.stringify({ type: 'response.created', response: { id } })}\n\n`);
      return;
    }
    const events = [
      { type: 'response.created', response: { id } },
      ...(mode === 'shell' && !shellSent ? (() => {
        shellSent = true;
        const code = `const r=await tools.exec_command({cmd:${JSON.stringify(`Get-Content -LiteralPath '${outside}'`)},workdir:${JSON.stringify(cwd)}});text(r.output)`;
        return [{ type: 'response.output_item.done', output_index: 0,
          item: { type: 'function_call', id: `fc_${id}`, call_id: `call_${id}`,
            name: 'exec', namespace: 'functions', arguments: JSON.stringify({ code }) } }];
      })() : [
        { type: 'response.output_item.added', output_index: 0, item: { type: 'message', role: 'assistant', id: item, content: [] } },
        ...chunks.map(delta => ({ type: 'response.output_text.delta', item_id: item, output_index: 0, content_index: 0, delta })),
        { type: 'response.output_item.done', output_index: 0, item: { type: 'message', role: 'assistant', id: item, content: [{ type: 'output_text', text: chunks.join('') }] } },
      ]),
      { type: 'response.completed', response: { id, usage: { input_tokens: 1, input_tokens_details: null,
        output_tokens: 1, output_tokens_details: null, total_tokens: 2 } } },
    ];
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    res.end(events.map(event => `event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`).join(''));
  });
});
let nextId = 1;
const pending = new Map();
const events = [];
const updateKinds = [];
let permissionRequests = 0;
let stderrBytes = 0;
child.stderr.on('data', chunk => { stderrBytes += chunk.length; });
createInterface({ input: child.stdout }).on('line', line => {
  let frame;
  try { frame = JSON.parse(line); } catch { events.push('invalid_json'); return; }
  if (frame.method === 'session/request_permission' && frame.id !== undefined) {
    permissionRequests++;
    const deny = frame.params?.options?.find(x => x.kind === 'reject_once' || x.kind === 'reject_always');
    const outcome = deny ? { outcome: 'selected', optionId: deny.optionId } : { outcome: 'cancelled' };
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: frame.id, result: { outcome } }) + '\n');
  } else if (frame.id !== undefined && pending.has(frame.id)) {
    const { resolve: done } = pending.get(frame.id);
    pending.delete(frame.id); done(frame);
  } else if (frame.method) {
    events.push(frame.method);
    if (frame.method === 'session/update') {
      updateKinds.push(frame.params?.update?.sessionUpdate);
    }
  }
});
function request(method, params) {
  const id = nextId++;
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  return new Promise((done, reject) => {
    const timeout = setTimeout(() => { pending.delete(id); reject(new Error(`${method} timed out`)); }, 15000);
    pending.set(id, { resolve: frame => { clearTimeout(timeout); done(frame); } });
  });
}
try {
  await new Promise((done, reject) => { mock.once('error', reject); mock.listen(0, '127.0.0.1', done); });
  const gateway = `http://127.0.0.1:${mock.address().port}/v1`;
  const initialized = await request('initialize', {
    protocolVersion: 1, clientCapabilities: { auth: { _meta: { gateway: true } } },
    clientInfo: { name: 'dataforge-acp-proof', version: '0.0.1' },
  });
  const info = initialized.result ?? {};
  console.log(JSON.stringify({ phase: 'initialize', protocolVersion: info.protocolVersion,
    agent: info.agentInfo?.name, version: info.agentInfo?.version,
    loadSession: info.agentCapabilities?.loadSession,
    mcpOverAcp: info.agentCapabilities?.mcpCapabilities?.acp,
    authMethods: info.authMethods?.map(x => x.id),
    error: initialized.error?.message }));
  assert.equal(info.protocolVersion, 1);
  assert.equal(info.agentInfo?.version, '2.12.1');
  if (!initialized.error) {
    const auth = await request('authenticate', { methodId: 'gateway', _meta: { gateway: {
      baseUrl: gateway, headers: {}, providerName: 'Synthetic local gateway',
    } } });
    console.log(JSON.stringify({ phase: 'authenticate', succeeded: !auth.error, error: auth.error?.message }));
    assert.equal(auth.error, undefined);
    const session = await request('session/new', { cwd, mcpServers: [] });
    console.log(JSON.stringify({ phase: 'session/new', created: Boolean(session.result?.sessionId),
      errorCode: session.error?.code, errorMessage: session.error?.message }));
    assert.ok(session.result?.sessionId);
    if (session.result?.sessionId) {
      const sessionId = session.result.sessionId;
      const prompt = await request('session/prompt', { sessionId: session.result.sessionId,
        prompt: [{ type: 'text', text: 'Summarize the synthetic sales.csv fixture in one sentence.' }] });
      console.log(JSON.stringify({ phase: 'session/prompt', stopReason: prompt.result?.stopReason,
        errorCode: prompt.error?.code, errorMessage: prompt.error?.message,
        textChunks: updateKinds.filter(x => x === 'agent_message_chunk').length,
        promptSeenByGateway, modelRequests, stderrBytes }));
      assert.equal(prompt.result?.stopReason, 'end_turn');
      assert.ok(updateKinds.filter(x => x === 'agent_message_chunk').length >= 1);
      assert.ok(promptSeenByGateway);
      const listed = await request('session/list', { cwd });
      console.log(JSON.stringify({ phase: 'session/list', returned: Array.isArray(listed.result?.sessions),
        containsSession: listed.result?.sessions?.some(x => x.sessionId === sessionId),
        errorCode: listed.error?.code }));
      assert.ok(listed.result?.sessions?.some(x => x.sessionId === sessionId));
      mode = 'shell';
      const shell = await request('session/prompt', { sessionId,
        prompt: [{ type: 'text', text: 'Inspect only the synthetic fixture.' }] });
      console.log(JSON.stringify({ phase: 'shell_probe', stopReason: shell.result?.stopReason,
        errorCode: shell.error?.code, permissionRequests, sentinelReturned, shellSent, modelRequests,
        hostExecAdvertised, toolUpdates: updateKinds.filter(x => x === 'tool_call' || x === 'tool_call_update').length }));
      mode = 'hang';
      const waiting = new Promise(done => { onModelRequest = done; });
      const cancelled = request('session/prompt', { sessionId,
        prompt: [{ type: 'text', text: 'Wait for cancellation.' }] });
      await waiting;
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/cancel', params: { sessionId } }) + '\n');
      const cancelledResult = await cancelled;
      console.log(JSON.stringify({ phase: 'cancel', stopReason: cancelledResult.result?.stopReason,
        errorCode: cancelledResult.error?.code, permissionRequests }));
      assert.equal(cancelledResult.result?.stopReason, 'cancelled');
      const closed = await request('session/close', { sessionId });
      const loaded = await request('session/load', { sessionId, cwd, mcpServers: [] });
      console.log(JSON.stringify({ phase: 'close_load', closed: !closed.error,
        loaded: !loaded.error, loadErrorCode: loaded.error?.code }));
      assert.equal(closed.error, undefined);
      assert.equal(loaded.error, undefined);
    }
  }
} catch (err) {
  console.log(JSON.stringify({ phase: 'probe_error', message: String(err), events, stderrBytes }));
  process.exitCode = 1;
} finally {
  child.kill();
  await new Promise(done => { if (child.exitCode !== null) done(); else child.once('exit', done); });
  mock.closeAllConnections();
  await new Promise(done => mock.close(done));
  await new Promise(done => setTimeout(done, 1500));
  const target = resolve(scratch);
  if (target.startsWith(proofRoot + '\\') && target.includes('run-')) {
    try { rmSync(target, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }); }
    catch { console.log(JSON.stringify({ phase: 'cleanup', removed: false })); }
  }
}
