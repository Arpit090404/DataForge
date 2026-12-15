import type { Completion, CompletionContext, CompletionResult, CompletionSource } from '@codemirror/autocomplete';
import { PostgreSQL } from '@codemirror/lang-sql';

export type SqlCompletionColumn = { name: string; data_type: string };
export type SqlCompletionRelation = {
  name: string;
  kind: 'table' | 'view';
  schema_key: string;
  columns: SqlCompletionColumn[] | null;
};
export type SqlCompletionCatalog = { project_id: string; relations: SqlCompletionRelation[]; truncated: boolean };
export type SqlCompletionSchema = { project_id: string; schema_key: string; columns: SqlCompletionColumn[] | null };

type TokenKind = 'word' | 'quoted' | 'string' | 'line-comment' | 'block-comment' | 'symbol';
type Token = { kind: TokenKind; text: string; from: number; to: number; closed: boolean };
type Scope = { parent: Scope | null; opening: Token | null; tokens: Token[] };
type RelationRef = { name: string; relation?: SqlCompletionRelation };
type Context = {
  from: number;
  to: number;
  prefix: string;
  quoted: boolean;
  position: 'relation' | 'column' | 'join-key' | 'type' | 'expression';
  references: RelationRef[];
};
type Choice = Completion & { match?: string };

const keywords = 'SELECT FROM WHERE JOIN LEFT RIGHT FULL INNER OUTER CROSS ASOF ON USING AS AND OR NOT IS NULL TRUE FALSE IN BETWEEN LIKE ILIKE CASE WHEN THEN ELSE END DISTINCT ALL GROUP BY HAVING ORDER ASC DESC NULLS FIRST LAST LIMIT OFFSET UNION INTERSECT EXCEPT QUALIFY OVER PARTITION ROWS RANGE FILTER EXCLUDE REPLACE'.split(' ');
const functions = 'ABS AVG CAST CEIL COALESCE CONCAT COUNT DATE_PART DATE_TRUNC EXTRACT FLOOR GREATEST LAG LEAD LEAST LENGTH LIST LOWER MAX MEDIAN MIN NULLIF QUANTILE_CONT REGEXP_MATCHES ROUND ROW_NUMBER STRING_AGG SUBSTRING SUM TRIM TRY_CAST UPPER'.split(' ');
const types = 'BIGINT BLOB BOOLEAN DATE DECIMAL DOUBLE FLOAT HUGEINT INTEGER INTERVAL REAL SMALLINT TIME TIMESTAMP TIMESTAMPTZ TINYINT UBIGINT UHUGEINT UINTEGER USMALLINT UTINYINT UUID VARCHAR'.split(' ');
const identifierKeywords = new Set([
  ...PostgreSQL.spec.keywords?.toUpperCase().split(/\s+/) ?? [],
  ...keywords, ...types, 'ANTI', 'PIVOT', 'SAMPLE', 'SEMI', 'SUMMARIZE', 'UNPIVOT',
]);
const clauseEnds = new Set(['WHERE', 'GROUP', 'HAVING', 'QUALIFY', 'ORDER', 'LIMIT', 'OFFSET', 'FETCH', 'WINDOW']);
const setOperators = new Set(['UNION', 'INTERSECT', 'EXCEPT']);
const aliasBoundaries = new Set([
  ...clauseEnds, ...setOperators, 'FROM', 'JOIN', 'LEFT', 'RIGHT', 'FULL', 'INNER', 'OUTER', 'CROSS',
  'NATURAL', 'SEMI', 'ANTI', 'ASOF', 'POSITIONAL', 'ON', 'USING', 'SAMPLE', 'TABLESAMPLE', 'PIVOT', 'UNPIVOT',
]);
const maxTextLength = 20_000;
const maxOptions = 100;
const maxRelationReferences = 64;
const maxSchemaLoads = 4;

const foldName = (name: string) => name.replace(/[A-Z]/g, letter => letter.toLowerCase());
const isWord = (token: Token | undefined, word: string) => token?.kind === 'word' && token.text.toUpperCase() === word;
const isIdentifier = (token: Token | undefined): token is Token => token?.kind === 'word' || token?.kind === 'quoted';
const isComment = (token: Token) => token.kind === 'line-comment' || token.kind === 'block-comment';

