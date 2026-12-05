import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import { ChatWorkspace } from '../src/ChatWorkspace';
import { useConversations, type ConversationMessage, type ConversationTurn } from '../src/conversations';

const fixtureMode = new URLSearchParams(location.search);
const now = '2026-12-05T10:00:00Z';
const projectId = 'synthetic-project';
const id = 'synthetic-conversation';
const summary = { id, project_id: projectId, title: 'Revenue investigation', investigation_id: 'synthetic-investigation',
  created_at: now, updated_at: now };
let messages: ConversationMessage[] = [];
let turns: ConversationTurn[] = [];
const detail = () => ({ ...summary, messages, turns });
const callbacks = new Map<number, (event: unknown) => void>();
let callbackId = 0;
let grant: { text: string; token: string } | null = null;
let stopped = false;
let finish: (() => void) | undefined;
let dispatches = 0;

function persistUser(text: string, status: ConversationTurn['status'], turnId = 'turn-' + turns.length) {
  turns = [...turns, { id: turnId, conversation_id: id, status, sequence: turns.length + 1,
    schema_version: 1, created_at: now, updated_at: now }];
  messages = [...messages, { id: 'message-' + messages.length, conversation_id: id, turn_id: turnId,
    role: 'user', status: 'saved', text, sequence: messages.length + 1, schema_version: 1, created_at: now }];
  return turnId;
}

Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  transformCallback: (callback: (event: unknown) => void) => {
    callbacks.set(++callbackId, callback);
    return callbackId;
  },
  unregisterCallback: (handle: number) => callbacks.delete(handle),
  invoke: async (command: string, args?: Record<string, unknown>) => {
    if (command !== 'probe_audit_codex_v1' && args?.projectId !== projectId) throw Error('Wrong fixture project');
    if (command !== 'probe_audit_codex_v1' && command !== 'list_conversations_v1' && args?.id !== id) throw Error('Wrong fixture conversation');
    switch (command) {
      case 'probe_audit_codex_v1': return {
        installed: true,
        models: [{ model: 'synthetic-model', display_name: 'Synthetic model', is_default: true }],
      };
      case 'list_conversations_v1': return [summary];
      case 'open_conversation_v1': return detail();
      case 'prepare_conversation_turn_v1': {
        if (fixtureMode.has('blocked')) {
          throw { code: 'conversation_provider_unverified', message: 'Codex Chat is unavailable until this installation has been verified.' };
        }
        if (fixtureMode.has('replace') && !args?.replaceThread) {
          throw { code: 'conversation_thread_changed', message: 'The previous provider thread cannot resume.' };
        }
        grant = { text: String(args?.text), token: 'fixture-grant-' + callbackId };
        return { ...grant, model: args?.model, recipient: 'Synthetic recipient', resumes_thread: !args?.replaceThread };
      }
      case 'start_conversation_turn_v1': {
        if (!grant || args?.token !== grant.token || !args.acknowledgedDisclosure || !args.automaticReloadDisabled) {
          throw Error('Invalid fixture authorization');
        }
        dispatches += 1;
        const question = grant.text;
        const grantId = grant.token;
        grant = null;
        const events = args.events as { id: number };
        const callback = callbacks.get(events.id);
        callback?.({ index: 0, message: { kind: 'waiting' } });
        callback?.({ index: 1, message: { kind: 'progress', text: 'Provisional fixture reply.' } });
        await new Promise<void>(resolve => { finish = resolve; });
        if (fixtureMode.has('preflight') && stopped) {
          callback?.({ index: 2, end: true });
          return detail();
        }
        const status = stopped ? 'cancelled' : fixtureMode.has('failed') ? 'outcome_unknown' : 'completed';
        const turnId = persistUser(question, status, grantId);
        if (status === 'completed') {
          messages = [...messages, { id: 'final-reply', conversation_id: id, turn_id: turnId, role: 'assistant',
            status: 'saved', text: 'Final fixture reply.', sequence: messages.length + 1, schema_version: 1, created_at: now }];
        }
        callback?.({ index: 2, end: true });
        return detail();
      }
      case 'stop_conversation_turn_v1':
        stopped = true;
        return;
      case 'save_conversation_message_v1':
        persistUser(String(args?.text), 'local_only');
        return detail();
      default: throw Error('Unsupported fixture command: ' + command);
    }
  },
} });

