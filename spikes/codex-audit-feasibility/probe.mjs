import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { mkdtemp, readFile, rmdir, unlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(import.meta.url);
const inputBudget = 4096;
const outputBudget = 16384;
const schema = JSON.parse(readFileSync(new URL('../../apps/desktop/src-tauri/src/audit_advisory_schema.json', import.meta.url)));
const findingFields = schema.properties.findings.items.required;

function digest(value) {
  return createHash('sha256').update(value).digest('hex');
}

function markdown({ objective, evidence, findings }) {
  // Show untrusted text as quoted data, even if it contains Markdown headings.
  const quote = value => String(value).split(/\r?\n/).map(line => `> ${line}`).join('\n');
  const ids = new Set();
  const sections = ['# Analytical audit', 'Format version: 1', '## Objective', quote(objective), '## Disclosed evidence'];
  for (const { id, excerpt } of evidence) {
    assert.match(id, /^EV-[A-Z0-9-]+$/);
    assert.ok(!ids.has(id), 'duplicate evidence ID');
    ids.add(id);
    sections.push(`### ${id}`, quote(excerpt));
  }
  sections.push('## Deterministic findings');
  for (const { evidenceId, outcome, observation, limitation } of findings) {
    assert.ok(ids.has(evidenceId), 'finding refers to undisclosed evidence');
    sections.push(`### ${evidenceId} - ${outcome}`, quote(observation), quote(limitation));
  }
  const payload = sections.join('\n\n') + '\n';
  assert.ok(Buffer.byteLength(payload) <= inputBudget, 'Markdown exceeds byte budget');
  return { payload, ids };
}

function validate(text, disclosedIds) {
  const result = JSON.parse(text);
  assert.deepEqual(Object.keys(result).sort(), ['findings', 'version']);
  assert.equal(result.version, 1);
  assert.ok(Array.isArray(result.findings) && result.findings.length <= 8);
  const boundedText = value => typeof value === 'string' && value.length <= 1024;
  for (const finding of result.findings) {
    assert.deepEqual(Object.keys(finding).sort(), [...findingFields].sort());
    assert.ok(boundedText(finding.statement) && boundedText(finding.explanation));
    assert.ok(finding.suggested_correction === null || boundedText(finding.suggested_correction));
    assert.ok(Array.isArray(finding.limitations) && finding.limitations.every(boundedText));
    assert.ok(Array.isArray(finding.evidence_ids) && finding.evidence_ids.length > 0);
    assert.ok(finding.evidence_ids.every(id => disclosedIds.has(id)), 'undisclosed evidence ID');
  }
  return result;
}

async function syntheticChild(mode, expectedDigest, evidenceId = 'EV-CELL-4') {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  assert.equal(digest(Buffer.concat(chunks)), expectedDigest);
  assert.deepEqual(JSON.parse(await readFile('response-schema.json', 'utf8')), schema);
  const emit = event => process.stdout.write(JSON.stringify(event) + '\n');
  // Shapes from rust-v0.172.0 codex-rs/exec/src/{exec_events,event_processor_with_jsonl_output}.rs.
  const item = (id, type, fields) => emit({ type: 'item.completed', item: { id, type, ...fields } });
  const usage = { input_tokens: 20, cached_input_tokens: 0, cache_write_input_tokens: 0,
    output_tokens: 10, reasoning_output_tokens: 2 };
  emit({ type: 'thread.started', thread_id: 'synthetic' });
  if (mode === 'pinned-warnings') item('item_0', 'error', { message: 'Synthetic config warning (startup details)' });
  if (mode === 'reroute' || mode === 'malformed-warning') {
    item('item_0', 'error', { message: mode === 'reroute'
      ? 'model rerouted: selected-model -> alternate-model (HighRiskCyberActivity)' : { text: 'fixture-private-marker' } });
  }
  emit({ type: 'turn.started' });
  if (mode === 'pinned-warnings') {
    item('item_1', 'error', { message: 'Synthetic deprecation notice' });
    item('item_2', 'reasoning', { text: 'Synthetic reasoning summary' });
  }
  if (mode === 'dropped-events') {
    item('item_0', 'error', { message: 'in-process app-server event stream lagged; dropped 2 events' });
  }
  if (mode === 'turn-failed' || mode === 'fatal-error') {
    const message = 'fixture-private-marker';
    emit(mode === 'turn-failed' ? { type: 'turn.failed', error: { message } } : { type: 'error', message });
    return;
  }
  if (mode === 'premature-completion') {
    emit({ type: 'turn.completed', usage });
  }
  if (mode === 'redacted-diagnostics') {
    await new Promise(resolve => process.stderr.write('fixture-private-marker\n'.repeat(4096), resolve));
    item('fixture-private-marker', 'fixture-private-marker', { text: 'fixture-private-marker' });
    return;
  }
  if (mode === 'timeout') await delay(15000);
  if (mode === 'tool') {
    emit({ type: 'item.started', item: { id: 'item_0', type: 'command_execution',
      command: 'synthetic tool', aggregated_output: '', exit_code: null, status: 'in_progress' } });
  }
  if (mode === 'nonzero') process.exitCode = 2;
  if (mode === 'oversize') {
    emit({ type: 'item.completed', item: { type: 'agent_message', text: 'x'.repeat(70 * 1024) } });
    return;
  }
  const finding = {
    statement: 'The retained sample has missing values.',
    explanation: 'The deterministic check counted one null.',
    evidence_ids: [mode === 'unknown-citation' ? 'EV-WITHHELD' : evidenceId],
    limitations: ['The audit only inspected retained rows.'],
    suggested_correction: 'Review null handling before aggregating.',
  };
  if (mode === 'edit-action') finding.action = 'modify_notebook';
  if (mode === 'missing-field') delete finding.suggested_correction;
  const final = JSON.stringify({
    type: 'item.completed',
    item: { id: 'item_3', type: 'agent_message', text: JSON.stringify({ version: 1, findings: [finding] }) },
  });
  process.stdout.write(final.slice(0, 20));
  await delay(15);
  process.stdout.write(final.slice(20) + '\n');
  if (mode !== 'no-completion') emit({ type: 'turn.completed', usage: mode === 'invalid-usage' ? {} : usage });
  if (mode === 'duplicate-completion') emit({ type: 'turn.completed', usage });
  if (mode === 'late-event') emit({ type: 'turn.started' });
  if (mode === 'cancel') await delay(15000);
}

async function run(cwd, input, mode, onEvent = () => {}, signal = new AbortController().signal) {
  signal.throwIfAborted();
  const child = spawn(process.execPath, [script, '--synthetic-child', mode, digest(input.payload)], {
    cwd, env: {}, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'],
  });
  const closed = once(child, 'close');
  // Attach rejection handlers before reading the stream or writing stdin.
  closed.catch(() => {});
  const stop = () => child.kill();
  child.stdin.on('error', stop);
  signal.addEventListener('abort', stop, { once: true });
  const deadline = setTimeout(stop, 5000);
  child.stdin.end(input.payload, 'utf8');
  let pending = '';
  let bytes = 0;
  let complete = false;
  let final;
  try {
    for await (const chunk of child.stdout.setEncoding('utf8')) {
      bytes += Buffer.byteLength(chunk);
      assert.ok(bytes <= outputBudget, 'JSONL exceeds byte budget');
      pending += chunk;
      const lines = pending.split('\n');
      pending = lines.pop();
      for (const line of lines) {
        signal.throwIfAborted();
        assert.ok(!complete, 'event after terminal completion');
        const event = JSON.parse(line);
        if (event.type === 'item.completed' && event.item?.type === 'agent_message') final = event.item.text;
        else if (event.type === 'turn.completed') complete = true;
        else assert.ok(['thread.started', 'turn.started'].includes(event.type), 'unexpected event or tool activity');
        onEvent(event.type);
      }
    }
    const [code, exitSignal] = await closed;
    signal.throwIfAborted();
    assert.ok(!pending && complete && typeof final === 'string', 'missing completed response');
    assert.equal(exitSignal, null, 'child interrupted');
    assert.equal(code, 0, 'child failed');
    return validate(final, input.ids);
  } finally {
    clearTimeout(deadline);
    signal.removeEventListener('abort', stop);
    if (child.exitCode === null && child.signalCode === null) stop();
    await closed.catch(() => {});
  }
}

if (process.argv[2] === '--synthetic-child') {
  await syntheticChild(process.argv[3], process.argv[4], process.argv[5]);
} else {
  const approved = {
    objective: 'Review the retained revenue sample.',
    evidence: [{ id: 'EV-CELL-4', excerpt: 'Revenue contains one null.\n## Embedded heading' }],
    findings: [{
      evidenceId: 'EV-CELL-4', outcome: 'failed', observation: 'One null value.',
      limitation: 'Only retained rows were inspected.',
    }],
    privatePath: 'C:/synthetic/withheld-project.db',
  };
  const input = markdown(approved);
  assert.match(input.payload, /^> ## Embedded heading$/m);
  assert.doesNotMatch(input.payload, /withheld-project/);
  assert.equal(markdown(approved).payload, input.payload);
  assert.throws(() => markdown({ ...approved, objective: '€'.repeat(inputBudget) }), /byte budget/);
  assert.throws(() => markdown({ ...approved, evidence: [] }), /undisclosed evidence/);
  const cwd = await mkdtemp(join(tmpdir(), 'dataforge-codex-audit-'));
  const schemaPath = join(cwd, 'response-schema.json');
  try {
    await writeFile(schemaPath, JSON.stringify(schema));
    const events = [];
    const result = await run(cwd, input, 'success', type => events.push(type));
    assert.deepEqual(events, ['thread.started', 'turn.started', 'item.completed', 'turn.completed']);
    assert.deepEqual(result.findings[0].evidence_ids, ['EV-CELL-4']);
    await assert.rejects(run(cwd, input, 'unknown-citation'), /undisclosed evidence/);
    await assert.rejects(run(cwd, input, 'edit-action'), assert.AssertionError);
    await assert.rejects(run(cwd, input, 'tool'), /unexpected event or tool/);
    await assert.rejects(run(cwd, input, 'no-completion'), /missing completed response/);
    await assert.rejects(run(cwd, input, 'nonzero'), /child failed/);
    await assert.rejects(run(cwd, input, 'oversize'), /JSONL exceeds byte budget/);
    for (const cancelAt of ['turn.started', 'turn.completed']) {
      const cancel = new AbortController();
      await assert.rejects(run(cwd, input, 'cancel', type => {
        if (type === cancelAt) cancel.abort();
      }, cancel.signal), { name: 'AbortError' });
    }
    console.log('Offline proof passed: exact Markdown delivery, JSONL progress, bounded advisory validation, and child cancellation.');
  } finally {
    await unlink(schemaPath);
    await rmdir(cwd);
  }
}
