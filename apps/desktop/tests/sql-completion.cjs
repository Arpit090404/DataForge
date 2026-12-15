const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const esbuild = require('esbuild');
const { CompletionContext } = require('@codemirror/autocomplete');
const { EditorState } = require('@codemirror/state');

const filename = path.resolve(__dirname, '../src/sqlCompletion.ts');
const compiled = esbuild.transformSync(fs.readFileSync(filename, 'utf8'), { loader: 'ts', format: 'cjs' }).code;
const sqlModule = new Module(filename, module);
sqlModule.filename = filename;
sqlModule.paths = Module._nodeModulePaths(path.dirname(filename));
sqlModule._compile(compiled, filename);
const { createSqlCompletionSource } = sqlModule.exports;

const col = (name, data_type) => ({ name, data_type });
const sales = { name: 'Sales', kind: 'table', schema_key: 'sales-v1', columns: [
  col('customer_id', 'BIGINT'), col('amount', 'DOUBLE'), col('New "status"', 'VARCHAR'), col('group', 'BOOLEAN'),
] };
const customers = { name: 'Customers', kind: 'view', schema_key: 'customers-v1', columns: [
  col('customer_id', 'BIGINT'), col('customer_name', 'VARCHAR'),
] };
const dotted = { name: 'Daily.Sales "file".csv', kind: 'table', schema_key: 'dotted-v1', columns: [col('Order Total', 'DOUBLE')] };
const relations = [sales, customers, dotted, { ...sales, name: 'source' }];
const complete = createSqlCompletionSource(() => relations);

function context(query, explicit = true, readOnly = false) {
  const cursor = query.indexOf('|');
  assert.notEqual(cursor, -1, 'Add a cursor marker to the SQL fixture');
  return new CompletionContext(EditorState.create({
    doc: query.slice(0, cursor) + query.slice(cursor + 1),
    extensions: EditorState.readOnly.of(readOnly),
  }), cursor, explicit);
}

function options(query, explicit = true) {
  return complete(context(query, explicit))?.options ?? [];
}

function accepted(query, label) {
  const ctx = context(query);
  const result = complete(ctx);
  assert.ok(result, 'Missing result for ' + query);
  const item = result.options.find(option => option.label === label);
  assert.ok(item, 'Missing ' + label + ' in ' + result.options.map(option => option.label));
  return ctx.state.sliceDoc(0, result.from) + (item.apply ?? item.label) + ctx.state.sliceDoc(result.to ?? ctx.pos);
}

assert.deepEqual(options('SELECT * FROM |').map(({ label, type }) => [label, type]), [
  ['Sales', 'table'], ['Customers', 'view'], ['Daily.Sales "file".csv', 'table'], ['source', 'table'],
]);
assert.deepEqual(options('SELECT * FROM Sales JOIN cus|', false).map(({ label }) => label), ['Customers']);
assert.deepEqual(options('SELECT * FROM Sales, cus|', false).map(({ label }) => label), ['Customers']);
assert.equal(accepted('SELECT * FROM "Daily.Sales |"', dotted.name), 'SELECT * FROM "Daily.Sales ""file"".csv"');
assert.equal(accepted('SELECT * FROM "Daily.Sales ""fi|"" .csv"', dotted.name), 'SELECT * FROM "Daily.Sales ""file"".csv"');
assert.equal(accepted('SELECT * FROM dai|y.Sales', dotted.name), 'SELECT * FROM "Daily.Sales ""file"".csv".Sales');
assert.equal(accepted('SELECT * FROM cus|tomers c', 'Customers'), 'SELECT * FROM Customers c');
assert.equal(accepted('SELECT amount FROM source WHERE am|', 'amount'), 'SELECT amount FROM source WHERE amount');

