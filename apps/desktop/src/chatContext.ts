import { useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

export const contextKinds = {
  dataset: 'Dataset',
  notebook_cell: 'Notebook cell',
  retained_output: 'Retained output',
  analytical_result: 'Session result',
} as const;

export type ContextSelection = { kind: keyof typeof contextKinds; id: string };
export type ContextEvidence = {
  selection: ContextSelection;
  status?: string | null;
  limitations?: string[];
};
export type ContextOption = ContextEvidence & { label: string; detail?: string | null };
export type ContextState = { selected: ContextOption[]; limit: number };
export type ContextCatalog = { items: ContextOption[]; has_more: boolean };
export type PersistentContextItem = {
  selection: ContextSelection;
  source_revision: string;
  current_status: 'current' | 'changed' | 'stale' | 'missing' | 'unverifiable';
  label: string;
  detail?: string | null;
};
export type PersistentContextState = { revision: number; selected: PersistentContextItem[]; limit: number };

export function contextKey(selection: ContextSelection) {
  return `${selection.kind}:${selection.id}`;
}

export function contextNotices({ status, limitations = [] }: ContextEvidence) {
  const notices: string[] = [];
  if (status === 'missing') notices.push('Missing');
  if (status === 'stale' || limitations.includes('source_stale')) notices.push('Stale');
  if (status === 'changed') notices.push('Changed');
  if (status === 'unverifiable' || limitations.some(item => item.includes('unverifiable') || item.includes('not_reverified'))) {
    notices.push('Unverifiable');
  }
  if (limitations.some(item => /truncated|partial/.test(item))) notices.push('Truncated');
  if (limitations.some(item => ['stored_output_missing', 'execution_rows_not_retained'].includes(item))) notices.push('Output unavailable');
  if (limitations.some(item => ['cached_schema_unavailable', 'cached_schema_missing'].includes(item))) {
    notices.push('Schema unavailable');
  }
  if (limitations.includes('non_text_or_diagnostic_output_omitted')) notices.push('Some outputs omitted');
  if (limitations.includes('python_lineage_incomplete')) notices.push('Incomplete lineage');
  return notices;
}

export function usePersistentChatContext(projectId: string | undefined, id: string | undefined) {
  const key = `${projectId}/${id}`;
  const currentKey = useRef(key);
  currentKey.current = key;
  const [loaded, setLoaded] = useState<{ key: string; revision: number; value: PersistentContextState }>();
  const [failure, setFailure] = useState<{ key: string; revision: number; message: string }>();
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef<string | null>(null);

  useLayoutEffect(() => {
    setBusy(inFlight.current === key);
    if (!projectId || !id) return;
    let current = true;
    invoke<PersistentContextState>('list_persistent_conversation_context_v1', { projectId, id }).then(value => {
      if (!current) return;
      setLoaded({ key, revision, value });
      setFailure(undefined);
    }, () => {
      if (current) setFailure({ key, revision, message: 'Saved sources could not be loaded.' });
    });
    return () => { current = false; };
  }, [projectId, id, key, revision]);

  const value = loaded?.key === key && loaded.revision === revision ? loaded.value : undefined;
  const error = failure?.key === key && failure.revision === revision ? failure.message : undefined;
  async function change(selection: ContextSelection, remove: boolean) {
    if (!projectId || !id || !value || inFlight.current === key) return;
    inFlight.current = key;
    setBusy(true);
    setFailure(undefined);
    const owner = key;
    try {
      const result = await invoke<PersistentContextState>(remove
        ? 'remove_persistent_conversation_context_v1' : 'add_persistent_conversation_context_v1',
        { projectId, id, selection, expectedRevision: value.revision });
      if (currentKey.current === owner) setLoaded({ key: owner, revision, value: result });
    } catch (cause) {
      if (currentKey.current === owner) {
        if (cause && typeof cause === 'object' && 'code' in cause && cause.code === 'persistent_context_changed') {
          setRevision(previous => previous + 1);
        } else {
          setFailure({ key: owner, revision, message: cause && typeof cause === 'object' && 'message' in cause
            ? String(cause.message) : 'Could not update saved sources.' });
        }
      }
    } finally {
      if (inFlight.current === owner) inFlight.current = null;
      if (currentKey.current === owner) setBusy(false);
    }
  }
  return { value, ready: !!value && !error, error, busy,
    refresh: () => setRevision(previous => previous + 1), change };
}

export function useChatContext(projectId: string | undefined, id: string | undefined) {
  const [state, setState] = useState<{ key: string; revision: number; value: ContextState }>();
  const [failure, setFailure] = useState<{ key: string; revision: number }>();
  const [revision, setRevision] = useState(0);
  const key = `${projectId}/${id}`;

  useLayoutEffect(() => {
    if (!projectId || !id) return;
    let current = true;
    invoke<ContextState>('get_conversation_context_state_v1', { projectId, id }).then(value => {
      if (!current) return;
      setState({ key, revision, value });
      setFailure(undefined);
    }, () => {
      if (current) setFailure({ key, revision });
    });
    return () => { current = false; };
  }, [projectId, id, key, revision]);

  const error = failure?.key === key && failure.revision === revision ? 'Saved context could not be loaded.' : undefined;
  return {
    value: state?.key === key ? state.value : undefined,
    ready: !error && state?.key === key && state.revision === revision,
    error,
    refresh: () => setRevision(value => value + 1),
  };
}
