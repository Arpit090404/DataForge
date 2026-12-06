import { useLayoutEffect, useState } from 'react';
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

export function contextKey(selection: ContextSelection) {
  return `${selection.kind}:${selection.id}`;
}

export function contextNotices({ status, limitations = [] }: ContextEvidence) {
  const notices: string[] = [];
  if (status === 'missing') notices.push('Missing');
  if (status === 'stale' || limitations.includes('source_stale')) notices.push('Stale');
  if (status === 'unverifiable' || limitations.some(item => item.includes('unverifiable') || item.includes('not_reverified'))) {
    notices.push('Unverified');
  }
  if (limitations.some(item => /truncated|partial/.test(item))) notices.push('Truncated');
  if (limitations.some(item => ['stored_output_missing', 'execution_rows_not_retained'].includes(item))) notices.push('Output unavailable');
  if (limitations.includes('cached_schema_missing')) notices.push('No saved schema');
  if (limitations.includes('non_text_or_diagnostic_output_omitted')) notices.push('Some outputs omitted');
  if (limitations.includes('python_lineage_incomplete')) notices.push('Incomplete lineage');
  return notices;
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
