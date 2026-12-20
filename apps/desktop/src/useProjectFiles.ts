import { invoke } from '@tauri-apps/api/core';
import { useCallback, useEffect, useRef, useState } from 'react';

type Scope = { project_id: string; session: string };
export type EntryRef = { relative_path: string[]; stamp: string };
type Workspace = { scope: Scope; root: EntryRef };
export type FileEntry = {
  entry: EntryRef | null;
  name: string;
  kind: { type: 'directory' | 'file' } | { type: 'unavailable'; reason: string };
  size_bytes: string | null;
  modified_windows_ticks: string | null;
};
type Page = { listing: string; entries: FileEntry[]; next: string | null; limit_reached: boolean };
type LoadedPage = Page & { pagesLoaded: number };
type Failure = { code: string; message: string };
export type Directory = { page?: LoadedPage; loading: boolean; error?: Failure };
type Run = { owner: number; controller: AbortController; tail: Promise<void>; pending: Set<string>; pageCounts: Map<string, number> };
type Snapshot = { owner: number; workspace?: Workspace; error?: Failure; directories: Map<string, Directory> };
type View = { owner: number; expanded: Set<string>; selected?: EntryRef };

export const rootKey = 'root';
export const entryKey = (entry: EntryRef) => JSON.stringify([entry.relative_path, entry.stamp]);
const emptyDirectories = new Map<string, Directory>();
const emptyExpansion = new Set<string>();

function failure(cause: unknown): Failure {
  if (cause && typeof cause === 'object' && 'code' in cause && typeof cause.code === 'string'
    && 'message' in cause && typeof cause.message === 'string') {
    return { code: cause.code, message: cause.message };
  }
  return { code: 'filesystem_error', message: 'Project files could not be read. Try refreshing.' };
}

export function useProjectFiles(projectId: string | undefined, owner: number, enabled: boolean) {
  const run = useRef<Run | null>(null);
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [view, setView] = useState<View>();
  const current = snapshot?.owner === owner ? snapshot : undefined;
  const currentView = view?.owner === owner ? view : undefined;

  const loadPage = useCallback((task: Run, workspace: Workspace, key: string, directory: EntryRef, previous?: LoadedPage) => {
    const signal = task.controller.signal;
    if (signal.aborted || task.pending.has(key)) return;
    task.pending.add(key);
    const commit = (value: Directory) => {
      if (signal.aborted) return;
      setSnapshot(state => {
        if (!state || state.owner !== task.owner || state.workspace !== workspace) return state;
        const directories = new Map(state.directories);
        directories.set(key, value);
        return { ...state, directories };
      });
    };
    commit({ loading: true, page: previous });
    // Keep one host listing in flight when restoring several expanded branches.
    task.tail = task.tail.then(async () => {
      try {
        // Resume the already viewed pages of this directory before another branch can evict its cursor.
        const target = previous ? previous.pagesLoaded + 1 : task.pageCounts.get(key) ?? 1;
        let loaded = previous;
        do {
          if (signal.aborted) return;
          const page = await invoke<Page>('files_list_v1', {
            scope: workspace.scope, directory, cursor: loaded?.next ?? null,
          });
          if (loaded && page.listing !== loaded.listing) {
            commit({ loading: false, page: previous, error: { code: 'stale_listing', message: 'The listing changed. Reload this folder.' } });
            return;
          }
          loaded = {
            ...page, entries: loaded ? [...loaded.entries, ...page.entries] : page.entries,
            pagesLoaded: (loaded?.pagesLoaded ?? 0) + 1,
          };
        } while (loaded.next && loaded.pagesLoaded < target);
        if (signal.aborted) return;
        task.pageCounts.set(key, loaded.pagesLoaded);
        commit({ loading: false, page: loaded });
      } catch (cause) {
        commit({ loading: false, page: previous, error: failure(cause) });
      } finally {
        task.pending.delete(key);
      }
    });
  }, []);

  const refresh = useCallback(() => {
    const prior = run.current;
    prior?.controller.abort();
    if (!projectId || !enabled) return;
    const task: Run = {
      owner, controller: new AbortController(), tail: Promise.resolve(), pending: new Set(),
      pageCounts: new Map(prior?.owner === owner ? prior.pageCounts : undefined),
    };
    run.current = task;
    setSnapshot({ owner, directories: emptyDirectories });
    void invoke<Workspace>('files_workspace_v1', { projectId }).then(workspace => {
      if (task.controller.signal.aborted) return;
      setSnapshot({ owner, workspace, directories: emptyDirectories });
      loadPage(task, workspace, rootKey, workspace.root);
    }).catch(cause => {
      if (!task.controller.signal.aborted) setSnapshot({ owner, error: failure(cause), directories: emptyDirectories });
    });
  }, [enabled, loadPage, owner, projectId]);

  useEffect(() => {
    refresh();
    return () => run.current?.controller.abort();
  }, [refresh]);

  const workspace = current?.workspace;
  const load = useCallback((key: string, directory: EntryRef, previous?: LoadedPage) => {
    const task = run.current;
    if (task && workspace && task.owner === owner) loadPage(task, workspace, key, directory, previous);
  }, [loadPage, owner, workspace]);
  function updateView(change: (view: View) => View) {
    setView(state => change(state?.owner === owner ? state : { owner, expanded: emptyExpansion }));
  }

  return {
    root: workspace?.root,
    scope: workspace?.scope,
    error: current?.error,
    directories: current?.directories ?? emptyDirectories,
    expanded: currentView?.expanded ?? emptyExpansion,
    selected: currentView?.selected && entryKey(currentView.selected),
    load,
    refresh,
    setExpanded(key: string, open: boolean) {
      updateView(state => {
        const expanded = new Set(state.expanded);
        if (open) expanded.add(key);
        else expanded.delete(key);
        return { ...state, expanded };
      });
    },
    collapseAll() { updateView(state => ({ ...state, expanded: emptyExpansion })); },
    select(entry: EntryRef, preserveDescendant = false) {
      updateView(state => {
        const selected = state.selected?.relative_path;
        const parent = entry.relative_path;
        if (preserveDescendant && selected && parent.length < selected.length
          && parent.every((part, index) => selected[index] === part)) return state;
        return { ...state, selected: entry };
      });
    },
  };
}
