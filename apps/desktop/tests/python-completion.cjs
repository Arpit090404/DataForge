const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const { transformSync } = require('esbuild');
const { CompletionContext } = require('@codemirror/autocomplete');
const { EditorState } = require('@codemirror/state');
const { pythonLanguage } = require('@codemirror/lang-python');

const filename = path.resolve(__dirname, '../src/pythonCompletion.ts');
const compiled = transformSync(fs.readFileSync(filename, 'utf8'), { loader: 'ts', format: 'cjs' }).code;
const pythonModule = new Module(filename, module);
pythonModule.filename = filename;
pythonModule.paths = Module._nodeModulePaths(path.dirname(filename));
pythonModule._compile(compiled, filename);
const { createPythonCompletionSource } = pythonModule.exports;

function context(code, explicit = true, readOnly = false, view) {
  const pos = code.indexOf('|');
  assert.notEqual(pos, -1);
  const state = EditorState.create({
    doc: code.slice(0, pos) + code.slice(pos + 1),
    selection: { anchor: pos },
    extensions: [pythonLanguage, EditorState.readOnly.of(readOnly)],
  });
  if (view) view.state = state;
  return new CompletionContext(state, pos, explicit, view);
}

function accepts(request, result, label) {
  const item = result?.options.find(option => option.label === label);
  assert.ok(item, 'Missing completion ' + label + ' for ' + request.state.doc.toString());
  return request.state.sliceDoc(0, result.from) + (item.apply ?? item.label) + request.state.sliceDoc(result.to ?? request.pos);
}

const completeStatic = createPythonCompletionSource();
const lookup = (code, label) => completeStatic(context(code))?.options.find(option => option.label === label);

assert.equal(lookup('ret|', 'return')?.type, 'keyword');
assert.equal(lookup('prin|', 'print')?.detail, 'Built-in');
assert.equal(lookup('IndexEr|', 'IndexError')?.type, 'type');
assert.equal(lookup('!python prin|', 'print'), undefined);
assert.equal(lookup('%%bash\nprin|', 'print'), undefined);
assert.equal(lookup('import package.prin|', 'print'), undefined);
assert.equal(lookup('import pandas as pd\np|', 'pd')?.type, 'module');
assert.equal(lookup('import os.path, pathlib as paths\npat|', 'paths')?.type, 'module');
assert.equal(lookup('from pandas import DataFrame as Data, Series\nd = Da|', 'Data')?.detail, 'Local');
assert.equal(lookup('def total(rows):\n    return r|', 'rows')?.detail, 'Local');
assert.equal(lookup('def total(rows):\n    inside_name = rows\nout = ins|', 'inside_name'), undefined);
assert.equal(lookup('def total(rows):\n    return rows\ncalc = tot|', 'total')?.type, 'function');
assert.equal(lookup('regions: str = "West"\nreg|', 'regions')?.type, 'variable');
assert.equal(lookup('left, (right, middle) = values\nmid|', 'middle')?.detail, 'Local');
assert.equal(lookup('x = y = paired\ny|', 'y')?.detail, 'Local');
assert.equal(lookup('for visit, store_name in items:\n    st|', 'store_name')?.detail, 'Local');
assert.equal(lookup('with borrow() as resource:\n    re|', 'resource')?.detail, 'Local');
assert.equal(lookup('try:\n    f()\nexcept ValueError as problem:\n    pro|', 'problem')?.detail, 'Local');
assert.equal(lookup('try:\n    f()\nexcept ValueError as problem:\n    pass\npro|', 'problem'), undefined);
assert.equal(lookup('price = 4\ncandidate = pr|ice', 'price')?.detail, 'Local');
assert.equal(lookup('city = 4\n# ci|', 'city'), undefined);
assert.equal(lookup("city = 'ci|ty'", 'city'), undefined);
assert.equal(lookup('city = 4\nf"{ci|}"', 'city'), undefined);
assert.equal(completeStatic(context('(|)', false)), null);

