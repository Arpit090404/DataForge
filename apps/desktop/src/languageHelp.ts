import { pythonLanguage } from '@codemirror/lang-python';
import { PostgreSQL } from '@codemirror/lang-sql';

export type HelpLanguage = 'python' | 'sql';
export type ParameterKind = 'positional_only' | 'positional_or_keyword' | 'keyword_only' | 'var_positional' | 'var_keyword';
export type HelpParameter = { label: string; name?: string; kind?: ParameterKind };
export type FunctionSignature = { parameters: readonly HelpParameter[] };
export type SymbolHelp = { name: string; description?: string; signatures: readonly FunctionSignature[] };
export type HelpSymbol = { name: string; target: string | null; from: number; to: number };
export type CallContext = HelpSymbol & { argumentIndex: number; keyword?: string };

type ParseTree = ReturnType<typeof pythonLanguage.parser.parse>;
type SyntaxNode = ParseTree['topNode'];

const MAX_SOURCE_LENGTH = 20_000;
const parsed = new Map<HelpLanguage, { source: string; tree: ParseTree }>();
const identifier = /^[_\p{ID_Start}][_\p{ID_Continue}]*$/u;
const sqlIdentifier = /^[_\p{L}][_\p{L}\p{M}\p{N}$]*$/u;
const nonCallableSqlWords = new Set('ALL AND ANY AS BETWEEN BY CASE CHECK DISTINCT ELSE END EXISTS FILTER FOR FROM GROUP HAVING IN JOIN LIMIT NOT ON OR ORDER OVER PARTITION QUALIFY ROWS SELECT SOME THEN USING VALUES WHEN WHERE WINDOW WITH'.split(' '));
const ignoredSqlTokens = new Set(['LineComment', 'BlockComment']);

function parse(language: HelpLanguage, source: string) {
  if (source.length > MAX_SOURCE_LENGTH) return;
  const previous = parsed.get(language);
  if (previous?.source === source) return previous.tree;
  const parser = language === 'python' ? pythonLanguage.parser : PostgreSQL.language.parser;
  const tree = parser.parse(source);
  parsed.set(language, { source, tree });
  return tree;
}

function nodeText(source: string, node: SyntaxNode) {
  return source.slice(node.from, node.to);
}

function pythonSymbol(source: string, node: SyntaxNode | null): HelpSymbol | undefined {
  if (node?.name === 'VariableName') {
    const name = nodeText(source, node);
    if (identifier.test(name)) return { name, target: null, from: node.from, to: node.to };
  }
  if (node?.name !== 'MemberExpression') return;
  const targetNode = node.firstChild;
  const dot = targetNode?.nextSibling;
  const member = dot?.nextSibling;
  if (targetNode?.name !== 'VariableName' || dot?.name !== '.' || member?.name !== 'PropertyName') return;
  const target = nodeText(source, targetNode);
  const name = nodeText(source, member);
  if (identifier.test(target) && identifier.test(name)) {
    return { name, target, from: targetNode.from, to: member.to };
  }
}

function previousSqlToken(node: SyntaxNode) {
  let previous = node.prevSibling;
  while (previous && ignoredSqlTokens.has(previous.name)) previous = previous.prevSibling;
  return previous;
}

function sqlSymbol(source: string, node: SyntaxNode | null): HelpSymbol | undefined {
  if (!node || !['Identifier', 'QuotedIdentifier', 'Keyword', 'Builtin'].includes(node.name)) return;
  const previous = previousSqlToken(node);
  if (previous && nodeText(source, previous) === '.') return;
  const raw = nodeText(source, node);
  const quoted = raw.startsWith('"') && raw.endsWith('"');
  const name = quoted ? raw.slice(1, -1).replaceAll('""', '"') : raw;
  if (!sqlIdentifier.test(name) || (!quoted && nonCallableSqlWords.has(name.toUpperCase()))) return;
  return { name, target: null, from: node.from, to: node.to };
}

