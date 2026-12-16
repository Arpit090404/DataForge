import type { Completion, CompletionContext, CompletionSource } from '@codemirror/autocomplete';
import { ensureSyntaxTree, syntaxTree } from '@codemirror/language';

export type PythonCompletionQuery =
  | { kind: 'names'; prefix: string }
  | { kind: 'members' | 'columns'; name: string; prefix: string };

export type PythonCompletionItem = {
  name: string;
  kind: 'variable' | 'module' | 'method' | 'property' | 'column';
};

type ReadRuntime = (query: PythonCompletionQuery, signal: AbortSignal) => Promise<readonly PythonCompletionItem[]>;
type SyntaxNode = ReturnType<typeof syntaxTree>['topNode'];
type Context = {
  query: PythonCompletionQuery;
  from: number;
  to: number;
  prefix: string;
  kind: PythonCompletionQuery['kind'];
  quote?: "'" | '"';
};

const keywords = 'False None True and as assert async await break case class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return try while with yield'.split(' ');
const builtins = ('abs aiter all anext any ascii bin bool breakpoint bytearray bytes callable chr classmethod compile complex delattr dict dir divmod enumerate eval exec filter float format frozenset getattr globals hasattr hash help hex id input int isinstance issubclass iter len list locals map max memoryview min next object oct open ord pow print property range repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip __import__').split(' ');
const builtinExceptions = ('ArithmeticError AssertionError AttributeError BaseException BlockingIOError BrokenPipeError BufferError ChildProcessError ConnectionAbortedError ConnectionError ConnectionRefusedError ConnectionResetError EOFError Exception FileExistsError FileNotFoundError FloatingPointError GeneratorExit ImportError IndentationError IndexError InterruptedError IsADirectoryError KeyError KeyboardInterrupt LookupError MemoryError ModuleNotFoundError NameError NotADirectoryError NotImplementedError OSError OverflowError PermissionError ProcessLookupError RecursionError ReferenceError RuntimeError StopAsyncIteration StopIteration SyntaxError SystemError SystemExit TabError TimeoutError TypeError UnboundLocalError UnicodeDecodeError UnicodeEncodeError UnicodeError UnicodeTranslateError ValueError ZeroDivisionError').split(' ');
const staticOptions: Completion[] = [
  ...keywords.map(label => ({ label, type: 'keyword', detail: 'Keyword' })),
  ...builtins.map(label => ({ label, type: 'function', detail: 'Built-in' })),
  ...builtinExceptions.map(label => ({ label, type: 'type', detail: 'Built-in' })),
];

const maxTextLength = 20_000;
const maxOptions = 100;
const runtimeWaitMs = 220;
const identifier = /^[_\p{ID_Start}][_\p{ID_Continue}]*$/u;
const identifierBefore = /[_\p{ID_Start}][_\p{ID_Continue}]*$/u;
const identifierTail = /^[_\p{ID_Continue}]*/u;
const controls = /[\x00-\x1f\x7f-\x9f]/;
const runtimeKinds = new Set(['variable', 'module', 'method', 'property', 'column']);
const unicodeEncoder = new TextEncoder();

function runtimePrefix(prefix: string) {
  return identifier.test(prefix) && unicodeEncoder.encode(prefix).length <= 255 ? prefix : '';
}

