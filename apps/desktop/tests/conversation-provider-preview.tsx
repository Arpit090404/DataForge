import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import { ChatWorkspace } from '../src/ChatWorkspace';
import type { AnalyticalProposal } from '../src/ChatProposal';
import { contextKey, type ContextOption, type ContextSelection } from '../src/chatContext';
import { useConversations, type ConversationMessage, type ConversationTurn } from '../src/conversations';

const fixtureMode = new URLSearchParams(location.search);
const bigmartMode = fixtureMode.has('bigmart') || fixtureMode.has('analyze-invalid');
const now = '2026-12-05T10:00:00Z';
const projectId = 'synthetic-project';
const id = 'synthetic-conversation';
const summary = { id, project_id: projectId, title: 'Revenue investigation', investigation_id: 'synthetic-investigation',
  created_at: now, updated_at: now };
const other = { ...summary, id: 'second-conversation', title: 'Second conversation' };
const attachments: ContextOption[] = [
  { selection: { kind: 'dataset', id: 'dataset' }, label: bigmartMode ? 'BigMart_Sales.csv' : 'Sales.csv', status: bigmartMode ? 'current' : 'stale' },
  { selection: { kind: 'notebook_cell', id: 'cell' }, label: 'Forecast cell' },
  { selection: { kind: 'retained_output', id: 'output' }, label: 'Saved output' },
  { selection: { kind: 'analytical_result', id: 'result' }, label: 'Regional totals' },
];
const savedContext = new Map<string, ContextSelection[]>();
if (fixtureMode.has('sent-attachment')) savedContext.set(id, [{ kind: 'notebook_cell', id: 'cell' }]);
if (fixtureMode.has('preflight')) savedContext.set(id, [{ kind: 'notebook_cell', id: 'cell' }]);
if (fixtureMode.has('attachment-wrap')) savedContext.set(id, attachments.map(item => item.selection));
if (fixtureMode.has('analyze')) savedContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (bigmartMode) savedContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
let contextRevision = 0;
const selectedContext = (owner: string) => (savedContext.get(owner) ?? []).map(selection =>
  attachments.find(item => contextKey(item.selection) === contextKey(selection)) ?? { selection, label: 'Removed dataset', status: 'missing' });
let messages: ConversationMessage[] = [];
let turns: ConversationTurn[] = [];
const evidenceId = `EV-chat-${'a'.repeat(64)}`;
const unsupportedId = `EV-chat-${'b'.repeat(64)}`;
if (fixtureMode.has('citations')) {
  turns = [{ id: 'cited-turn', conversation_id: id, status: 'completed', sequence: 1, schema_version: 1, created_at: now, updated_at: now }];
  messages = [{ id: 'cited-answer', conversation_id: id, turn_id: 'cited-turn', role: 'assistant', status: 'saved', sequence: 1, schema_version: 1, created_at: now,
    text: `Revenue was 18 [${evidenceId}]. Unsupported [${unsupportedId}].`, citations: [
      { evidence_id: evidenceId, verified: true, selection: { kind: 'dataset', id: 'dataset' }, label: 'Sales.csv', status: 'current' },
      { evidence_id: unsupportedId, verified: false, selection: null, label: null, status: null },
    ] }];
}
const proposalMode = ['proposals', 'proposal-run', 'proposal-cancel', 'proposal-fail', 'proposal-reopen', 'result-delivery', 'result-historical', 'result-partial', 'chart-result', 'chart-time', 'message-actions'].some(mode => fixtureMode.has(mode));
if (proposalMode) {
  turns = [{ id: 'proposal-turn', conversation_id: id, status: 'completed', sequence: 1, schema_version: 1, created_at: now, updated_at: now }];
  messages = [{ id: 'proposal-answer', conversation_id: id, turn_id: 'proposal-turn', role: 'assistant', status: 'saved', sequence: 1,
    schema_version: 1, created_at: now, text: 'I found a useful grouped summary.', citations: [] }];
}
if (fixtureMode.has('message-actions')) messages = [
  { id: 'original-question', conversation_id: id, turn_id: 'proposal-turn', role: 'user', status: 'saved', sequence: 1,
    schema_version: 1, created_at: now, text: 'Summarize revenue by category.', citations: [] },
  { ...messages[0], sequence: 2, text: 'A recorded answer with its original analytical result.' },
];
if (fixtureMode.has('long')) {
  for (let index = 0; index < 45; index++) {
    const turnId = `long-turn-${index}`;
    turns.push({ id: turnId, conversation_id: id, status: 'completed', sequence: index + 1, schema_version: 1,
      created_at: now, updated_at: now });
    messages.push({ id: `long-question-${index}`, conversation_id: id, turn_id: turnId, role: 'user', status: 'saved',
      sequence: index * 2 + 1, schema_version: 1, created_at: now, text: `Question ${index}: Compare the recorded values.`, citations: [] });
    messages.push({ id: `long-answer-${index}`, conversation_id: id, turn_id: turnId, role: 'assistant', status: 'saved',
      sequence: index * 2 + 2, schema_version: 1, created_at: now,
      text: `Answer ${index}: The recorded values are shown in the selected project evidence.`, citations: [] });
  }
}
const proposals: AnalyticalProposal[] = proposalMode ? [{
  id: 'proposal-1', conversation_id: id, turn_id: 'proposal-turn', investigation_id: 'synthetic-investigation',
  dataset_id: 'dataset', source_fingerprint: 'a'.repeat(64), binding: 'b'.repeat(64), created_at: now, decided_at: null,
  status: 'pending', request: { kind: 'group', filters: { op: 'gt', column: 'Amount', value: '5' },
    sort: [{ column: 'total', direction: 'desc', nulls: 'last' }], group_by: ['Category'],
    aggregations: [{ op: 'sum', column: 'Amount', alias: 'total' }], limit: 10, offset: null },
  run_status: null, step_id: null, execution_id: null, evidence_id: null, result_id: null, preview: null,
  run_error: null, result_row_count: null,
}] : [];
const resultPreview = { schema_version: 1 as const,
  columns: fixtureMode.has('chart-time') ? [{ name: 'Sale_Date', data_type: 'DATE' }, { name: 'Revenue', data_type: 'DOUBLE' }]
    : bigmartMode ? [{ name: 'Item_Type', data_type: 'text' }, { name: 'total_revenue', data_type: 'decimal' }]
    : [{ name: 'Category', data_type: 'text' }, { name: 'total', data_type: 'integer' }],
  rows: fixtureMode.has('chart-time') ? [['2026-12-01', '7'], ['2026-12-02', '11'], ['2026-12-03', '13']]
    : bigmartMode ? [['Dairy', '30.0'], ['Snack Foods', '20.0']]
    : [['A', '18'], ['B', '2']], has_more: false, preview_truncated: false };