function inArguments(node: SyntaxNode, pos: number) {
  return node.firstChild?.name === '(' && pos >= node.firstChild.to &&
    (node.lastChild?.name === ')' ? pos <= node.lastChild.from : pos <= node.to);
}

function argumentsAt(language: HelpLanguage, source: string, node: SyntaxNode, pos: number) {
  let argumentIndex = 0;
  let first: SyntaxNode | null = null;
  for (let child = node.firstChild?.nextSibling; child && child.to <= pos; child = child.nextSibling) {
    if (nodeText(source, child) === ',') {
      argumentIndex++;
      first = null;
    } else if (!first && !['Comment', 'LineComment', 'BlockComment'].includes(child.name)) {
      first = child;
    }
  }
  const assignment = first?.nextSibling;
  const keyword = language === 'python' && first?.name === 'VariableName' && assignment?.name === 'AssignOp' &&
    assignment.to <= pos && nodeText(source, assignment) === '=' ? nodeText(source, first) : undefined;
  return { argumentIndex, keyword };
}

export function findCallContext(language: HelpLanguage, source: string, pos: number): CallContext | undefined {
  if (pos < 0 || pos > source.length) return;
  const tree = parse(language, source);
  for (let node = tree?.resolveInner(pos, -1); node; node = node.parent ?? undefined) {
    if (language === 'python' && node.name === 'ArgList' && node.parent?.name === 'CallExpression' && inArguments(node, pos)) {
      const symbol = pythonSymbol(source, node.parent.firstChild);
      return symbol && { ...symbol, ...argumentsAt(language, source, node, pos) };
    }
    if (language === 'sql' && node.name === 'Parens' && inArguments(node, pos)) {
      const callee = previousSqlToken(node);
      const symbol = sqlSymbol(source, callee);
      if (symbol) return { ...symbol, ...argumentsAt(language, source, node, pos) };
      const previous = callee && previousSqlToken(callee);
      if (callee?.name === 'CompositeIdentifier' || (previous && nodeText(source, previous) === '.')) return;
    }
  }
}

export function findHelpSymbol(language: HelpLanguage, source: string, pos: number): HelpSymbol | undefined {
  if (pos < 0 || pos > source.length) return;
  const tree = parse(language, source);
  if (!tree) return;
  for (const bias of [-1, 1] as const) {
    const node = tree.resolveInner(pos, bias);
    const symbol = language === 'sql' ? sqlSymbol(source, node) :
      node.name === 'PropertyName' ? pythonSymbol(source, node.parent) : pythonSymbol(source, node);
    if (symbol && pos >= symbol.from && pos <= symbol.to) return symbol;
  }
}

