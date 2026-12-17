const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const esbuild = require('esbuild');

const filename = path.resolve(__dirname, '../src/languageHelp.ts');
const compiled = esbuild.transformSync(fs.readFileSync(filename, 'utf8'), { loader: 'ts', format: 'cjs' }).code;
const helpModule = new Module(filename, module);
helpModule.filename = filename;
helpModule.paths = Module._nodeModulePaths(path.dirname(filename));
helpModule._compile(compiled, filename);
const { findCallContext, findHelpSymbol, localSymbolHelp, activeParameter, selectSignature } = helpModule.exports;

function marked(find, language, value) {
  const pos = value.indexOf('|');
  assert.ok(pos >= 0, 'fixture must include a caret');
  return find(language, value.slice(0, pos) + value.slice(pos + 1), pos);
}

function context(language, value) {
  return marked(findCallContext, language, value);
}

function checkCall(language, value, name, argumentIndex, keyword) {
  const actual = context(language, value);
  assert.ok(actual, value);
  assert.equal(actual.name, name, value);
  assert.equal(actual.argumentIndex, argumentIndex, value);
  assert.equal(actual.keyword, keyword, value);
  return actual;
}

checkCall('python', 'round(abs(|', 'abs', 0);
checkCall('python', 'round(abs(1), |', 'round', 1);
checkCall('python', 'round(abs(1|), 2)', 'abs', 0);
checkCall('python', 'round(abs(1)|, 2)', 'round', 0);
checkCall('python', 'print("abc, d|ef", end="!")', 'print', 0);
checkCall('python', 'print("a, \\"b", end = |', 'print', 1, 'end');
checkCall('python', 'print("""a,b ( """, sep = "|")', 'print', 1, 'sep');
checkCall('python', 'print(\n # commented, comma\n sample, flush = |', 'print', 1, 'flush');
checkCall('python', 'print([1, 2], {"key,a": 3}, end=|)', 'print', 2, 'end');
checkCall('python', 'max([1, 2], key=lambda a, b: (a, b)|)', 'max', 1, 'key');
assert.deepEqual(context('python', ' df   .   plot(value, |'), {
  name: 'plot', target: 'df', from: 1, to: 14, argumentIndex: 1, keyword: undefined,
});
assert.equal(context('python', 'def own(pa|ram): pass'), undefined);
assert.equal(context('python', '# abs(1, |'), undefined);
assert.equal(context('python', 'outer(factory().member(|'), undefined);
assert.equal(context('python', 'print("a")|'), undefined);
checkCall('python', 'abs(|)', 'abs', 0);

checkCall('sql', 'select round(abs(|', 'abs', 0);
checkCall('sql', 'SELECT ROUND(ABS(1), |', 'ROUND', 1);
checkCall('sql', 'SELECT ROUND(ABS(1|), 2)', 'ABS', 0);
checkCall('sql', 'SELECT ROUND(ABS(1)|, 2)', 'ROUND', 0);
checkCall('sql', "SELECT COALESCE('a,b', CAST(NULL AS VARCHAR), |", 'COALESCE', 2);
checkCall('sql', "SELECT COALESCE('a''b, c|', 1)", 'COALESCE', 0);
checkCall('sql', 'SELECT round(/*a,b*/ 2, |)', 'round', 1);
checkCall('sql', 'SELECT round(/* a /* nested (, ) */ b */ 2, |)', 'round', 1);
checkCall('sql', 'SELECT concat($inner$a,b,(|inside$inner$, x)', 'concat', 0);
checkCall('sql', 'SELECT ROUND((3 + |2), 1)', 'ROUND', 0);
checkCall('sql', 'SELECT ABS /* comment */ (|)', 'ABS', 0);
checkCall('sql', 'SELECT "ROUND"(1, |)', 'ROUND', 1);
assert.equal(context('sql', 'SELECT sum(1) -- round(|'), undefined);
assert.equal(context('sql', 'SELECT * FROM table WHERE x IN (|)'), undefined);
assert.equal(context('sql', 'SELECT custom.round(1, |)'), undefined);
assert.equal(context('sql', 'SELECT coalesce(custom./* reference */round(1, |), 2)'), undefined);
assert.equal(context('sql', 'SELECT round(1, 2)|'), undefined);

assert.deepEqual(marked(findHelpSymbol, 'python', 'wrap( item.cap|tion )'), { name: 'caption', target: 'item', from: 6, to: 18 });
assert.deepEqual(marked(findHelpSymbol, 'python', 'len|([1])'), { name: 'len', target: null, from: 0, to: 3 });
assert.deepEqual(marked(findHelpSymbol, 'python', 'model.fit|'), { name: 'fit', target: 'model', from: 0, to: 9 });
assert.equal(marked(findHelpSymbol, 'python', 'item.prop.child|'), undefined);
assert.equal(marked(findHelpSymbol, 'python', '# item.cap|tion'), undefined);
assert.equal(marked(findHelpSymbol, 'python', '"item.cap|tion"'), undefined);
assert.deepEqual(marked(findHelpSymbol, 'sql', 'SELECT "RO|UND"(x)'), { name: 'ROUND', target: null, from: 7, to: 14 });
assert.equal(marked(findHelpSymbol, 'sql', "SELECT 'RO|UND'"), undefined);
assert.equal(marked(findHelpSymbol, 'sql', 'SELECT custom.ro|und(x)'), undefined);

const print = localSymbolHelp('python', 'print');
assert.equal(activeParameter(print.signatures[0], 5), 0, 'extra positionals bind to *objects');
assert.equal(activeParameter(print.signatures[0], 0, 'sep'), 1);
assert.equal(activeParameter(print.signatures[0], 3, 'flush'), 4);
assert.equal(activeParameter(print.signatures[0], 0, 'unknown'), -1);
const sorted = localSymbolHelp('python', 'sorted');
assert.equal(activeParameter(sorted.signatures[0], 0), 0);
assert.equal(activeParameter(sorted.signatures[0], 1), -1, 'keyword-only slots are not positional');
assert.equal(activeParameter(sorted.signatures[0], 0, 'iterable'), -1, 'positional-only slots cannot match keywords');
assert.equal(activeParameter(sorted.signatures[0], 0, 'reverse'), 4);
const dict = localSymbolHelp('python', 'dict');
assert.equal(dict.signatures[0].parameters[activeParameter(dict.signatures[0], 0, 'arbitrary')].kind, 'var_keyword');

const range = localSymbolHelp('python', 'range');
assert.equal(selectSignature(range, 0).parameters[0].label, 'stop');
assert.equal(selectSignature(range, 2).parameters[2].label, 'step=1');
const round = localSymbolHelp('sql', 'rouND');
assert.equal(round.name, 'rouND');
assert.equal(round.signatures[0].parameters[activeParameter(round.signatures[0], 1)].label, 'scale = 0');
assert.equal(activeParameter(localSymbolHelp('sql', 'coalesce').signatures[0], 5), 1);
assert.equal(activeParameter(localSymbolHelp('sql', 'row_number').signatures[0], 0), -1);
assert.equal(localSymbolHelp('sql', 'CAST'), undefined);
assert.equal(localSymbolHelp('python', 'len', 'unknown'), undefined);

const notebook = ('x = round(abs(3.14159), 3)\n').repeat(500) + 'result = round(3.14159, ';
const start = performance.now();
for (let index = 0; index < 500; index++) findCallContext('python', notebook, notebook.length);
console.log('Language help context, nested calls, signatures and active parameters passed. 500 cached lookups in ' +
  (performance.now() - start).toFixed(1) + ' ms.');