function tokenName(token: Token) {
  return token.kind === 'quoted'
    ? token.text.slice(1, token.closed ? -1 : undefined).replace(/""/g, '"')
    : token.text;
}

function quoteName(name: string, always = false) {
  if (!always && /^[a-z_][a-z0-9_]*$/i.test(name) && !identifierKeywords.has(name.toUpperCase())) return name;
  return '"' + name.replace(/"/g, '""') + '"';
}

function quotedEnd(source: string, start: number, quote: string, escape: boolean) {
  for (let index = start; index < source.length; index++) {
    if (escape && source[index] === '\\') index++;
    else if (source[index] === quote) {
      if (source[index + 1] === quote) index++;
      else return index + 1;
    }
  }
  return -1;
}

function blockCommentEnd(source: string, start: number) {
  let depth = 1;
  for (const match of source.slice(start).matchAll(/\/\*|\*\//g)) {
    depth += match[0] === '/*' ? 1 : -1;
    if (depth === 0) return start + match.index + 2;
  }
  return -1;
}

// A small tolerant lexer is enough to locate identifiers in incomplete edits. The CodeMirror
// SQL grammar remains responsible for highlighting and folding.
function tokenize(source: string) {
  const tokens: Token[] = [];
  const lexeme = /\s+|--[^\r\n]*|\/\*|\$(?:[a-z_][a-z_0-9]*)?\$|e'|'|"|[\p{L}_][\p{L}\p{M}\p{N}_$]*|\d+(?:\.\d+)?|::|./giuy;
  for (let match = lexeme.exec(source); match; match = lexeme.exec(source)) {
    const text = match[0];
    if (/^\s/.test(text)) continue;
    const from = match.index;
    let kind: TokenKind = /^[\p{L}_]/u.test(text) ? 'word' : 'symbol';
    let end = lexeme.lastIndex;
    if (text.startsWith('--')) kind = 'line-comment';
    else if (text === '/*') {
      kind = 'block-comment';
      end = blockCommentEnd(source, end);
    } else if (text.endsWith("'") || text === '"') {
      kind = text === '"' ? 'quoted' : 'string';
      end = quotedEnd(source, end, text.at(-1)!, text.length === 2);
    } else if (text.length > 1 && text.startsWith('$')) {
      kind = 'string';
      end = source.indexOf(text, end);
      if (end !== -1) end += text.length;
    }
    const closed = end !== -1;
    lexeme.lastIndex = closed ? end : source.length;
    tokens.push({ kind, text: source.slice(from, lexeme.lastIndex), from, to: lexeme.lastIndex, closed });
  }
  return tokens;
}

function queryScope(tokens: Token[], position: number) {
  let scope: Scope = { parent: null, opening: null, tokens: [] };
  let active = scope;
  for (const token of tokens) {
    if (isComment(token)) continue;
    if (token.kind === 'symbol' && token.text === '(') {
      scope.tokens.push(token);
      scope = { parent: scope, opening: token, tokens: [] };
      if (token.to <= position) active = scope;
      continue;
    }
    if (token.kind === 'symbol' && token.text === ')' && scope.parent) {
      scope = scope.parent;
      if (token.from < position) active = scope;
    }
    scope.tokens.push(token);
  }
  return active;
}

function statementTokens(scope: Scope, position: number) {
  let start = 0;
  for (let index = 0; index < scope.tokens.length; index++) {
    const token = scope.tokens[index];
    if (token.kind === 'symbol' && token.text === ';' ||
        token.kind === 'word' && setOperators.has(token.text.toUpperCase())) {
      if (token.from >= position) return scope.tokens.slice(start, index);
      start = index + 1;
    }
  }
  return scope.tokens.slice(start);
}

function relationReferences(tokens: Token[], cursor: number, byName: Map<string, SqlCompletionRelation>) {
  const references: RelationRef[] = [];
  let inRelations = false;
  let expectsRelation = false;
  let relationPosition = false;
  for (let index = 0; index < tokens.length; index++) {
    const token = tokens[index];
    if (token.kind === 'word' && clauseEnds.has(token.text.toUpperCase())) inRelations = false;
    const newRelation = isWord(token, 'JOIN') ||
      isWord(token, 'FROM') && !isWord(tokens[index - 1], 'DISTINCT') ||
      inRelations && token.kind === 'symbol' && token.text === ',';
    if (token.to <= cursor) relationPosition = newRelation;
    if (newRelation) {
      inRelations = true;
      expectsRelation = true;
      continue;
    }
    if (!expectsRelation) continue;
    expectsRelation = false;
    if (references.length >= maxRelationReferences) continue;
    if (!isIdentifier(token) || tokens[index + 1]?.text === '(' || tokens[index + 1]?.text === '.') {
      // A derived relation or table function may expose colliding columns.
      references.push({ name: '' });
      continue;
    }
    const name = tokenName(token);
    const relation = byName.get(foldName(name));
    const next = tokens[index + (isWord(tokens[index + 1], 'AS') ? 2 : 1)];
    const alias = isIdentifier(next) &&
      (next.kind === 'quoted' || !aliasBoundaries.has(next.text.toUpperCase())) ? tokenName(next) : name;
    references.push({ name: alias, relation });
  }
  return { references, relationPosition };
}

function completionContext(source: string, pos: number, explicit: boolean, catalog: readonly SqlCompletionRelation[]): Context | null {
  const tokens = tokenize(source);
  if (tokens.some(token => (isComment(token) || token.kind === 'string') &&
      token.from < pos && (pos < token.to || pos === token.to && (!token.closed || token.kind === 'line-comment')))) return null;

  const previousTokens = tokens.filter(token => token.to <= pos && !isComment(token));
  const current = tokens.find(token => isIdentifier(token) && token.from < pos && token.to >= pos) ??
    (explicit || previousTokens.at(-1)?.text === '.' ? tokens.find(token => isIdentifier(token) && token.from === pos) : undefined);
  const from = current?.from ?? pos;
  const to = current?.to ?? pos;
  const before = previousTokens.filter(token => token.to <= from);
  const previous = before.at(-1);
  const qualifier = previous?.kind === 'symbol' && previous.text === '.' ? before.at(-2) : undefined;
  const quoted = current?.kind === 'quoted';
  const rawPrefix = source.slice(from, pos);
  const prefix = quoted
    ? rawPrefix.slice(1, current.closed && pos === to ? -1 : undefined).replace(/""/g, '"')
    : rawPrefix;
  if (!explicit && !quoted && !prefix && !qualifier && previous?.text !== '::') return null;

  const byName = new Map(catalog.map(relation => [foldName(relation.name), relation]));
  let scope = queryScope(tokens, pos);
  const opener = scope.opening;
  const parentTokens = scope.parent?.tokens;
  const callee = opener && parentTokens?.[parentTokens.indexOf(opener) - 1];
  const inCast = (isWord(callee || undefined, 'CAST') || isWord(callee || undefined, 'TRY_CAST')) && isWord(previous, 'AS');
  if (!quoted && (inCast || previous?.text === '::')) return { from, to, prefix, quoted, position: 'type', references: [] };

  const usingJoin = opener && isWord(callee || undefined, 'USING');
  while (scope.parent && !scope.tokens.some(token => isWord(token, 'SELECT') || isWord(token, 'FROM'))) scope = scope.parent;
  const statement = statementTokens(scope, pos);
  if (usingJoin) {
    if (qualifier) return null;
    const { references } = relationReferences(statement.filter(token => token.from < opener.from), from, byName);
    return { from, to, prefix, quoted, position: 'join-key', references };
  }
  const { references, relationPosition } = relationReferences(statement, from, byName);
  if (previous?.kind === 'symbol' && previous.text === '.') {
    if (!isIdentifier(qualifier) || before.at(-3)?.text === '.') return null;
    const name = tokenName(qualifier);
    const aliases = references.filter(ref => foldName(ref.name) === foldName(name));
    const direct = !references.length ? byName.get(foldName(name)) : undefined;
    return { from, to, prefix, quoted, position: 'column',
      references: aliases.length === 1 ? aliases : direct ? [{ name, relation: direct }] : [] };
  }
  if (relationPosition) return { from, to, prefix, quoted, position: 'relation', references };
  return { from, to, prefix, quoted, position: 'expression', references };
}

function calcChoices(context: Context, catalog: readonly SqlCompletionRelation[]): Choice[] {
  const { position, references, quoted } = context;
  if (position === 'relation') return catalog.map(relation => ({
    label: relation.name, type: relation.kind, detail: relation.kind === 'table' ? 'Table' : 'View',
    apply: quoteName(relation.name, quoted),
  }));
  if (position === 'type') return types.map(label => ({ label, type: 'type', detail: 'Type' }));
  if (position === 'join-key') {
    const left = new Set(references.slice(0, -1).flatMap(ref =>
      (ref.relation?.columns ?? []).map(column => foldName(column.name))));
    return (references.at(-1)?.relation?.columns ?? [])
      .filter(column => left.has(foldName(column.name)))
      .map(column => ({
        label: column.name, type: 'column', detail: column.data_type,
        apply: quoteName(column.name, quoted),
      }));
  }

  const columns = new Map<string, { reference: RelationRef; column: SqlCompletionColumn }[]>();
  for (const reference of references) {
    for (const column of reference.relation?.columns ?? []) {
      const key = foldName(column.name);
      const item = { column, reference };
      const matches = columns.get(key);
      if (matches) matches.push(item);
      else columns.set(key, [item]);
    }
  }
  const choices: Choice[] = [];
  const nameCounts = new Map<string, number>();
  for (const reference of references) {
    const name = foldName(reference.name);
    nameCounts.set(name, (nameCounts.get(name) ?? 0) + 1);
  }
  const allSchemasKnown = references.every(reference => reference.relation?.columns != null);
  for (const matches of columns.values()) {
    for (const { column, reference } of matches) {
      const qualify = position === 'expression' && (matches.length > 1 || !allSchemasKnown);
      if (qualify && nameCounts.get(foldName(reference.name)) !== 1) continue;
      choices.push({
        label: qualify ? reference.name + '.' + column.name : column.name,
        match: column.name,
        type: 'column',
        detail: column.data_type,
        apply: (qualify ? quoteName(reference.name) + '.' : '') + quoteName(column.name, quoted),
      });
    }
  }
  if (position === 'column') return choices;

  for (const reference of references) {
    if (reference.relation) choices.push({
      label: reference.name, type: reference.relation.kind, detail: 'Relation',
      apply: quoteName(reference.name, quoted),
    });
  }
  if (!quoted) {
    choices.push(...functions.map(label => ({ label, type: 'function', detail: 'Function' })));
    choices.push(...keywords.map(label => ({ label, type: 'keyword', detail: 'Keyword' })));
  }
  return choices;
}

function resultFor(context: Context, relations: readonly SqlCompletionRelation[]): CompletionResult | null {
  const query = foldName(context.prefix);
  const exact: Completion[] = [];
  const partial: Completion[] = [];
  const seen = new Set<string>();
  for (const choice of calcChoices(context, relations)) {
    const { match, ...option } = choice;
    const key = option.type + '|' + option.label;
    if (seen.has(key)) continue;
    const label = foldName(option.label);
    const name = foldName(match ?? option.label);
    if (name.startsWith(query) || label.startsWith(query)) exact.push(option);
    else if (name.includes(query) || label.includes(query)) partial.push(option);
    else continue;
    seen.add(key);
  }
  const options = exact.concat(partial).slice(0, maxOptions);
  return options.length ? { from: context.from, to: context.to, options, filter: false } : null;
}

export function createSqlCompletionSource(
  getRelations: () => readonly SqlCompletionRelation[],
  loadSchemas?: (keys: readonly string[], signal: AbortSignal) => Promise<void>,
): CompletionSource {
  return (request: CompletionContext) => {
    if (request.aborted || request.state.readOnly || request.state.doc.length > maxTextLength) return null;
    const source = request.state.doc.toString();
    const relations = getRelations();
    const context = completionContext(source, request.pos, request.explicit, relations);
    if (!context) return null;

    const keys = Array.from(new Set(
      context.references.flatMap(ref => ref.relation?.columns === null ? [ref.relation.schema_key] : []),
    )).slice(0, maxSchemaLoads);
    if (!loadSchemas || !keys.length || context.position === 'relation' || context.position === 'type') {
      return resultFor(context, relations);
    }

    const controller = new AbortController();
    request.addEventListener('abort', () => controller.abort(), { onDocChange: true });
    const resolved = () => {
      if (request.aborted || controller.signal.aborted) return null;
      const current = getRelations();
      const fresh = completionContext(source, request.pos, request.explicit, current);
      return fresh ? resultFor(fresh, current) : null;
    };
    return loadSchemas(keys, controller.signal).then(resolved, resolved);
  };
}