function Preview() {
  const conversations = useConversations(projectId, 1, error => { throw error; });
  return <div className="flex h-screen flex-col">
    <ChatWorkspace chat={{ ...conversations, start: () => {} }}/>
  </div>;
}

createRoot(document.getElementById('root')!).render(<Preview/>);

if (fixtureMode.has('verify')) {
  function check(condition: unknown, description: string): asserts condition {
    if (!condition) throw Error(description);
  }
  function button(label: string) {
    return [...document.querySelectorAll('button')].find(button => button.textContent?.trim() === label);
  }
  async function waitFor<T>(description: string, find: () => T | undefined | null | false): Promise<T> {
    for (let attempt = 0; attempt < 150; attempt++) {
      const value = find();
      if (value) return value;
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    throw Error('Timed out: ' + description);
  }
  const question = 'How was revenue calculated?';
  void (async () => {
    const composer = await waitFor('composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(composer, question);
    composer.dispatchEvent(new Event('input', { bubbles: true }));
    const send = await waitFor('Send enabled', () => !button('Send to Codex')?.disabled && button('Send to Codex'));
    send.click();
    if (fixtureMode.has('blocked')) {
      await waitFor('compatibility blocker', () => document.body.textContent?.includes('this installation has been verified'));
      check(button('Authorize and send')?.disabled, 'Blocked provider exposed authorization');
      button('Cancel')?.click();
      (await waitFor('offline save', () => button('Save locally'))).click();
      await waitFor('local message', () => document.querySelector('.chat-message-body')?.textContent === question);
      check(dispatches === 0, 'Blocked flow used provider transport');
      return;
    }
    if (fixtureMode.has('replace')) {
      (await waitFor('fresh-thread action', () => button('Use a fresh Codex thread'))).click();
      await waitFor('replacement preview', () => document.body.textContent?.includes('Codex will start a fresh provider thread'));
    }
    const preview = await waitFor('exact preview', () => document.querySelector('pre[aria-label="Message to send"]'));
    check(preview.textContent === question, 'Outbound message changed');
    const boxes = [...document.querySelectorAll<HTMLInputElement>('[role="dialog"] input[type="checkbox"]')];
    check(boxes.length === 2 && button('Authorize and send')?.disabled, 'Consent was preselected');
    boxes[0].click();
    check(button('Authorize and send')?.disabled, 'Disclosure skipped separate reload confirmation');
    boxes[1].click();
    (await waitFor('authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
    await waitFor('provisional stream', () => document.body.textContent?.includes('Provisional fixture reply.'));
    check(!messages.length, 'Provisional stream became durable');
    if (fixtureMode.has('cancel') || fixtureMode.has('preflight')) {
      (await waitFor('stop', () => button('Stop reply'))).click();
      await waitFor('pending stop', () => button('Stopping…')?.disabled);
      check(!turns.length, 'Stop acknowledgement was treated as terminal');
    }
    finish?.();
    if (fixtureMode.has('preflight')) {
      await waitFor('turn settled before dispatch', () => button('Save locally'));
      check(composer.value === question && !messages.length, 'Early stop lost the unsent draft');
      return;
    }
    const expected = fixtureMode.has('cancel') ? 'Stopped'
      : fixtureMode.has('failed') ? 'Codex turn outcome unknown' : 'Final fixture reply.';
    await waitFor('terminal state', () => document.body.textContent?.includes(expected));
    check(!document.body.textContent?.includes('Provisional fixture reply.'), 'Draft leaked into terminal transcript');
    check(dispatches === 1, 'Authorized turn dispatched more than once');
  })().then(() => { document.documentElement.dataset.verification = 'passed'; }, error => {
    document.documentElement.dataset.verification = 'failed';
    document.documentElement.dataset.failure = String(error);
  });
}