if (fixtureMode.has('result-delivery') || fixtureMode.has('result-historical') || fixtureMode.has('result-partial') || fixtureMode.has('chart-result') || fixtureMode.has('chart-time') || fixtureMode.has('message-actions')) {
  proposals[0] = { ...proposals[0], status: 'approved', decided_at: now, run_status: 'succeeded',
    step_id: 'step-1', execution_id: 'execution-1', evidence_id: 'evidence-1', result_row_count: fixtureMode.has('chart-time') ? 3 : 2,
    preview: fixtureMode.has('result-historical') ? null : fixtureMode.has('result-partial')
      ? { ...resultPreview, rows: [resultPreview.rows[0]], has_more: true, preview_truncated: true } : resultPreview };
  attachments.push({ selection: { kind: 'analytical_result', id: 'execution-1' }, label: 'Grouped summary' });
}
if (fixtureMode.has('proposal-reopen')) proposals[0] = {
  ...proposals[0], status: 'approved', decided_at: now, run_status: 'interrupted',
  step_id: 'step-1', execution_id: 'execution-1', run_error: 'Execution was interrupted before completion.',
};
let conversationRevision = 0;
const detail = () => ({ ...summary, updated_at: new Date(Date.parse(now) + conversationRevision * 1000).toISOString(), messages, turns });
const callbacks = new Map<number, (event: unknown) => void>();
let callbackId = 0;
let grant: { text: string; question: string; token: string; revision: number } | null = null;
let stopped = false;
let finish: (() => void) | undefined;
let dispatches = 0;
let chartSaved: Record<string, unknown> | null = null;
let clipboardText = '';
Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (value: string) => { clipboardText = value; } } });