// DuckDB 1.4 metadata uses the documented scalar or aggregate form. SQL grammar forms
// such as CAST and EXTRACT are deliberately excluded from comma-based parameter hints.
// https://duckdb.org/docs/lts/sql/functions/overview
const duckdb = new Map<string, SymbolHelp>();
function sqlHelp(name: string, description: string, ...parameters: string[]) {
  const args: HelpParameter[] = parameters.map(label => label === '...' ? { label, kind: 'var_positional' } : { label });
  duckdb.set(name, { name, description, signatures: [{ parameters: args }] });
}
sqlHelp('ABS', 'Returns the magnitude of a number.', 'number');
sqlHelp('AVG', 'Averages the non-NULL values in a group.', 'expression');
sqlHelp('CEIL', 'Rounds up to the nearest integer.', 'number');
sqlHelp('COALESCE', 'Returns the first argument that is not NULL.', 'expression', '...');
sqlHelp('CONCAT', 'Joins strings and skips NULL arguments.', 'string', '...');
sqlHelp('COUNT', 'Counts non-NULL values. Use * to count every row.', 'expression');
sqlHelp('DATE_PART', 'Reads the requested part from a temporal value.', 'part', 'value');
sqlHelp('DATE_TRUNC', 'Truncates a temporal value to the requested precision.', 'part', 'value');
sqlHelp('FLOOR', 'Rounds down to the nearest integer.', 'number');
sqlHelp('GREATEST', 'Returns the largest of the supplied values.', 'value', '...');
sqlHelp('LAG', 'Reads an earlier row in the window.', 'expression', 'offset = 1', 'default = NULL');
sqlHelp('LEAD', 'Reads a later row in the window.', 'expression', 'offset = 1', 'default = NULL');
sqlHelp('LEAST', 'Returns the smallest of the supplied values.', 'value', '...');
sqlHelp('LENGTH', 'Returns the number of characters in a string.', 'string');
sqlHelp('LIST', 'Collects values in a group into a list.', 'expression');
sqlHelp('LOWER', 'Converts text to lowercase.', 'string');
sqlHelp('MAX', 'Returns the maximum value, or the largest n values when n is supplied.', 'expression', 'n (optional)');
sqlHelp('MEDIAN', 'Returns the middle value of the non-NULL inputs.', 'expression');
sqlHelp('MIN', 'Returns the minimum value, or the smallest n values when n is supplied.', 'expression', 'n (optional)');
sqlHelp('NULLIF', 'Returns NULL when the two values are equal.', 'value', 'other');
sqlHelp('QUANTILE_CONT', 'Computes an interpolated quantile for the requested fraction.', 'expression', 'fraction');
sqlHelp('REGEXP_MATCHES', 'Tests whether text contains a match for the regular expression.', 'string', 'pattern', 'options (optional)');
sqlHelp('ROUND', 'Rounds to the requested number of decimal places.', 'number', 'scale = 0');
sqlHelp('ROW_NUMBER', 'Numbers rows in the current window from 1.');
sqlHelp('STRING_AGG', 'Joins the non-NULL strings in a group with a separator.', 'string', 'separator (optional)');
sqlHelp('SUBSTRING', 'Extracts text using a one-based starting position.', 'string', 'start', 'length (optional)');
sqlHelp('SUM', 'Adds the non-NULL values in a group.', 'expression');
sqlHelp('UPPER', 'Converts text to uppercase.', 'string');

// Concise built-in descriptions based on the documented Python 3 call forms.
// https://docs.python.org/3.11/library/functions.html
const python = new Map<string, SymbolHelp>();
function pythonHelp(name: string, description: string, ...signatures: HelpParameter[][]) {
  python.set(name, { name, description, signatures: signatures.map(parameters => ({ parameters })) });
}
const positional = (name: string, label = name): HelpParameter => ({ name, label, kind: 'positional_only' });
const keyword = (name: string, label: string): HelpParameter => ({ name, label, kind: 'keyword_only' });
const both = (name: string, label = name): HelpParameter => ({ name, label, kind: 'positional_or_keyword' });
const rest = (name: string): HelpParameter => ({ name, label: '*' + name, kind: 'var_positional' });
const slash: HelpParameter = { label: '/' };
const star: HelpParameter = { label: '*' };
pythonHelp('abs', 'Returns the absolute value of a number.', [positional('x'), slash]);
pythonHelp('all', 'Checks that every item is true, including for an empty iterable.', [positional('iterable'), slash]);
pythonHelp('any', 'Checks whether at least one item is true.', [positional('iterable'), slash]);
pythonHelp('bool', 'Converts a value to true or false.', [positional('x', 'x=False'), slash]);
const namedItems: HelpParameter = { name: 'kwargs', label: '**kwargs', kind: 'var_keyword' };
pythonHelp('dict', 'Creates a dictionary from a mapping, key-value pairs, or named items.',
  [namedItems], [positional('mapping_or_pairs'), slash, namedItems]);
pythonHelp('enumerate', 'Yields an index and value for each item.', [both('iterable'), both('start', 'start=0')]);
pythonHelp('float', 'Converts a number or numeric string to floating point.', [positional('x', 'x=0.0'), slash]);
pythonHelp('int', 'Converts a number or string to an integer.', [positional('x', 'x=0'), slash], [positional('string'), slash, both('base', 'base=10')]);
pythonHelp('isinstance', 'Checks whether an object is an instance of a type.', [positional('object'), positional('classinfo'), slash]);
pythonHelp('iter', 'Returns an iterator, optionally calling a function until a sentinel is returned.',
  [positional('iterable'), slash], [positional('callable'), positional('sentinel'), slash]);