async function runtimeChecks() {
  const reads = [];
  const complete = createPythonCompletionSource(async query => {
    reads.push(query);
    if (query.kind === 'names') return [{ name: 'payments', kind: 'variable' }, { name: 'pandas', kind: 'module' }];
    if (query.kind === 'members') return [{ name: 'groupby', kind: 'method' }, { name: 'shape', kind: 'property' }];
    return [{ name: 'order_id', kind: 'column' }, { name: "Store 'name'", kind: 'column' }, { name: 'he said "yes"', kind: 'column' }];
  });

  const names = await complete(context('pa|'));
  assert.deepEqual(names.options.map(({ label, type }) => [label, type]).slice(0, 2), [['payments', 'variable'], ['pandas', 'module']]);
  assert.deepEqual(reads.pop(), { kind: 'names', prefix: 'pa' });

  const member = context('¡\nframe.gr|p');
  const memberResult = await complete(member);
  assert.equal(accepts(member, memberResult, 'groupby'), '¡\nframe.groupby');
  assert.deepEqual(reads.pop(), { kind: 'members', name: 'frame', prefix: 'gr' });
  assert.equal((await complete(context('pd.|'))).options.find(option => option.label === 'shape').type, 'property');

  const column = context("frame['Store|']");
  const columnResult = await complete(column);
  assert.equal(accepts(column, columnResult, "Store 'name'"), "frame['Store \\'name\\'']");
  assert.deepEqual(reads.pop(), { kind: 'columns', name: 'frame', prefix: 'Store' });

  const double = context('frame["he|"]');
  assert.equal(accepts(double, await complete(double), 'he said "yes"'), 'frame["he said \\"yes\\""]');
  const bare = context('frame[|]');
  assert.equal(accepts(bare, await complete(bare), 'order_id'), "frame['order_id']");
  const partial = context("frame['order|");
  assert.equal(accepts(partial, await complete(partial), 'order_id'), "frame['order_id'");
  const escaped = context("frame['Store \\'n|");
  assert.equal(accepts(escaped, await complete(escaped), "Store 'name'"), "frame['Store \\'name\\''");

  const count = reads.length;
  for (const code of ['factory().gr|', 'report.frame.gr|', 'report[0].gr|', 'factory()["he|"]', 'frame[["he|"]]', 'frame[0,"he|"]',
    'frame["he|" + another]', 'frame[f"he|"]', 'frame[r"he|"]', 'f"{frame.gr|}"', '# frame.gr|', "'frame.gr|'", '!echo frame.gr|']) {
    assert.equal(await complete(context(code)), null, code);
  }
  assert.equal(await complete(context('frame.gr|', true, true)), null);
  assert.equal(reads.length, count, 'Strings, comments, and computed targets should not reach the runtime');

  const offline = createPythonCompletionSource(async () => { throw Error('disconnected'); });
  assert.equal((await offline(context('prin|'))).options[0].label, 'print');

  let release;
  let signal;
  const delayed = createPythonCompletionSource((_, requestSignal) => {
    signal = requestSignal;
    return new Promise(resolve => { release = resolve; });
  });

  const abortedContext = context('frame.gr|');
  const aborted = delayed(abortedContext);
  await Promise.resolve();
  for (const listener of abortedContext.abortListeners) listener();
  assert.equal(await aborted, null);
  assert.equal(signal.aborted, true);
  release([{ name: 'groupby', kind: 'method' }]);

  const view = {};
  const moving = context('frame.gr|', true, false, view);
  const oldCursor = delayed(moving);
  await Promise.resolve();
  view.state = moving.state.update({ selection: { anchor: 0 } }).state;
  release([{ name: 'groupby', kind: 'method' }]);
  assert.equal(await oldCursor, null);

  const deadline = await delayed(context('prin|'));
  assert.equal(deadline.options[0].label, 'print');
  assert.equal(signal.aborted, true);
  release([]);

  const bench = context('value = 1\n'.repeat(400) + 'va|');
  const begin = performance.now();
  for (let index = 0; index < 100; index++) assert.equal(completeStatic(bench).options[0].label, 'value');
  console.log('Python completion context, quoting, static fallback, timeout and stale-response checks passed. 100 static lookups in ' +
    (performance.now() - begin).toFixed(1) + ' ms.');
}

runtimeChecks().catch(error => { console.error(error); process.exitCode = 1; });