function memberContext(node: SyntaxNode, request: CompletionContext): Context | null | undefined {
  const base = node.firstChild;
  const suffix = base?.nextSibling;
  if (!base || !suffix || request.pos < suffix.from) return undefined;
  const name = request.state.sliceDoc(base.from, base.to);
  const direct = base.name === 'VariableName' && identifier.test(name) && unicodeEncoder.encode(name).length <= 255;

  if (suffix.name === '.') {
    const property = suffix.nextSibling;
    if (request.pos < suffix.to || (property?.name === 'PropertyName' && request.pos > property.to)) return undefined;
    if (!direct) return null;
    const from = property?.name === 'PropertyName' ? property.from : request.pos;
    const to = property?.name === 'PropertyName' ? property.to : request.pos;
    const prefix = request.state.sliceDoc(from, Math.max(from, request.pos));
    return { kind: 'members', query: { kind: 'members', name, prefix: runtimePrefix(prefix) }, from, to, prefix };
  }

  if (suffix.name !== 'Subscript' || !direct) return undefined;
  const bracket = suffix.firstChild;
  if (bracket?.name !== '[' || request.pos < bracket.to) return undefined;
  const index = bracket.nextSibling;
  const following = index?.nextSibling;
  if (following && following.name !== ']' && !following.type.isError) return undefined;

  if (index?.name === 'String' && request.pos > index.from && request.pos <= index.to) {
    const literal = request.state.sliceDoc(index.from, index.to);
    const quote = literal[0];
    if ((quote !== "'" && quote !== '"') || literal.startsWith(quote.repeat(3))) return null;
    const rawPrefix = request.state.sliceDoc(index.from + 1, request.pos);
    const bodyPrefix = request.pos === index.to && !index.lastChild?.type.isError && rawPrefix.endsWith(quote)
      ? rawPrefix.slice(0, -1) : rawPrefix;
    if (!/^(?:[^\\]|\\[\\'"])*$/.test(bodyPrefix)) return null;
    const prefix = bodyPrefix.replace(/\\([\\'"])/g, '$1');
    return {
      kind: 'columns', query: { kind: 'columns', name, prefix: runtimePrefix(prefix) },
      from: index.from, to: index.to, prefix, quote,
    };
  }

  const emptySlice = index?.name === 'Slice' && index.from === index.to;
  if ((!index || index.type.isError || index.name === ']' || emptySlice) && request.pos <= (index?.from ?? suffix.to)) {
    return {
      kind: 'columns', query: { kind: 'columns', name, prefix: '' },
      from: request.pos, to: request.pos, prefix: '', quote: "'",
    };
  }
  return undefined;
}

function completionContext(request: CompletionContext, tree: ReturnType<typeof syntaxTree>): Context | null {
  const { state, pos } = request;
  const line = state.doc.lineAt(pos);
  if (/^\s*[!%]/.test(line.text) || /^\s*%%/.test(state.doc.line(1).text)) return null;

  let member: Context | null | undefined;
  let inLiteral = false;
  for (let node: SyntaxNode | null = tree.resolveInner(pos, -1); node; node = node.parent) {
    if (node.name === 'Comment' || node.name === 'FormatString' || node.name === 'ImportStatement') return null;
    if (node.name === 'String') inLiteral = true;
    if (node.name === 'MemberExpression' && member === undefined) member = memberContext(node, request);
  }
  if (member !== undefined) return member;
  if (inLiteral) return null;

  const prefix = line.text.slice(0, pos - line.from).match(identifierBefore)?.[0] ?? '';
  if (!prefix && !request.explicit) return null;
  const tail = prefix ? line.text.slice(pos - line.from).match(identifierTail)?.[0] ?? '' : '';
  return {
    kind: 'names', query: { kind: 'names', prefix: runtimePrefix(prefix) },
    from: pos - prefix.length, to: pos + tail.length, prefix,
  };
}

function localOptions(tree: ReturnType<typeof syntaxTree>, request: CompletionContext, before: number) {
  const choices = new Map<string, Completion>();
  const nameOf = (node: SyntaxNode) => request.state.sliceDoc(node.from, node.to);
  function add(node: SyntaxNode | null, type = 'variable') {
    if (node?.name !== 'VariableName' || node.to > before) return;
    const label = nameOf(node);
    if (identifier.test(label)) choices.set(label, { label, type, detail: 'Local' });
  }

  function addTarget(node: SyntaxNode) {
    const pending = [node];
    while (pending.length) {
      const target = pending.pop()!;
      if (target.name === 'VariableName') add(target);
      else if (['TupleExpression', 'ArrayExpression', 'ParenthesizedExpression', 'StarredExpression'].includes(target.name)) {
        for (let child = target.firstChild; child; child = child.nextSibling) pending.push(child);
      }
    }
  }

  function addImports(node: SyntaxNode) {
    const imports = node.firstChild?.name !== 'from';
    let clause = node.getChild('import')?.nextSibling ?? null;
    let binding: SyntaxNode | null = null;
    while (clause) {
      if (clause.name === ',') {
        add(binding, imports ? 'module' : 'variable');
        binding = null;
      } else if (clause.name === 'as') {
        binding = clause.nextSibling;
        clause = binding;
      } else if (!binding && clause.name === 'VariableName') {
        binding = clause;
      }
      clause = clause?.nextSibling ?? null;
    }
    add(binding, imports ? 'module' : 'variable');
  }

  const pending = [tree.topNode];
  while (pending.length) {
    const node = pending.pop()!;
    if (node.from >= before) continue;
    if (node.name === 'FunctionDefinition' || node.name === 'ClassDefinition' || node.name === 'LambdaExpression') {
      if (node.name !== 'LambdaExpression') add(node.getChild('VariableName'), node.name === 'FunctionDefinition' ? 'function' : 'type');
      const body = node.name === 'LambdaExpression' ? node.lastChild : node.getChild('Body');
      if (!body || body.from > request.pos || body.to < request.pos) continue;

      let hasParameter = false;
      for (let child = node.getChild('ParamList')?.firstChild; child; child = child.nextSibling) {
        if (child.name === ',') hasParameter = false;
        else if (child.name === 'VariableName' && !hasParameter) {
          add(child);
          hasParameter = true;
        }
      }
      pending.push(body);
      continue;
    }
    if (node.name === 'ImportStatement') addImports(node);
    else if (node.name === 'WithStatement' || node.name === 'TryStatement') {
      for (const alias of node.getChildren('as')) {
        const target = alias.nextSibling;
        const body = target?.nextSibling;
        if (target && (node.name === 'WithStatement' ||
          body?.name === 'Body' && body.from <= request.pos && request.pos <= body.to)) addTarget(target);
      }
    }
    else if (node.name === 'AssignStatement' || node.name === 'ForStatement') {
      const boundary = node.name === 'AssignStatement'
        ? (node.getChildren('AssignOp').at(-1) ?? node.getChild('TypeDef')) : node.getChild('in');
      for (let child = node.firstChild; child && boundary && child.from < boundary.from; child = child.nextSibling) addTarget(child);
    } else if (node.name === 'NamedExpression' || node.name === 'UpdateStatement') {
      add(node.firstChild);
    }
    for (let child = node.lastChild; child; child = child.prevSibling) pending.push(child);
  }
  return [...choices.values()];
}

function quoteColumn(name: string, quote: "'" | '"') {
  return quote + name.replaceAll('\\', '\\\\').replaceAll(quote, '\\' + quote) + quote;
}

function results(context: Context, statics: readonly Completion[], runtime: readonly PythonCompletionItem[]) {
  const options = new Map<string, Completion>();
  for (const item of runtime) {
    if (!runtimeKinds.has(item.kind) || !item.name.startsWith(context.prefix) || controls.test(item.name) ||
      (context.kind === 'columns' ? item.kind !== 'column' : item.kind === 'column' || !identifier.test(item.name))) continue;
    const detail = item.kind[0].toUpperCase() + item.kind.slice(1);
    options.set(item.name, {
      label: item.name, type: item.kind, detail,
      ...(context.quote ? { apply: quoteColumn(item.name, context.quote) } : {}),
    });
  }
  for (const option of statics) {
    if (option.label.startsWith(context.prefix) && !options.has(option.label)) options.set(option.label, option);
  }
  return options.size ? {
    from: context.from, to: context.to, options: Array.from(options.values()).slice(0, maxOptions), filter: false,
  } : null;
}

function readWhileCurrent(request: CompletionContext, query: PythonCompletionQuery, readRuntime: ReadRuntime) {
  const controller = new AbortController();
  return new Promise<readonly PythonCompletionItem[] | null>(resolve => {
    const complete = (items: readonly PythonCompletionItem[] | null) => {
      clearTimeout(timeout);
      resolve(items);
    };
    const timeout = setTimeout(() => {
      complete([]);
      controller.abort();
    }, runtimeWaitMs);
    request.addEventListener('abort', () => {
      complete(null);
      controller.abort();
    }, { onDocChange: true });
    void Promise.resolve().then(() => controller.signal.aborted ? [] : readRuntime(query, controller.signal))
      .then(complete, () => complete([]));
  });
}

export function createPythonCompletionSource(readRuntime?: ReadRuntime): CompletionSource {
  return request => {
    const { state, pos, view } = request;
    if (request.aborted || state.readOnly || !state.selection.main.empty || state.doc.length > maxTextLength) return null;
    const tree = ensureSyntaxTree(state, state.doc.length, 12) ?? syntaxTree(state);
    if (tree.length < pos || tree.topNode.name !== 'Script') return null;

    const context = completionContext(request, tree);
    if (!context) return null;
    const statics = context.kind === 'names' ? [...localOptions(tree, request, context.from), ...staticOptions] : [];
    if (!readRuntime) return results(context, statics, []);
    return readWhileCurrent(request, context.query, readRuntime).then(runtime => {
      if (!runtime || request.aborted || view && (view.state.doc !== state.doc || view.state.selection.main.head !== pos ||
          !view.state.selection.main.empty || view.state.readOnly)) return null;
      return results(context, statics, runtime);
    });
  };
}
