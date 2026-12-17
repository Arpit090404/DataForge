import { invoke } from '@tauri-apps/api/core';
import { createPythonCompletionSource, type PythonCompletionItem, type PythonCompletionQuery } from './pythonCompletion';
import type { HelpParameter, ParameterKind, SymbolHelp } from './languageHelp';

type KernelScope = { projectId: string; notebookId: string; python: string; generation: string };
type KernelCompletion = { generation: string | null; items: PythonCompletionItem[] };

const maxCachedQueries = 32;
const cacheLifetimeMs = 1_000;


export const staticPythonCompletion = createPythonCompletionSource();

export function createNotebookPythonCompletion(scope: KernelScope) {
  const cache = new Map<string, { until: number; reply: Promise<KernelCompletion | null> }>();

  function lookup(query: PythonCompletionQuery) {
    const target = 'name' in query ? query.name : null;
    const prefix = query.prefix ?? null;
    const key = JSON.stringify([query.kind, target, prefix]);
    const now = Date.now();
    const cached = cache.get(key);
    if (cached && cached.until > now) return cached.reply;
    cache.delete(key);

    const reply = invoke<KernelCompletion>('notebook_python_completion_v1', {
      ...scope, mode: query.kind, target, prefix,
    }).catch(() => null);
    if (cache.size >= maxCachedQueries) {
      const oldest = cache.keys().next();
      if (!oldest.done) cache.delete(oldest.value);
    }
    cache.set(key, { until: now + cacheLifetimeMs, reply });
    return reply;
  }

  return createPythonCompletionSource(async (query, signal) => {
    if (signal.aborted) return [];
    const result = await lookup(query);
    return !signal.aborted && result?.generation === scope.generation ? result.items : [];
  });
}

type KernelSymbol = {
  name: string;
  parameters: { name: string; kind: ParameterKind; optional: boolean }[] | null;
  documentation: string | null;
};
type SymbolReply = { generation: string | null; symbol: KernelSymbol | null };

export function createNotebookPythonHelp(scope: KernelScope) {
  const entries = new Map<string, { until: number; result: Promise<SymbolHelp | undefined> }>();
  return (name: string, target: string | null) => {
    const key = JSON.stringify([target, name]);
    const now = Date.now();
    const entry = entries.get(key);
    if (entry && entry.until > now) return entry.result;
    entries.delete(key);
    const result = invoke<SymbolReply>('notebook_python_symbol_v1', { ...scope, target, name }).then(reply => {
      if (reply.generation !== scope.generation || !reply.symbol) return undefined;
      const { symbol } = reply;
      const parameters: HelpParameter[] = [];
      const lastPositionalOnly = symbol.parameters?.map(parameter => parameter.kind).lastIndexOf('positional_only');
      let keywordSeparator = false;
      symbol.parameters?.forEach((parameter, index) => {
        if (parameter.kind === 'keyword_only' && !keywordSeparator) {
          parameters.push({ label: '*' });
          keywordSeparator = true;
        }
        if (parameter.kind === 'var_positional') keywordSeparator = true;
        const prefix = parameter.kind === 'var_keyword' ? '**' : parameter.kind === 'var_positional' ? '*' : '';
        parameters.push({
          label: prefix + parameter.name + (parameter.optional ? '=…' : ''),
          name: parameter.name,
          kind: parameter.kind,
        });
        if (index === lastPositionalOnly) parameters.push({ label: '/' });
      });
      return {
        name: symbol.name,
        description: symbol.documentation ?? undefined,
        signatures: symbol.parameters ? [{ parameters }] : [],
      };
    }).catch(() => undefined);
    if (entries.size >= maxCachedQueries) {
      const oldest = entries.keys().next();
      if (!oldest.done) entries.delete(oldest.value);
    }
    entries.set(key, { until: now + cacheLifetimeMs, result });
    return result;
  };
}
