import { invoke } from '@tauri-apps/api/core';
import { createPythonCompletionSource, type PythonCompletionItem, type PythonCompletionQuery } from './pythonCompletion';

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