function persistUser(text: string, status: ConversationTurn['status'], turnId = 'turn-' + turns.length) {
  turns = [...turns, { id: turnId, conversation_id: id, status, sequence: turns.length + 1,
    schema_version: 1, created_at: now, updated_at: now }];
  messages = [...messages, { id: 'message-' + messages.length, conversation_id: id, turn_id: turnId,
    role: 'user', status: 'saved', text, sequence: messages.length + 1, schema_version: 1, created_at: now, citations: [] }];
  conversationRevision++;
  return turnId;
}

Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  transformCallback: (callback: (event: unknown) => void) => {
    callbacks.set(++callbackId, callback);
    return callbackId;
  },
  unregisterCallback: (handle: number) => callbacks.delete(handle),
  invoke: async (command: string, args?: Record<string, unknown>) => {
    const localResultCommand = ['get_execution_result', 'publish_investigation_evidence_result_v1', 'attach_investigation_evidence_v1'].includes(command);
    if (command !== 'probe_audit_codex_v1' && !localResultCommand && args?.projectId !== projectId) throw Error('Wrong fixture project');
    if (command !== 'probe_audit_codex_v1' && command !== 'list_conversations_v1' && !localResultCommand && args?.id !== id && args?.id !== other.id) throw Error('Wrong fixture conversation');
    switch (command) {
      case 'probe_audit_codex_v1': return {
        installed: true,
        models: [{ model: 'synthetic-model', display_name: 'Synthetic model', is_default: true }],
      };
      case 'list_conversations_v1': return fixtureMode.has('attachments') || fixtureMode.has('result-delivery') || fixtureMode.has('chart-result') || fixtureMode.has('chart-time') ? [summary, other] : [summary];
      case 'open_conversation_v1': return args?.id === other.id ? { ...other, messages: [], turns: [] } : detail();
      case 'list_conversation_proposals_v1': return args?.id === id ? [...proposals] : [];
      case 'get_analytical_chart_v1': {
        if (args?.id !== id || args?.proposalId !== 'proposal-1' || args?.executionId !== 'execution-1' || args?.evidenceId !== 'evidence-1') throw Error('Wrong chart result binding');
        return chartSaved;
      }
      case 'save_analytical_chart_v1': {
        if (args?.id !== id || args?.proposalId !== 'proposal-1' || args?.executionId !== 'execution-1' || args?.evidenceId !== 'evidence-1') throw Error('Wrong chart result binding');
        chartSaved = args?.config as Record<string, unknown>;
        return chartSaved;
      }
      case 'decide_conversation_proposal_v1': {
        if (args?.id !== id || args?.turnId !== proposals[0]?.turn_id || args?.proposalId !== proposals[0]?.id || args?.binding !== proposals[0]?.binding) throw Error('Wrong proposal binding');
        if (proposals[0].status !== 'pending') throw Error('Already decided');
        proposals[0] = { ...proposals[0], status: args?.approve ? 'approved' : 'rejected', decided_at: now };
        return proposals[0];
      }
      case 'run_conversation_proposal_v1': {
        if (args?.id !== id || args?.turnId !== proposals[0]?.turn_id || args?.proposalId !== proposals[0]?.id || args?.binding !== proposals[0]?.binding) throw Error('Wrong execution binding');
        if (proposals[0].status !== 'approved' || proposals[0].run_status) throw Error('Already run');
        proposals[0] = { ...proposals[0], run_status: 'running', step_id: 'step-1', execution_id: 'execution-1' };
        await new Promise(resolve => setTimeout(resolve, 900));
        proposals[0] = proposals[0].run_status === 'cancel_requested'
          ? { ...proposals[0], run_status: 'cancelled', run_error: 'The operation was cancelled.' }
          : fixtureMode.has('proposal-fail')
          ? { ...proposals[0], run_status: 'failed', run_error: 'The local analytical engine could not complete.' }
          : { ...proposals[0], run_status: 'succeeded', evidence_id: 'evidence-1', result_row_count: 2, preview: resultPreview };
        if (proposals[0].run_status === 'cancelled' || proposals[0].run_status === 'failed') throw Error(proposals[0].run_error ?? 'Execution failed.');
        return proposals[0];
      }
      case 'cancel_conversation_proposal_v1': {
        if (args?.id !== id || args?.turnId !== proposals[0]?.turn_id || args?.proposalId !== proposals[0]?.id || proposals[0].run_status !== 'running') throw Error('No running proposal');
        proposals[0] = { ...proposals[0], run_status: 'cancel_requested' };
        return proposals[0];
      }
      case 'get_execution_result': {
        if (args?.executionId !== 'execution-1') throw Error('Wrong execution');
        return { ...resultPreview, execution: { id: 'execution-1' } };
      }
      case 'pin_conversation_result_preview_v1': {
        if (args?.projectId !== projectId || args?.id !== id || args?.turnId !== 'proposal-turn' || args?.proposalId !== 'proposal-1') throw Error('Wrong historical result scope');
        proposals[0] = { ...proposals[0], preview: resultPreview };
        return proposals[0];
      }
      case 'publish_investigation_evidence_result_v1': {
        if (args?.evidenceId !== 'evidence-1') throw Error('Wrong evidence');
        proposals[0] = { ...proposals[0], result_id: 'result-1' };
        return { result_id: 'result-1', notebooks: [] };
      }
      case 'attach_investigation_evidence_v1': {
        if (args?.evidenceId !== 'evidence-1' || args?.notebookId !== null) throw Error('Wrong Notebook attachment');
        return { result_id: proposals[0].result_id, notebooks: [{ notebook_id: 'notebook-1', block_id: 'block-1' }] };
      }
      case 'get_conversation_context_state_v1': return { selected: selectedContext(String(args?.id)), limit: 8 };
      case 'get_conversation_turn_evidence_v1': return bigmartMode ? [{ evidence_id: evidenceId,
        selection: { kind: 'dataset', id: 'dataset' }, current_status: 'current',
        snapshot: { status: 'current', name: 'BigMart_Sales.csv', limitations: [],
          cached_schema: { columns: [{ name: 'Item_Type', data_type: 'text' }, { name: 'Item_Outlet_Sales', data_type: 'decimal' }] } } }]
        : fixtureMode.has('sent-attachment') ? [{ evidence_id: evidenceId,
        selection: { kind: 'notebook_cell', id: 'cell' }, current_status: 'current',
        snapshot: { status: 'current', name: 'Forecast cell', limitations: [] } }]
        : fixtureMode.has('citations') ? [{ evidence_id: evidenceId,
        selection: { kind: 'dataset', id: 'dataset' }, current_status: 'stale', snapshot: { status: 'current', name: 'Sales.csv',
          cached_schema: { columns: [{ name: 'revenue', data_type: 'integer' }] }, limitations: [] } }] : [];
      case 'list_conversation_context_options_v1': return { has_more: false,
        items: attachments.filter(item => item.label.toLowerCase().includes(String(args?.query).trim().toLowerCase())) };
      case 'set_conversation_context_v1':
        savedContext.set(String(args?.id), args?.selections as ContextSelection[]);
        contextRevision++;
        return;
      case 'prepare_conversation_turn_v1': {
        if (fixtureMode.has('blocked')) {
          throw { code: 'conversation_provider_unverified', message: 'Codex Chat is unavailable until this installation has been verified.' };
        }
        const evidence = selectedContext(String(args?.id)).map(item => ({ ...item, limitations: ['record_truncated_by_context_budget'] }));
        const markdown = args?.mode === 'analyze'
          ? `## Analyst-requested typed analysis\nReturn a typed rows or grouped-summary proposal.\n\n${evidence.length ? `## Selected analytical evidence\n${evidence.map(item => item.label).join('\n')}\n\n` : ''}## Latest user message\n\n    ${args?.text}\n`
          : evidence.length ? `## Selected analytical evidence\n${evidence.map(item => item.label + (item.selection.id === 'execution-1' ? `\n${JSON.stringify(resultPreview)}` : '')).join('\n')}\n\n${args?.text}` : String(args?.text);
        grant = { text: markdown, question: String(args?.text), token: 'fixture-grant-' + callbackId, revision: contextRevision };
        return { ...grant, evidence, model: args?.model, recipient: 'Synthetic recipient', includes_history: !args?.replaceThread };
      }
      case 'start_conversation_turn_v1': {
        if (!grant || args?.token !== grant.token || !args.acknowledgedDisclosure || !args.automaticReloadDisabled) {
          throw Error('Invalid fixture authorization');
        }
        if (grant.revision !== contextRevision) {
          grant = null;
          throw { code: 'conversation_consent_required', message: 'Review and approve a fresh disclosure for this exact message.' };
        }
        dispatches += 1;
        const question = grant.question;
        const grantId = grant.token;
        grant = null;
        const events = args.events as { id: number };
        const callback = callbacks.get(events.id);
        if (fixtureMode.has('sent-attachment')) await new Promise(resolve => setTimeout(resolve, 400));
        callback?.({ index: 0, message: { kind: 'waiting' } });
        if (!fixtureMode.has('preflight')) {
          callback?.({ index: 1, message: { kind: 'stage', stage: 'subscription_admitted' } });
          persistUser(question, 'running', grantId);
          savedContext.delete(id);
          contextRevision++;
          callback?.({ index: 2, message: { kind: 'stage', stage: 'context_saved' } });
          callback?.({ index: 3, message: { kind: 'stage', stage: 'provider_starting' } });
        }
        await new Promise<void>(resolve => { finish = resolve; });
        if (fixtureMode.has('analyze-invalid')) {
          turns = turns.map(turn => turn.id === grantId ? { ...turn, status: 'failed' as const } : turn);
          callback?.({ index: 4, end: true });
          throw { code: 'unknown_column', message: 'The selected column is not in this dataset.' };
        }
        if (fixtureMode.has('preflight') && stopped) {
          callback?.({ index: 4, end: true });
          return detail();
        }
        const status = stopped ? 'cancelled' : fixtureMode.has('failed') ? 'outcome_unknown' : 'completed';
        const turnId = grantId;
        turns = turns.map(turn => turn.id === turnId ? { ...turn, status } : turn);
        if (status === 'completed') {
          messages = [...messages, { id: 'final-reply', conversation_id: id, turn_id: turnId, role: 'assistant',
            status: 'saved', text: '**Final** fixture reply.', sequence: messages.length + 1, schema_version: 1, created_at: now, citations: [] }];
          if (fixtureMode.has('bigmart')) proposals.push({
            id: 'proposal-1', conversation_id: id, turn_id: turnId, investigation_id: 'synthetic-investigation',
            dataset_id: 'dataset', source_fingerprint: 'a'.repeat(64), binding: 'b'.repeat(64), created_at: now, decided_at: null,
            status: 'pending', request: { kind: 'group', filters: null, sort: [], group_by: ['Item_Type'],
              aggregations: [{ op: 'sum', column: 'Item_Outlet_Sales', alias: 'total_revenue' }], limit: 10, offset: 0 },
            run_status: null, step_id: null, execution_id: null, evidence_id: null, result_id: null, preview: null,
            run_error: null, result_row_count: null,
          });
          conversationRevision++;
        }
        callback?.({ index: 4, end: true });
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
    {(fixtureMode.has('attachments') || fixtureMode.has('result-delivery') || fixtureMode.has('chart-result') || fixtureMode.has('chart-time')) && <div>
      <button type="button" onClick={() => conversations.open(id)}>Open first</button>
      <button type="button" onClick={() => conversations.open(other.id)}>Open second</button>
    </div>}
    <ChatWorkspace chat={{ ...conversations, start: () => {} }} datasets={[{ id: 'dataset', name: bigmartMode ? 'BigMart_Sales.csv' : 'Sales.csv' }]}
      onNavigateEvidence={() => { document.documentElement.dataset.navigated = 'true'; }}
      onNotebookResult={(notebookId, blockId) => { document.documentElement.dataset.notebook = `${notebookId}/${blockId}`; }}
      onOpenSessionResult={resultId => { document.documentElement.dataset.sessionResult = resultId; }}
      onSessionResultPublished={resultId => { document.documentElement.dataset.published = resultId; }}/>
  </div>;
}

createRoot(document.getElementById('root')!).render(<Preview/>);

if (fixtureMode.has('verify')) {
  function check(condition: unknown, description: string): asserts condition {
    if (!condition) throw Error(description);
  }
  function button(label: string) {
    return [...document.querySelectorAll('button')].find(button => (button.getAttribute('aria-label') ?? button.textContent?.trim()) === label);
  }
  function menuItem(label: string) {
    return [...document.querySelectorAll<HTMLElement>('[data-slot="menu-item"]')].find(item => item.textContent?.trim() === label);
  }
  async function waitFor<T>(description: string, find: () => T | undefined | null | false): Promise<T> {
    for (let attempt = 0; attempt < 150; attempt++) {
      const value = find();
      if (value) return value;
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    throw Error('Timed out: ' + description);
  }
  const question = bigmartMode ? 'analyse revenue per item type' : 'How was revenue calculated?';
  function type(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
    const prototype = input instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
    Object.getOwnPropertyDescriptor(prototype, 'value')?.set?.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }

  async function verifyAttachments(composer: HTMLTextAreaElement) {
    button('Prompt actions')?.click();
    const attach = await waitFor('Attach context action', () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find(item => item.textContent?.trim() === 'Attach context'));
    check(!document.querySelector('input[aria-label="Search prompt actions"]'), 'Two-action menu still has a search field');
    check(attach.getBoundingClientRect().width < 200, 'Prompt actions menu is too wide');
    if (fixtureMode.has('actions-menu')) return;
    attach.click();
    const search = await waitFor('context search', () => document.querySelector<HTMLInputElement>('input[aria-label="Search context"]'));
    await waitFor('all attachment categories', () => attachments.every(item => button(item.label)));
    type(search, 'sale');
    await waitFor('matching dataset only', () => !!button('Sales.csv') && !button('Forecast cell'));
    (await waitFor('select dataset', () => !button('Sales.csv')?.disabled && button('Sales.csv'))).click();
    await waitFor('saved selection', () => button('Sales.csv')?.getAttribute('aria-pressed') === 'true');
    if (fixtureMode.has('picker')) return;
    (await waitFor('close picker', () => !button('Done')?.disabled && button('Done'))).click();
    await waitFor('attached chip', () => button('Remove Sales.csv'));
    check(document.querySelector('[aria-label="Attached context"]')?.textContent?.includes('Stale'), 'Stale chip is unlabelled');
    check(document.querySelector('[data-slot="attachment"][data-orientation="horizontal"]'),
      `Selected context is not an Attachment tile: ${document.querySelector('[aria-label="Attached context"]')?.innerHTML.slice(0, 500)}`);
    if (fixtureMode.has('tile')) return;
    button('Open second')?.click();
    await waitFor('second conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
    check(!button('Remove Sales.csv'), 'Selection leaked to another conversation');
    button('Open first')?.click();
    await waitFor('restored conversation context', () => button('Remove Sales.csv'));

    type(composer, question);
    (await waitFor('send attached context', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
    await waitFor('exact evidence Markdown', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent?.includes('Sales.csv'));
    (await waitFor('attached source status', () => button('Context sources · 1 attached'))).click();
    await waitFor('actual disclosure truncation', () => document.body.textContent?.includes('Sales.csv · Stale, Truncated'));
    const boxes = [...document.querySelectorAll<HTMLInputElement>('[role="dialog"] input[type="checkbox"]')];
    check(boxes.length === 2 && boxes.every(box => !box.checked), 'Consent was preselected');
    boxes.forEach(box => box.click());
    contextRevision++; // Simulates a concurrent change between preview and claim.
    (await waitFor('authorize preview', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
    await waitFor('stale grant rejection', () => document.body.textContent?.includes('Review and approve a fresh disclosure'));
    check(dispatches === 0, 'Stale disclosure dispatched');
    check(composer.value === question && !document.querySelector('.chat-message[data-role="user"]'), 'Rejected disclosure lost the recoverable draft');
    (await waitFor('remove attachment', () => !button('Remove Sales.csv')?.disabled && button('Remove Sales.csv'))).click();
    await waitFor('no attachment chips', () => !document.querySelector('[aria-label="Attached context"]'));
    (await waitFor('request new disclosure', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
    await waitFor('new disclosure without removed attachment', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent === question);
    check(button('Authorize and send')?.disabled, 'New request reused a previous approval');
  }

  void (async () => {
    if (fixtureMode.has('message-actions')) {
      const user = await waitFor('saved user message', () => document.querySelector<HTMLElement>('.chat-message[data-role="user"]'));
      const assistant = await waitFor('saved assistant message', () => document.querySelector<HTMLElement>('.chat-message[data-role="assistant"]'));
      check(!!user.querySelector('[data-slot="message-footer"] time') && !!assistant.querySelector('[data-slot="message-footer"] time') &&
        !document.querySelector('.chat-message [data-slot="message-header"]'), 'Timestamps did not move into message footers');
      check(user.querySelector('[data-slot="message-footer"]')?.getBoundingClientRect().height! >= 24 &&
        assistant.querySelector('[data-slot="message-footer"]')?.getBoundingClientRect().height! >= 24,
        'Footer actions did not reserve space');
      const userCopy = user.querySelector<HTMLButtonElement>('button[aria-label="Copy message"]')!;
      userCopy.focus();
      await waitFor('keyboard focus reveals actions', () =>
        getComputedStyle(user.querySelector('.chat-message-actions')!).opacity === '1');
      userCopy.click();
      await waitFor('copied user message', () => clipboardText === 'Summarize revenue by category.' &&
        !!user.querySelector('button[aria-label="Copied"]'));
      assistant.querySelector<HTMLButtonElement>('button[aria-label="Copy message"]')?.click();
      await waitFor('copied assistant Markdown', () => clipboardText === 'A recorded answer with its original analytical result.');
      user.querySelector<HTMLButtonElement>('button[aria-label="Edit message in composer"]')?.click();
      const composer = await waitFor('edited draft', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      await waitFor('original question in composer', () => composer.value === 'Summarize revenue by category.');
      check(!!assistant.querySelector('button[aria-label="Finish the current draft to regenerate"]'),
        'Regenerate could overwrite an unsent draft');
      type(composer, '');
      (await waitFor('regenerate action', () => assistant.querySelector<HTMLButtonElement>('button[aria-label="Regenerate as a new turn"]'))).click();
      const outbound = await waitFor('regeneration disclosure', () => document.querySelector<HTMLElement>('pre[aria-label="Message to send"]'));
      check(outbound.textContent === 'Summarize revenue by category.' && dispatches === 0 &&
        document.body.textContent?.includes('The saved answer and analytical results remain.'),
        'Regenerate bypassed exact disclosure or altered the original answer');
      const boxes = [...document.querySelectorAll<HTMLInputElement>('[role="dialog"] input[type="checkbox"]')];
      check(boxes.length === 2 && button('Authorize and send')?.disabled, 'Regeneration skipped fresh consent');
      boxes[0].click(); boxes[1].click();
      (await waitFor('regeneration authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      await waitFor('new guarded turn', () => dispatches === 1 && messages.filter(item => item.role === 'user').length === 2);
      check(messages.some(item => item.id === 'proposal-answer' && item.text === 'A recorded answer with its original analytical result.') &&
        proposals[0].run_status === 'succeeded' && !!document.querySelector('[data-slot="chat-analytical-proposal"]'),
        'Regeneration replaced the original response or executed result');
      finish?.();
      await waitFor('regenerated reply saved', () => messages.filter(item => item.role === 'assistant').length === 2);
      return;
    }
    if (fixtureMode.has('result-partial')) {
      await waitFor('partial result', () => document.body.textContent?.includes('Partial preview'));
      button('More result actions')?.click();
      const publishAction = await waitFor('partial publication action', () => menuItem('Save to Session Results'));
      check(publishAction.hasAttribute('data-disabled') || publishAction.getAttribute('aria-disabled') === 'true',
        'Partial result could be published as a complete table');
      button('More result actions')?.click();
      check(document.body.textContent?.includes('More matching rows may exist'), 'Missing operation limit notice');
      check(document.body.textContent?.includes('omits rows, columns, or long cell values'), 'Missing preview truncation notice');
      (await waitFor('partial chart option', () => button('Chart view')?.getAttribute('aria-disabled') !== 'true' && button('Chart view'))).click();
      await waitFor('partial chart rendered', () => document.querySelector('.analytical-chart svg.recharts-surface'));
      check(document.body.textContent?.includes('Partial preview') && document.body.textContent?.includes('omits rows, columns, or long cell values'),
        'Chart hid the partial or truncated data notice');
      return;
    }
    if (fixtureMode.has('result-historical')) {
      (await waitFor('historical preview action', () => button('Load historical preview'))).click();
      const table = await waitFor('recovered result table', () => document.querySelector<HTMLElement>('.chat-result-delivery [data-slot="table"]'));
      check(table.textContent?.includes('18'), 'Explicit historical preview did not show saved data');
      return;
    }
    if (fixtureMode.has('result-delivery')) {
      const table = await waitFor('persisted result preview', () => document.querySelector<HTMLElement>('.chat-result-delivery [data-slot="table"]'));
      check(table.textContent?.includes('18') && table.textContent?.includes('Category'), 'Persisted result cells were not rendered');
      check(!!document.querySelector('.chat-result-delivery [role="tablist"]') &&
        button('Table view')?.getAttribute('role') === 'tab' && button('Chart view')?.getAttribute('role') === 'tab',
        'Result view tabs are missing keyboard semantics');
      check(button('Operation details')?.getAttribute('aria-expanded') === 'false', 'Completed operation parameters did not collapse');
      button('Operation details')?.click();
      await waitFor('expanded operation parameters', () => button('Operation details')?.getAttribute('aria-expanded') === 'true');
      button('Operation details')?.click();
      button('Result details')?.click();
      await waitFor('stable evidence ID', () => document.body.textContent?.includes('evidence-1'));
      button('Result details')?.click();
      button('Open Result')?.click();
      await waitFor('full result dialog', () => document.querySelector('[role="dialog"] [data-slot="table"]'));
      button('Close')?.click();
      button('More result actions')?.click();
      (await waitFor('Add to Notebook', () => menuItem('Add to Notebook'))).click();
      await waitFor('Notebook navigation', () => document.documentElement.dataset.notebook === 'notebook-1/block-1');
      button('More result actions')?.click();
      (await waitFor('Save to Session Results', () => menuItem('Save to Session Results'))).click();
      await waitFor('session registry publication', () => document.documentElement.dataset.published === 'result-1');
      button('More result actions')?.click();
      (await waitFor('Open Session Result', () => menuItem('Open Session Result'))).click();
      check(document.documentElement.dataset.sessionResult === 'result-1', 'Session Result did not navigate');
      button('Discuss')?.click();
      await waitFor('pinned result attachment', () => button('Remove Grouped summary'));
      const composer = document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!;
      type(composer, 'What does this grouped result show?');
      (await waitFor('send action', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      const disclosed = await waitFor('fresh result disclosure', () => document.querySelector<HTMLElement>('pre[aria-label="Message to send"]'));
      check(disclosed.textContent?.includes('18') && disclosed.textContent?.includes('Grouped summary'), 'Exact result data was not disclosed');
      check(dispatches === 0 && !!button('Authorize and send')?.disabled, 'Discuss Result sent without fresh consent');
      button('Cancel')?.click();
      await waitFor('closed disclosure', () => !document.querySelector('pre[aria-label="Message to send"]'));
      button('Open second')?.click();
      await waitFor('separate conversation', () => document.querySelector('#chat-title')?.textContent === 'Second conversation');
      check(!button('Remove Grouped summary') && !document.querySelector('.chat-result-delivery'), 'Result leaked to another conversation');
      button('Open first')?.click();
      await waitFor('restored historical result', () => document.querySelector('.chat-result-delivery [data-slot="table"]'));
      await waitFor('restored result attachment', () => button('Remove Grouped summary'));
      button('Result details')?.click();
      await waitFor('restored result provenance', () => document.body.textContent?.includes('Evidence ID') && document.body.textContent?.includes('evidence-1'));
      return;
    }
    if (fixtureMode.has('chart-result') || fixtureMode.has('chart-time')) {
      await waitFor('persisted chartable result', () => document.querySelector('.chat-result-delivery [data-slot="table"]'));
      const recommended = fixtureMode.has('chart-time') ? 'Line' : 'Bar';
      await waitFor('chart recommendation ready', () => button('Chart view')?.getAttribute('aria-disabled') !== 'true' && button('Chart view'));
      (await waitFor('chart switch', () => button('Chart view'))).click();
      await waitFor('saved chart config', () => chartSaved?.kind === recommended.toLowerCase());
      await waitFor('rendered chart', () => document.querySelector('.analytical-chart svg.recharts-surface'));
      check(getComputedStyle(button('Table view')!).backgroundColor === 'rgba(0, 0, 0, 0)',
        'Inactive result tab retained a filled rectangle');
      const nextKind = fixtureMode.has('chart-time') ? 'Area' : 'Donut';
      button('Chart settings')?.click();
      const settings = await waitFor('chart settings popover', () => document.querySelector<HTMLElement>('.chat-chart-settings-popover'));
      check(settings.getBoundingClientRect().width <= 230, 'Chart settings popover remained too wide');
      button('Chart type')?.click();
      await waitFor('chart type options', () => document.querySelector('.base-select-popup'));
      const incompatible = [...document.querySelectorAll<HTMLElement>('[data-slot="select-item-text"]')]
        .find(item => item.textContent?.trim() === (fixtureMode.has('chart-time') ? 'Donut' : 'Line'))?.parentElement;
      check(incompatible?.getAttribute('aria-disabled') === 'true' || incompatible?.hasAttribute('data-disabled'), `An incompatible chart type remained selectable: ${incompatible?.outerHTML}; popup ${document.querySelector('.base-select-popup')?.outerHTML}`);
      const option = await waitFor('compatible chart type', () => [...document.querySelectorAll<HTMLElement>('[data-slot="select-item-text"]')]
        .find(item => item.textContent?.trim() === nextKind)?.parentElement);
      option.click();
      await waitFor('changed chart persisted', () => chartSaved?.kind === nextKind.toLowerCase());
      await waitFor('selected chart rendered', () => document.querySelector(`.analytical-chart[aria-label^="${nextKind.toLowerCase()} chart"] svg.recharts-surface`));
      button('Chart settings')?.click();
      button('Table view')?.click();
      await waitFor('table restored', () => document.querySelector('.chat-result-delivery [data-slot="table"]'));
      button('Open second')?.click();
      await waitFor('different conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
      check(!document.querySelector('.analytical-chart'), 'Chart leaked into another conversation');
      button('Open first')?.click();
      await waitFor('saved result reopened', () => document.querySelector('.chat-result-delivery [data-slot="table"]'));
      (await waitFor('reopened chart switch', () => button('Chart view')?.getAttribute('aria-disabled') !== 'true' && button('Chart view'))).click();
      await waitFor('reopened chart rendered', () => document.querySelector('.analytical-chart svg.recharts-surface'));
      button('Chart settings')?.click();
      await waitFor('reopened saved chart type', () => button('Chart type')?.textContent?.includes(nextKind));
      return;
    }
    if (['proposal-run', 'proposal-cancel', 'proposal-fail'].some(mode => fixtureMode.has(mode))) {
      await waitFor('proposal approval', () => button('Approve'));
      button('Approve')?.click();
      await waitFor('run action', () => button('Run analysis'));
      button('Run analysis')?.click();
      await waitFor('running tool', () => document.querySelector('[data-slot="chat-proposal-tool"] [data-status="running"]'));
      if (fixtureMode.has('proposal-cancel')) {
        (await waitFor('stop action', () => button('Stop analysis'))).click();
        await waitFor('cancelled tool', () => document.body.textContent?.includes('Analytical operation stopped'));
        check(!button('Run analysis'), 'Cancelled proposal became runnable again');
      } else if (fixtureMode.has('proposal-fail')) {
        await waitFor('failed tool', () => document.body.textContent?.includes('Analytical operation failed'));
        check(!button('Run analysis'), 'Failed proposal became runnable again');
        (await waitFor('failed details', () => button('Analytical operation failed'))).click();
        await waitFor('failure reason', () => document.body.textContent?.includes('The local analytical engine could not complete.'));
        await new Promise(resolve => setTimeout(resolve, 100));
        check(!document.querySelector('[role="alert"]'), 'Saved failure was duplicated outside the execution Trace');
      } else {
        await waitFor('completed tool', () => document.body.textContent?.includes('Analyzed selected dataset'));
        check(!button('Run analysis'), 'Successful proposal became runnable again');
        (await waitFor('result details', () => button('Result details'))).click();
        await waitFor('stable evidence reference', () => document.body.textContent?.includes('evidence-1'));
        check(document.body.textContent?.includes('execution-1'), 'Execution provenance is missing');
      }
      return;
    }
    if (fixtureMode.has('proposal-reopen')) {
      await waitFor('recovered interruption', () => document.body.textContent?.includes('Analytical operation interrupted'));
      check(!button('Run analysis') && !button('Stop analysis'), 'Recovered proposal exposed an execution action');
      (await waitFor('recovery details', () => button('Analytical operation interrupted'))).click();
      await waitFor('interruption reason', () => document.body.textContent?.includes('Execution was interrupted before completion.'));
      return;
    }
    if (fixtureMode.has('proposals')) {
      const card = await waitFor('proposal confirmation', () => document.querySelector<HTMLElement>('[data-slot="chat-analytical-proposal"]'));
      for (const expected of ['Sales.csv', 'Amount > 5', 'Category', 'total: SUM(Amount)', 'total desc, nulls last', 'Limit', '10']) {
        check(card.textContent?.includes(expected), `Missing proposal detail: ${expected}`);
      }
      check(card.querySelector('[data-slot="item"]') === null && card.getAttribute('data-variant') === 'outline', 'Confirmation is not the outlined Item');
      button('Approve')?.click();
      await waitFor('persisted approval label', () => card.textContent?.includes('Approved to run'));
      check(!button('Approve') && !button('Reject'), 'Decided proposal still has actions');
      return;
    }
    if (fixtureMode.has('citations')) {
      const cited = await waitFor('verified citation', () => button('Sales.csv, Dataset citation'));
      check(!!document.querySelector('.chat-citation-unsupported'), 'Unsupported ID was rendered as verified evidence');
      const style = getComputedStyle(cited);
      const swatch = document.createElement('span');
      swatch.style.color = 'var(--color-link-foreground)';
      document.body.append(swatch);
      const linkColor = getComputedStyle(swatch).color;
      swatch.remove();
      check(style.backgroundColor === 'rgba(0, 0, 0, 0)' && style.borderTopWidth === '0px' &&
        style.paddingLeft === '0px' && style.display.startsWith('inline') && style.color === linkColor,
        'Verified citation still has button chrome or lacks the semantic link color');
      cited.focus();
      cited.click();
      await waitFor(`pinned historical preview (active=${document.activeElement?.getAttribute('aria-label')}, popup=${!!document.querySelector('[data-slot="hover-card-content"]')})`, () => document.body.textContent?.includes('Snapshot disclosed with this reply. Current source: stale.'));
      check(document.body.textContent?.includes('revenue'), 'Pinned schema is missing from preview');
      button('Open source')?.click();
      check(document.documentElement.dataset.navigated === 'true', 'Citation did not navigate to source');
      return;
    }
    if (fixtureMode.has('attachment-wrap')) {
      const group = await waitFor('draft attachment group', () => document.querySelector<HTMLElement>('.chat-persistent-context [data-slot="attachment-group"]'));
      check(!document.querySelector('.chat-context-caption'), 'Composer has an unnecessary attachment caption');
      group.style.width = '340px';
      const chips = [...group.querySelectorAll<HTMLElement>('[data-slot="attachment"]')];
      check(chips.length === 4 && chips[0].textContent?.includes('Sales.csv') && chips[1].textContent?.includes('Forecast cell') &&
        chips[0].getBoundingClientRect().left < chips[1].getBoundingClientRect().left &&
        chips[2].getBoundingClientRect().top > chips[0].getBoundingClientRect().top,
        'Draft attachments are not left aligned in insertion order with wrapping');
      return;
    }
    if (fixtureMode.has('long')) {
      const viewport = await waitFor('long conversation viewport', () => document.querySelector<HTMLElement>('.chat-transcript'));
      await waitFor('long conversation rendered', () => document.querySelectorAll('.chat-message').length === 90);
      check(viewport.scrollHeight > viewport.clientHeight * 3, 'Long conversation did not scroll');
      check(!document.querySelector('.chat-message[data-arrival]'), 'Historical messages replayed entrance motion');
      await new Promise(resolve => setTimeout(resolve, 330));
      viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -200, bubbles: true }));
      viewport.scrollTop = 0;
      viewport.dispatchEvent(new Event('scroll'));
      await waitFor('earlier messages visible', () => viewport.scrollTop < 10);
      const firstTrace = document.querySelector<HTMLElement>('[data-slot="chat-turn-trace"] button');
      firstTrace?.click();
      await waitFor('expanded historical activity', () => firstTrace?.getAttribute('aria-expanded') === 'true');
      check(viewport.scrollTop < 30, 'Expanding an earlier trace moved the reading position');
      check(!!document.querySelector('[data-slot="message-scroller-button"]'), 'Jump to latest control is missing');
      (document.querySelector<HTMLElement>('[data-slot="message-scroller-button"]'))?.click();
      await waitFor('jumped to latest', () => viewport.scrollTop > viewport.scrollHeight - viewport.clientHeight - 30);
      const content = document.querySelector<HTMLElement>('.chat-thread')!;
      const growth = document.createElement('div');
      growth.style.height = '240px';
      content.append(growth);
      await waitFor('bottom anchored after content growth', () => viewport.scrollTop > viewport.scrollHeight - viewport.clientHeight - 30);
      viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -200, bubbles: true }));
      viewport.scrollTop = 0;
      viewport.dispatchEvent(new Event('scroll'));
      growth.style.height = '480px';
      await new Promise(resolve => setTimeout(resolve, 100));
      check(viewport.scrollTop < 30, 'Content growth moved the reader away from older messages');
      growth.remove();
      return;
    }
    const composer = await waitFor('composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
    const frame = await waitFor('conversation frame', () => document.querySelector('.chat-conversation'));
    const firstPrompt = await waitFor('first prompt', () => document.querySelector('.chat-first-prompt'));
    const form = composer.form;
    check(form, 'Composer has no form');
    check((await waitFor('selected model', () => button('Selected model: Synthetic model')))?.disabled,
      'Composer did not display the selected Codex model');
    check(button('Ask')?.getAttribute('aria-pressed') === 'true' && button('Analyze')?.getAttribute('aria-pressed') === 'false',
      'Ask is not the default mode');
    check(button('Effort: Low, selection unavailable')?.disabled, 'Composer effort control was enabled');
    const inputGroup = form.querySelector('[data-slot="input-group"]');
    const submit = button('Send to Codex');
    check(inputGroup && submit, 'Missing Prompt Input controls');
    check(getComputedStyle(inputGroup).borderTopLeftRadius === '16px', 'Prompt shape differs from Base Rhea');
    check(submit.getBoundingClientRect().width === 32 && submit.getBoundingClientRect().height === 32,
      'Send button differs from the upstream icon-sm dimensions');
    check(getComputedStyle(composer).fontSize === '14px', `Prompt text differs from Base Rhea desktop size: ${getComputedStyle(composer).fontSize}`);
    check(inputGroup.getBoundingClientRect().width > 500, 'Prompt did not reach the shared conversation width');
    const unfocusedGroupColor = getComputedStyle(inputGroup).backgroundColor;
    const unfocusedTextColor = getComputedStyle(composer).backgroundColor;
    composer.focus();
    check(document.activeElement === composer, 'Prompt did not receive focus');
    check(getComputedStyle(composer).outlineStyle === 'none', 'Focused textarea showed an outline');
    const focusedGroup = getComputedStyle(inputGroup);
    check(focusedGroup.backgroundColor === unfocusedGroupColor && getComputedStyle(composer).backgroundColor === unfocusedTextColor,
      'Prompt background changed on focus');
    check(focusedGroup.borderTopColor === 'rgba(0, 0, 0, 0)' && focusedGroup.boxShadow === 'none',
      'Focused prompt showed a border or ring');
    const promptActions = button('Prompt actions');
    check(promptActions, 'Missing prompt action button');
    const defaultButtonBorder = getComputedStyle(promptActions).borderTopColor;
    promptActions.focus();
    check(getComputedStyle(promptActions).outlineStyle === 'none' && getComputedStyle(promptActions).borderTopColor === defaultButtonBorder,
      'Focused prompt action showed a new border or outline');
    composer.focus();
    const firstPromptRect = firstPrompt.getBoundingClientRect();
    const frameRect = frame.getBoundingClientRect();
    const formRect = form.getBoundingClientRect();
    check(Math.abs((firstPromptRect.top + formRect.bottom) - (frameRect.top + frameRect.bottom)) <= 4,
      'First prompt and composer were not centered together');
    if (fixtureMode.has('empty')) {
      button('Analyze')?.click();
      await waitFor('analyze without dataset', () => button('Analyze')?.getAttribute('aria-pressed') === 'true');
      check(button('Send to Codex')?.disabled && document.body.textContent?.includes('Attach a dataset as selected context'),
        'Analyze mode sent without approved dataset context');
      button('Ask')?.click();
      return;
    }
    if (fixtureMode.has('attachments')) return verifyAttachments(composer);
    if (fixtureMode.has('analyze') || bigmartMode) {
      button('Analyze')?.click();
      await waitFor('analyze mode', () => button('Analyze')?.getAttribute('aria-pressed') === 'true');
      check(composer.placeholder.includes('typed analysis'), 'Analyze mode does not explain typed analysis');
    }
    type(composer, question);
    const send = await waitFor('Send enabled', () => !button('Send to Codex')?.disabled && button('Send to Codex'));
    check(composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true, cancelable: true })),
      'Shift+Enter prevented a newline');
    if (fixtureMode.has('blocked')) send.click();
    else check(!composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })),
      'Enter did not submit the prompt');
    check(dispatches === 0, 'Enter bypassed disclosure');
    if (fixtureMode.has('blocked')) {
      await waitFor('compatibility blocker', () => document.body.textContent?.includes('this installation has been verified'));
      check(button('Authorize and send')?.disabled, 'Blocked provider exposed authorization');
      button('Cancel')?.click();
      (await waitFor('prompt actions', () => button('Prompt actions'))).click();
      (await waitFor('offline save', () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
        .find(item => item.textContent?.trim() === 'Save locally'))).click();
      await waitFor('local message', () => document.querySelector('.chat-message-body')?.textContent === question);
      check(dispatches === 0, 'Blocked flow used provider transport');
      return;
    }
    if (fixtureMode.has('replace')) {
      (await waitFor('omit-history action', () => button('Omit saved messages'))).click();
      await waitFor('new preview', () => document.body.textContent?.includes('This request includes the new message only.'));
    }
    (await waitFor('context sources', () => [...document.querySelectorAll('button')]
      .find(item => item.textContent?.trim().startsWith('Context sources')))).click();
    await waitFor('new message source', () => document.body.textContent?.includes('New message'));
    check(document.body.textContent?.includes('Recent saved messages from this conversation') !== fixtureMode.has('replace'),
      'Context sources did not match the disclosure');
    const preview = await waitFor('exact preview', () => document.querySelector('pre[aria-label="Message to send"]'));
    check(fixtureMode.has('analyze') || bigmartMode ? preview.textContent?.includes('Return a typed rows or grouped-summary proposal')
      : fixtureMode.has('sent-attachment') || fixtureMode.has('preflight') ? preview.textContent?.includes('Forecast cell') && preview.textContent.endsWith(question)
      : preview.textContent === question, 'Outbound message changed');
    if (fixtureMode.has('analyze') || bigmartMode) {
      check(preview.textContent?.includes(`## Latest user message\n\n    ${question}\n`),
        'Analyze instructions leaked into the analyst message');
    }
    const boxes = [...document.querySelectorAll<HTMLInputElement>('[role="dialog"] input[type="checkbox"]')];
    check(boxes.length === 2 && button('Authorize and send')?.disabled, 'Consent was preselected');
    boxes[0].click();
    check(button('Authorize and send')?.disabled, 'Disclosure skipped separate reload confirmation');
    boxes[1].click();
    const authorize = await waitFor('authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'));
    if (fixtureMode.has('disclosure') || fixtureMode.has('analyze')) return;
    authorize.click();
    await waitFor('question in timeline', () => document.querySelector('.chat-message[data-role="user"] .chat-message-body')?.textContent === question);
    if (fixtureMode.has('sent-attachment') || fixtureMode.has('preflight')) {
      check(composer.value === '' && !button('Remove Forecast cell'), 'Attachment or text remained in the composer after Send');
      check(!!document.querySelector('.chat-message[data-role="user"] [data-slot="attachment"]'),
        'Pending message did not receive the attachment snapshot');
    }
    if (fixtureMode.has('analyze-invalid')) {
      finish?.();
      await waitFor('visible proposal validation failure', () => document.querySelector<HTMLElement>('.chat-composer [role="alert"]')?.textContent?.includes('selected column is not in this dataset'));
      check(!button('Remove BigMart_Sales.csv') && !!document.querySelector('.chat-message[data-role="user"] [data-slot="attachment"]'),
        'Failed post-claim analysis lost its sent snapshot or retained draft context');
      check(!button('Approve'), 'Invalid proposal became approvable');
      return;
    }
    if (fixtureMode.has('bigmart')) {
      const sent = await waitFor('pinned BigMart attachment', () => document.querySelector<HTMLElement>('.chat-message[data-role="user"] [data-slot="attachment"]'));
      check(sent.textContent?.includes('BigMart_Sales.csv'), 'Submitted BigMart snapshot is missing');
      await waitFor('cleared draft context', () => !button('Remove BigMart_Sales.csv'));
      check(composer.value === '', 'Accepted Analyze submission did not clear the draft');
      finish?.();
      await waitFor('generated BigMart proposal', () => button('Approve'));
      check(!!document.querySelector('[data-slot="chat-analytical-proposal"][data-arrival="proposal"]'), 'New proposal did not enter');
      check(document.body.textContent?.includes('Item_Type') && document.body.textContent?.includes('Item_Outlet_Sales'),
        'The typed proposal does not show BigMart grouping and revenue fields');
      button('Approve')?.click();
      (await waitFor('approved BigMart run', () => button('Run analysis'))).click();
      const table = await waitFor('inline BigMart DuckDB result', () => document.querySelector<HTMLElement>('.chat-result-delivery [data-slot="table"]'));
      check(!!document.querySelector('.chat-result-delivery[data-arrival="result"]'), 'New analytical result did not enter');
      check(table.textContent?.includes('Dairy') && table.textContent?.includes('30.0') &&
        table.textContent?.includes('Snack Foods') && table.textContent?.includes('20.0'),
        'Inline BigMart result omitted expected grouped totals');
      check(!button('Remove BigMart_Sales.csv') && !!document.querySelector('.chat-message[data-role="user"] [data-slot="attachment"]'),
        'Draft context or historical snapshot did not reconcile after execution');
      return;
    }
    check(![...document.querySelectorAll('.chat-message-meta strong')].some(label => ['You', 'Assistant'].includes(label.textContent ?? '')),
      'Role labels remain visible');
    if (fixtureMode.has('sent-attachment')) {
      const chip = await waitFor('sent attachment', () => document.querySelector<HTMLElement>('.chat-message[data-role="user"] [data-slot="attachment"]'));
      const bubble = document.querySelector<HTMLElement>('.chat-message[data-role="user"] [data-slot="bubble"]');
      check(!!bubble && chip.getBoundingClientRect().bottom <= bubble.getBoundingClientRect().top, 'Sent attachment is below the message bubble');
    }
    check(composer.value === '', 'Composer did not clear after authorization');
    check(document.querySelector('[data-slot="chat-turn-trace"] button[aria-expanded="true"]'), 'Active trace is not expanded');
    if (!fixtureMode.has('preflight')) await waitFor('host processing checkpoint', () => document.body.textContent?.includes('Codex request in progress'));
    if (!fixtureMode.has('preflight')) check(messages.length === 1, 'Claimed question was not persisted');
    if (fixtureMode.has('cancel') || fixtureMode.has('preflight')) {
      (await waitFor('stop', () => button('Stop reply'))).click();
      await waitFor('pending stop', () => button('Stopping…')?.disabled);
      check(!turns.some(turn => turn.status === 'cancelled'), 'Stop acknowledgement was treated as terminal');
    }
    finish?.();
    if (fixtureMode.has('preflight')) {
      await waitFor('turn settled before dispatch', () => button('Send to Codex'));
      check(composer.value === question && !!button('Remove Forecast cell') && !messages.length,
        'Early stop lost the unsent draft or attachment');
      return;
    }
    const expected = fixtureMode.has('cancel') ? 'Stopped after'
      : fixtureMode.has('failed') ? 'Outcome unknown after' : 'Final fixture reply.';
    await waitFor('terminal state', () => document.body.textContent?.includes(expected));
    check(!document.querySelector('.chat-first-prompt'), 'First prompt stayed visible after starting the conversation');
    check(form === composer.form && Math.abs(form.getBoundingClientRect().bottom - frame.getBoundingClientRect().bottom) <= 4,
      'The same composer did not dock at the bottom of the conversation');
    check(document.querySelectorAll('.chat-message[data-role="user"]').length === 1, 'Claimed question was duplicated');
    check(dispatches === 1, 'Authorized turn dispatched more than once');
    if (expected === 'Final fixture reply.') {
      check(document.querySelector('.chat-response strong')?.textContent === 'Final', 'Assistant reply was not rendered as Markdown');
      check(!!document.querySelector('.chat-message[data-role="assistant"][data-arrival="response"]'),
        'Newly completed assistant response did not enter as one unit');
      const trace = await waitFor('worked duration', () => document.querySelector<HTMLElement>('.chat-message[data-role="assistant"] [data-slot="chat-turn-trace"]'));
      const response = document.querySelector<HTMLElement>('.chat-response');
      check(!!response && trace.getBoundingClientRect().bottom <= response.getBoundingClientRect().top, 'Activity is not above the assistant reply');
      (await waitFor('recorded activity', () => button('Worked for 0s'))).click();
      await waitFor('saved reply trace', () => document.body.textContent?.includes('Codex reply received and saved'));
      if (fixtureMode.has('sent-attachment')) {
        const chip = await waitFor('saved sent attachment', () => document.querySelector<HTMLElement>('.chat-message[data-role="user"] [data-slot="attachment"]'));
        const bubble = document.querySelector<HTMLElement>('.chat-message[data-role="user"] [data-slot="bubble"]');
        check(!!bubble && chip.getBoundingClientRect().bottom <= bubble.getBoundingClientRect().top, 'Saved sent attachment is below the message bubble');
      }
    } else check(!!document.querySelector('[data-slot="chat-turn-trace"]'), 'Terminal trace is missing');
  })().then(() => { document.documentElement.dataset.verification = 'passed'; document.title = 'PASS · Chat fixture'; }, error => {
    document.documentElement.dataset.verification = 'failed';
    document.documentElement.dataset.failure = String(error);
    document.title = `FAIL · ${String(error)}`;
  });
}