pythonHelp('len', 'Returns the number of items in an object.', [positional('object'), slash]);
pythonHelp('list', 'Creates a mutable list from an iterable.', [positional('iterable', 'iterable=()'), slash]);
pythonHelp('map', 'Applies a callable to successive items from the iterables.', [positional('function'), positional('iterable'), slash, rest('iterables')]);
pythonHelp('max', 'Returns the largest item.',
  [positional('iterable'), slash, star, keyword('key', 'key=None'), keyword('default', 'default')],
  [positional('arg1'), positional('arg2'), slash, rest('args'), keyword('key', 'key=None')]);
pythonHelp('min', 'Returns the smallest item.',
  [positional('iterable'), slash, star, keyword('key', 'key=None'), keyword('default', 'default')],
  [positional('arg1'), positional('arg2'), slash, rest('args'), keyword('key', 'key=None')]);
pythonHelp('next', 'Reads the next item or returns the supplied default when exhausted.',
  [positional('iterator'), slash], [positional('iterator'), positional('default'), slash]);
pythonHelp('print', 'Writes values to a text stream.', [
  rest('objects'), keyword('sep', "sep=' '"), keyword('end', "end='\\n'"), keyword('file', 'file=None'), keyword('flush', 'flush=False'),
]);
pythonHelp('range', 'Returns an immutable sequence of integers, excluding stop.',
  [positional('stop'), slash], [positional('start'), positional('stop'), positional('step', 'step=1'), slash]);
pythonHelp('repr', 'Returns the printable representation of an object.', [positional('object'), slash]);
pythonHelp('round', 'Rounds a number to the requested precision.', [both('number'), both('ndigits', 'ndigits=None')]);
pythonHelp('set', 'Creates a set of distinct items.', [positional('iterable', 'iterable=()'), slash]);
pythonHelp('sorted', 'Returns a new list sorted by value or the supplied key.', [
  positional('iterable'), slash, star, keyword('key', 'key=None'), keyword('reverse', 'reverse=False'),
]);
pythonHelp('str', 'Returns a text representation or decodes a bytes-like object.',
  [positional('object', "object=''"), slash],
  [both('object'), both('encoding', "encoding='utf-8'"), both('errors', "errors='strict'")]);
pythonHelp('sum', 'Adds the items to the initial value.', [positional('iterable'), slash, both('start', 'start=0')]);
pythonHelp('tuple', 'Creates an immutable tuple from an iterable.', [positional('iterable', 'iterable=()'), slash]);
pythonHelp('zip', 'Yields tuples containing one item from each iterable.', [rest('iterables'), keyword('strict', 'strict=False')]);

export function localSymbolHelp(language: HelpLanguage, name: string, target?: string | null) {
  if (target) return;
  const help = language === 'sql' ? duckdb.get(name.toUpperCase()) : python.get(name);
  return help && (help.name === name ? help : { ...help, name });
}

export function activeParameter(signature: FunctionSignature, argumentIndex: number, keyword?: string) {
  const parameters = signature.parameters;
  if (keyword) {
    const named = parameters.findIndex(parameter => parameter.name === keyword &&
      (parameter.kind === 'keyword_only' || parameter.kind === 'positional_or_keyword'));
    return named === -1 ? parameters.findIndex(parameter => parameter.kind === 'var_keyword') : named;
  }
  let position = argumentIndex;
  for (let index = 0; index < parameters.length; index++) {
    const parameter = parameters[index];
    if (parameter.kind === 'var_positional') return index;
    if (parameter.kind === 'keyword_only' || parameter.kind === 'var_keyword' || parameter.label === '/' || parameter.label === '*') continue;
    if (position-- === 0) return index;
  }
  return -1;
}

export function selectSignature(help: SymbolHelp, argumentIndex: number, keyword?: string) {
  return help.signatures.find(signature => activeParameter(signature, argumentIndex, keyword) !== -1) ?? help.signatures[0];
}
