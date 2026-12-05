import { useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

export type ConversationSummary = {
  id: string;
  project_id: string;
  investigation_id: string;
  title: string;
  created_at: string;
  updated_at: string;
};

export type ConversationMessage = {
  id: string;
  conversation_id: string;
  turn_id: string;
  sequence: number;
  schema_version: number;
  role: 'user' | 'assistant';
  status: 'saved';
  text: string;
  created_at: string;
};

export type ConversationTurn = {
  id: string;
  conversation_id: string;
  sequence: number;
  schema_version: number;
  status: 'local_only' | 'prepared' | 'running' | 'cancel_requested' | 'completed' | 'failed' | 'cancelled' | 'interrupted' | 'outcome_unknown';
  created_at: string;
  updated_at: string;
};

type Conversation = ConversationSummary & { messages: ConversationMessage[]; turns: ConversationTurn[] };

function savedSelection(projectId: string) {
  try { return localStorage.getItem(`dataforge.chat.selection.${projectId}`); }
  catch { return null; }
}

export function useConversations(projectId: string | undefined, projectSession: number, reportError: (error: unknown) => void) {
  const [list, setList] = useState<ConversationSummary[]>([]);
  const [active, setActive] = useState<Conversation | null>(null);
  const [pending, setPending] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const [reload, setReload] = useState(0);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const generation = useRef(0);
  const locked = useRef(false);
  const submission = useRef<{ conversationId: string; text: string; messageId: string } | null>(null);
  const report = useRef(reportError);
  report.current = reportError;

  useLayoutEffect(() => {
    const current = ++generation.current;
    setList([]);
    setActive(null);
    setDrafts({});
    setLoadError(false);
    submission.current = null;
    locked.current = !!projectId;
    setPending(!!projectId);
    if (!projectId) return;

    async function load() {
      try {
        const items = await invoke<ConversationSummary[]>('list_conversations_v1', { projectId });
        if (current !== generation.current) return;
        setList(items);
        const lastId = savedSelection(projectId!);
        const selected = items.find(item => item.id === lastId) ?? items[0];
        if (!selected) return;
        const detail = await invoke<Conversation>('open_conversation_v1', { projectId, id: selected.id });
        if (current === generation.current) setActive(detail);
      } catch (error) {
        if (current === generation.current) {
          setLoadError(true);
          report.current(error);
        }
      } finally {
        if (current === generation.current) {
          locked.current = false;
          setPending(false);
        }
      }
    }

    void load();
    return () => { generation.current += 1; };
  }, [projectId, projectSession, reload]);

  function select(detail: Conversation | null) {
    setActive(detail);
    try {
      const key = `dataforge.chat.selection.${projectId}`;
      if (detail) localStorage.setItem(key, detail.id);
      else localStorage.removeItem(key);
    } catch { /* Conversation storage does not depend on UI preferences. */ }
  }

  function updateSummary(item: ConversationSummary) {
    const { id, project_id, investigation_id, title, created_at, updated_at } = item;
    setList(previous => [{ id, project_id, investigation_id, title, created_at, updated_at }, ...previous.filter(entry => entry.id !== id)]);
  }

  async function run<T>(command: string, args: Record<string, string>, apply: (value: T) => void, onError = report.current) {
    if (!projectId || locked.current) return;
    const current = generation.current;
    locked.current = true;
    setPending(true);
    try {
      const result = await invoke<T>(command, { projectId, ...args });
      if (current === generation.current) apply(result);
    } catch (error) {
      if (current === generation.current) onError(error);
    } finally {
      if (current === generation.current) {
        locked.current = false;
        setPending(false);
      }
    }
  }

  const draft = active ? drafts[active.id] ?? '' : '';
  function submit() {
    if (!active || !draft.trim() || locked.current) return;
    const id = active.id;
    const text = draft;
    const prior = submission.current;
    const messageId = prior?.conversationId === id && prior.text === text ? prior.messageId : crypto.randomUUID();
    submission.current = { conversationId: id, text, messageId };
    return run<Conversation>('save_conversation_message_v1', { id, text, messageId }, detail => {
      updateSummary(detail);
      select(detail);
      setDrafts(previous => ({ ...previous, [id]: '' }));
      submission.current = null;
    });
  }

  return {
    list, active, pending, draft, loadError,
    retryLoad: () => setReload(value => value + 1),
    setDraft: (text: string) => { if (active) setDrafts(previous => ({ ...previous, [active.id]: text })); },
    create: () => run<Conversation>('create_conversation_v1', {}, detail => { updateSummary(detail); select(detail); setLoadError(false); }),
    open: (id: string) => {
      if (active?.id !== id) return run<Conversation>('open_conversation_v1', { id }, detail => { select(detail); setLoadError(false); });
    },
    rename: (id: string, title: string, after: () => void, onError: (error: unknown) => void) =>
      run<ConversationSummary>('rename_conversation_v1', { id, title }, summary => {
        updateSummary(summary);
        setActive(current => current?.id === id ? { ...current, ...summary } : current);
        after();
      }, onError),
    remove: (id: string, after: () => void, onError: (error: unknown) => void) =>
      run<void>('delete_conversation_v1', { id }, () => {
        setList(previous => previous.filter(item => item.id !== id));
        setDrafts(previous => {
          const remaining = { ...previous };
          delete remaining[id];
          return remaining;
        });
        if (active?.id === id) select(null);
        after();
      }, onError),
    submit,
  };
}

export type Conversations = ReturnType<typeof useConversations>;