assert.deepEqual(options('SELECT s.| FROM Sales AS s', false).map(({ label, detail }) => [label, detail]), sales.columns.map(column => [column.name, column.data_type]));
assert.deepEqual(options('SELECT c.cus| FROM Sales s JOIN Customers C ON s.customer_id = C.customer_id', false).map(({ label }) => label), ['customer_id', 'customer_name']);
assert.deepEqual(options('SELECT customer_i| FROM Sales s JOIN Customers c ON c.customer_id = s.customer_id').filter(item => item.type === 'column').map(item => item.label), ['s.customer_id', 'c.customer_id']);
assert.equal(accepted('SELECT cust| FROM Sales s JOIN Customers c ON c.customer_id = s.customer_id', 'c.customer_id'), 'SELECT c.customer_id FROM Sales s JOIN Customers c ON c.customer_id = s.customer_id');
assert.deepEqual(options('SELECT * FROM Sales s JOIN Customers c USING (customer_|)').map(item => item.label), ['customer_id']);
assert.equal(accepted('SELECT * FROM Sales s JOIN Customers c USING ("cus|")', 'customer_id'), 'SELECT * FROM Sales s JOIN Customers c USING ("customer_id")');
assert.deepEqual(options('SELECT * FROM Sales s JOIN Customers c USING (s.|)'), []);
assert.deepEqual(options('SELECT customer_i| FROM Sales s JOIN (SELECT customer_id FROM Customers) c ON c.customer_id = s.customer_id').filter(item => item.type === 'column').map(item => item.label), ['s.customer_id']);
assert.equal(accepted('SELECT INCLUDE."New ""st|" FROM sales "INCLUDE"', 'New "status"'), 'SELECT INCLUDE."New ""status""" FROM sales "INCLUDE"');
assert.equal(accepted('SELECT "x""z".or| FROM "Daily.Sales ""file"".csv" AS "x""z"', 'Order Total'), 'SELECT "x""z"."Order Total" FROM "Daily.Sales ""file"".csv" AS "x""z"');
assert.equal(accepted('SELECT s.gr| FROM Sales AS s', 'group'), 'SELECT s."group" FROM Sales AS s');
assert.deepEqual(options('SELECT sales.am| FROM sales s').map(({ label }) => label), []);
assert.deepEqual(options('SELECT s.| FROM Customers s JOIN Sales s ON 1=1').map(({ label }) => label), []);
assert.deepEqual(options('SELECT sum(s.am|) FROM Sales s').map(({ label }) => label), ['amount']);
assert.deepEqual(options('SELECT (SELECT c.cus| FROM Customers c) FROM Sales s').map(({ label }) => label), ['customer_id', 'customer_name']);
assert.deepEqual(options('SELECT s.am| FROM Sales s WHERE x IN (SELECT customer_id FROM Customers)').map(({ label }) => label), ['amount']);
assert.deepEqual(options('SELECT c.cus| FROM Customers c; SELECT x.amount FROM Sales x').map(({ label }) => label), ['customer_id', 'customer_name']);
assert.deepEqual(options('SELECT customer_id FROM Customers UNION ALL SELECT s.am| FROM Sales s').map(({ label }) => label), ['amount']);
assert.deepEqual(options('SELECT amount FROM Sales WHERE amount IS DISTINCT FROM am|').filter(item => item.type === 'column').map(({ label }) => label), ['amount']);

assert.equal(options('SELECT su| FROM Sales').find(item => item.label === 'SUM')?.type, 'function');
assert.equal(options('SEL|').find(item => item.label === 'SELECT')?.type, 'keyword');
assert.deepEqual(options('SELECT CAST(amount AS var|) FROM Sales').map(({ label, type }) => [label, type]), [['VARCHAR', 'type']]);
assert.deepEqual(options('SELECT amount::do| FROM Sales').map(({ label, type }) => [label, type]), [['DOUBLE', 'type']]);
assert.equal(complete(context('SELECT | FROM Sales', false)), null);
assert.equal(complete(context('SELECT am| FROM Sales', true, true)), null);
assert.equal(complete(context('SELECT ' + ' '.repeat(20_000) + '| FROM Sales')), null);

for (const sql of [
  "SELECT 'FROM sa|les', amount FROM Sales",
  "SELECT E'escape \\' value|', amount FROM Sales",
  'SELECT $tag$ FROM Sales | $tag$, amount FROM Sales',
  'SELECT /* FROM Sales /* nested */ | */ amount FROM Sales',
  'SELECT amount FROM Sales -- WHERE bill|',
  "SELECT 'open |",
]) assert.deepEqual(options(sql), [], sql);

async function run() {
  let snapshot = [{ ...sales, columns: null }, customers];
  let reads = 0;
  let expectedSignal;
  let release;
  const lazy = createSqlCompletionSource(() => snapshot, (keys, signal) => {
    reads++;
    assert.deepEqual(keys, ['sales-v1']);
    expectedSignal = signal;
    return new Promise(resolve => { release = resolve; });
  });

  assert.ok(lazy(context('SELECT * FROM Sa|')));
  assert.equal(reads, 0, 'No schema fetch is needed for table names');
  const pending = lazy(context('SELECT s.am| FROM Sales s'));
  assert.equal(reads, 1);
  snapshot = [{ ...sales, columns: [col('amount_latest', 'DECIMAL')] }, customers];
  release();
  assert.deepEqual((await pending).options.map(item => [item.label, item.detail]), [['amount_latest', 'DECIMAL']]);
  assert.equal(lazy(context('SELECT s.am| FROM Sales s')).options[0].label, 'amount_latest');
  assert.equal(reads, 1, 'Warm metadata avoids repeat host calls');

  snapshot = [{ ...sales, columns: null }, customers];
  const stale = context('SELECT s.am| FROM Sales s');
  const old = lazy(stale);
  // CodeMirror clears listeners when an edited document, editor or menu invalidates the request.
  for (const listener of stale.abortListeners) listener();
  snapshot = [{ ...sales, columns: [col('amount_foreign_project', 'DECIMAL')] }];
  release();
  assert.equal(expectedSignal.aborted, true);
  assert.equal(await old, null);

  const largeCatalog = Array.from({ length: 256 }, (_, index) => ({
    name: 'table_' + index, kind: 'table', schema_key: 'key-' + index,
    columns: Array.from({ length: 128 }, (_, column) => col('field_' + column, 'BIGINT')),
  }));
  const large = createSqlCompletionSource(() => largeCatalog);
  const warm = context('SELECT table_150.field_12| FROM table_150');
  const start = performance.now();
  for (let index = 0; index < 200; index++) assert.ok(large(warm)?.options.length);
  const duration = performance.now() - start;
  assert.equal(large(context('SELECT * FROM table_|')).options.length, 100);
  console.log('SQL completion contexts, quoting, refresh/cancellation, and bounded warm requests passed. 200 warm requests in ' +
    duration.toFixed(1) + ' ms.');
}

run().catch(error => { console.error(error); process.exitCode = 1; });
