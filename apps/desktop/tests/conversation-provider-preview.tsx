import { createRoot } from 'react-dom/client';
import { useState } from 'react';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import App from '../src/App';
import AIProvidersSettings from '../src/AIProvidersSettings';
import { ChatSidebar, ChatWorkspace, useChatInvestigation } from '../src/ChatWorkspace';
import type { AnalyticalProposal } from '../src/ChatProposal';
import type { NativeResult } from '../src/NativeChatResult';
import type { PlanHeader, PlanState } from '../src/InvestigationPlan';
import { contextKey, type ContextOption, type ContextSelection } from '../src/chatContext';
import { datasetMentions, reconcileMentionDraft, visibleMentionText } from '../src/chatMentions';
import { useConversations, type ConversationMessage, type ConversationTurn, type TraceActivity, type TraceCheckpoint } from '../src/conversations';

const fixtureMode = new URLSearchParams(location.search);
const nativeCharts = fixtureMode.has('native-charts');
const nativeAnalyticalTable = fixtureMode.has('analytical-table');
const denseNativeChart = fixtureMode.has('dense-native-chart');
const denseCategories = ['Fruits and Vegetables', 'Snack Foods', 'Household', 'Frozen Foods', 'Dairy', 'Canned',
  'Baking Goods', 'Health and Hygiene', 'Meat', 'Soft Drinks', 'Breads', 'Hard Drinks', 'Starchy Foods',
  'Others', 'Breakfast', 'Seafood'];
const nativeArtifacts: NativeResult[] = [];
let publishNativeChart: (() => void) | undefined;
let finishNativeChart: (() => void) | undefined;
const modelSelectionMode = fixtureMode.has('model-selection');
const providerSettingsMode = fixtureMode.has('provider-settings');
let providerStatus: 'connected' | 'disconnected' | 'failed' = fixtureMode.has('disconnected') ? 'disconnected' : 'connected';
let reviewOverride = false;
let reviewOverrideWrites = 0;
const namingMode = fixtureMode.has('chat-naming');
const handoffMode = fixtureMode.has('analysis-handoff');
const handoffScoped = handoffMode && fixtureMode.has('scope-chat');
let nativeDecision: 'deny' | 'allow_once' | undefined;
let releaseNativeStatus: (() => void) | undefined;
let finishNativeMarkdown: (() => void) | undefined;
const nativeMarkdownMode = fixtureMode.has('native-agent') && fixtureMode.has('markdown');
const nativeMarkdown = [
  'Streaming fixture answer', 'Next  line', '',
  '| Item | Revenue | Long description of the analytical result | Another descriptive field |',
  '| --- | --- | --- | --- |',
  '| Fruit | $1,234.50 | A long description that still needs to be readable on a narrow Chat layout | Additional data |',
  '', 'Follow-up paragraph.', '', '### Another comparison', '',
  '| Segment | Total |', '| --- | --- |', '| East | 42 |', '',
  '### Recommended actions', '', '- Parent', '', '  - Nested step', '  - Nested sibling', '',
  '~~~sql', 'SELECT total', '  FROM sales', '~~~', '', 'Closing paragraph.',
].join('\n');
let nativeToken: string | undefined;
if (modelSelectionMode) localStorage.removeItem('dataforge:chat-codex-configuration');
let capabilityCatalog: 'all' | 'removed' | 'unavailable' = 'all';
const syntheticCodex = { model: 'synthetic-model', display_name: 'Synthetic model', is_default: true,
  default_effort: 'low', supported_efforts: ['low', 'medium', 'max', 'ultra'], guarded_efforts: ['low', 'medium', 'max'] };
const scopedMode = fixtureMode.has('scope-chat') || fixtureMode.has('scope-plan') || modelSelectionMode;
const bigmartMode = fixtureMode.has('bigmart') || fixtureMode.has('analyze-invalid');
const synthesisMode = fixtureMode.has('synthesis');
const continuousPlanMode = fixtureMode.has('plan-continuous');
let finishContinuousStep: (() => void) | undefined;
const planStepMode = fixtureMode.has('plan-step') || fixtureMode.has('plan-tool') || synthesisMode || continuousPlanMode;
const toolMode = planStepMode || fixtureMode.has('plan-progress') || fixtureMode.has('plan-disclosure');
const planProgressMode = fixtureMode.has('plan-progress');
const planHistoryMode = fixtureMode.has('plan-history');
const planTimelineMode = fixtureMode.has('plan-timeline');
const planDisclosureMode = fixtureMode.has('plan-disclosure');
const planSwitchMode = fixtureMode.has('plan-switch');
const planErrorMode = fixtureMode.has('plan-error-recovery');
const planMode = fixtureMode.has('plan') || planStepMode || planProgressMode || planHistoryMode || planTimelineMode || planDisclosureMode || planSwitchMode || planErrorMode || fixtureMode.has('lifecycle') && fixtureMode.has('investigate');
const planCreateMode = fixtureMode.has('plan-create');
const lifecycleMode = fixtureMode.has('lifecycle');
let planCreated = false;
let readsAfterPlanCreation = 0;
let delayedPlanReads = 0;
let failedPlanDecision = false;
const now = '2026-12-05T10:00:00Z';
const projectId = 'synthetic-project';
const id = 'synthetic-conversation';
const mentionIds = ['11111111-1111-4111-8111-111111111111', '22222222-2222-4222-8222-222222222222'];
const mentionOptions: ContextOption[] = mentionIds.map(id => ({ selection: { kind: 'dataset', id }, label: 'Sales.csv', detail: `Dataset · ${id.slice(0, 8)}`, status: 'current' }));
const summary = { id, project_id: projectId, title: namingMode ? 'New conversation' : 'Revenue investigation', investigation_id: 'synthetic-investigation',
  created_at: now, updated_at: now };
const other = { ...summary, id: 'second-conversation', title: 'Second conversation' };
let namingPending = namingMode;
const attachments: ContextOption[] = [
  { selection: { kind: 'dataset', id: 'dataset' }, label: bigmartMode ? 'BigMart_Sales.csv' : 'Sales.csv', status: bigmartMode || planStepMode || scopedMode || fixtureMode.has('sources-menu') ? 'current' : 'stale' },
  { selection: { kind: 'notebook_cell', id: 'cell' }, label: 'Forecast cell' },
  { selection: { kind: 'retained_output', id: 'output' }, label: 'Saved output' },
  { selection: { kind: 'analytical_result', id: 'result' }, label: 'Regional totals' },
];
if (handoffMode) attachments.push(mentionOptions[0]);
const savedContext = new Map<string, ContextSelection[]>();
const persistentContext = new Map<string, ContextSelection[]>();
const persistentRevision = new Map<string, number>();
if (fixtureMode.has('persistent-race')) persistentContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (fixtureMode.has('sent-attachment')) savedContext.set(id, [{ kind: 'notebook_cell', id: 'cell' }]);
if (fixtureMode.has('preflight')) savedContext.set(id, [{ kind: 'notebook_cell', id: 'cell' }]);
if (fixtureMode.has('attachment-wrap')) savedContext.set(id, attachments.map(item => item.selection));
if (fixtureMode.has('analyze')) savedContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (bigmartMode) savedContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (planStepMode) savedContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (continuousPlanMode) persistentContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (planProgressMode) savedContext.set(id, [{ kind: 'analytical_result', id: 'result' }]);
if (synthesisMode) savedContext.set(id, [{ kind: 'analytical_result', id: 'result' }]);
if (fixtureMode.has('scope-plan')) {
  savedContext.delete(id);
  persistentContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
}
if (fixtureMode.has('scope-change')) persistentContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (fixtureMode.has('preauthorize')) {
  const dataset = { kind: 'dataset', id: 'dataset' } as const;
  persistentContext.set(id, [dataset]);
  savedContext.set(id, [dataset]);
}
if (lifecycleMode || planCreateMode) savedContext.set(id, [{ kind: 'notebook_cell', id: 'cell' }]);
if (lifecycleMode) persistentContext.set(id, [{ kind: 'dataset', id: 'dataset' }]);
if (handoffScoped) persistentContext.set(id, [mentionOptions[0].selection]);
let contextRevision = 0;
const selectedContext = (owner: string) => (savedContext.get(owner) ?? []).map(selection =>
  attachments.find(item => contextKey(item.selection) === contextKey(selection)) ?? { selection, label: 'Removed dataset', status: 'missing' });
const persistentState = (owner: string) => ({ revision: persistentRevision.get(owner) ?? 0, limit: 8,
  selected: (persistentContext.get(owner) ?? []).map(selection => {
    const option = attachments.find(item => contextKey(item.selection) === contextKey(selection));
    return { selection, source_revision: 'a'.repeat(64), current_status: fixtureMode.has('persistent-changed') ? 'changed'
      : option?.status ?? 'missing', label: option?.label ?? 'Missing project record', detail: option?.detail ?? null };
  }) });
const requestContext = (owner: string) => {
  const all = [...persistentState(owner).selected.map(item => ({ ...item, status: item.current_status })), ...selectedContext(owner)];
  return all.filter((item, index) => all.findIndex(other => contextKey(other.selection) === contextKey(item.selection)) === index);
};
let messages: ConversationMessage[] = [];
let turns: ConversationTurn[] = [];
const evidenceId = `EV-chat-${'a'.repeat(64)}`;
const unsupportedId = `EV-chat-${'b'.repeat(64)}`;
const handoffTurnId = 'ask-for-aggregation';
const handoffQuestion = `Now group that by region using @{dataset:${mentionIds[0]}|53616c65732e637376}.`;
if (handoffMode) {
  turns = ['ask-for-period', handoffTurnId].map((turnId, index) => ({
    id: turnId, conversation_id: id, status: 'completed', purpose: 'ask', sequence: index + 1,
    schema_version: 1, created_at: now, updated_at: now,
    ...(index ? { analysis_handoff: { schema_version: 1 as const, kind: 'analysis_needed' as const, reason: 'Totals by region need calculation.' } } : {}),
  }));
  messages = ['Which period does the data cover?', `The saved preview covers December. [${evidenceId}]`, handoffQuestion, 'Preparing regional totals requires analysis.']
    .map((value, index) => ({ id: `handoff-message-${index}`, conversation_id: id, turn_id: turns[Math.floor(index / 2)].id,
      role: index % 2 ? 'assistant' : 'user', status: 'saved', sequence: index + 1, schema_version: 1, created_at: now, text: value, citations: [] }));
}
if (fixtureMode.has('citations')) {
  turns = [{ id: 'cited-turn', conversation_id: id, status: 'completed', sequence: 1, schema_version: 1, created_at: now, updated_at: now }];
  messages = [{ id: 'cited-answer', conversation_id: id, turn_id: 'cited-turn', role: 'assistant', status: 'saved', sequence: 1, schema_version: 1, created_at: now,
    text: `Revenue was 18 [${evidenceId}]. Unsupported [${unsupportedId}].`, citations: [
      { evidence_id: evidenceId, verified: true, selection: { kind: 'dataset', id: 'dataset' }, label: 'Sales.csv', status: 'current' },
      { evidence_id: unsupportedId, verified: false, selection: null, label: null, status: null },
    ] }];
}
const proposalMode = toolMode || ['proposals', 'proposal-run', 'proposal-cancel', 'proposal-fail', 'proposal-reopen', 'proposal-recover-approval', 'proposal-stale', 'result-delivery', 'result-historical', 'result-partial', 'chart-result', 'chart-time', 'message-actions', 'plan', 'plan-step', 'plan-progress', 'plan-history', 'plan-timeline', 'plan-disclosure'].some(mode => fixtureMode.has(mode));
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
  planned_step_id: null, plan_revision_id: null, plan_revision_digest: null,
  run_error: null, result_row_count: null,
}] : [];
let combinedProposalCalls = 0;
let ordinaryClaims = 0;
const resultPreview = { schema_version: 1 as const,
  columns: fixtureMode.has('chart-time') ? [{ name: 'Sale_Date', data_type: 'DATE' }, { name: 'Revenue', data_type: 'DOUBLE' }]
    : bigmartMode ? [{ name: 'Item_Type', data_type: 'text' }, { name: 'total_revenue', data_type: 'decimal' }]
    : [{ name: 'Category', data_type: 'text' }, { name: 'total', data_type: 'integer' }],
  rows: fixtureMode.has('chart-time') ? [['2026-12-01', '7'], ['2026-12-02', '11'], ['2026-12-03', '13']]
    : bigmartMode ? [['Dairy', '30.0'], ['Snack Foods', '20.0']]
    : [['A', '18'], ['B', '2']], has_more: false, preview_truncated: false };
if (fixtureMode.has('result-delivery') || fixtureMode.has('result-historical') || fixtureMode.has('result-partial') || fixtureMode.has('chart-result') || fixtureMode.has('chart-time') || fixtureMode.has('message-actions') || planMode) {
  proposals[0] = { ...proposals[0], status: 'approved', decided_at: now, run_status: 'succeeded',
    planned_step_id: planStepMode ? 'step-1' : null, plan_revision_id: planStepMode ? 'revision-1' : null,
    plan_revision_digest: planStepMode ? 'digest-1' : null,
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
let grant: { text: string; question: string; token: string; revision: number; mode?: string; stepId?: string; scoped?: boolean;
  requestOrigin?: 'analyst' | 'plan_tool'; model?: string; effort?: string } | null = null;
let scope: { id: string; model: string; status: string; remaining: number; claim_limit: number; expires_at: string;
  purposes: string[]; investigation_id: string | null; history_policy: string; resources: unknown[]; effort?: string } | null = null;
if (handoffScoped) scope = { id: 'handoff-grant', model: syntheticCodex.model, effort: syntheticCodex.default_effort,
  status: 'active', remaining: 3, claim_limit: 20, expires_at: new Date(Date.now() + 30_000).toISOString(),
  purposes: ['ask', 'analyze'], investigation_id: null, history_policy: 'bounded_conversation', resources: persistentState(id).selected };
let scopeReview: { token: string; investigationId: string | null; model: string; effort: string } | null = null;
let scopeReviews = 0;
let scopedPreparations = 0;
let handoffPreparations = 0;
const dispatchedConfigurations: { model?: string; effort?: string }[] = [];
let scopeExpiredOnce = false;
let finishScopeReview: (() => void) | undefined;
let scopedPreparationPending = false;
let lastMentionEvidenceIds: string[] = [];
const turnSnapshots = new Map<string, ContextOption[]>();
let stopped = false;
let finish: (() => void) | undefined;
let finishSendPreparation: (() => void) | undefined;
let beginProviderTurn: (() => void) | undefined;
let dispatches = 0;
let chartSaved: Record<string, unknown> | null = null;
let clipboardText = '';
let planState: PlanState = {
  schema_version: 1, conversation_id: id, investigation_id: summary.investigation_id,
  investigation_status: 'active', objective: 'Compare revenue by category', objective_revision_id: 'objective-1', objective_stale: false,
  model_requests_used: 0, model_requests_limit: 8, steps_used: 2, steps_limit: 12, revisions_limit: 16,
  drafts: [], revisions: [{ id: 'revision-1', version: 1, digest: 'digest-1', status: 'accepted', created_at: now,
    steps: [{ step_id: 'step-1', title: 'Group revenue', intended_outcome: 'Sum sales by category.', depends_on_step_ids: [] },
      { step_id: 'step-2', title: 'Inspect leaders', intended_outcome: 'Compare the largest categories.', depends_on_step_ids: ['step-1'] }] }],
};
if (continuousPlanMode) {
  planState.steps_used = 3;
  planState.revisions[0].steps.push({ step_id: 'step-3', title: 'Review concentration',
    intended_outcome: 'Review category revenue concentration.', depends_on_step_ids: ['step-2'] });
}
const planHeader = (): PlanHeader => ({ schema_version: 1, investigation_id: planState.investigation_id,
  title: planState.objective.slice(0, 120), objective: planState.objective, status: planState.investigation_status,
  active: planState.investigation_status !== 'archived' && planState.investigation_status !== 'completed',
  created_at: planTimelineMode ? '2026-12-05T09:59:59Z' : '2026-12-05T10:00:00.500Z',
  ended_at: planState.investigation_status === 'archived' ? now : null });
const historicalState: PlanState = { ...planState, investigation_id: 'historical-investigation',
  objective: 'Earlier regional audit', investigation_status: 'archived', drafts: [{
    id: 'retained-draft', source: 'model', origin_turn_id: null, status: 'rejected', created_at: now,
    input: { schema_version: 1, expected_plan_digest: 'historical-digest', reason: 'Earlier suggestion',
      steps: [{ key: 'retained-step', step_id: null, title: 'Retained draft step',
        intended_outcome: 'Keep the rejected suggestion inspectable.', depends_on: [] }] },
  }], recommendations: [],
  revisions: [{ ...planState.revisions[0], id: 'historical-revision', digest: 'historical-digest' }] };
const historicalHeader: PlanHeader = { schema_version: 1, investigation_id: historicalState.investigation_id,
  title: 'Earlier regional audit', objective: historicalState.objective, status: 'archived', active: false,
  created_at: '2026-12-05T09:59:59.500Z', ended_at: now };
if (synthesisMode) {
  proposals[0] = { ...proposals[0], result_id: 'result' };
  if (!fixtureMode.has('incomplete')) {
    const revision = planState.revisions[0];
    planState = { ...planState, steps_used: 1, revisions: [{ ...revision, steps: revision.steps.slice(0, 1) }] };
  }
  if (fixtureMode.has('exhausted')) planState.model_requests_used = planState.model_requests_limit;
  historicalState.syntheses = [{ id: 'earlier-synthesis', turn_id: 'earlier-turn', revision_id: 'historical-revision',
    created_at: historicalHeader.created_at, status: 'draft', complete: true, sufficient: true, evidence_ids: [evidenceId] }];
  turns = [{ ...turns[0], id: 'earlier-turn', created_at: historicalHeader.created_at }, { ...turns[0], sequence: 2 }];
  messages = [{ ...messages[0], id: 'earlier-answer', turn_id: 'earlier-turn', created_at: historicalHeader.created_at,
    text: `## Executive summary\n\nEarlier regional analysis [${evidenceId}].`, citations: [{ evidence_id: evidenceId,
      verified: true, selection: { kind: 'analytical_result', id: 'result' }, label: 'Regional totals', status: 'current' }] },
    { ...messages[0], sequence: 2 }];
}
if (planHistoryMode || planTimelineMode) {
  const before = '2026-12-05T09:59:59Z';
  const after = '2026-12-05T10:00:01Z';
  turns = [
    { id: 'before-turn', conversation_id: id, status: 'local_only', sequence: 1, schema_version: 1, created_at: before, updated_at: before },
    { id: 'proposal-turn', conversation_id: id, status: 'completed', sequence: 2, schema_version: 1, created_at: after, updated_at: after },
  ];
  messages = [
    { id: 'before-message', conversation_id: id, turn_id: 'before-turn', role: 'user', status: 'saved', sequence: 1,
      schema_version: 1, created_at: before, text: 'Earlier ordinary question', citations: [] },
    { id: 'proposal-answer', conversation_id: id, turn_id: 'proposal-turn', role: 'assistant', status: 'saved', sequence: 2,
      schema_version: 1, created_at: after, text: 'I found a useful grouped summary.', citations: [] },
  ];
  if (planHistoryMode) {
    proposals[0] = { ...proposals[0], investigation_id: historicalState.investigation_id,
      planned_step_id: 'step-1', plan_revision_id: 'historical-revision', plan_revision_digest: 'historical-digest',
      status: 'pending', decided_at: null, run_status: null, execution_id: null, evidence_id: null, preview: null };
  }
}
if (planProgressMode) planState = { ...planState, recommendations: [{ id: 'recommendation-1', turn_id: 'proposal-turn', revision_id: 'revision-1',
  kind: 'continue', rationale: `The saved totals support inspecting category leaders [${evidenceId}].`,
  evidence_ids: [evidenceId], target_step_id: 'step-2', proposal_id: null, draft_id: null, status: 'pending', created_at: now }] };
if (planProgressMode) messages = messages.map(message => ({ ...message, citations: [{ evidence_id: evidenceId,
  verified: true, selection: { kind: 'analytical_result' as const, id: 'result' }, label: 'Regional totals', status: 'current' }] }));
if (planProgressMode) proposals[0] = { ...proposals[0], planned_step_id: 'step-1', plan_revision_id: 'revision-1',
  plan_revision_digest: 'digest-1', result_id: 'result' };
Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (value: string) => { clipboardText = value; } } });

function persistUser(text: string, status: ConversationTurn['status'], turnId = 'turn-' + turns.length,
  requestOrigin: 'analyst' | 'plan_tool' = 'analyst', purpose: ConversationTurn['purpose'] = 'ask', messageId?: string) {
  turns = [...turns, { id: turnId, conversation_id: id, status, sequence: turns.length + 1,
    schema_version: 1, created_at: now, updated_at: now, request_origin: requestOrigin, purpose }];
  if (requestOrigin === 'analyst') messages = [...messages, { id: messageId ?? 'message-' + messages.length, conversation_id: id, turn_id: turnId,
    role: 'user', status: 'saved', text, sequence: messages.length + 1, schema_version: 1, created_at: now, citations: [] }];
  turnSnapshots.set(turnId, (status === 'local_only' ? selectedContext(id) : requestContext(id)).map(item => ({ ...item })));
  conversationRevision++;
  return turnId;
}

Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
  transformCallback: (callback: (event: unknown) => void) => {
    callbacks.set(++callbackId, callback);
    return callbackId;
  },
  unregisterCallback: (handle: number) => callbacks.delete(handle),
  invoke: async (command: string, args?: Record<string, unknown>) => {
    if (command === 'native_agent_chat_status_v1') {
      const enabled = fixtureMode.has('native-agent') || providerSettingsMode;
      if (fixtureMode.has('native-agent') && fixtureMode.has('verify') && !releaseNativeStatus) {
        await new Promise<void>(resolve => { releaseNativeStatus = resolve; });
      }
      const connected = enabled && providerStatus === 'connected';
      return { enabled, provider: 'OpenAI Codex', account: connected ? 'Signed in with ChatGPT' : null,
        permission_scope: 'Codex workspace permissions', disclosure_key: enabled ? 'fixture-cloud-key' : null,
        blocker: enabled && !connected ? 'Codex is signed out.' : null, models: connected ? [syntheticCodex] : [] };
    }
    if (command === 'get_audit_review_override_v1') return reviewOverride;
    if (command === 'set_audit_review_override_v1') {
      if (typeof args?.enabled !== 'boolean') throw Error('Override writes must supply a boolean.');
      reviewOverrideWrites++;
      return reviewOverride = args.enabled;
    }
    if (toolMode) {
      if (command === 'plugin:dialog|open') return 'fixture';
      if (command === 'open_project') return { project: { id: projectId, name: 'Retail study', path: 'fixture' }, datasets: [] };
      if (command.startsWith('plugin:window|') || command.startsWith('plugin:event|')) return false;
      if (command.startsWith('list_notebook') || command.startsWith('list_session')) return [];
    }
    const localResultCommand = ['get_execution_result', 'publish_investigation_evidence_result_v1', 'attach_investigation_evidence_v1'].includes(command);
    const planCommand = command.includes('investigation_plan') || command === 'complete_investigation_synthesis_v2' || command === 'decide_investigation_recommendation_v2' || command === 'get_investigation_v1' || command === 'revise_investigation_objective_v1';
    if (command !== 'probe_audit_codex_v1' && !localResultCommand && !planCommand && args?.projectId !== projectId) throw Error('Wrong fixture project');
    if (command !== 'probe_audit_codex_v1' && command !== 'list_conversations_v1' && !localResultCommand && !planCommand && args?.id !== id && args?.id !== other.id) throw Error('Wrong fixture conversation');
    switch (command) {
      case 'list_investigation_plans_v2':
        if (args?.conversationId !== id) return [];
        return planHistoryMode || toolMode ? [historicalHeader, planHeader()] : planMode || planCreated ? [planHeader()] : [];
      case 'get_investigation_plan_v2':
        if (args?.conversationId !== id) throw Error('Wrong plan conversation');
        if (args?.investigationId === historicalState.investigation_id && (planHistoryMode || toolMode)) return historicalState;
        if (args?.investigationId !== planState.investigation_id || !(planMode || planCreated)) throw Error('Wrong plan identity');
        if (planSwitchMode && delayedPlanReads++ === 0) await new Promise(resolve => setTimeout(resolve, 500));
        return planState;
      case 'create_investigation_plan_v2':
        if (!planCreateMode || planCreated || !String(args?.objective).trim()) throw Error('Invalid plan creation');
        if (args?.conversationId !== id) throw Error('Creation changed conversations');
        if (typeof args?.messageId !== 'string') throw Error('Investigation creation did not bind the exact submitted message');
        await new Promise(resolve => setTimeout(resolve, 120));
        if (fixtureMode.has('create-failed')) throw { code: 'synthetic_save_failed', message: 'The investigation could not be saved. Try again.' };
        planCreated = true;
        persistUser(String(args.objective), 'local_only', String(args.messageId), 'analyst', 'plan', String(args.messageId));
        savedContext.delete(id); contextRevision++;
        planState = { ...planState, conversation_id: id, investigation_id: 'planned-investigation',
          objective: String(args?.objective), investigation_status: 'draft', steps_used: 0, revisions: [], drafts: [] };
        if (fixtureMode.has('create-uncertain')) throw { code: 'synthetic_transport_failure', message: 'The local response was interrupted.' };
        return planState;
      case 'get_investigation_v1': return args?.id === historicalState.investigation_id ? { plan_steps: [] } : { plan_steps: [
        { id: 'step-1', status: 'succeeded' },
        ...['step-2', ...(planState.revisions.at(-1)?.steps.slice(2).map(step => step.step_id) ?? [])].map(stepId => {
          const proposal = [...proposals].reverse().find(item => item.planned_step_id === stepId);
          const ready = planStepMode && (stepId === 'step-2' || continuousPlanMode);
          return { id: stepId, status: ready ? proposal?.run_status ?? (proposal?.status === 'approved' ? 'authorized' : 'awaiting_review') : 'proposed' };
        })] };
      case 'propose_investigation_plan_v2': {
        if (args?.investigationId !== planState.investigation_id || args?.conversationId !== id) throw Error('Wrong plan mutation scope');
        const input = args?.input as PlanState['drafts'][number]['input'];
        if (input.expected_plan_digest !== (planState.revisions.at(-1)?.digest ?? null)) throw Error('Stale plan');
        planState = { ...planState, drafts: [...planState.drafts.map(draft => draft.status === 'proposed' ? { ...draft, status: 'superseded' as const } : draft),
          { id: `draft-${planState.drafts.length + 1}`, status: 'proposed', source: 'analyst', origin_turn_id: null, input, created_at: now }] };
        return planState;
      }
      case 'decide_investigation_plan_v2': {
        if (args?.investigationId !== planState.investigation_id || args?.conversationId !== id) throw Error('Wrong plan decision scope');
        if (planErrorMode && !failedPlanDecision) {
          failedPlanDecision = true;
          throw { code: 'stale_plan', message: 'Plan changed before this decision.' };
        }
        const draft = planState.drafts.find(item => item.id === args?.draftId && item.status === 'proposed');
        if (!draft) throw Error('Draft already decided');
        const accepted = args?.accept === true;
        if (accepted && continuousPlanMode && planState.recommendations?.some(item => item.draft_id === draft.id && item.status !== 'accepted')) {
          throw Error('First approve the recommendation for this revision');
        }
        const keys = new Map(draft.input.steps.map((step, index) => [step.key, step.step_id ?? `step-${index + 1}`]));
        const next = accepted ? { id: `revision-${planState.revisions.length + 1}`, version: planState.revisions.length + 1,
          digest: `digest-${planState.revisions.length + 1}`, status: 'accepted' as const, created_at: now,
          steps: draft.input.steps.map(step => ({ step_id: keys.get(step.key)!, title: step.title, intended_outcome: step.intended_outcome,
            depends_on_step_ids: step.depends_on.map(key => keys.get(key)!) })) } : null;
        planState = { ...planState, drafts: planState.drafts.map(item => item.id === draft.id ? { ...item, status: accepted ? 'accepted' as const : 'rejected' as const } : item),
          revisions: next ? [...planState.revisions.map(item => ({ ...item, status: 'superseded' as const })), next] : planState.revisions,
          objective_stale: accepted ? false : planState.objective_stale };
        return planState;
      }
      case 'complete_investigation_synthesis_v2': {
        const draft = planState.syntheses?.[0];
        if (!(synthesisMode || continuousPlanMode) || args?.projectId !== projectId || args?.conversationId !== id ||
          args?.investigationId !== planState.investigation_id || !draft || args?.synthesisId !== draft.id ||
          !draft.complete || !draft.sufficient || draft.status !== 'draft') throw Error('Invalid synthesis completion');
        planState = { ...planState, investigation_status: 'completed', syntheses: [{ ...draft, status: 'accepted' }] };
        return planState;
      }
      case 'decide_investigation_recommendation_v2': {
        if (!(planProgressMode || continuousPlanMode) || args?.conversationId !== id || args?.recommendationId !== 'recommendation-1' ||
          args?.investigationId !== planState.investigation_id ||
          planState.recommendations?.[0]?.status !== 'pending') throw Error('Wrong recommendation decision');
        planState = { ...planState, recommendations: planState.recommendations?.map(item => ({ ...item,
          status: args?.accept ? 'accepted' as const : 'rejected' as const })) };
        if (continuousPlanMode && !args?.accept) {
          planState = { ...planState, drafts: planState.drafts.map(draft => ({ ...draft, status: 'rejected' })) };
        }
        return planState;
      }
      case 'cancel_investigation_plan_draft_v2':
        if (args?.investigationId !== planState.investigation_id) throw Error('Wrong draft owner');
        planState = { ...planState, drafts: planState.drafts.map(item => item.id === args?.draftId ? { ...item, status: 'cancelled' } : item) as PlanState['drafts'] };
        return planState;
      case 'cancel_investigation_plan_v2':
        if (args?.investigationId !== planState.investigation_id) throw Error('Wrong cancellation owner');
        planState = { ...planState, investigation_status: 'archived' };
        return planState;
      case 'revise_investigation_objective_v1':
        if (args?.id !== planState.investigation_id) throw Error('Wrong objective owner');
        planState = { ...planState, objective: String(args?.objective), objective_revision_id: 'objective-2', objective_stale: true };
        return {};
      case 'probe_audit_codex_v1': {
        if (providerStatus === 'failed') throw Error('Fixture refresh failed');
        const disconnected = providerStatus === 'disconnected';
        return {
        installed: true,
        version: '0.177.3',
        executable_path: 'C:\\Fixture\\codex.exe',
        authentication: disconnected ? 'signed_out' : 'chatgpt',
        route: disconnected ? 'unknown' : 'native_chatgpt',
        catalog_status: disconnected || capabilityCatalog === 'unavailable' ? 'unavailable' : 'reported',
        blocking_reasons: disconnected ? ['authentication_required'] : [],
        audit_blocking_reasons: disconnected ? ['authentication_required'] : [],
        usage_windows: [{ limit_id: 'codex', window: 'primary', used_percent: 21, duration_minutes: 300, resets_at: 1800000000 }],
        models: disconnected || capabilityCatalog === 'unavailable' ? [] : [syntheticCodex, ...(modelSelectionMode && capabilityCatalog === 'all'
          ? [{ model: 'synthetic-alternate', display_name: 'Synthetic alternate', is_default: false,
            default_effort: 'high', supported_efforts: ['high'], guarded_efforts: ['high'] }] : [])],
        };
      }
      case 'set_conversation_configuration_v1': {
        if (args?.projectId !== projectId || args.id !== id) throw Error('Wrong settings target');
        Object.assign(summary, { configuration: args.configuration });
        return;
      }
      case 'list_conversations_v1': return nativeCharts || nativeMarkdownMode || scopedMode || namingMode || handoffMode || fixtureMode.has('mentions') || fixtureMode.has('attachments') || fixtureMode.has('result-delivery') || fixtureMode.has('chart-result') || fixtureMode.has('chart-time') || planSwitchMode ? [summary, other] : [summary];
      case 'rename_conversation_v1': {
        if (!namingMode || args?.id !== id) throw Error('Wrong conversation');
        namingPending = false;
        summary.title = String(args.title);
        return { ...summary };
      }
      case 'open_conversation_v1':
        if (planCreated) readsAfterPlanCreation += 1;
        return args?.id === other.id ? { ...other, messages: [], turns: [] } : detail();
      case 'resolve_conversation_analysis_handoff_v1': {
        if (!handoffMode || args?.projectId !== projectId || args?.id !== id || args?.turnId !== handoffTurnId) throw Error('Wrong handoff origin');
        return { question: handoffQuestion, ...(fixtureMode.has('handoff-unavailable') ? { notice: 'Reselect the current dataset revision in Sources.' } : {}) };
      }
      case 'list_conversation_proposals_v1': return args?.id === id ? [...proposals] : [];
      case 'list_native_conversation_results_v1': return args?.id === id ? [...nativeArtifacts] : [];
      case 'save_native_conversation_chart_v1': {
        const index = nativeArtifacts.findIndex(result => result.id === args?.resultId);
        if (args?.id !== id || index < 0 || !nativeArtifacts[index].chart) throw Error('Wrong native chart result binding');
        nativeArtifacts[index] = { ...nativeArtifacts[index], chart: args?.config as NativeResult['chart'] };
        return nativeArtifacts[index];
      }
      case 'get_analytical_chart_v1': {
        if (planStepMode && (args?.proposalId === 'proposal-2' || args?.proposalId === 'proposal-3')) return null;
        if (args?.id !== id || args?.proposalId !== 'proposal-1' || args?.executionId !== 'execution-1' || args?.evidenceId !== 'evidence-1') throw Error('Wrong chart result binding');
        return chartSaved;
      }
      case 'save_analytical_chart_v1': {
        if (args?.id !== id || args?.proposalId !== 'proposal-1' || args?.executionId !== 'execution-1' || args?.evidenceId !== 'evidence-1') throw Error('Wrong chart result binding');
        chartSaved = args?.config as Record<string, unknown>;
        return chartSaved;
      }
      case 'decide_conversation_proposal_v1': {
        if (planStepMode && (args?.proposalId === 'proposal-2' || args?.proposalId === 'proposal-3')) {
          const index = proposals.findIndex(item => item.id === args?.proposalId);
          if (index < 0 || args?.turnId !== proposals[index].turn_id || args?.binding !== proposals[index].binding || proposals[index].status !== 'pending') throw Error('Wrong planned approval');
          proposals[index] = { ...proposals[index], status: args?.approve ? 'approved' : 'rejected', decided_at: now };
          return proposals[index];
        }
        if (args?.id !== id || args?.turnId !== proposals[0]?.turn_id || args?.proposalId !== proposals[0]?.id || args?.binding !== proposals[0]?.binding) throw Error('Wrong proposal binding');
        if (args?.approve && !proposals[0].planned_step_id) throw Error('Ordinary proposal used a separate approval command');
        if (proposals[0].status !== 'pending') throw Error('Already decided');
        proposals[0] = { ...proposals[0], status: args?.approve ? 'approved' : 'rejected', decided_at: now };
        return proposals[0];
      }
      case 'approve_and_run_conversation_proposal_v1':
      case 'run_conversation_proposal_v1': {
        const combined = command === 'approve_and_run_conversation_proposal_v1';
        if (planStepMode && (args?.proposalId === 'proposal-2' || args?.proposalId === 'proposal-3')) {
          if (combined) throw Error('Planned proposal used the combined command');
          const index = proposals.findIndex(item => item.id === args?.proposalId);
          if (index < 0 || args?.turnId !== proposals[index].turn_id || args?.binding !== proposals[index].binding || proposals[index].status !== 'approved' || proposals[index].run_status) throw Error('Wrong planned Run');
          const number = args.proposalId === 'proposal-2' ? 2 : 3;
          const executionId = `execution-${number}`;
          proposals[index] = { ...proposals[index], run_status: 'running', step_id: `step-${number}`, execution_id: executionId };
          if (continuousPlanMode && number === 2) {
            await new Promise<void>(resolve => { finishContinuousStep = resolve; });
          } else {
            await new Promise(resolve => setTimeout(resolve, 900));
          }
          if (proposals[index].run_status === 'cancel_requested' || fixtureMode.has('failed-run')) {
            const cancelled = proposals[index].run_status === 'cancel_requested';
            const error = cancelled ? 'The operation was cancelled.' : 'The local analytical engine could not complete.';
            proposals[index] = { ...proposals[index], run_status: cancelled ? 'cancelled' : 'failed', run_error: error };
            throw Error(error);
          }
          proposals[index] = { ...proposals[index], run_status: 'succeeded', evidence_id: `evidence-${number}`, result_row_count: 2, preview: resultPreview };
          attachments.push({ selection: { kind: 'analytical_result', id: executionId }, label: `Category result ${number}` });
          return proposals[index];
        }
        if (args?.id !== id || args?.turnId !== proposals[0]?.turn_id || args?.proposalId !== proposals[0]?.id || args?.binding !== proposals[0]?.binding) throw Error('Wrong execution binding');
        if (combined) {
          combinedProposalCalls++;
          if (args?.projectId !== projectId || proposals[0].planned_step_id || proposals[0].status !== 'pending' || proposals[0].run_status) throw Error('Invalid combined approval');
          if (fixtureMode.has('proposal-stale')) {
            proposals[0] = { ...proposals[0], status: 'invalidated' };
            throw Error('The source changed before approval.');
          }
          proposals[0] = { ...proposals[0], status: 'approved', decided_at: now };
          if (fixtureMode.has('proposal-recover-approval')) throw Error('Claim could not start.');
        } else if (!proposals[0].planned_step_id && !fixtureMode.has('proposal-recover-approval')) {
          throw Error('Ordinary proposal attempted the standalone Run command');
        }
        if (proposals[0].status !== 'approved' || proposals[0].run_status) throw Error('Already run');
        ordinaryClaims++;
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
        const index = proposals.findIndex(item => item.id === args?.proposalId && item.turn_id === args?.turnId);
        if (args?.id !== id || index < 0 || proposals[index].run_status !== 'running') throw Error('No running proposal');
        proposals[index] = { ...proposals[index], run_status: 'cancel_requested' };
        return proposals[index];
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
      case 'list_persistent_conversation_context_v1': {
        if (fixtureMode.has('persistent-race') && args?.id === id) await new Promise(resolve => setTimeout(resolve, 250));
        return persistentState(String(args?.id));
      }
      case 'add_persistent_conversation_context_v1':
      case 'remove_persistent_conversation_context_v1': {
        const owner = String(args?.id);
        const current = persistentState(owner);
        if (args?.projectId !== projectId || args?.expectedRevision !== current.revision) throw Error('Persistent context revision or owner changed');
        const selection = args.selection as ContextSelection;
        const old = persistentContext.get(owner) ?? [];
        const next = command === 'remove_persistent_conversation_context_v1'
          ? old.filter(item => contextKey(item) !== contextKey(selection))
          : old.some(item => contextKey(item) === contextKey(selection)) ? old : [...old, selection];
        persistentContext.set(owner, next);
        persistentRevision.set(owner, current.revision + 1);
        contextRevision++;
        return persistentState(owner);
      }
      case 'resolve_persistent_conversation_context_v1': {
        const item = persistentState(String(args?.id)).selected.find(item => contextKey(item.selection) === contextKey(args?.selection as ContextSelection));
        if (!item) throw Error('Persistent resource missing');
        return { ...item, snapshot: { status: item.current_status } };
      }
      case 'get_conversation_turn_evidence_v1': return (lifecycleMode || planCreateMode) && turnSnapshots.has(String(args?.turnId))
        ? turnSnapshots.get(String(args?.turnId))!.map((item, index) => ({ evidence_id: `${evidenceId}-${index}`, selection: item.selection,
          current_status: item.status ?? 'current', snapshot: { status: item.status ?? 'current', name: item.label, limitations: [] } }))
        : planProgressMode || synthesisMode ? [{ evidence_id: evidenceId,
        selection: { kind: 'analytical_result', id: 'result' }, current_status: 'current',
        snapshot: { status: 'current', name: 'Regional totals', limitations: [], table: resultPreview } }]
        : bigmartMode ? [{ evidence_id: evidenceId,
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
        items: (fixtureMode.has('mentions') || fixtureMode.has('scope-race') || lifecycleMode ? mentionOptions : attachments)
          .filter(item => item.label.toLowerCase().includes(String(args?.query).trim().toLowerCase())) };
      case 'set_conversation_context_v1':
        savedContext.set(String(args?.id), args?.selections as ContextSelection[]);
        contextRevision++;
        return;
      case 'get_conversation_scope_v1': return scope && args?.id === id
        ? { ...scope, status: scope.status === 'active' && scope.resources.length !== persistentState(id).selected.length ? 'scope_changed' : scope.status } : null;
      case 'prepare_conversation_scope_v1': {
        if (!scopedMode) throw Error('Use exact disclosure in legacy fixture');
        scopeReviews++;
        scopeReview = { token: `scope-review-${++callbackId}`, investigationId: args?.investigationId ? String(args.investigationId) : null,
          model: String(args?.model), effort: String(args?.effort ?? 'low') };
        return { token: scopeReview.token, model: scopeReview.model, effort: scopeReview.effort, hours: 8, request_limit: 20, expires_in_seconds: 300,
          purposes: ['ask', 'analyze', 'plan', 'step_proposal', 'progress', 'synthesis'],
          investigation_id: scopeReview.investigationId, history_policy: 'bounded_conversation',
          resources: persistentState(id).selected.map(item => ({ selection: item.selection, source_revision: item.source_revision, projection: 'bounded_preview' })) };
      }
      case 'authorize_conversation_scope_v1': {
        if (!scopeReview || args?.token !== scopeReview.token || !args?.accepted || !args?.automaticReloadDisabled) throw Error('Consent missing');
        const review = scopeReview;
        if (fixtureMode.has('scope-review-race')) {
          await new Promise<void>(resolve => { finishScopeReview = resolve; });
        }
        scope = { id: `scope-${++callbackId}`, model: review.model, effort: review.effort, status: 'active', remaining: 20, claim_limit: 20,
          expires_at: '2026-12-15T10:00:00Z', purposes: ['ask', 'analyze', 'plan', 'step_proposal', 'progress', 'synthesis'],
          investigation_id: review.investigationId, history_policy: 'bounded_conversation',
          resources: persistentState(id).selected.map(item => ({ selection: item.selection, source_revision: item.source_revision, projection: 'bounded_preview' })) };
        scopeReview = null;
        return scope;
      }
      case 'revoke_conversation_scope_v1':
        if (!scope || args?.grantId !== scope.id) throw Error('Wrong scope revocation');
        scope = { ...scope, status: 'revoked' };
        return;
      case 'prepare_scoped_conversation_turn_v1': {
        if (handoffMode) {
          if (!handoffScoped || args?.id !== id || args?.handoffTurnId !== handoffTurnId || args?.text !== handoffQuestion || args?.mode !== 'analyze') throw Error('Wrong scoped handoff request');
          handoffPreparations++;
        }
        scopedPreparations++;
        if (fixtureMode.has('scope-race') && dispatches === 1) {
          scopedPreparationPending = true;
          await new Promise(resolve => setTimeout(resolve, 350));
          scopedPreparationPending = false;
        }
        if (!scope || scope.status !== 'active' || args?.grantId !== scope.id) throw { code: 'conversation_grant_revoked', message: 'Review consent again.' };
        if (args?.model !== scope.model || (args?.effort ?? 'low') !== scope.effort ||
            (args?.investigationId ?? null) !== (['ask', 'analyze'].includes(String(args?.mode)) ? null : scope.investigation_id))
          throw { code: 'conversation_grant_consent_required', message: 'Scope changed.' };
        if (fixtureMode.has('scope-expired') && !scopeExpiredOnce) {
          scopeExpiredOnce = true; scope = { ...scope, status: 'expired' };
          throw { code: 'conversation_grant_expired', message: 'Authorization expired.' };
        }
        const evidence = requestContext(id).map(item => ({ ...item, limitations: [] }));
        grant = { text: String(args?.text), question: String(args?.text), token: `scoped-turn-${++callbackId}`, revision: contextRevision,
          mode: String(args?.mode), scoped: true, model: scope.model, effort: scope.effort,
          requestOrigin: args?.requestOrigin as 'analyst' | 'plan_tool' | undefined };
        return { ...grant, evidence, model: scope.model, recipient: 'Synthetic recipient', includes_history: true };
      }
      case 'prepare_conversation_turn_v2':
      case 'prepare_conversation_turn_v1': {
        if (fixtureMode.has('send-responsive')) await new Promise<void>(resolve => { finishSendPreparation = resolve; });
        if (handoffMode) {
          if (handoffScoped || args?.id !== id || args?.handoffTurnId !== handoffTurnId || args?.text !== handoffQuestion || args?.mode !== 'analyze') throw Error('Wrong exact handoff request');
          handoffPreparations++;
        }
        const planned = ['plan', 'step_proposal', 'progress', 'synthesis'].includes(String(args?.mode));
        if (planned !== (command === 'prepare_conversation_turn_v2')) throw Error('Wrong preparation contract');
        if (planned && args?.investigationId !== planState.investigation_id) throw Error('Wrong planned request identity');
        if (!planned && args?.investigationId) throw Error('Ordinary request inherited investigation identity');
        if (fixtureMode.has('blocked')) {
          throw { code: 'conversation_provider_unverified', message: 'Codex Chat is unavailable until this installation has been verified.' };
        }
        const mentioned = datasetMentions(String(args?.text)).map(item => mentionOptions.find(option => option.selection.id === item.id)!).filter(Boolean);
        if (fixtureMode.has('mentions-removed') && mentioned.some(item => item.selection.id === mentionIds[1])) {
          throw { code: 'conversation_mention_missing', message: 'A mentioned dataset is missing. Remove or replace its reference before sending.' };
        }
        const evidence = [...requestContext(String(args?.id)), ...mentioned]
          .filter(item => !continuousPlanMode || args?.mode !== 'synthesis' || item.selection.kind === 'analytical_result' &&
            proposals.some(proposal => proposal.execution_id === item.selection.id && proposal.run_status === 'succeeded' && proposal.investigation_id === planState.investigation_id))
          .filter((item, index, all) => all.findIndex(other => contextKey(other.selection) === contextKey(item.selection)) === index)
          .map(item => ({ ...item, limitations: ['record_truncated_by_context_budget'] }));
        lastMentionEvidenceIds = evidence.filter(item => item.selection.kind === 'dataset' && mentionIds.includes(item.selection.id)).map(item => item.selection.id);
        const revision = planState.revisions.at(-1)!;
        const stepId = args?.targetStepId as string | undefined;
        if (planStepMode && args?.mode === 'step_proposal' && stepId !== (continuousPlanMode && revision.version === 2 ? 'step-3' : 'step-2')) throw Error('Wrong plan step disclosure');
        const markdown = args?.mode === 'synthesis'
          ? `## Investigation synthesis\n${planState.objective}\nPlan revision ID: ${revision.id}\nCompleted step: step-1\n${evidence.map(item => item.label).join('\n')}\n${args.text}`
          : args?.mode === 'step_proposal'
          ? `## Investigation step operation request\nPlan revision ID: ${revision.id}\nStep ID: ${stepId}\nSelected analytical evidence: Sales.csv\n## Latest user message\n    ${args?.text}\n`
          : continuousPlanMode && args?.mode === 'progress'
          ? `## Investigation progress\nObjective: ${planState.objective}\nPlan revision ID: ${revision.id}\n${evidence.map(item => item.label).join('\n')}\n${args.text}`
          : args?.mode === 'analyze'
          ? `## Analyst-requested typed analysis\nReturn a typed rows or grouped-summary proposal.\n\n${evidence.length ? `## Selected analytical evidence\n${evidence.map(item => item.label).join('\n')}\n\n` : ''}${handoffMode ? '## Earlier conversation\n\nThe saved preview covers December.\n\n' : ''}## Latest user message\n\n    ${handoffMode ? visibleMentionText(String(args.text)) : args?.text}\n`
          : evidence.length ? `## Selected analytical evidence\n${evidence.map(item => item.label + (item.selection.id === 'execution-1' ? `\n${JSON.stringify(resultPreview)}` : '')).join('\n')}\n\n${visibleMentionText(String(args?.text))}` : visibleMentionText(String(args?.text));
        grant = { text: markdown, question: String(args?.text), token: 'fixture-grant-' + callbackId, revision: contextRevision,
          mode: String(args?.mode), stepId, model: String(args?.model), effort: String(args?.effort ?? 'low'),
          requestOrigin: args?.requestOrigin as 'analyst' | 'plan_tool' | undefined };
        return { ...grant, evidence, model: args?.model, recipient: 'Synthetic recipient', includes_history: !args?.replaceThread };
      }
      case 'start_native_conversation_turn_v1': {
        if (!fixtureMode.has('native-agent') || args?.disclosureKey !== 'fixture-cloud-key'
          || args.effort !== 'low' || args.planMode !== !nativeCharts || args.automaticReloadDisabled !== undefined) {
          throw Error('Invalid native fixture dispatch');
        }
        nativeToken = String(args.token);
        persistUser(String(args.text), 'running', nativeToken);
        const callback = callbacks.get((args.events as { id: number }).id);
        let index = 0;
        const emit = (message: Record<string, unknown>) => callback?.({ index: index++, message });
        emit({ kind: 'waiting' });
        emit({ kind: 'stage', stage: 'context_saved' });
        emit({ kind: 'activity', activity: { kind: 'provider_started' } });
        if (nativeAnalyticalTable) {
          const source: NativeResult = {
            id: 'tier-summary', turn_id: nativeToken, execution_id: 'tier-execution', dataset_id: 'dataset',
            dataset_name: 'Sales.csv', source_fingerprint: 'tier-source-revision', title: 'Revenue by tier and format',
            column_roles: { city_tier: 'dimension', outlet_count: 'count', total_revenue: 'aggregate',
              percentile_threshold: 'dimension' },
            preview: { schema_version: 1, has_more: false, preview_truncated: false,
              columns: ['city_tier', 'outlet_count', 'total_revenue', 'percentile_threshold', 'decimal_value',
                'outlet_format', 'measurement_window', 'additional_comparison', 'comparison_period', 'baseline_group'].map((name, index) => ({ name,
                data_type: ['VARCHAR', 'BIGINT', 'DECIMAL(18,4)', 'INTEGER', 'DOUBLE'][index] ?? 'VARCHAR' })),
              rows: [['Tier 1', '12345', '2820059.8234', '1985', '0.123456789', 'Supermarket with an extended display name',
                'Baseline', 'One tier and format', 'Pilot', 'Comparable outlets']] }, chart: null,
          };
          nativeArtifacts.push(source, { ...source, id: 'tier-check', execution_id: 'tier-check-execution',
            title: 'Outlet-level evidence', preview: { ...source.preview, presentation: 'supporting' } });
          emit({ kind: 'native_results_changed' });
          await new Promise<void>(resolve => { finishNativeChart = resolve; });
          finishNativeChart = undefined;
          turns = turns.map(turn => turn.id === nativeToken ? { ...turn, status: 'completed' } : turn);
          messages.push({ id: `reply-${nativeToken}`, turn_id: nativeToken, conversation_id: id, role: 'assistant',
            status: 'saved', sequence: messages.length + 1, schema_version: 1, created_at: now, citations: [],
            text: 'Compare outlets of the same format before deciding where to invest.' });
          callback?.({ index, end: true });
          return detail();
        }
        if (nativeCharts) {
          const prior = nativeArtifacts[0];
          const transform = args.text === 'Show the same result as a donut';
          const repeat = args.text === 'Run the same query again';
          if ((!prior && args.text !== 'Chart BigMart revenue by city tier') || (prior && !transform && !repeat)) {
            throw Error('Unexpected native chart question');
          }
          const source: NativeResult = transform ? prior : {
            id: 'native-query', turn_id: nativeToken, title: 'Revenue by city tier', execution_id: 'city-tier-execution',
            dataset_id: 'dataset', dataset_name: 'BigMart_Sales.csv', source_fingerprint: 'city-tier-source-revision',
            preview: { schema_version: 1, columns: [{ name: 'Outlet_Location_Type', data_type: 'VARCHAR' },
              { name: 'Revenue', data_type: 'DOUBLE' }], rows: denseNativeChart
                ? denseCategories.map((category, index) => [category, String(2_820_059.82 - 100_000 * index)])
                : [['Tier 1', '15'], ['Tier 2', '12'], ['Tier 3', '4']],
              preview_truncated: false, has_more: false, presentation: denseNativeChart ? 'supporting' : undefined }, chart: null,
          };
          if (!transform) {
            nativeArtifacts.push(repeat ? { ...source, id: 'native-query-repeat', execution_id: 'city-tier-repeat' } : source);
            emit({ kind: 'native_results_changed' });
          }
          if (!repeat) {
            if (!transform) await new Promise<void>(resolve => { publishNativeChart = resolve; });
            publishNativeChart = undefined;
            const kind = transform ? 'donut' : 'bar';
            nativeArtifacts.push({ ...source, id: `city-tier-${kind}`, turn_id: nativeToken,
              chart: { schema_version: 1, kind, category: 'Outlet_Location_Type', value: 'Revenue',
                x_label: denseNativeChart ? 'Item type' : 'City tier',
                y_label: denseNativeChart ? 'Revenue (Item_Outlet_Sales)' : 'Revenue', show_legend: false } });
          }
          emit({ kind: 'native_results_changed' });
          await new Promise<void>(resolve => { finishNativeChart = resolve; });
          finishNativeChart = undefined;
          turns = turns.map(turn => turn.id === nativeToken ? { ...turn, status: 'completed' } : turn);
          messages.push({ id: `reply-${nativeToken}`, turn_id: nativeToken, conversation_id: id, role: 'assistant',
            status: 'saved', sequence: messages.length + 1, schema_version: 1, created_at: now, citations: [],
            text: 'Here is the saved BigMart result.' });
          callback?.({ index, end: true });
          return detail();
        }
        if (fixtureMode.has('native-failure')) {
          const message = 'Codex stopped before confirming this turn. Check the project before sending again.';
          turns = turns.map(turn => turn.id === nativeToken ? { ...turn, status: 'outcome_unknown',
            trace: [{ kind: 'provider_started' }, { kind: 'issue', message }] } : turn);
          callback?.({ index, end: true });
          throw { code: 'conversation_native_outcome_unknown', message };
        }
        emit({ kind: 'native_plan', steps: [{ step: 'Read the synthetic request', status: 'inProgress' }] });
        if (fixtureMode.has('markdown')) {
          const split = nativeMarkdown.indexOf('  FROM');
          emit({ kind: 'native_delta', item_id: 'native-answer', text: nativeMarkdown.slice(0, split) });
          await new Promise<void>(resolve => { finishNativeMarkdown = resolve; });
          emit({ kind: 'native_delta', item_id: 'native-answer', text: nativeMarkdown.slice(split) });
          messages.push({ id: 'native-markdown', conversation_id: id, turn_id: nativeToken, role: 'assistant',
            status: 'saved', sequence: messages.length + 1, schema_version: 1, created_at: now, text: nativeMarkdown, citations: [] });
          turns = turns.map(turn => turn.id === nativeToken ? { ...turn, status: 'completed', trace: [{ kind: 'native_turn' }] } : turn);
          callback?.({ index, end: true });
          return detail();
        }
        emit({ kind: 'native_delta', item_id: 'native-answer', text: 'Provisional fixture text' });
        emit({ kind: 'native_text_snapshot', item_id: 'native-answer', text: 'Streaming fixture answer' });
        const operation = (itemId: string, status: string) => emit({ kind: 'activity', activity: {
          kind: 'operation', operation: { itemId, status, kind: 'analytics', title: 'Execute DuckDB analysis', detail: '16 saved rows' },
        } });
        operation('one', 'running');
        operation('two', 'running');
        operation('one', 'completed');
        operation('one', 'completed');
        operation('one', 'running');
        let approvalId = 'fixture-approval';
        emit({ kind: 'native_permission', approval_id: approvalId, summary: 'This action is unavailable.', allow_once: false });
        for (let wait = 0; !stopped && wait < 250; wait++) {
          await new Promise(resolve => setTimeout(resolve, 20));
          if (nativeDecision) {
            nativeDecision = undefined;
            emit({ kind: 'native_permission_resolved', approval_id: approvalId });
            if (approvalId === 'fixture-approval') {
              approvalId = 'fixture-command';
              emit({ kind: 'native_permission', approval_id: approvalId,
                summary: 'Run in C:\\DataForgeFixture\nCheck first synthetic path\nCheck second synthetic path\nWrite final marker.txt',
                allow_once: true });
            }
          }
        }
        if (!stopped) throw Error('Native fixture did not receive Stop');
        turns = turns.map(turn => turn.id === nativeToken ? { ...turn, status:'cancelled' } : turn);
        callback?.({ index, end:true });
        return detail();
      }
      case 'resolve_native_conversation_permission_v1': {
        if (args?.token !== nativeToken || !((args?.approvalId === 'fixture-approval' && args?.decision === 'deny')
          || (args?.approvalId === 'fixture-command' && args?.decision === 'allow_once'))) {
          throw Error('Native fixture accepted the wrong approval');
        }
        nativeDecision = args.decision as 'deny' | 'allow_once';
        return;
      }
      case 'start_conversation_turn_v1': {
        if (!grant || args?.token !== grant.token || (grant.scoped
          ? args?.acknowledgedDisclosure !== false || args?.automaticReloadDisabled !== false
          : !args?.acknowledgedDisclosure || !args?.automaticReloadDisabled)) {
          throw Error('Invalid fixture authorization');
        }
        if (grant.revision !== contextRevision) {
          grant = null;
          throw { code: 'conversation_consent_required', message: 'Review and approve a fresh disclosure for this exact message.' };
        }
        if (grant.scoped && fixtureMode.has('scope-admission')) {
          grant = null;
          throw { code: 'audit_provider_allowance_low', message: 'Subscription allowance is low. Review AI Providers before retrying.' };
        }
        dispatches += 1;
        dispatchedConfigurations.push({ model: grant.model, effort: grant.effort });
        if (grant.scoped && scope) scope = { ...scope, remaining: scope.remaining - 1 };
        const question = grant.question;
        const responseMode = grant.mode;
        const stepId = grant.stepId;
        const requestOrigin = grant.requestOrigin ?? 'analyst';
        const grantId = grant.token;
        grant = null;
        const events = args.events as { id: number };
        const callback = callbacks.get(events.id);
        let eventIndex = 0;
        const emit = (message: Record<string, unknown>) => callback?.({ index: eventIndex++, message });
        function checkpoint(activity: TraceCheckpoint) {
          turns = turns.map(turn => turn.id === grantId ? { ...turn, trace: [...turn.trace ?? [], activity] } : turn);
          emit({ kind: 'activity', activity });
        }
        if (fixtureMode.has('sent-attachment')) await new Promise(resolve => setTimeout(resolve, 400));
        emit({ kind: 'waiting' });
        if (lifecycleMode) await new Promise(resolve => setTimeout(resolve, 120));
        if (fixtureMode.has('preflight-failed')) throw { code: 'synthetic_admission_failure', message: 'Subscription admission failed before dispatch.' };
        if (!fixtureMode.has('preflight')) {
          emit({ kind: 'stage', stage: 'subscription_admitted' });
          persistUser(question, 'running', grantId, requestOrigin, responseMode as ConversationTurn['purpose']);
          if (fixtureMode.has('trace')) checkpoint({ kind: 'context_pinned', records: new Set([
            ...requestContext(id).map(item => contextKey(item.selection)),
            ...datasetMentions(question).map(item => contextKey({ kind: 'dataset', id: item.id })),
          ]).size });
          savedContext.delete(id);
          contextRevision++;
          emit({ kind: 'stage', stage: 'context_saved' });
          if (lifecycleMode) await new Promise(resolve => setTimeout(resolve, 120));
          emit({ kind: 'stage', stage: 'provider_starting' });
          if (fixtureMode.has('send-responsive')) await new Promise<void>(resolve => { beginProviderTurn = resolve; });
          checkpoint({ kind: 'provider_started' });
          if (fixtureMode.has('trace')) {
            await new Promise(resolve => setTimeout(resolve, 130));
            checkpoint({ kind: 'response_received' });
          }
        }
        await new Promise<void>(resolve => { finish = resolve; });
        if (fixtureMode.has('analyze-invalid')) {
          turns = turns.map(turn => turn.id === grantId ? { ...turn, status: 'failed' as const } : turn);
          callback?.({ index: eventIndex, end: true });
          throw { code: 'unknown_column', message: 'The selected column is not in this dataset.' };
        }
        if (fixtureMode.has('preflight') && stopped) {
          callback?.({ index: eventIndex, end: true });
          return detail();
        }
        const status = stopped ? 'cancelled' : fixtureMode.has('failed') ? 'outcome_unknown' : 'completed';
        const turnId = grantId;
        turns = turns.map(turn => turn.id === turnId ? { ...turn, status } : turn);
        if (status === 'completed') {
          if (namingPending) {
            summary.title = 'Revenue by Sales Region';
            namingPending = false;
          }
          messages = [...messages, { id: 'final-reply-' + turnId, conversation_id: id, turn_id: turnId, role: 'assistant',
            status: 'saved', text: '**Final** fixture reply.', sequence: messages.length + 1, schema_version: 1, created_at: now, citations: [] }];
          if (lifecycleMode && responseMode === 'plan') planState = { ...planState, drafts: [...planState.drafts, {
            id: `lifecycle-draft-${turnId}`, source: 'model', origin_turn_id: turnId, status: 'proposed', created_at: now,
            input: { schema_version: 1, expected_plan_digest: planState.revisions.at(-1)?.digest ?? null, reason: 'Review the selected source.',
              steps: [{ key: 'review', step_id: null, title: 'Review source', intended_outcome: 'Inspect the selected dataset.', depends_on: [] }] },
          }] };
          const revision = planState.revisions.at(-1);
          if (continuousPlanMode && responseMode === 'progress' && revision) {
            planState = { ...planState, model_requests_used: planState.model_requests_used + 1,
              recommendations: [{ id: 'recommendation-1', turn_id: turnId, revision_id: revision.id, kind: 'revise',
                rationale: 'Check revenue concentration to support the category comparison.', evidence_ids: [evidenceId],
                target_step_id: null, proposal_id: null, draft_id: 'recommended-revision', status: 'pending', created_at: now }],
              drafts: [{ id: 'recommended-revision', source: 'model', status: 'proposed', origin_turn_id: turnId, created_at: now,
                input: { schema_version: 1, expected_plan_digest: revision.digest, reason: 'Check the revenue concentration behind the category totals.',
                  steps: [...revision.steps.filter(step => step.step_id !== 'step-3').map(step => ({ key: step.step_id, step_id: step.step_id, title: step.title,
                    intended_outcome: step.intended_outcome, depends_on: step.depends_on_step_ids })),
                    { key: 'step-3', step_id: 'step-3', title: 'Check revenue concentration',
                      intended_outcome: 'Verify whether the leading categories dominate revenue.', depends_on: ['step-2'] }] } }] };
          }
          if (responseMode === 'synthesis') {
            const complete = continuousPlanMode ? !!revision?.steps.every(step => proposals.some(proposal =>
              proposal.planned_step_id === step.step_id && proposal.run_status === 'succeeded')) : !fixtureMode.has('incomplete');
            const sufficient = !fixtureMode.has('insufficient');
            const text = `### Executive summary\n\nCategory A leads. [${evidenceId}]\n\n### Observed findings\n\n- A totaled 18 and B totaled 2. [${evidenceId}]\n\n### AI interpretations\n\n- Demand may differ. [${evidenceId}]\n\n### Limitations and unresolved questions\n\n- One reporting period. [${evidenceId}]\n\n### Recommendations\n\n- Review another period. [${evidenceId}]`;
            messages[messages.length - 1] = { ...messages[messages.length - 1], text, citations: [{ evidence_id: evidenceId,
              verified: true, selection: { kind: 'analytical_result', id: 'result' }, label: 'Regional totals', status: 'current' }] };
            planState = { ...planState, model_requests_used: planState.model_requests_used + 1, syntheses: [{
              id: 'new-synthesis', turn_id: turnId, revision_id: revision?.id ?? 'revision-1', created_at: now,
              status: 'draft', complete, sufficient, evidence_ids: [evidenceId] }] };
          }
          if (fixtureMode.has('bigmart') || fixtureMode.has('trace') && responseMode === 'analyze') proposals.push({
            id: 'proposal-1', conversation_id: id, turn_id: turnId, investigation_id: 'synthetic-investigation',
            dataset_id: 'dataset', source_fingerprint: 'a'.repeat(64), binding: 'b'.repeat(64), created_at: now, decided_at: null,
            status: 'pending', request: { kind: 'group', filters: null, sort: [], group_by: ['Item_Type'],
              aggregations: [{ op: 'sum', column: 'Item_Outlet_Sales', alias: 'total_revenue' }], limit: 10, offset: 0 },
            run_status: null, step_id: null, planned_step_id: null, plan_revision_id: null, plan_revision_digest: null,
            execution_id: null, evidence_id: null, result_id: null, preview: null,
            run_error: null, result_row_count: null,
          });
          if (planStepMode && responseMode === 'step_proposal' && stepId && revision) {
            proposals.push({ ...proposals[0], id: stepId === 'step-2' ? 'proposal-2' : 'proposal-3', turn_id: turnId,
              status: 'pending', decided_at: null, binding: (stepId === 'step-2' ? 'c' : 'd').repeat(64),
              planned_step_id: stepId, plan_revision_id: revision.id, plan_revision_digest: revision.digest,
              run_status: null, step_id: null, execution_id: null, evidence_id: null, result_id: null, preview: null, result_row_count: null });
            if (continuousPlanMode) planState = { ...planState, model_requests_used: planState.model_requests_used + 1 };
          }
          conversationRevision++;
        }
        if (fixtureMode.has('trace')) {
          const published: TraceActivity[] = [];
          if (status === 'completed') {
            if (!fixtureMode.has('no-summary')) published.push({ kind: 'reasoning_summary', text: 'Use the selected sales schema to plan a comparison.' });
            if (responseMode === 'plan') published.push({ kind: 'plan_draft_validated' });
            if (responseMode === 'analyze') published.push({ kind: 'proposal_validated', count: 1 });
          } else if (status === 'outcome_unknown') {
            published.push({ kind: 'issue', message: 'Codex did not confirm completion. Review the saved turn before retrying.' });
          }
          turns = turns.map(turn => turn.id === turnId ? { ...turn, trace: [...turn.trace ?? [], ...published] } : turn);
        }
        callback?.({ index: eventIndex, end: true });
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
  const [providersOpen, setProvidersOpen] = useState(false);
  const conversations = useConversations(projectId, 1, error => { throw error; });
  const chat = { ...conversations, start: () => {} };
  return <div className="flex h-screen flex-col">
    {namingMode && <ChatSidebar chat={chat} enabled visible search="" onOpen={conversations.open} errorMessage={String}/>}
    {(modelSelectionMode || providerSettingsMode) && <button type="button" onClick={() => setProvidersOpen(true)}>Open AI Providers</button>}
    {providersOpen && <AIProvidersSettings projectId={projectId} onClose={() => setProvidersOpen(false)}/>}
    {(nativeCharts || nativeMarkdownMode || scopedMode || handoffMode || lifecycleMode || planCreateMode || fixtureMode.has('mentions') || fixtureMode.has('attachments') || fixtureMode.has('persistent-context') || fixtureMode.has('persistent-race') || fixtureMode.has('result-delivery') || fixtureMode.has('chart-result') || fixtureMode.has('chart-time') || planSwitchMode) && <div>
      <button type="button" onClick={() => conversations.open(id)}>Open first</button>
      <button type="button" onClick={() => conversations.open(other.id)}>Open second</button>
    </div>}
    <ChatWorkspace investigation={useChatInvestigation(conversations.active)} chat={chat}
      datasets={fixtureMode.has('mentions') || fixtureMode.has('scope-race') || handoffMode || lifecycleMode ? mentionIds.map(id => ({ id, name: 'Sales.csv' })) : [{ id: 'dataset', name: bigmartMode ? 'BigMart_Sales.csv' : 'Sales.csv' }]}
      onNavigateEvidence={() => { document.documentElement.dataset.navigated = 'true'; }}
      onNotebookResult={(notebookId, blockId) => { document.documentElement.dataset.notebook = `${notebookId}/${blockId}`; }}
      onOpenSessionResult={resultId => { document.documentElement.dataset.sessionResult = resultId; }}
      onSessionResultPublished={resultId => { document.documentElement.dataset.published = resultId; }}/>
  </div>;
}

createRoot(document.getElementById('root')!).render(toolMode ? <App/> : <Preview/>);

if (fixtureMode.has('verify')) {
  const checkboxSelector = '[role="dialog"] [role="checkbox"]';
  const scopeRadio = (value: 'request' | 'conversation') => document.querySelector<HTMLElement>(
    `.chat-scope-popover [role="radio"][value="${value}"]`,
  ) ?? [...document.querySelectorAll<HTMLElement>('.chat-scope-popover label [role="radio"]')][value === 'request' ? 0 : 1];
  const scopeReviewShown = () => /Conversation review|Authorize this conversation/.test(document.body.textContent ?? '');
  if (!scopedMode) {
    const exactDisclosure = new MutationObserver(() => {
      const radio = scopeRadio('request');
      if (document.querySelector('.chat-scope-popover')?.textContent?.includes('Conversation review') &&
          radio?.getAttribute('aria-checked') === 'false' && radio.getAttribute('aria-disabled') !== 'true') radio.click();
      const fallback = [...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')]
        .find(button => button.textContent?.trim() === 'Use exact disclosure');
      if (fallback && !fallback.disabled) fallback.click();
    });
    exactDisclosure.observe(document.body, { childList: true, subtree: true });
  }
  function check(condition: unknown, description: string): asserts condition {
    if (!condition) throw Error(description);
  }
  function button(label: string) {
    return [...document.querySelectorAll('button')].find(button => (button.getAttribute('aria-label') ?? button.textContent?.trim()) === label);
  }
  function selectedMode() {
    return button('Message mode')?.textContent?.trim();
  }
  async function chooseMode(label: string) {
    if (selectedMode() === label) return;
    (await waitFor('mode Select', () => button('Message mode'))).click();
    const option = await waitFor(`mode option ${label}`, () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find(item => item.textContent?.trim() === label));
    option.click();
    await waitFor(`selected ${label}`, () => selectedMode() === label);
  }
  function menuItem(label: string) {
    return [...document.querySelectorAll<HTMLElement>('[data-slot="menu-item"]')].find(item => item.textContent?.trim() === label);
  }
  async function openInspectorToolMenu() {
    button('Show inspector')?.click();
    (await waitFor('inspector tool menu button', () => button('Open sidebar tool'))).click();
  }
  async function choosePlanAction(label: string) {
    const primary = [...document.querySelectorAll<HTMLButtonElement>('[data-slot="plan-tool"] button')].find(item =>
      !item.disabled && item.textContent?.trim() === label);
    if (primary) { primary.click(); return; }
    (await waitFor('Plan actions menu', () => button('Plan tool actions'))).click();
    (await waitFor(label, () => {
      const item = menuItem(label);
      return item?.getAttribute('aria-disabled') !== 'true' && item;
    })).click();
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

    type(document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]') ?? composer, question);
    (await waitFor('send attached context', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
    await waitFor('exact evidence Markdown', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent?.includes('Sales.csv'));
    (await waitFor('attached source status', () => button('Context sources · 1 attached'))).click();
    await waitFor('actual disclosure truncation', () => document.body.textContent?.includes('Sales.csv · Stale, Truncated'));
    const boxes = [...document.querySelectorAll<HTMLElement>(checkboxSelector)];
    check(boxes.length === 2 && boxes.every(box => !box.checked), 'Consent was preselected');
    boxes.forEach(box => box.click());
    contextRevision++; // Simulates a concurrent change between preview and claim.
    (await waitFor('authorize preview', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
    await waitFor('stale grant rejection', () => document.body.textContent?.includes('Review and approve a fresh disclosure'));
    check(dispatches === 0, 'Stale disclosure dispatched');
    check(document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')?.value === question &&
      !document.querySelector('.chat-message[data-role="user"]'), 'Rejected disclosure lost the recoverable draft');
    (await waitFor('remove attachment', () => !button('Remove Sales.csv')?.disabled && button('Remove Sales.csv'))).click();
    await waitFor('no attachment chips', () => !document.querySelector('[aria-label="Attached context"]'));
    (await waitFor('request new disclosure', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
    await waitFor('new disclosure without removed attachment', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent === question);
    check(button('Authorize and send')?.disabled, 'New request reused a previous approval');
  }

  async function verifyPersistent(composer: HTMLTextAreaElement) {
    const controls = document.querySelector<HTMLElement>('.chat-composer-controls');
    check(controls && controls.scrollWidth <= controls.clientWidth, 'Compact composer overflowed at narrow width');
    const centers = [...controls.querySelectorAll(':scope > button')].map(button => {
      const rect = button.getBoundingClientRect();
      return rect.top + rect.height / 2;
    });
    check(Math.max(...centers) - Math.min(...centers) < 2, 'Composer controls wrapped to a second row');
    const sourceButton = () => button('Conversation sources, 0 selected') ?? button('Conversation sources, 1 selected');
    (await waitFor('source selector', sourceButton)).click();
    const search = await waitFor('source search', () => document.querySelector<HTMLInputElement>('input[aria-label="Search conversation sources"]'));
    if (fixtureMode.has('sources-menu')) {
      await waitFor('source groups shown without typing', () => document.querySelectorAll('.chat-sources-group-label').length === 3);
      check([...document.querySelectorAll('.chat-sources-group-label')].map(item => item.textContent).join('/') === 'Datasets/Notebook/Results',
        'Sources were not grouped in the intended order');
      const dataset = document.querySelector<HTMLElement>('.chat-sources-group [role="option"]');
      check(dataset?.textContent?.trim() === 'Sales.csv', 'Source row included secondary metadata');
      dataset.click();
      await waitFor('saved source checkmark', () => document.querySelector('.chat-sources-option[aria-selected="true"] .base-choice-indicator'));
      const menuBounds = document.querySelector('.chat-sources-popover')?.getBoundingClientRect();
      const promptBounds = document.querySelector('.chat-prompt')?.getBoundingClientRect();
      check(menuBounds && promptBounds && menuBounds.bottom <= promptBounds.top && Math.abs(menuBounds.left - promptBounds.left) < 2,
        'Sources menu overlapped or was offset from the composer');
      return;
    }
    type(search, 'sale');
    search.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    const option = await waitFor('searchable source', () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find(item => item.textContent?.includes('Sales.csv')));
    option.click();
    await waitFor('saved persistent source', () => button('Conversation sources, 1 selected'));
    if (fixtureMode.has('persistent-changed')) {
      check(document.querySelector('.chat-sources-status')?.textContent?.includes('Changed'), 'Changed revision status is hidden');
    }
    check(!document.querySelector('[aria-label="Attached context"]'), 'Persistent source appeared as a one-turn attachment');
    await chooseMode('Ask');
    await chooseMode('Analyze');
    await chooseMode('Ask');
    check(!!button('Conversation sources, 1 selected'), 'Mode switch lost saved source');
    button('Open second')?.click();
    await waitFor('second conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
    check(!!button('Conversation sources, 0 selected'), 'Persistent source leaked into another conversation');
    button('Open first')?.click();
    await waitFor('first conversation sources restored', () => button('Conversation sources, 1 selected'));
    type(composer, 'Check the saved source.');
    (await waitFor('ready to send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
    const preview = await waitFor('persistent source in disclosure', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent?.includes('Sales.csv'));
    check(preview && button('Authorize and send')?.disabled && dispatches === 0, 'Persistent context bypassed per-turn disclosure');
    check(document.querySelectorAll(checkboxSelector).length === 2, 'Per-turn consent controls missing');
  }

  async function verifyPersistentRace() {
    button('Open second')?.click();
    await waitFor('second conversation opened', () => document.querySelector('#chat-title')?.textContent === other.title);
    await waitFor('second context loaded', () => button('Conversation sources, 0 selected'));
    await new Promise(resolve => setTimeout(resolve, 350));
    check(!!button('Conversation sources, 0 selected'), 'Late first-conversation context leaked into second');
    button('Open first')?.click();
    await waitFor('first context restored', () => button('Conversation sources, 1 selected'));
  }

  void (async () => {
    if (providerSettingsMode) {
      const openProviders = async () => {
        (await waitFor('AI Providers trigger', () => button('Open AI Providers'))).click();
        return waitFor('AI Providers dialog', () => document.querySelector<HTMLElement>('[role="dialog"]'));
      };
      const switchControl = () => document.querySelector<HTMLElement>('[role="dialog"] [role="switch"]');
      const panel = await openProviders();
      await waitFor('provider identity', () => panel.textContent?.includes(providerStatus === 'disconnected' ? 'Signed out' : 'ChatGPT connected'));
      await waitFor('override loaded', () => switchControl()?.getAttribute('aria-checked') === 'false');
      check(panel.textContent?.includes('AI Providers') && panel.textContent.includes('0.177.3'), 'The provider identity should show the installed CLI version');
      check(!panel.querySelector('#codex-chat-model, #codex-chat-effort') && !panel.textContent?.includes('Chat model'),
        'Chat model and effort belong in the composer');
      check(!/Usage windows|% remaining|\bResets\b/.test(panel.textContent ?? ''), 'Usage cards should be kept out of this dialog');
      check(panel.textContent?.includes('Allow agents to use credits') && [...panel.querySelectorAll<HTMLAnchorElement>('a[href]')].some(link => /codex\/settings\/usage|chatgpt\.com.*usage/i.test(link.href)),
        'Credit settings should use the provider link when the local API cannot change the preference');
      check(panel.querySelectorAll('[role="switch"]').length === 1, 'An unsupported credits control should not create a switch');
      const override = switchControl()!;
      const labelText = override.getAttribute('aria-label') ?? (override.getAttribute('aria-labelledby') ?? '').split(' ')
        .map(id => document.getElementById(id)?.textContent ?? '').join(' ');
      check(labelText.includes('Bypass DataForge review block') || !!override.id &&
        [...panel.querySelectorAll<HTMLLabelElement>('label')].some(label => label.htmlFor === override.id && label.textContent?.includes('Bypass DataForge review block')),
      'The override switch should have an accessible name');
      check(panel.querySelector('#codex-audit-model') && panel.textContent?.includes('Audit reasoning effort'), 'Audit settings need both compact Select fields');
      const bounds = panel.getBoundingClientRect();
      check(bounds.left >= 0 && bounds.right <= innerWidth && bounds.top >= 0 && bounds.bottom <= innerHeight,
        'The provider modal must fit within the window');
      if (fixtureMode.has('narrow')) {
        check(panel.scrollHeight - panel.clientHeight <= 1,
          `The collapsed provider settings overflow at the narrow test size (${panel.scrollHeight} vs ${panel.clientHeight}px)`);
      }
      if (!fixtureMode.has('narrow') && !fixtureMode.has('disconnected')) {
        const body = panel.querySelector<HTMLElement>('.ui-dialog-body');
        check(bounds.width >= 700 && bounds.width <= 840 && bounds.height <= 570 && !!body && body.scrollHeight - body.clientHeight <= 1,
          'Desktop provider settings should fit at a compact height without body scrolling');
      }
      if (fixtureMode.has('disconnected')) {
        check(panel.querySelector('#codex-audit-model')?.matches(':disabled,[aria-disabled="true"]'), 'Unavailable Audit options should be disabled');
        check(!panel.textContent?.includes('ChatGPT connected'), 'Signed-out status must not report a connected account');
        return;
      }
      override.click();
      await waitFor('saved override enabled', () => reviewOverride && reviewOverrideWrites === 1 && switchControl()?.getAttribute('aria-checked') === 'true');
      (button('Close AI Providers settings') ?? button('Close'))?.click();
      await waitFor('provider panel closed', () => !document.querySelector('[role="dialog"]'));
      const reopened = await openProviders();
      await waitFor('persisted override restored', () => switchControl()?.getAttribute('aria-checked') === 'true');
      switchControl()!.click();
      await waitFor('saved override disabled', () => !reviewOverride && reviewOverrideWrites === 2 && switchControl()?.getAttribute('aria-checked') === 'false');
      const details = await waitFor('Codex information disclosure', () => button('Codex information'));
      check(details.getAttribute('aria-expanded') === 'false', 'Optional provider information should start collapsed');
      details.click();
      await waitFor('reported provider information', () => reopened.textContent?.includes('codex.exe') &&
        [...reopened.querySelectorAll<HTMLAnchorElement>('a[href]')].some(link => /learn\.chatgpt\.com|developers\.openai\.com/.test(link.href)));
      check(reopened.textContent?.includes('Last successful'), 'Provider information should show the last successful status refresh');
      details.click();
      providerStatus = 'failed';
      (await waitFor('manual refresh', () => !button('Refresh status')?.disabled && button('Refresh status'))).click();
      await waitFor('failed refresh is visible', () => /stale|could not be (read|refreshed)|refresh failed|out of date/i.test(reopened.textContent ?? ''));
      check(!reviewOverride && reviewOverrideWrites === 2, 'Refreshing provider status must not change the local override');
      providerStatus = 'connected';
      (await waitFor('recover provider status', () => !button('Refresh status')?.disabled && button('Refresh status'))).click();
      await waitFor('live provider status restored', () => reopened.textContent?.includes('ChatGPT connected') &&
        !/stale|could not be (read|refreshed)|refresh failed|out of date/i.test(reopened.textContent ?? ''));
      return;
    }
    if (fixtureMode.has('native-agent')) {
      await waitFor('neutral pending transport', () => document.body.textContent?.includes('Connecting to Chat…') && releaseNativeStatus);
      check(!button('Prompt actions') && !button('Message mode') &&
        !document.querySelector('[aria-label^="Conversation authorization"]'), 'Transport controls appeared while status was unresolved');
      releaseNativeStatus?.();
      const composer = await waitFor('native composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      await waitFor('cloud disclosure control', () => button('Cloud disclosure'));
      check(!document.querySelector('[aria-label^="Conversation authorization"]'), 'Native Chat has the guarded consent controls');
      check(!button('Message mode') && !button('Sources'), 'Native Chat rendered a legacy mode or Sources control');
      if (nativeAnalyticalTable) {
        type(composer, 'What can I do to improve this revenue realistically for every tier?');
        (await waitFor('analytical table send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        (await waitFor('analytical table consent', () => button('Agree and send'))).click();
        const cards = () => [...document.querySelectorAll<HTMLElement>('[aria-label="Native analytical result"]')];
        const table = await waitFor('formatted analytical table', () => cards()[0]?.querySelector<HTMLTableElement>('table'));
        const cells = [...table.querySelectorAll('td')];
        const headings = [...table.querySelectorAll('th > span')].map(node => node.textContent?.toLowerCase());
        check(headings.includes('total revenue') && headings.includes('city tier'), 'Schema headers should have readable labels');
        check(cells[2]?.textContent === new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 2 }).format(2820059.8234),
          'Aggregated revenue should use compact notation');
        check(cells[1]?.textContent === new Intl.NumberFormat().format(12345) && cells[3]?.textContent === '1985',
          'Count formatting should leave numeric dimensions intact');
        check(getComputedStyle(cells[2]).textAlign === 'end' && cells[2].title === '2820059.8234',
          'Measure values should align right and expose the saved decimal');
        check(getComputedStyle(cells[5]).whiteSpace === 'normal', 'Important text should wrap without clipping');
        const scroll = table.closest<HTMLElement>('.chat-result-table-scroll');
        check(!!scroll && getComputedStyle(scroll).overflowX === 'auto' && scroll.scrollWidth > scroll.clientWidth,
          'Wide results should scroll inside the table');
        cards()[0].querySelector<HTMLButtonElement>('[aria-label="Result details"]')?.click();
        const exact = await waitFor('exact values action', () => [...document.querySelectorAll('button')]
          .find(candidate => candidate.textContent === 'Show exact values'));
        check(document.querySelector('.chat-result-details')?.textContent?.includes('tier-execution'), 'Result details should retain execution provenance');
        exact.click();
        await waitFor('exact raw value', () => table.querySelectorAll('td')[2]?.textContent === '2820059.8234');
        const supporting = await waitFor('supporting result disclosure', () => [...document.querySelectorAll<HTMLButtonElement>('button')]
          .find(candidate => candidate.textContent?.trim() === 'Supporting results (1)'));
        check(cards().length === 1 && supporting.getAttribute('aria-expanded') === 'false', 'Supporting work should not add another visible table');
        supporting.click();
        await waitFor('supporting result available', () => cards().length === 2 && cards()[1]?.textContent?.includes('Outlet-level evidence'));
        finishNativeChart?.();
        await waitFor('analytical result saved', () => button('Send to Codex'));
        button('Open second')?.click();
        await waitFor('separate chat', () => document.querySelector('#chat-title')?.textContent === other.title);
        button('Open first')?.click();
        await waitFor('restored supporting disclosure', () => cards().length === 1 && cards()[0].querySelector('table'));
        check(document.querySelector('[data-slot="collapsible-trigger"][aria-expanded="false"]')?.textContent?.includes('Supporting results'),
          'Reopening should restore the supporting results disclosure');
        return;
      }
      if (nativeCharts) {
        const resultSelector = '[aria-label="Native analytical result"]';
        const results = () => [...document.querySelectorAll<HTMLElement>(resultSelector)];
        const chart = (kind: string) => document.querySelector(`.analytical-chart[aria-label^="${kind} chart"] svg.recharts-surface`);
        const selectedView = (card: HTMLElement, view: 'Table' | 'Chart') =>
          card.querySelector<HTMLButtonElement>(`[aria-label="${view} view"][aria-selected="true"]`);
        type(composer, 'Chart BigMart revenue by city tier');
        (await waitFor('native query send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        (await waitFor('cloud consent', () => button('Agree and send'))).click();
        const supportingResults = () => [...document.querySelectorAll('button')].find(item => item.textContent?.trim() === 'Supporting results (1)');
        let streamedCard: HTMLElement | undefined;
        if (denseNativeChart) {
          await waitFor('saved supporting query before chart', () => supportingResults() && publishNativeChart);
          check(results().length === 0, 'The chart query should not add an inline table before the chart arrives');
        } else {
          await waitFor('streamed query table', () => results()[0]?.querySelector('table') && publishNativeChart);
          streamedCard = results()[0];
          check(results().length === 1 && !!selectedView(streamedCard, 'Table'), 'An explicit inline query should render one table result');
        }
        let maxCards = 1;
        const observer = new MutationObserver(() => { maxCards = Math.max(maxCards, results().length); });
        observer.observe(document.body, { subtree: true, childList: true });
        publishNativeChart?.();
        await waitFor('streamed BigMart bar chart', () => chart('bar'));
        const originalCard = results()[0];
        check(results().length === 1 && (!streamedCard || originalCard === streamedCard) && !supportingResults(),
          'The chart should replace the query presentation without another card');
        await waitFor('chart replaces the streamed table', () => selectedView(originalCard, 'Chart') && !originalCard.querySelector('table'));
        if (denseNativeChart) {
          const ticks = await waitFor('BigMart axis ticks', () => {
            const nodes = [...originalCard.querySelectorAll('.recharts-cartesian-axis-tick-value')];
            return nodes.length > 0 && nodes;
          });
          const xTicks = ticks.filter(tick => denseCategories.some(category => tick.textContent === category));
          const yTicks = ticks.filter(tick => /^[\d,.]+$/.test(tick.textContent ?? ''));
          const yTitle = [...originalCard.querySelectorAll('text, p')].find(node => node.textContent === 'Revenue (Item_Outlet_Sales)');
          const failures = [];
          if (xTicks.length !== denseCategories.length || xTicks.some((tick, index) => tick.textContent !== denseCategories[index])) {
            failures.push(`Expected 16 category labels; found ${xTicks.length}`);
          }
          const surface = chart('bar')!.getBoundingClientRect();
          if (xTicks.some(tick => {
            const bounds = tick.getBoundingClientRect();
            return bounds.left < surface.left || bounds.right > surface.right || bounds.bottom > surface.bottom;
          })) failures.push('A category label is clipped by the chart canvas');
          if (!yTitle || !yTicks.length || yTicks.some(tick => {
            const a = tick.getBoundingClientRect(), b = yTitle.getBoundingClientRect();
            return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
          })) failures.push('Y-axis title shares the tick labels’ space');
          (await waitFor('dense chart settings', () => button('Chart settings'))).click();
          (await waitFor('chart type control', () => button('Chart type'))).click();
          const option = (label: string) => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
            .find(item => item.textContent?.trim() === label);
          const donut = await waitFor('donut chart option', () => option('Donut'));
          if (donut.getAttribute('aria-disabled') === 'true') failures.push('Donut is disabled for the complete 16-row result');
          check(!failures.length, failures.join('. '));
          check(['Line', 'Area'].every(label => option(label)?.getAttribute('aria-disabled') === 'true'),
            'Line and Area should require an ordered category');
          donut.click();
          await waitFor('persisted donut of the same result', () => chart('donut') && nativeArtifacts[1]?.chart?.kind === 'donut');
          check(results().length === 1 && results()[0] === originalCard &&
            originalCard.querySelectorAll('.recharts-pie-sector').length === denseCategories.length,
          'Changing chart type should preserve the result card and all categories');
          observer.disconnect();
          finishNativeChart?.();
          await waitFor('dense chart turn settled', () => button('Send to Codex'));
          button('Open second')?.click();
          await waitFor('other conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
          button('Open first')?.click();
          await waitFor('saved dense donut reopened', () => results().length === 1 && chart('donut'));
          (await waitFor('restored chart settings', () => button('Chart settings'))).click();
          (await waitFor('restored chart type control', () => button('Chart type'))).click();
          (await waitFor('Bar chart option', () => option('Bar'))).click();
          await waitFor('bar chart restored with all rows', () => chart('bar') && nativeArtifacts[1]?.chart?.kind === 'bar');
          const settings = button('Chart settings');
          settings?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
          results()[0].scrollIntoView({ block: 'start' });
          return;
        }
        check(originalCard.querySelector('.chat-result-heading')?.textContent === 'Revenue by city tier3 shown',
          'Table and chart should share one title and row count');
        originalCard.querySelector<HTMLButtonElement>('[aria-label="Table view"]')?.click();
        await waitFor('original table restored', () => selectedView(originalCard, 'Table') && originalCard.querySelector('table') && !chart('bar'));
        check(originalCard.querySelector('table')?.textContent?.includes('Tier 3') && !chart('bar'),
          'The table should replace the chart and retain the original rows');
        originalCard.querySelector<HTMLButtonElement>('[aria-label="Chart view"]')?.click();
        await waitFor('original chart restored', () => chart('bar'));
        check(results().length === 1 && nativeArtifacts.filter(result => !result.chart).length === 1,
          'Tab switching should preserve one card and one execution');
        (await waitFor('bar chart settings', () => button('Chart settings'))).click();
        const barLegend = await waitFor('bar legend setting', () => document.querySelector<HTMLInputElement>('.chat-chart-legend-toggle input'));
        barLegend.click();
        await waitFor('saved bar edit', () => nativeArtifacts.find(result => result.chart?.kind === 'bar')?.chart?.show_legend);
        barLegend.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        check(!document.querySelector('[data-slot="chat-analytical-proposal"]'), 'Native result required a legacy proposal');
        originalCard.querySelector<HTMLButtonElement>('[aria-label="Table view"]')?.click();
        await waitFor('selected table before turn completion', () => selectedView(originalCard, 'Table'));
        finishNativeChart?.();
        await waitFor('first turn settled', () => button('Send to Codex'));
        check(results()[0] === originalCard && !!selectedView(originalCard, 'Table'),
          'Publishing the completed turn should preserve the chosen tab');
        type(composer, 'Show the same result as a donut');
        (await waitFor('follow-up send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        await waitFor('follow-up inline chart', () => chart('donut') && finishNativeChart);
        check(!chart('bar') && results()[0] === originalCard && maxCards === 1 &&
          nativeArtifacts.every(result => result.execution_id === 'city-tier-execution'),
          'The follow-up should update the original card without another execution');
        observer.disconnect();
        finishNativeChart?.();
        await waitFor('follow-up settled', () => button('Send to Codex'));
        const donutCard = chart('donut')?.closest('[aria-label="Native analytical result"]');
        (await waitFor('inline chart settings', () => donutCard?.querySelector<HTMLButtonElement>('[aria-label="Chart settings"]'))).click();
        const legend = await waitFor('inline legend setting', () => document.querySelector<HTMLInputElement>('.chat-chart-legend-toggle input'));
        check(!legend.checked, 'The new chart inherited an edit scoped to the earlier chart');
        legend.click();
        await waitFor('saved chart edit', () => nativeArtifacts.find(result => result.chart?.kind === 'donut')?.chart?.show_legend);
        legend.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        type(composer, 'Run the same query again');
        (await waitFor('second query send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        await waitFor('separate result with the same title', () => results().length === 2 && finishNativeChart);
        check(results().every(card => card.querySelector('.chat-result-heading')?.textContent === 'Revenue by city tier3 shown') &&
          !!selectedView(results()[1], 'Table'), 'Distinct executions with the same title should stay separate');
        finishNativeChart?.();
        await waitFor('second query settled', () => button('Send to Codex'));
        button('Open second')?.click();
        await waitFor('different conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
        check(!document.querySelector('[aria-label="Native analytical result"]'), 'Native results leaked across conversations');
        button('Open first')?.click();
        await waitFor('saved results reopened', () => results().length === 2 && !chart('bar') && chart('donut'));
        await waitFor('saved legend restored', () => chart('donut')?.closest('.analytical-chart')?.querySelector('.analytical-chart-legend'));
        results()[0].querySelector<HTMLButtonElement>('[aria-label="Result details"]')?.click();
        await waitFor('shared execution and revision details', () => {
          const details = document.querySelector('.chat-result-details')?.textContent;
          return details?.includes('city-tier-execution') && details.includes('city-tier-source-revision');
        });
        button('Result details')?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        return;
      }
      (await waitFor('native permissions', () => button('Default permissions'))).click();
      (await waitFor('native Plan option', () => document.querySelector<HTMLElement>('[role="menuitem"]:last-child')?.textContent?.includes('Use Plan mode')
        ? document.querySelector<HTMLElement>('[role="menuitem"]:last-child') : undefined)).click();
      await waitFor('selected native Plan mode', () => button('Default permissions · Plan'));
      (await waitFor('effort dropdown', () => button('Reasoning effort: Low'))).click();
      const effort = await waitFor('checked native effort', () => document.querySelector<HTMLElement>('[role="menuitemradio"][aria-checked="true"]'));
      check(effort.textContent?.trim() === 'Low', 'Native effort dropdown did not reflect the verified effort');
      effort.click();
      button('Cloud disclosure')?.click();
      await waitFor('view-only disclosure', () => button('Check provider'));
      check(!button('Agree and send'), 'Opening disclosure details can send a prompt');
      button('Close')?.click();
      type(composer, 'Synthetic planning question');
      await waitFor('native Send', () => button('Send to Codex')?.disabled === false && button('Send to Codex'));
      button('Send to Codex')?.click();
      await waitFor('first cloud review', () => button('Agree and send'));
      check(!nativeToken, 'A request was sent before acknowledging cloud inference');
      const disclosure = document.querySelector('[role="dialog"]')?.textContent;
      check(disclosure?.includes('reads elsewhere on your computer') && disclosure.includes('NTFS hardlinks') &&
        disclosure.includes('File contents, command output') && disclosure.includes('rows and summaries'),
        'Native disclosure omits tool or filesystem scope');
      button('Agree and send')?.click();
      if (nativeMarkdownMode) {
        const stream = await waitFor('streamed Markdown', () => document.querySelector('[aria-label="Streaming Codex reply"] .notebook-markdown'));
        const assertMarkdown = (body: Element, line: string, completed: boolean) => {
          const paragraph = body.querySelector('p');
          const number = body.querySelector<HTMLElement>('td[data-numeric]');
          const scroll = body.querySelector<HTMLElement>('.markdown-table-scroll');
          check(paragraph?.textContent === 'Streaming fixture answer\nNext  line' && getComputedStyle(paragraph).whiteSpace === 'pre-wrap',
            'Markdown flattened source whitespace');
          check(number?.textContent === '$1,234.50' && getComputedStyle(number).textAlign === 'right',
            'Markdown numeric column is not right aligned');
          check(scroll && scroll.scrollWidth > scroll.clientWidth && getComputedStyle(scroll).overflowX === 'auto',
            'Wide Markdown table does not have local horizontal overflow');
          check(body.querySelector('ul ul li')?.textContent === 'Nested step' && body.querySelector('pre code')?.textContent?.includes(line),
            'Markdown list hierarchy or fenced code was lost');
          const blocks = [...body.children];
          const spacing = getComputedStyle(body);
          const smallGap = Number.parseFloat(spacing.getPropertyValue('--space-1'));
          const blockGap = Number.parseFloat(spacing.getPropertyValue('--space-2'));
          const sectionGap = Number.parseFloat(spacing.getPropertyValue('--space-3'));
          const gapBetween = (before: Element, after: Element) =>
            Math.round(after.getBoundingClientRect().top - before.getBoundingClientRect().bottom);
          const blockKinds = blocks.map(block => block.matches('.markdown-table-scroll') ? 'TABLE' : block.tagName);
          check(blockKinds.join(' ') === `P TABLE P H3 TABLE H3 UL PRE${completed ? ' P' : ''}`, 'Markdown block order changed');
          const expectedGaps = [sectionGap, sectionGap, sectionGap, sectionGap, sectionGap, blockGap, blockGap];
          if (completed) expectedGaps.push(blockGap);
          check(expectedGaps.every((gap, index) => gapBetween(blocks[index], blocks[index + 1]) === gap),
            'Markdown block spacing is missing or doubled');
          const nestedList = body.querySelector('li > p + ul')!;
          check(gapBetween(nestedList.previousElementSibling!, nestedList) <= smallGap &&
            gapBetween(nestedList.children[0], nestedList.children[1]) <= smallGap, 'Nested lists have excessive spacing');
        };
        assertMarkdown(stream, 'SELECT total', false);
        finishNativeMarkdown?.();
        const savedMarkdown = () => document.querySelector('[data-response-turn] [data-role="assistant"] .notebook-markdown');
        const saved = await waitFor('saved Markdown', savedMarkdown);
        const noTools = document.querySelector(`[data-activity-turn="${nativeToken}"]`);
        check(noTools?.textContent?.includes('Worked for') && !noTools.querySelector('button, [data-trace-kind]'),
          'A native answer without tools fabricated activity or an empty disclosure');
        assertMarkdown(saved, '  FROM sales', true);
        button('Open second')?.click();
        await waitFor('other conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
        check(!savedMarkdown(), 'The earlier reply leaked into the other conversation');
        button('Open first')?.click();
        assertMarkdown(await waitFor('reopened Markdown', savedMarkdown), '  FROM sales', true);
        return;
      }
      if (fixtureMode.has('native-failure')) {
        const issue = await waitFor('saved native turn issue', () => {
          const activity = document.querySelector(`[data-activity-turn="${nativeToken}"]`);
          return activity?.textContent?.includes('Codex stopped before confirming this turn.');
        });
        check(issue && !document.querySelector('.inline-error[role="alert"]'), 'Native issue leaked to the composer or was hidden');
        return;
      }
      await waitFor('streamed native plan and answer', () =>
        document.body.textContent?.includes('Read the synthetic request') && document.body.textContent?.includes('Streaming fixture answer'));
      check(!document.body.textContent?.includes('Provisional fixture text'), 'Canonical native text did not replace its streamed preview');
      await waitFor('native permission request', () => button('Deny'));
      const operations = document.querySelectorAll('[data-trace-kind="operation"]');
      check(operations.length === 2 && operations[0].getAttribute('data-operation-status') === 'completed' &&
        operations[1].getAttribute('data-operation-status') === 'running', 'Activity order, identity or terminal status changed');
      operations[0].querySelector('button')?.click();
      await waitFor('operation details', () => operations[0].textContent?.includes('16 saved rows'));
      check(!button('Allow once'), 'A denied permission profile offered elevation');
      button('Deny')?.click();
      await waitFor('eligible one-time command approval', () => button('Allow once'));
      const preview = document.querySelector<HTMLElement>('[aria-label="Codex permission request"] [data-slot="item-description"]');
      check(preview?.textContent?.includes('\nWrite final marker.txt') && getComputedStyle(preview).whiteSpace === 'pre-wrap' &&
        getComputedStyle(preview).webkitLineClamp === 'none', 'Native approval preview hid or flattened the final operation');
      button('Allow once')?.click();
      await waitFor('cleared permission', () => !button('Deny'));
      button('Stop reply')?.click();
      await waitFor('durable cancelled turn', () => turns.some(turn => turn.id === nativeToken && turn.status === 'cancelled'));
      return;
    }
    if (handoffMode) {
      const initial = await waitFor('saved handoff action', () => {
        const action = button('Analyze this question');
        return action && !action.disabled && action;
      });
      check(dispatches === 0 && handoffPreparations === 0 && !document.querySelector('[data-response-turn="ask-for-period"] [data-chat-analysis-handoff]'),
        'Passive rendering sent a request or direct evidence answer received a handoff');
      const composer = await waitFor('composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      type(composer, 'Another question in my draft.');
      initial.click();
      if (fixtureMode.has('handoff-unavailable')) {
        await waitFor('source recovery', () => [...document.querySelectorAll('[role="alert"]')]
          .find(alert => alert.textContent === 'Reselect the current dataset revision in Sources.'));
        check(Number(dispatches) === 0 && Number(handoffPreparations) === 0 && composer.value === 'Another question in my draft.',
          'Unavailable source started a turn or changed the draft');
        return;
      }
      if (!handoffScoped) {
        const preview = await waitFor('exact handoff disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
        check(preview.textContent?.includes('The saved preview covers December.') && preview.textContent.includes('Now group that by region using @Sales.csv.') &&
          !preview.textContent.includes('Another question in my draft.') && Number(dispatches) === 0 && button('Authorize and send')?.disabled,
          'Exact disclosure lost context or skipped consent');
        button('Cancel')?.click();
        await waitFor('review dismissed', () => !document.querySelector('pre[aria-label="Message to send"]'));
        check(composer.value === 'Another question in my draft.' && Number(dispatches) === 0, 'Cancelling the handoff changed the draft or sent a request');
        (await waitFor('review again', () => !button('Analyze this question')?.disabled && button('Analyze this question'))).click();
        await waitFor('second exact review', () => document.querySelector('pre[aria-label="Message to send"]'));
        document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
        (await waitFor('confirm handoff', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      }
      (await waitFor('matching Analyze dispatch', () => Number(dispatches) === 1 && finish))();
      await waitFor('Analyze reply saved', () => document.querySelectorAll('.chat-message[data-role="assistant"]').length === 3);
      check(turns.at(-1)?.purpose === 'analyze' && turns.at(-1)?.conversation_id === id && messages.at(-2)?.text === handoffQuestion &&
        composer.value === 'Another question in my draft.' && proposals.length === 0,
        'Handoff changed the original question, draft, or conversation');
      if (handoffScoped) check(scope?.remaining === 2 && Number(handoffPreparations) === 1 && !scopeReviewShown(), 'Handoff did not reuse the valid conversation grant');
      (await waitFor('open second conversation', () => !button('Open second')?.disabled && button('Open second'))).click();
      await waitFor('second conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
      check(!button('Analyze this question'), 'Handoff leaked to another conversation');
      button('Open first')?.click();
      await waitFor('saved handoff restored on reopen', () => button('Analyze this question') && document.querySelectorAll('.chat-message[data-role="assistant"]').length === 3);
      return;
    }
    if (namingMode) {
      const titleIs = (title: string) => document.querySelector('#chat-title')?.textContent === title &&
        document.querySelector('[aria-label="Conversations"] button[aria-current="true"]')?.textContent?.trim() === title;
      await waitFor('untitled chat and sidebar', () => titleIs('New conversation'));
      const send = async (request: string, count: number) => {
        const composer = await waitFor('Chat composer after transport resolution', () =>
          document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
        type(composer, request);
        (await waitFor('send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        await waitFor('review', () => document.querySelector('pre[aria-label="Message to send"]'));
        document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
        (await waitFor('consent', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
        (await waitFor('reply fixture', () => dispatches === count && finish))();
        await waitFor('assistant publication', () => document.querySelectorAll('.chat-message[data-role="assistant"]').length === count);
      };
      await send('Compare revenue by sales region', 1);
      await waitFor('title updates after reply', () => titleIs('Revenue by Sales Region'));
      (await waitFor('rename actions', () => !button('Actions for Revenue by Sales Region')?.disabled && button('Actions for Revenue by Sales Region'))).click();
      (await waitFor('rename action', () => menuItem('Rename'))).click();
      type(await waitFor('title field', () => document.querySelector<HTMLInputElement>('input[aria-label="Conversation title"]')), 'My regional report');
      (await waitFor('save manual title', () => button('Save title'))).click();
      await waitFor('manual title', () => titleIs('My regional report'));
      await send('Now compare gross margin', 2);
      await waitFor('manual title remains', () => titleIs('My regional report'));
      (await waitFor('open second chat', () => !button('Second conversation')?.disabled && button('Second conversation'))).click();
      await waitFor('second chat', () => titleIs('Second conversation'));
      (await waitFor('reopen renamed chat', () => button('My regional report'))).click();
      await waitFor('reopened title', () => titleIs('My regional report'));
      return;
    }
    if (fixtureMode.has('send-responsive')) {
      const composer = await waitFor('responsive composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      const bubble = () => [...document.querySelectorAll<HTMLElement>('.chat-message[data-role="user"]')]
        .find(message => message.querySelector('.chat-message-body')?.textContent === question);
      const count = () => [...document.querySelectorAll('.chat-message[data-role="user"]')]
        .filter(message => message.querySelector('.chat-message-body')?.textContent === question).length;
      const send = async () => {
        const submit = await waitFor('Send enabled', () => !button('Send to Codex')?.disabled && button('Send to Codex'));
        submit.click();
        submit.click();
        const preparing = await waitFor('immediate message before preparation completes', bubble);
        check(preparing.dataset.messageState === 'preparing' && count() === 1 && dispatches === 0,
          'Early message was dispatched, persisted, or duplicated');
        return preparing;
      };
      const releasePreparation = async () => {
        const release = await waitFor('held host preparation', () => finishSendPreparation);
        finishSendPreparation = undefined;
        release();
      };
      type(composer, question);
      await send();
      await waitFor('held first preparation', () => finishSendPreparation);
      (await waitFor('Cancel preparation action', () => button('Cancel preparation'))).click();
      await releasePreparation();
      await waitFor('restored unsent question', () => !bubble() && composer.value === question);
      check(messages.every(message => message.text !== question) && dispatches === 0, 'Cancelled preparation persisted or dispatched');

      await send();
      await releasePreparation();
      await waitFor('exact review', () => document.querySelector('pre[aria-label="Message to send"]'));
      (await waitFor('Cancel exact review', () => button('Cancel'))).click();
      await waitFor('restored question after review dismissal', () => !bubble() && composer.value === question);
      check(messages.every(message => message.text !== question) && dispatches === 0, 'Dismissed review persisted or dispatched');

      const early = await send();
      await releasePreparation();
      await waitFor('new exact review', () => document.querySelector('pre[aria-label="Message to send"]'));
      document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
      (await waitFor('Authorize and send', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      const begin = await waitFor('provider startup gate', () => beginProviderTurn);
      await waitFor('preparing through provider startup', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="preparing"]'));
      check(early.isConnected && count() === 1 && !document.querySelector('[data-slot="chat-turn-trace"][data-state="working"]'),
        'Provider startup appeared as active work or remounted the message');
      begin();
      await waitFor('working after actual provider event', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="working"]'));
      (await waitFor('synthetic result completion', () => finish))();
      await waitFor('saved turn', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="completed"]'));
      check(early.isConnected && count() === 1 && Number(dispatches) === 1 &&
        messages.filter(message => message.role === 'user' && message.text === question).length === 1,
        'Claim or publication replaced or duplicated the optimistic message');
      return;
    }
    if (lifecycleMode) {
      const composer = await waitFor('lifecycle composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      await waitFor('lifecycle context', () => button('Remove Forecast cell') && button('Conversation sources, 1 selected'));
      const mode = fixtureMode.has('investigate') ? 'Investigate' : fixtureMode.has('analyze') ? 'Analyze' : 'Ask';
      if (mode === 'Investigate') await waitFor('loaded investigation', () => document.querySelector('[data-slot="investigation-plan"]'));
      await chooseMode(mode);
      type(composer, '  Inspect @');
      await waitFor('lifecycle mention', () => document.querySelectorAll('[role="listbox"] [role="option"]').length === 2);
      composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
      await waitFor('selected lifecycle mention', () => document.querySelector('.chat-mention-mirror .chat-inline-mention'));
      const exactDisplay = composer.value;
      const originalUserCount = messages.filter(message => message.role === 'user').length;
      (await waitFor('lifecycle send', () => {
        const action = button(mode === 'Investigate' ? 'Review plan disclosure' : 'Send to Codex');
        return action && !action.disabled && action;
      })).click();
      const optimistic = await waitFor('immediate optimistic bubble', () => {
        const user = [...document.querySelectorAll<HTMLElement>('.chat-message[data-role="user"]')].at(-1);
        return user?.querySelector('.chat-message-body')?.textContent === exactDisplay && user;
      });
      check(optimistic.dataset.messageState === 'preparing' && !dispatches, 'Send did not display an unsaved message before authorization');
      await waitFor('lifecycle disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
      check(optimistic.isConnected && !dispatches, 'Disclosure preparation replaced or sent the pending message');
      document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
      (await waitFor('lifecycle authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      await waitFor('authorized message reconciliation', () => composer.value === '' && optimistic.dataset.messageState === 'pending');
      check(optimistic.isConnected && composer.value === '' && optimistic.dataset.messageState === 'pending' &&
        optimistic.querySelector('.chat-inline-mention')?.getAttribute('data-resource-id') === mentionIds[0],
        'Accepted submission did not clear the composer or preserve optimistic mention identity');
      await waitFor('preparing lifecycle state', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="preparing"]'));
      if (fixtureMode.has('preflight-failed')) {
        await waitFor('preclaim failure recovery', () => composer.value === exactDisplay &&
          document.body.textContent?.includes('Subscription admission failed before dispatch'));
        check(messages.filter(message => message.role === 'user').length === originalUserCount &&
          !!button('Remove Forecast cell') && !!document.querySelector('.chat-mention-mirror .chat-inline-mention'),
          'Preclaim failure lost draft, attachment, or mention identity');
        return;
      }
      await waitFor('working lifecycle state', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="working"]'));
      if (fixtureMode.has('trace')) {
        const live = await waitFor('received response checkpoint', () => document.querySelector('[data-trace-kind="response_received"]'));
        const trace = live.closest('[data-slot="chat-turn-trace"]')!;
        check(trace.querySelector('button[aria-expanded="true"]') && trace.querySelector('[data-trace-kind="context_pinned"]') &&
          trace.querySelector('[data-trace-kind="provider_started"]') && live.textContent?.includes('checking before saving') &&
          !trace.querySelector('[data-trace-kind="reasoning_summary"]') && !trace.textContent?.includes('Checking subscription'),
          'Live Trace omitted observed checkpoints or exposed unpublished text');
      }
      check(optimistic.isConnected && document.querySelectorAll('.chat-message[data-role="user"]').length === originalUserCount + 1 &&
        messages.filter(message => message.role === 'user').length === originalUserCount + 1,
        'Claim reconciliation remounted or duplicated the analyst bubble');
      check(datasetMentions(messages.at(-1)?.text ?? '')[0]?.id === mentionIds[0] && !!optimistic.querySelector('[data-slot="attachment"]') &&
        !button('Remove Forecast cell') && !!button('Conversation sources, 1 selected'),
        'Claim lost exact mention or attachment snapshot, or cleared persistent context');
      if (fixtureMode.has('cancel')) {
        (await waitFor('lifecycle Stop', () => !button('Stop reply')?.disabled && button('Stop reply'))).click();
        await waitFor('cancelling lifecycle state', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="cancelling"]'));
        check(!turns.some(turn => turn.status === 'cancelled'), 'Stop acknowledgement fabricated completion');
      }
      await waitFor('synthetic response completion', () => finish);
      finish?.();
      const expected = fixtureMode.has('cancel') ? 'cancelled' : fixtureMode.has('failed') ? 'outcome_unknown' : 'completed';
      await waitFor('terminal lifecycle state', () => document.querySelector(`[data-slot="chat-turn-trace"][data-state="${expected}"]`));
      check(optimistic.isConnected && document.querySelectorAll('.chat-message[data-role="user"]').length === originalUserCount + 1 &&
        composer.value === '' && dispatches === 1, 'Terminal reconciliation duplicated or lost a submitted message');
      if (fixtureMode.has('reduced-motion')) {
        const answer = document.querySelector<HTMLElement>('.chat-message[data-role="assistant"]');
        check(!!answer && getComputedStyle(answer).animationName === 'none', 'Reduced motion replayed a response entrance');
      }
      button('Open second')?.click();
      await waitFor('lifecycle conversation isolation', () => document.querySelector('#chat-title')?.textContent === other.title);
      check(!document.querySelector('.chat-message[data-role="user"]'), 'Saved message leaked into another conversation');
      button('Open first')?.click();
      await waitFor('reopened lifecycle history', () => document.querySelector(`[data-slot="chat-turn-trace"][data-state="${expected}"]`));
      check(document.querySelectorAll('.chat-message[data-role="user"]').length === originalUserCount + 1 &&
        !!document.querySelector('.chat-message[data-role="user"] .chat-inline-mention') && dispatches === 1,
        'Reopening lost saved mention history or resent the request');
      if (fixtureMode.has('trace')) {
        const trace = document.querySelector(`[data-slot="chat-turn-trace"][data-state="${expected}"]`)!;
        const trigger = trace.querySelector<HTMLButtonElement>('button')!;
        check(trigger.getAttribute('aria-expanded') === 'false', 'Saved Trace did not default to collapsed');
        trigger.click();
        await waitFor('reopened saved context checkpoint', () => trace.querySelector('[data-trace-kind="context_pinned"]'));
        check(trace.querySelector('[data-trace-kind="response_received"]'), 'Progressive checkpoint was lost on reopen');
        if (expected === 'completed') {
          if (mode === 'Analyze') check(trace.querySelector('[data-trace-kind="proposal_validated"]'), 'Proposal validation was lost');
          if (mode === 'Investigate') {
            check(trace.querySelector('[data-trace-kind="plan_draft_validated"]'), 'Draft validation was lost');
            (await waitFor('stored plan rationale', () => trace.querySelector<HTMLButtonElement>('[data-trace-kind="analytical_rationale"] button'))).click();
            await waitFor('exact stored plan rationale', () => trace.textContent?.includes('Review the selected source.'));
          }
          if (fixtureMode.has('no-summary')) check(!trace.querySelector('[data-trace-kind="reasoning_summary"]'), 'Missing provider summary was fabricated');
          else {
            (await waitFor('saved reasoning summary', () => trace.querySelector<HTMLButtonElement>('[data-trace-kind="reasoning_summary"] button'))).click();
            await waitFor('exact provider summary text', () => trace.textContent?.includes('Use the selected sales schema to plan a comparison.'));
          }
        } else {
          check(!trace.querySelector('[data-trace-kind="reasoning_summary"], [data-trace-kind$="_validated"]'), 'Unpublished response showed reasoning or successful validation');
          if (expected === 'outcome_unknown') check(trace.querySelector('[data-trace-kind="issue"]')?.textContent?.includes('before retrying'),
            'Actionable failure detail was lost after reopening');
        }
      }
      if (fixtureMode.has('regenerate')) {
        const originalAnswer = messages.find(message => message.role === 'assistant')!;
        const originalQuestion = messages.find(message => message.role === 'user')!;
        (await waitFor('lifecycle regenerate', () => button('Regenerate as a new turn'))).click();
        await waitFor('fresh lifecycle regeneration disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
        check(grant?.mode === (mode === 'Investigate' ? 'plan' : mode.toLowerCase()) &&
          grant.question === originalQuestion.text && button('Authorize and send')?.disabled && dispatches === 1,
          'Regeneration lost mode, exact mention identity, or fresh consent');
        document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
        (await waitFor('lifecycle regenerate authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
        await waitFor('lifecycle regenerated processing', () => dispatches === 2 &&
          document.querySelector('[data-slot="chat-turn-trace"][data-state="working"]'));
        finish?.();
        await waitFor('lifecycle regenerated answer', () => messages.filter(message => message.role === 'assistant').length === 2 &&
          !document.querySelector('[data-slot="chat-turn-trace"][data-state="working"]'));
        check(messages.some(message => message.id === originalAnswer.id && message.text === originalAnswer.text) &&
          document.querySelectorAll('.chat-message[data-role="user"]').length === originalUserCount + 2,
          'Regeneration replaced history or duplicated optimistic messages');
      }
      return;
    }
    if (fixtureMode.has('sidebar-lifecycle')) {
      const leftToggle = await waitFor('project sidebar toggle', () => button('Hide project sidebar'));
      const mark = document.querySelector('.titlebar-brand .brand-mark')!.getBoundingClientRect();
      check(leftToggle.getBoundingClientRect().right <= mark.left && !document.querySelector('.inspector') &&
        button('Show inspector')?.getAttribute('aria-pressed') === 'false', 'Boot layout misplaced the project control or opened the inspector');
      leftToggle.focus();
      leftToggle.click();
      await waitFor('project sidebar closes', () => !document.querySelector('.left-sidebar'));
      check(button('Show project sidebar') === leftToggle && document.activeElement === leftToggle, 'Closing navigation moved or unfocused its toggle');
      leftToggle.click();
      (await waitFor('sidebar lifecycle project', () => button('Open project'))).click();
      const search = await waitFor('conversation search ready', () => {
        const input = document.querySelector<HTMLInputElement>('input[aria-label="Search conversations"]');
        return input && !input.disabled && input;
      });
      const sidebar = search.closest('aside')!;
      check(!sidebar.textContent?.includes('Session Results') && !sidebar.textContent?.includes('Sources'), 'Data tools appeared in conversation navigation');
      type(search, 'unmatched conversation');
      await waitFor('conversation filter shows no results', () => sidebar.textContent?.includes('No matching chats'));
      search.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      await waitFor('clearing search restores the conversation', () => sidebar.textContent?.includes(summary.title));
      if (!document.querySelector('[data-slot="plan-tool"]')) {
        await openInspectorToolMenu();
        (await waitFor('sidebar lifecycle Plan menu', () => menuItem('Plan'))).click();
      }
      const composer = await waitFor('sidebar lifecycle composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      const draft = 'An unrelated draft must stay in the composer.';
      type(composer, draft);
      const priorUsers = messages.filter(message => message.role === 'user').length;
      (await waitFor('sidebar lifecycle suggestion', () => !button('Suggest operation')?.disabled && button('Suggest operation'))).click();
      const preview = await waitFor('sidebar action disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
      check(preview.textContent?.includes('Suggest a typed analytical operation') && !preview.textContent.includes(draft) &&
        composer.value === draft, 'Sidebar action consumed or impersonated the composer draft');
      document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
      (await waitFor('sidebar lifecycle authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      await waitFor('genuine sidebar activity', () => document.querySelector('[data-slot="chat-turn-trace"][data-origin="plan_tool"][data-state="working"]'));
      check(composer.value === draft && messages.filter(message => message.role === 'user').length === priorUsers &&
        document.querySelectorAll('.chat-message[data-role="user"]').length === priorUsers &&
        document.body.textContent?.includes('Operation suggestion requested'),
        'Sidebar request fabricated an analyst message or cleared the draft');
      finish?.();
      await waitFor('saved sidebar activity', () => document.querySelector('[data-slot="chat-turn-trace"][data-origin="plan_tool"][data-state="completed"]'));
      check(composer.value === draft && dispatches === 1 && messages.filter(message => message.role === 'user').length === priorUsers,
        'Completed sidebar action lost its origin or changed the draft');
      return;
    }
    if (fixtureMode.has('mentions')) {
      const composer = await waitFor('mention composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      composer.focus();
      type(composer, 'Compare @');
      await waitFor('same-name dataset suggestions', () => document.querySelectorAll('[role="listbox"] [role="option"]').length === 2);
      if (fixtureMode.has('mentions-menu')) return;
      check([...document.querySelectorAll<HTMLElement>('[role="option"]')].every((item, index) => item.textContent?.includes('Sales.csv') && item.textContent?.includes(mentionIds[index].slice(0, 8))),
        'Duplicate filenames were not disambiguated');
      composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await waitFor('mention dismissal', () => !document.querySelector('[role="listbox"]'));
      composer.click();
      check(!document.querySelector('.chat-mention-menu'), 'Dismissed suggestions reopened without editing');
      type(composer, '@');
      await waitFor('standalone mention trigger', () => document.querySelector('.chat-mention-menu'));
      type(composer, '');
      await waitFor('removed trigger closes suggestions', () => !document.querySelector('.chat-mention-menu'));
      type(composer, 'Compare @Sa');
      await waitFor('search resumed', () => document.querySelectorAll('[role="listbox"] [role="option"]').length === 2);
      composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
      await new Promise(resolve => setTimeout(resolve, 30));
      composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
      await waitFor('selected second dataset', () => document.querySelector(`.chat-mention-mirror [data-resource-id="${mentionIds[1]}"]`));
      check(composer.value === 'Compare @Sales.csv ', 'Keyboard selection did not insert an inline mention');
      type(composer, 'Compare @Sales.csv and @');
      await waitFor('second mention suggestions', () => document.querySelectorAll('[role="listbox"] [role="option"]').length === 2);
      composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
      await waitFor('two distinct mentions', () => document.querySelectorAll('.chat-mention-mirror .chat-inline-mention').length === 2);
      const refs = [...document.querySelectorAll<HTMLElement>('.chat-mention-mirror .chat-inline-mention')].map(item => item.dataset.resourceId);
      check(refs.join(',') === `${mentionIds[1]},${mentionIds[0]}` && persistentState(id).selected.length === 0,
        'Mention identity used a filename or changed persistent context');
      if (fixtureMode.has('caret')) return;
      const edited = reconcileMentionDraft(`@{dataset:${mentionIds[1]}|53616c65732e637376} and @{dataset:${mentionIds[0]}|53616c65732e637376}`,
        '@SalesX.csv and @Sales.csv');
      check(datasetMentions(edited).map(item => item.id).join(',') === mentionIds[0],
        'Editing a mention label retained the wrong resource identity');
      type(composer, 'Please compare @Sales.csv and @Sales.csv ');
      check(document.querySelectorAll('.chat-mention-mirror .chat-inline-mention').length === 2, 'Editing ordinary text lost mention identity');
      await chooseMode('Analyze'); await chooseMode('Ask');
      check(document.querySelectorAll('.chat-mention-mirror .chat-inline-mention').length === 2, 'Mode switch lost mentions');
      (await waitFor('switch conversation', () => button('Open second'))).click();
      await waitFor('isolated mention draft', () => document.querySelector('#chat-title')?.textContent === other.title);
      check(!document.querySelector('.chat-mention-mirror .chat-inline-mention'), 'Mention leaked to another conversation');
      button('Open first')?.click();
      await waitFor('restored mention draft', () => document.querySelectorAll('.chat-mention-mirror .chat-inline-mention').length === 2);
      (await waitFor('mention send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      if (fixtureMode.has('mentions-removed')) {
        await waitFor('removed source error', () => document.body.textContent?.includes('A mentioned dataset is missing'));
        check(dispatches === 0 && document.querySelectorAll('.chat-mention-mirror .chat-inline-mention').length === 2,
          'Missing mention dispatched or lost draft identity');
        return;
      }
      await waitFor('mention exact disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
      check(dispatches === 0 && button('Authorize and send')?.disabled &&
        lastMentionEvidenceIds.join(',') === refs.join(','),
        'New mentions bypassed exact disclosure');
      button('Cancel')?.click();
      await waitFor('mention draft recovery', () => !document.querySelector('pre[aria-label="Message to send"]'));
      check(document.querySelectorAll('.chat-mention-mirror .chat-inline-mention').length === 2, 'Cancellation lost mention identities');
      (await waitFor('resend mention', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      await waitFor('fresh mention disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
      document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
      (await waitFor('authorize mentioned turn', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      await waitFor('persisted mention turn', () => dispatches === 1 && document.querySelectorAll('.chat-message[data-role="user"] .chat-inline-mention').length === 2);
      check(datasetMentions(messages.find(item => item.role === 'user')?.text ?? '').map(item => item.id).join(',') === refs.join(','),
        'Saved message did not retain typed IDs');
      finish?.();
      return;
    }
    if (scopedMode) {
      if (fixtureMode.has('scope-chat')) {
        const controls = await waitFor('compact composer', () => document.querySelector<HTMLElement>('.chat-composer-controls'));
        check(controls.scrollWidth <= controls.clientWidth, 'Scope indicator overflowed the narrow composer');
      }
      if (fixtureMode.has('preauthorize')) {
        (await waitFor('authorization shield', () => button('Conversation authorization: Required'))).click();
        (await waitFor('request radio', () => scopeRadio('request'))).click();
        (await waitFor('conversation radio', () => scopeRadio('conversation'))).click();
        const approve = await waitFor('standing review', () => button('Authorize conversation'));
        const boxes = await waitFor('both scope attestations', () => {
          const controls = document.querySelectorAll<HTMLElement>(checkboxSelector);
          return controls.length === 2 && controls;
        });
        check(boxes.length === 2 && approve.disabled && dispatches === 0, 'Pre-authorization skipped consent');
        boxes[0].click();
        check(approve.disabled, 'The credit reload confirmation was skipped');
        boxes[1].click();
        (await waitFor('pre-authorize without sending', () => !approve.disabled && approve)).click();
        await waitFor('standing grant', () => button('Conversation authorization: Authorized · 20 left'));
        check(dispatches === 0, 'Pre-authorization dispatched inference');
        const composer = await waitFor('composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
        const measure = fixtureMode.has('timing');
        const samples: Array<{ domMs: number; twoFrameMs: number }> = [];
        const questions = measure ? Array.from({ length: 12 }, (_, i) => `Inspect revenue ${i + 1}.`)
          : ['Inspect revenue.', 'Compare revenue categories.'];
        for (const question of questions) {
          const next = scopedPreparations + 1;
          type(composer, question);
          const send = await waitFor('send with existing scope', () => !button('Send to Codex')?.disabled && button('Send to Codex'));
          if (measure) {
            const sample = new Promise<{ domMs: number; twoFrameMs: number }>((resolve, reject) => {
              const started = performance.now();
              const observer = new MutationObserver(() => {
                if (![...document.querySelectorAll('[data-role="user"]')].some(bubble => bubble.textContent?.includes(question))) return;
                observer.disconnect();
                clearTimeout(timeout);
                const domMs = performance.now() - started;
                requestAnimationFrame(() => requestAnimationFrame(() => resolve({ domMs, twoFrameMs: performance.now() - started })));
              });
              const timeout = window.setTimeout(() => { observer.disconnect(); reject(Error('Message did not reach the DOM')); }, 3000);
              observer.observe(document.body, { childList: true, subtree: true, characterData: true });
            });
            send.click();
            samples.push(await sample);
          } else send.click();
          await waitFor('direct dispatch', () => dispatches === next && !!finish);
          check(!scopeReviewShown() && !document.querySelector('pre[aria-label="Message to send"]'), 'Pre-authorization reopened consent');
          finish?.();
          await waitFor('claim settled', () => button(`Conversation authorization: Authorized · ${20 - next} left`) && !composer.readOnly);
        }
        if (measure) document.documentElement.dataset.sendTiming = JSON.stringify(samples);
        return;
      }
      if (fixtureMode.has('scope-chat') && !fixtureMode.has('scope-race') && !fixtureMode.has('scope-admission') && !fixtureMode.has('scope-expired')) {
        (await waitFor('required authorization trigger', () => button('Conversation authorization: Required'))).click();
        const popup = await waitFor('authorization summary', () => document.querySelector('.chat-scope-popover'));
        check(popup.textContent?.includes('ChatGPT subscription') && popup.querySelectorAll('[role="radio"]').length === 2,
          'Authorization did not identify the account route or offer both consent scopes');
        (await waitFor('full disclosure', () => button('Full disclosure'))).click();
        await waitFor('expanded disclosure', () => popup.textContent?.includes('Additional charges are still possible'));
        check(dispatches === 0, 'Opening the scope review invoked paid inference');
        button('Conversation authorization: Required')?.click();
        await waitFor('authorization summary closed', () => !document.querySelector('.chat-scope-popover'));
      }
      if (fixtureMode.has('scope-plan')) {
        (await waitFor('open project', () => button('Open project'))).click();
        if (!document.querySelector('[data-slot="plan-tool"]')) {
          await openInspectorToolMenu();
          (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
        }
        (await waitFor('suggest operation', () => button('Suggest operation'))).click();
      } else {
        const composer = await waitFor('composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
        type(composer, 'Inspect revenue.');
        (await waitFor('send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      }
      await waitFor('scoped consent', scopeReviewShown);
      await waitFor('scope preview', () => document.body.textContent?.includes('Scope · 20 requests'));
      check(dispatches === 0 && button('Authorize and send')?.disabled, 'Conversation sent before scoped consent');
      document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
      await new Promise(resolve => setTimeout(resolve, 50));
      check([...document.querySelectorAll<HTMLElement>(checkboxSelector)].every(box => box.getAttribute("aria-checked") === "true"), 'Scope checkboxes did not retain consent');
      (await waitFor('scope authorization', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      if (fixtureMode.has('scope-review-race')) {
        const finishReview = await waitFor('pending host authorization', () => finishScopeReview);
        await chooseMode('Analyze');
        await waitFor('invalidated review closes', () => !document.querySelector('.chat-scope-popover'));
        finishReview();
        await waitFor('completed scope remains visible', () => button('Conversation authorization: Authorized · 20 left'));
        check(scopedPreparations === 0 && dispatches === 0 &&
          document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')?.value === 'Inspect revenue.',
        'An invalidated review dispatched the previous draft or lost the draft');
        return;
      }
      if (fixtureMode.has('scope-expired')) {
        await waitFor('expired scope feedback', () => document.body.textContent?.includes('Authorization expired.'));
        check(dispatches === 0 && document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')?.value === 'Inspect revenue.',
          'Expired grant dispatched or lost the draft');
        return;
      }
      if (fixtureMode.has('scope-admission')) {
        await waitFor('admission feedback', () => document.body.textContent?.includes('Subscription allowance is low'));
        check(dispatches === 0 && document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')?.value === 'Inspect revenue.',
          'Admission failure dispatched or lost the draft');
        return;
      }
      await waitFor('scoped dispatch', () => dispatches === 1 && !!finish);
      check(scope?.remaining === 19, 'Scoped claim was not used');
      if (modelSelectionMode) {
        const select = async (selector: string, option: string) => {
          (await waitFor(selector, () => document.querySelector<HTMLButtonElement>(selector + ':not(:disabled):not([aria-disabled="true"])'))).click();
          const radio = await waitFor(option, () => [...document.querySelectorAll<HTMLElement>('[role="menuitemradio"]')]
            .find(item => item.textContent?.trim() === option));
          radio.click();
        };
        const firstRequest = dispatchedConfigurations[0];
        check(firstRequest?.model === 'synthetic-model' && firstRequest.effort === 'low', 'Default request selected the wrong configuration');
        await select('.chat-model-trigger', 'Synthetic alternate');
        await waitFor('alternate selection', () => button('Selected model: Synthetic alternate'));
        check(dispatches === 1 && scopeReviews === 1 && scopedPreparations === 1 &&
          firstRequest?.model === 'synthetic-model' && firstRequest.effort === 'low', 'Model selection changed an in-flight request or invoked authorization');
        finish?.();
        const composer = await waitFor('settled first turn', () => {
          const input = document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]');
          return input && !input.readOnly && input;
        });
        type(composer, 'Keep this draft across a configuration change.');
        await waitFor('incompatible effort blocks submission', () => button('Send to Codex')?.disabled &&
          document.body.textContent?.includes('Choose a reasoning effort supported by this model.'));
        await select('.chat-effort-trigger', 'High');
        await waitFor('high effort', () => button('Reasoning effort: High'));
        check(composer.value === 'Keep this draft across a configuration change.' &&
          dispatches === 1 && scopeReviews === 1 && scopedPreparations === 1, 'Effort selection sent the draft, opened authorization, or lost data');
        const preference = JSON.stringify(summary);
        check(!localStorage.getItem('dataforge:chat-codex-configuration') && !('configuration' in other), 'Selection leaked into defaults or a different conversation');
        check(preference.includes('synthetic-alternate') && preference.includes('high'), 'Selected model and effort were not persisted');
        (await waitFor('second send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        await waitFor('renewed scope', () => scopeReviews === 2 && scopeReviewShown());
        check(dispatches === 1 && scopeReview?.model === 'synthetic-alternate' && scopeReview.effort === 'high',
          'Incompatible grant was reused or new consent did not carry the exact configuration');
        document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
        (await waitFor('renewed consent', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
        await waitFor('second dispatch', () => dispatches === 2 && !!finish);
        check(dispatchedConfigurations[1]?.model === 'synthetic-alternate' && dispatchedConfigurations[1].effort === 'high',
          'Second request lost its exact configuration');
        finish?.();
        await waitFor('second request settled', () => !composer.readOnly);
        (await waitFor('provider settings', () => button('Open AI Providers'))).click();
        await waitFor('audit model in settings', () => document.querySelector('#codex-audit-model'));
        check(!document.querySelector('#codex-chat-model, #codex-chat-effort'), 'AI Providers must not duplicate the composer configuration');
        capabilityCatalog = 'removed';
        (await waitFor('refresh shared capabilities', () => button('Refresh status'))).click();
        await waitFor('removed model remains explicit in the composer', () => document.querySelector('.chat-model-trigger')?.textContent?.includes('Choose model'));
        check(JSON.stringify(summary).includes('synthetic-alternate'),
          'Refresh silently changed the saved model');
        (button('Close AI Providers settings') ?? button('Close'))?.click();
        await waitFor('provider settings closed', () => !document.querySelector('[role="dialog"]'));
        await select('.chat-model-trigger', 'Synthetic model');
        await select('.chat-effort-trigger', 'Max');
        await waitFor('composer effort updated', () => button('Reasoning effort: Max'));
        (await waitFor('provider settings again', () => button('Open AI Providers'))).click();
        capabilityCatalog = 'unavailable';
        (await waitFor('refresh missing catalog', () => button('Refresh status'))).click();
        await waitFor('subscription and unavailable catalog are separate', () => document.body.textContent?.includes('ChatGPT connected') &&
          document.querySelector('#codex-audit-model')?.matches(':disabled,[aria-disabled="true"]'));
        check(dispatches === 2 && JSON.stringify(summary).includes('"effort":"max"'),
          'Unavailable catalog changed the preference or sent a request');
        return;
      }
      finish?.();
      await waitFor('claim indicator', () => button('Conversation authorization: Authorized · 19 left'));
      if (fixtureMode.has('scope-plan')) return;
      if (fixtureMode.has('scope-change')) {
        persistentContext.set(id, [{ kind: 'dataset', id: 'dataset' }, { kind: 'notebook_cell', id: 'cell' }]);
        persistentRevision.set(id, 1);
        const composer = document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!;
        type(composer, 'Use both sources.');
        (await waitFor('scope change send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
        await waitFor('expanded scope consent', scopeReviewShown);
        check(dispatches === 1 && composer.value === 'Use both sources.', 'Expanded context dispatched or lost the draft');
        return;
      }
      const composer = document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!;
      type(composer, 'Compare categories.');
      (await waitFor('second send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      if (fixtureMode.has('scope-race')) {
        await waitFor('delayed scoped preparation', () => scopedPreparationPending);
        type(composer, 'Revised question using @');
        await waitFor('race draft mention suggestions', () => document.querySelectorAll('[role="listbox"] [role="option"]').length === 2);
        composer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
        await waitFor('race draft mention identity', () => document.querySelector('.chat-mention-mirror .chat-inline-mention'));
        const changedDraft = composer.value;
        await waitFor('changed draft blocks scoped dispatch', () => document.body.textContent?.includes('The conversation or draft changed'));
        check(dispatches === 1 && composer.value === changedDraft &&
          document.querySelector('.chat-mention-mirror .chat-inline-mention')?.getAttribute('data-resource-id') === mentionIds[0] &&
          !messages.some(message => message.role === 'user' && message.text === 'Compare categories.'),
          'Delayed preparation sent the stale message or destroyed the newer draft identity');
        return;
      }
      await waitFor('direct second dispatch', () => dispatches === 2 && !!finish);
      check(!scopeReviewShown(), 'Valid scope reopened consent');
      finish?.();
      await waitFor('second claim indicator', () => button('Conversation authorization: Authorized · 18 left'));
      await waitFor('second reply settled', () => !button('Conversation authorization: Authorized · 18 left')?.disabled
        && button('Conversation authorization: Authorized · 18 left'));
      (await waitFor('switch conversation', () => !button('Open second')?.disabled && button('Open second'))).click();
      await waitFor('second conversation isolation', () => document.querySelector('#chat-title')?.textContent === other.title);
      check(!button('Conversation authorization: Authorized · 18 left'), 'Scoped grant leaked to another conversation');
      (await waitFor('return conversation', () => !button('Open first')?.disabled && button('Open first'))).click();
      await waitFor('first conversation scope restored', () => button('Conversation authorization: Authorized · 18 left'));
      const restoredComposer = document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!;
      (await waitFor('exact option indicator', () => !button('Conversation authorization: Authorized · 18 left')?.disabled
        && button('Conversation authorization: Authorized · 18 left'))).click();
      const authorization = await waitFor('anchored authorization', () => document.querySelector('.chat-scope-popover'));
      check(authorization.textContent?.includes('18 of 20 requests left') &&
        !authorization.textContent?.includes('Reasoning effort'), 'Grant status or composer-owned settings are misplaced');
      (await waitFor('exact request radio', () => scopeRadio('request'))).click();
      (await waitFor('exact next option', () => button('Conversation authorization: This request only') ?? button('Conversation authorization: Authorized · 18 left'))).click();
      type(restoredComposer, 'Review the exact payload.');
      (await waitFor('exact next send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      await waitFor('exact next disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
      check(dispatches === 2 && button('Authorize and send')?.disabled, 'Exact-next option sent without approval');
      button('Cancel')?.click();
      await waitFor('exact disclosure closed', () => !document.querySelector('pre[aria-label="Message to send"]'));
      type(restoredComposer, '');
      (await waitFor('authorization indicator', () => !button('Conversation authorization: Authorized · 18 left')?.disabled && button('Conversation authorization: Authorized · 18 left'))).click();
      (await waitFor('revoke action', () => button('Revoke authorization'))).click();
      await waitFor('revoked status', () => button('Conversation authorization: Revoked'));
      type(restoredComposer, 'After revocation.');
      (await waitFor('third send', () => !button('Send to Codex')?.disabled && button('Send to Codex'))).click();
      await waitFor('renewal dialog', scopeReviewShown);
      check(dispatches === 2 && restoredComposer.value === 'After revocation.', 'Revocation sent or lost the draft');
      (await waitFor('request radio after revocation', () => scopeRadio('request'))).click();
      await waitFor('exact fallback', () => document.querySelector('pre[aria-label="Message to send"]'));
      check(dispatches === 2 && button('Authorize and send')?.disabled, 'Exact per-turn path bypassed consent');
      return;
    }
    if (planDisclosureMode) {
      (await waitFor('open project', () => button('Open project'))).click();
      await openInspectorToolMenu();
      (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
    }
    if (planStepMode && !synthesisMode && !fixtureMode.has('plan-tool'))
      (await waitFor('open project', () => button('Open project'))).click();
    if (synthesisMode) {
      const artifact = (key: string) => document.querySelector<HTMLElement>(`[data-slot="investigation-synthesis"][data-synthesis-id="${key}"]`);
      const jump = (key: string) => document.querySelector<HTMLButtonElement>(`[data-slot="plan-tool"] button[data-synthesis-id="${key}"]`);
      (await waitFor('open project', () => button('Open project'))).click();
      const earlier = await waitFor('historical synthesis', () => artifact('earlier-synthesis'));
      check(earlier.dataset.investigationId === historicalState.investigation_id && earlier.textContent?.includes('Earlier regional analysis') &&
        !button('Complete investigation'), 'Historical synthesis detached from its original owner or exposed completion');
      if (!document.querySelector('[data-slot="plan-tool"]')) {
        await openInspectorToolMenu();
        (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
      }
      await waitFor('active Plan actions', () => document.querySelector('[data-slot="plan-tool"]'));
      if (fixtureMode.has('exhausted')) {
        check(!button('Plan tool actions') && !button('Request synthesis'),
          'Exhausted plan exposed a synthesis request');
        return;
      }
      await choosePlanAction('Request synthesis');
      const disclosure = await waitFor('synthesis disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
      check(disclosure.textContent?.includes('Investigation synthesis') && disclosure.textContent.includes('revision-1') &&
        disclosure.textContent.includes('Regional totals') && !Number(dispatches) && button('Authorize and send')?.disabled,
        'Synthesis omitted selected evidence or bypassed consent');
      const boxes = document.querySelectorAll<HTMLElement>(checkboxSelector);
      check(boxes.length === 2 && [...boxes].every(box => !box.checked), 'Synthesis reused previous consent');
      boxes.forEach(box => box.click());
      (await waitFor('authorize synthesis', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
      await waitFor('one synthesis request', () => dispatches === 1 && finish);
      finish?.();
      const saved = await waitFor('new synthesis', () => artifact('new-synthesis'));
      check(saved.dataset.investigationId === planState.investigation_id &&
        saved.querySelector('li')?.textContent?.includes('A totaled 18') && saved.querySelectorAll('h3').length === 5 &&
        saved.querySelectorAll('[aria-label="Regional totals, Session result citation"]').length === 5 &&
        saved.textContent?.includes('Observed findings') &&
        saved.textContent.includes('AI interpretations') && saved.querySelector('[aria-label="Regional totals, Session result citation"]'),
        'Saved synthesis lost Markdown, evidence citation or investigation identity');
      check(planState.investigation_status === 'active' && proposals.length === 1 && dispatches === 1,
        'Publishing synthesis changed the investigation, created an operation or sent a follow-up');
      if (!document.querySelector('[data-slot="plan-tool"]')) {
        await openInspectorToolMenu();
        (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
      }
      (await waitFor('saved synthesis link', () => jump('new-synthesis'))).click();
      await waitFor('active synthesis focus', () => document.activeElement === saved);
      const select = document.querySelector<HTMLSelectElement>('[data-slot="plan-tool"] select[aria-label="Investigation"]')!;
      select.value = historicalState.investigation_id;
      select.dispatchEvent(new Event('change', { bubbles: true }));
      (await waitFor('historical synthesis link', () => jump('earlier-synthesis'))).click();
      await waitFor('historical synthesis focus', () => document.activeElement === earlier);
      check(!jump('new-synthesis'), 'Plan mixed synthesis links across investigations');
      select.value = planState.investigation_id;
      select.dispatchEvent(new Event('change', { bubbles: true }));
      (await waitFor('restored synthesis link', () => jump('new-synthesis'))).click();
      await waitFor('restored synthesis focus', () => document.activeElement === saved);
      if (fixtureMode.has('incomplete') || fixtureMode.has('insufficient')) {
        check(saved.textContent?.includes(fixtureMode.has('incomplete') ? 'Incomplete investigation' : 'Insufficient evidence') &&
          !button('Complete investigation'), 'Unresolved synthesis allowed completion or hid the reason');
        return;
      }
      (await waitFor('explicit completion', () => button('Complete investigation'))).click();
      const confirm = await waitFor('completion confirmation', () => button('Confirm completion'));
      check(planState.investigation_status === 'active', 'Completion preceded confirmation');
      confirm.click();
      await waitFor('analyst acceptance', () => artifact('new-synthesis')?.textContent?.includes('Accepted synthesis'));
      check(!button('Complete investigation') && dispatches === 1 && artifact('earlier-synthesis')?.textContent?.includes('Earlier regional analysis'),
        'Completion was repeatable, initiated another request or lost historical synthesis');
      (await waitFor('accepted synthesis link', () => jump('new-synthesis')?.textContent?.includes('accepted') && jump('new-synthesis'))).click();
      await waitFor('accepted synthesis focus', () => document.activeElement === artifact('new-synthesis'));
      return;
    }
    if (toolMode && planProgressMode) {
      (await waitFor('open project', () => button('Open project'))).click();
      await waitFor('saved progress recommendation', () => button('Accept recommendation'));
      if (!document.querySelector('[data-slot="plan-tool"]')) {
        await openInspectorToolMenu();
        (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
      }
      await waitFor('pending decision in Plan', () => document.querySelector('[data-slot="plan-tool"] [data-recommendation-id="recommendation-1"]')?.textContent?.includes('pending'));
      const recommendation = document.querySelector<HTMLElement>('[data-slot="plan-tool"] [data-recommendation-id="recommendation-1"]')!;
      [...recommendation.querySelectorAll<HTMLButtonElement>('button')].find(item => item.textContent?.includes('Review step'))!.click();
      await waitFor('recommendation step opened in Plan', () => document.querySelector('[data-slot="plan-tool"] [data-step-id="step-2"] .ui-accordion-trigger[aria-expanded="true"]'));
      [...recommendation.querySelectorAll<HTMLButtonElement>('button')].find(item => item.textContent?.includes('Accept recommendation'))!.click();
      await waitFor('accepted decision in Chat', () => document.querySelector('[data-slot="investigation-recommendation"]')?.textContent?.includes('accepted'));
      await waitFor('accepted decision in Plan', () => document.querySelector('[data-slot="plan-tool"] [data-recommendation-id="recommendation-1"]')?.textContent?.includes('accepted'));
      check(dispatches === 0 && planState.revisions.length === 1, 'Recommendation decision sent inference or changed the plan');
      await choosePlanAction('Evaluate progress');
      await waitFor('progress disclosure', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent?.includes('Evaluate the completed investigation steps'));
      check(button('Authorize and send')?.disabled && dispatches === 0, 'Plan progress bypassed fresh disclosure');
      return;
    }
    if (fixtureMode.has('plan-tool') && !planDisclosureMode) {
      const tab = (name: string) => [...document.querySelectorAll<HTMLButtonElement>('.notebook-tool-tabs button')].find(el => el.textContent === name);
      const panel = () => document.querySelector<HTMLElement>('[data-slot="plan-tool"]');
      const openTool = async (name: string) => {
        await openInspectorToolMenu();
        (await waitFor(name + ' menu', () => menuItem(name))).click();
        await waitFor(name + ' selected', () => tab(name)?.getAttribute('aria-selected') === 'true');
      };
      const close = () => button('Close active sidebar tab')!.click();
      const save = async () => {
        type(document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!, 'Local follow-up');
        button('Prompt actions')!.click();
        (await waitFor('save', () => [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(el => el.textContent?.trim() === 'Save locally'))).click();
      };
      const initial = planState;
      planState = { ...initial, revisions: [], steps_used: 0 };
      (await waitFor('open project', () => button('Open project'))).click();
      await waitFor('local objective', () => document.querySelector('[data-investigation-active="true"]'));
      check(!tab('Plan'), 'Objective alone opened Plan');
      (await waitFor('show inspector', () => button('Show inspector'))).click();
      (await waitFor('Plan picker', () => button('Plan'))).click();
      await waitFor('picker opened Plan', () => panel()?.textContent?.includes('Suggest plan'));
      close();
      await waitFor('closed last tab', () => button('Data Explorer'));
      button('Data Explorer')!.click();
      await openTool('Audit');
      button('Draft plan')!.click();
      for (const [index, step] of initial.revisions[0].steps.entries()) {
        if (index) button('Add step')!.click();
        type(await waitFor('step title', () => document.querySelector<HTMLInputElement>(`input[aria-label="Step ${index + 1} title"]`)),
          index === 0 ? `${step.title} using Item_Outlet_Sales` : step.title);
        type(document.querySelector<HTMLTextAreaElement>(`textarea[aria-label="Step ${index + 1} intended outcome"]`)!, step.intended_outcome);
      }
      (await waitFor('valid draft', () => !button('Save draft')?.disabled && button('Save draft'))).click();
      await waitFor('draft opened Plan', () => tab('Plan')?.getAttribute('aria-selected') === 'true' && panel()?.textContent?.includes('Inspect leaders'));
      const draftStep = panel()!.querySelectorAll<HTMLElement>('[data-step-id]')[1];
      draftStep.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
      check(document.activeElement?.getAttribute('data-revision-id') !== 'draft-1', 'Selecting a step navigated to Chat');
      check(!draftStep.querySelector('.plan-tool-result'), 'Draft step showed a result action');
      panel()!.querySelector<HTMLButtonElement>('[aria-label="Review proposed plan"] button:last-child')!.click();
      await waitFor('first plan auto-open', () => tab('Plan')?.getAttribute('aria-selected') === 'true' &&
        panel()?.querySelector('[role="progressbar"][aria-valuetext="1 of 2 completed"]'));
      await openTool('Plan');
      check(document.querySelectorAll('.notebook-tool-tabs button').length === 3, 'Duplicate tool tab');
      tab('Audit')!.click();
      await waitFor('switch to audit', () => tab('Audit')?.getAttribute('aria-selected') === 'true');
      tab('Plan')!.click();
      await waitFor('return to Plan', () => tab('Plan')?.getAttribute('aria-selected') === 'true');
      const handle = document.querySelector<HTMLElement>('[aria-label="Resize right sidebar"]')!;
      handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true }));
      await waitFor('minimum sidebar width', () => handle.getAttribute('aria-valuenow') === '250');
      check(panel()!.scrollWidth <= panel()!.clientWidth, 'Plan overflow at minimum width');
      handle.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await waitFor('restore sidebar width', () => handle.getAttribute('aria-valuenow') === '270');
      const groupStep = panel()!.querySelector<HTMLElement>('[data-step-id="step-1"]')!;
      groupStep.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
      await waitFor('group step expanded', () => groupStep.querySelector<HTMLButtonElement>('.ui-accordion-trigger[aria-expanded="true"]'));
      handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true }));
      await waitFor('narrow proposal sidebar', () => handle.getAttribute('aria-valuenow') === '250');
      check(panel()!.scrollWidth <= panel()!.clientWidth, 'Expanded proposal overflowed the narrow Plan');
      check(groupStep.querySelector('.plan-tool-step-title')?.textContent === 'Group revenue' &&
        !groupStep.textContent?.includes('Item_Outlet_Sales'), 'Collapsed step details exposed technical instructions in the title');
      groupStep.querySelector<HTMLButtonElement>('[data-slot="collapsible-trigger"]')!.click();
      await waitFor('full technical title in step details', () => groupStep.textContent?.includes('Group revenue using Item_Outlet_Sales'));
      check(panel()!.scrollWidth <= panel()!.clientWidth, 'Detailed instructions overflowed the narrow Plan');
      groupStep.querySelector<HTMLButtonElement>('[data-slot="collapsible-trigger"]')!.click();
      handle.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await waitFor('proposal sidebar restored', () => handle.getAttribute('aria-valuenow') === '270');
      check(!!groupStep.querySelector('[data-proposal-id="proposal-1"]'), `Group proposal missing from Plan: ${groupStep.outerHTML.slice(0, 1500)}`);
      check(!!groupStep.querySelector('[data-proposal-id="proposal-1"] button'), `Group result action missing: ${groupStep.querySelector('[data-proposal-id="proposal-1"]')?.outerHTML.slice(0, 2000)}`);
      groupStep.querySelector<HTMLButtonElement>('.plan-tool-result')!.click();
      await waitFor('result focus', () => document.activeElement?.matches('[data-proposal-id="proposal-1"]'));
      const nextStep = panel()!.querySelector<HTMLElement>('[data-step-id="step-2"]')!;
      nextStep.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
      await waitFor('unfinished step expanded', () => nextStep.querySelector('.ui-accordion-trigger[aria-expanded="true"]'));
      check(!nextStep.querySelector('.plan-tool-result') && !document.activeElement?.matches('[data-plan-step-id="step-2"]'),
        'Expanding an unfinished step showed a result or navigated to Chat');
      close();
      await waitFor('closed Plan', () => !tab('Plan'));
      planState = { ...planState, revisions: [{ ...initial.revisions[0], status: 'superseded' }, { ...initial.revisions[0], id: 'revision-2', version: 2 }] };
      await save();
      await waitFor('updated inline', () => document.querySelector('[data-investigation-active="true"]')?.textContent?.includes('2/16 revisions'));
      check(!tab('Plan'), 'Revision reopened manually closed Plan');
      await openTool('Plan');
      const choose = async (label: string, id: string) => {
        if (label === 'Plan revision') {
          panel()!.querySelector<HTMLButtonElement>('button[aria-label="Plan revision"]')!.click();
          (await waitFor('revision option', () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
            .find(item => item.textContent?.includes(id === 'revision-1' ? 'Revision 1' : 'Revision 2')))).click();
          return;
        }
        const select = panel()!.querySelector<HTMLSelectElement>('select[aria-label="' + label + '"]')!;
        select.value = id;
        select.dispatchEvent(new Event('change', { bubbles: true }));
      };
      await choose('Plan revision', 'revision-1');
      await waitFor('old revision', () => panel()?.querySelector('[data-step-id="step-2"][data-status="saved"]'));
      await choose('Investigation', historicalState.investigation_id);
      await waitFor('history', () => panel()?.textContent?.includes(historicalState.objective));
      check(!panel()?.querySelector('[aria-label="Plan tool actions"]') && !panel()?.querySelector('.plan-tool-primary'),
        'Historical investigation exposed a progression action');
      const historicalStep = panel()!.querySelector<HTMLElement>('[data-step-id="step-2"]')!;
      historicalStep.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
      await waitFor('historical step expanded', () => historicalStep.querySelector('.ui-accordion-trigger[aria-expanded="true"]'));
      (await waitFor('historical step details', () => historicalStep.querySelector<HTMLButtonElement>('[data-slot="collapsible-trigger"]'))).click();
      check(!historicalStep.querySelector('.plan-tool-result') && !document.activeElement?.matches('[data-plan-step-id="step-2"]'),
        'Historical step details offered a missing result or moved focus to Chat');
      check(dispatches === 0 && !panel()?.querySelector('.investigation-plan-decisions'), 'Tool exposed execution');
      handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true }));
      await waitFor('narrow historical sidebar', () => handle.getAttribute('aria-valuenow') === '250');
      check(panel()!.scrollWidth <= panel()!.clientWidth, 'Historical Plan overflow at minimum width');
      return;
    }
    if (planSwitchMode) {
      await waitFor('first conversation', () => document.querySelector('#chat-title')?.textContent === summary.title);
      button('Open second')?.click();
      await waitFor('second conversation', () => document.querySelector('#chat-title')?.textContent === other.title);
      await new Promise(resolve => setTimeout(resolve, 650));
      check(!document.querySelector('[data-slot="investigation-plan"]'), 'Late plan response leaked into another conversation');
      button('Open first')?.click();
      await waitFor('restored first conversation plan', () => document.querySelector('[data-slot="investigation-plan"][data-investigation-id="synthetic-investigation"]'));
      check(delayedPlanReads >= 2, 'Plan load race was not exercised');
      return;
    }
    if (planProgressMode) {
      await waitFor('saved progress recommendation', () => document.querySelector('[data-slot="investigation-recommendation"]'));
      check(document.body.textContent?.includes('The saved totals support inspecting category leaders') &&
        !!button('Accept recommendation') && !!button('Regional totals, Session result citation') && dispatches === 0,
        'Recommendation or its linked result citation was not rendered inertly');
      if (fixtureMode.has('inspect-initial')) return;
      button('Accept recommendation')?.click();
      await waitFor('accepted progress recommendation', () => planState.recommendations?.[0]?.status === 'accepted' &&
        document.querySelector('[data-slot="investigation-recommendation"]')?.textContent?.includes('accepted'));
      check(planState.revisions.length === 1 && dispatches === 0, 'Recommendation acceptance changed the plan or sent inference');
      if (!document.querySelector('[data-slot="plan-tool"]')) {
        const planTab = document.querySelector<HTMLButtonElement>('.notebook-tool-tabs button[aria-label="Plan"]');
        const planPicker = [...document.querySelectorAll<HTMLButtonElement>('.notebook-tool-picker button')].find(item => item.textContent?.trim() === 'Plan');
        if (planTab || planPicker) (planTab ?? planPicker)!.click();
        else {
          await openInspectorToolMenu();
          (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
        }
      }
      await choosePlanAction('Evaluate progress');
      await waitFor('progress disclosure', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent?.includes('Evaluate the completed investigation steps'));
      check(button('Authorize and send')?.disabled && dispatches === 0, 'Progress request bypassed exact disclosure consent');
      return;
    }
    if (planStepMode) {
      if (!document.querySelector('[data-slot="plan-tool"]')) {
        const planTab = document.querySelector<HTMLButtonElement>('.notebook-tool-tabs button[aria-label="Plan"]');
        const planPicker = [...document.querySelectorAll<HTMLButtonElement>('.notebook-tool-picker button')].find(item => item.textContent?.trim() === 'Plan');
        if (planTab || planPicker) (planTab ?? planPicker)!.click();
        else {
          await openInspectorToolMenu();
          (await waitFor('Plan tool menu', () => menuItem('Plan'))).click();
        }
      }
      await waitFor('eligible plan step', () => button('Suggest operation'));
      check(document.querySelector('[data-slot="plan-tool"] [data-step-id="step-2"] .ui-accordion-trigger')?.getAttribute('aria-expanded') === 'true',
        'The next eligible step was not revealed in Plan');
      check(dispatches === 0 && proposals.length === 1, 'Plan step sent inference automatically');
      if (fixtureMode.has('inspect-ready')) {
        const handle = document.querySelector<HTMLElement>('[aria-label="Resize right sidebar"]')!;
        handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true }));
        await waitFor('minimum Plan width', () => handle.getAttribute('aria-valuenow') === '250');
        const panel = document.querySelector<HTMLElement>('[data-slot="plan-tool"]')!;
        const track = panel.querySelector('[data-slot="progress-track"]')!.getBoundingClientRect();
        const indicator = panel.querySelector('[data-slot="progress-indicator"]')!.getBoundingClientRect();
        check(track.height <= 3 && Math.abs(indicator.width * 2 - track.width) < 2 && panel.scrollWidth <= panel.clientWidth,
          'Plan progress or layout does not fit the narrow task list');
        return;
      }
      const panel = () => document.querySelector<HTMLElement>('[data-slot="plan-tool"]');
      const step = (stepId: string) => panel()?.querySelector<HTMLElement>(`[data-step-id="${stepId}"]`);
      const inside = (owner: HTMLElement | null | undefined, label: string) => [...owner?.querySelectorAll<HTMLButtonElement>('button') ?? []]
        .find(item => (item.getAttribute('aria-label') ?? item.textContent?.trim()) === label);
      const act = (label: string) => inside(panel(), label);
      const expanded = (stepId: string) => step(stepId)?.querySelector('.ui-accordion-trigger')?.getAttribute('aria-expanded') === 'true';
      const disclose = () => document.querySelector('pre[aria-label="Message to send"]')?.textContent;
      const begin = async (requestCount: number) => {
        check(!button('Authorize and send') || button('Authorize and send')?.disabled, 'Disclosure skipped explicit consent');
        document.querySelectorAll<HTMLElement>(checkboxSelector).forEach(box => box.click());
        finish = undefined;
        (await waitFor('authorized send', () => !button('Authorize and send')?.disabled && button('Authorize and send'))).click();
        return waitFor('genuine provider turn', () => dispatches === requestCount && finish);
      };
      const notebook = () => document.querySelector('.app-shell')?.classList.contains('notebook-mode');
      if (continuousPlanMode) {
        const notebookTab = await waitFor('Notebook workspace tab', () => [...document.querySelectorAll<HTMLButtonElement>('button[role="tab"]')]
          .find(tab => tab.textContent?.trim() === 'Notebook'));
        notebookTab.click();
        await waitFor('Plan stays mounted in Notebook', () => notebook() && act('Suggest operation'));
      }
      act('Suggest operation')!.click();
      await waitFor('exact step disclosure', () => disclose()?.includes('Step ID: step-2'));
      if (continuousPlanMode) check(notebook(), 'A Plan request switched the workspace from Notebook to Chat');
      const resolveFirst = await begin(1);
      if (continuousPlanMode) {
        await waitFor('contextual request activity', () => step('step-2')?.textContent?.includes('Requesting operation'));
        check(!act('Suggest operation'), 'A pending model request still exposed Suggest operation');
      }
      resolveFirst();
      await waitFor('step proposal confirmation', () => proposals.length === 2 && document.body.textContent?.includes('Plan step: Inspect leaders'));
      check(proposals[1].run_status === null, 'Model proposal executed without approval');
      const action = (label: string) => inside(step('step-2'), label);
      await waitFor('sidebar approval', () => action('Approve operation'));
      check(!action('View Result') && !action('Run analysis') && !action('Suggest operation') && !step('step-2')?.textContent?.includes('Source revision'),
        'Pending approval offered Run, duplicate suggestions, or full technical details');
      action('Step details')!.click();
      await waitFor('exact operation parameters revealed', () => step('step-2')?.textContent?.includes('Source revision') &&
        step('step-2')?.textContent?.includes('After Group revenue'));
      action('Step details')!.click();
      if (fixtureMode.has('inspect-pending')) return;
      action('Approve operation')!.click();
      const run = await waitFor('sidebar Run action', () => action('Run analysis'));
      check(!proposals[1].run_status && !document.activeElement?.matches('[data-slot="chat-analytical-proposal"]'),
        'Approval ran analysis or navigated to the Chat proposal');
      if (continuousPlanMode) check(notebook(), 'Plan approval switched the workspace from Notebook to Chat');
      run.click();
      await waitFor('linked step execution', () => proposals[1].run_status === 'running' && !!document.querySelector('[data-plan-step-id="step-2"]'));
      await waitFor('sidebar execution progress', () => step('step-2')?.textContent?.includes('Running analysis'));
      if (fixtureMode.has('cancel-run') || fixtureMode.has('failed-run')) {
        const cancel = fixtureMode.has('cancel-run');
        if (cancel) {
          (await waitFor('step Stop', () => action('Stop analysis'))).click();
          await waitFor('pending step stop', () => step('step-2')?.textContent?.includes('Stopping analysis'));
        }
        const status = cancel ? 'cancelled' : 'failed';
        await waitFor(`step ${status}`, () => step('step-2')?.dataset.status === status &&
          step('step-2')?.querySelector('[role="alert"]')?.textContent?.includes(cancel ? 'operation was cancelled' : 'engine could not complete'));
        check(action('Suggest operation') && !action('Run analysis') && !action('View Result') && dispatches === 1,
          'An unsuccessful execution did not allow a new suggestion or offered invalid actions');
        return;
      }
      if (continuousPlanMode) {
        try {
          step('step-1')!.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
          await waitFor('manual expansion while running', () => expanded('step-1'));
          await new Promise(resolve => setTimeout(resolve, 150));
          check(expanded('step-1'), 'An execution update discarded the expanded step');
        } finally {
          finishContinuousStep?.();
        }
      }
      await waitFor('linked result', () => proposals[1].run_status === 'succeeded' && !!document.querySelector('[data-plan-step-id="step-2"] .chat-result-delivery'));
      if (continuousPlanMode) {
        await waitFor('next dependent step revealed', () => expanded('step-3') && inside(step('step-3'), 'Suggest operation'));
        check(dispatches === 1, 'Revealing a dependent step sent a model request');
        step('step-2')!.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
      }
      await waitFor('sidebar completed result', () => step('step-2')?.dataset.status === 'succeeded' && action('View Result'));
      check(!step('step-2')?.textContent?.includes('Summaries') && !step('step-2')?.textContent?.includes('Source revision'),
        'Plan kept the completed operation details expanded in the narrow sidebar');
      check(!action('Run analysis') && !action('Suggest operation'), 'Completed planned step remained runnable or suggestible');
      (await waitFor('select result for progress', () => action('Add result to context'))).click();
      await waitFor('result selected in shared context', () => step('step-2')?.querySelector('[aria-label="Added to context"]'));
      check(dispatches === 1, 'Selecting a result sent inference automatically');
      if (fixtureMode.has('inspect-popup') || fixtureMode.has('inspect-complete')) return;
      if (continuousPlanMode) {
        await choosePlanAction('Evaluate progress');
        await waitFor('objective-bound evaluation disclosure', () => disclose()?.includes(planState.objective) &&
          disclose()?.includes('Plan revision ID: revision-1') && disclose()?.includes('Category result 2'));
        (await begin(2))();
        const recommend = await waitFor('pending recommendation decision', () => act('Accept recommendation'));
        check(!act('Accept plan') || act('Accept plan')?.disabled, 'The revision could be approved before accepting its recommendation');
        recommend.click();
        (await waitFor('separate plan revision decision', () => !act('Accept plan')?.disabled && act('Accept plan'))).click();
        await waitFor('next revised step', () => planState.revisions.length === 2 && expanded('step-3') && step('step-3')?.textContent?.includes('Check revenue concentration'));
        check(Number(dispatches) === 2 && proposals.length === 2, 'Accepting a recommendation or revision dispatched work');
        step('step-2')!.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
        (await waitFor('preserved previous-revision result', () => action('View Result'))).click();
        await waitFor('exact saved result destination', () => document.activeElement?.matches(
          '[data-slot="chat-analytical-proposal"][data-proposal-id="proposal-2"][data-revision-id="revision-1"]'));
        step('step-3')!.querySelector<HTMLButtonElement>('.ui-accordion-trigger')!.click();
        (await waitFor('revised proposal request', () => inside(step('step-3'), 'Suggest operation'))).click();
        await waitFor('revised proposal disclosure', () => disclose()?.includes('Step ID: step-3') && disclose()?.includes('Plan revision ID: revision-2'));
        (await begin(3))();
        (await waitFor('revised proposal approval', () => inside(step('step-3'), 'Approve operation'))).click();
        (await waitFor('revised explicit Run', () => inside(step('step-3'), 'Run analysis'))).click();
        await waitFor('third step completed', () => step('step-3')?.dataset.status === 'succeeded' && inside(step('step-3'), 'View Result'));
        check(proposals[1].execution_id === 'execution-2' && !inside(step('step-3'), 'Suggest operation'), 'Revision changed the earlier result or offered duplicate work');
        (await waitFor('select synthesis evidence', () => inside(step('step-3'), 'Add result to context'))).click();
        await waitFor('third result selected', () => selectedContext(id).some(item => item.selection.id === 'execution-3'));
      }
      if (selectedContext(id).some(item => item.selection.kind !== 'analytical_result')) {
        await choosePlanAction('Keep only selected results');
        await waitFor('results-only context', () => selectedContext(id).every(item => item.selection.kind === 'analytical_result'));
      }
      await choosePlanAction('Request synthesis');
      await waitFor('synthesis disclosure', () => document.querySelector('pre[aria-label="Message to send"]')?.textContent?.includes('Investigation synthesis'));
      check(button('Authorize and send')?.disabled && Number(dispatches) === (continuousPlanMode ? 3 : 1), 'Sidebar synthesis sent inference without consent');
      if (continuousPlanMode) {
        check(!disclose()?.includes('Sales.csv') && disclose()?.includes('Category result 3') &&
          persistentContext.get(id)?.some(selection => selection.kind === 'dataset'),
          'Synthesis exposed or removed the saved dataset selection');
        (await begin(4))();
        const complete = await waitFor('separate sidebar completion', () => act('Complete investigation'));
        check(planState.investigation_status === 'active', 'Synthesis automatically completed the investigation');
        (await waitFor('explicit synthesis navigation', () => panel()?.querySelector<HTMLButtonElement>('[data-synthesis-id="new-synthesis"]'))).click();
        await waitFor('exact synthesis destination', () => document.activeElement?.matches('[data-slot="investigation-synthesis"][data-synthesis-id="new-synthesis"]'));
        complete.click();
        (await waitFor('explicit completion confirmation', () => button('Confirm completion'))).click();
        await waitFor('saved investigation completion', () => planState.syntheses?.[0]?.status === 'accepted' && !act('Complete investigation'));
        check(Number(dispatches) === 4 && !act('Suggest operation') && !act('Run analysis'), 'Completing a plan offered or sent more work');
      }
      return;
    }
    if (planCreateMode) {
      await waitFor('ordinary Chat composer', () => button('Message mode'));
      check(document.querySelector('#chat-title')?.textContent === summary.title, 'Wrong starting conversation');
      await chooseMode('Investigate');
      const composer = await waitFor('objective composer', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]'));
      const objective = '  Compare regional revenue\nusing the registered sources.  ';
      type(composer, objective);
      await chooseMode('Ask');
      await waitFor('Ask mode without draft loss', () => selectedMode() === 'Ask');
      check(composer.value === objective, 'Changing mode cleared the draft');
      await chooseMode('Investigate');
      await waitFor('restored Investigate mode', () => selectedMode() === 'Investigate');
      check(!!button('Start investigation') && !button('Send to Codex'), 'Investigate mode still exposed provider send');
      button('Start investigation')?.click();
      await waitFor('immediate local submission', () => composer.value === '' &&
        document.querySelector('.chat-message[data-role="user"] .chat-message-body')?.textContent === objective);
      check(document.querySelector('.chat-message[data-role="user"][data-message-state="pending"]'),
        'Local investigation submission did not expose pending state');
      if (fixtureMode.has('create-failed')) {
        await waitFor('failed objective draft recovery', () => composer.value === objective &&
          document.body.textContent?.includes('The investigation could not be saved'));
        check(!messages.length && !planCreated && !document.querySelector('.chat-message[data-role="user"]'),
          'Failed objective left a fabricated saved message');
        return;
      }
      await waitFor('inline plan in same conversation', () => document.querySelector('[data-slot="investigation-plan"]')?.textContent?.includes('Compare regional revenue'));
      check(planCreated && readsAfterPlanCreation === 1 && planState.revisions.length === 0 && dispatches === 0 &&
        !document.querySelector('pre[aria-label="Message to send"]'), 'Plan creation dispatched inference or accepted a plan');
      check(document.querySelector('#chat-title')?.textContent === summary.title &&
        document.querySelector('[data-slot="investigation-plan"]')?.getAttribute('data-investigation-id') === 'planned-investigation',
        'Plan creation switched or rebound the conversation');
      await waitFor('Investigate mode and draft action', () => selectedMode() === 'Investigate' && button('Draft plan'));
      check(composer.value === '', 'Objective remained in the new conversation composer');
      check(messages.length === 1 && messages[0].text === objective &&
        document.querySelectorAll('.chat-message[data-role="user"]').length === 1 &&
        document.querySelector('.chat-message[data-role="user"] .chat-message-body')?.textContent === objective,
        'Investigation objective did not persist exactly once as analyst text');
      check(!!document.querySelector('.chat-message[data-role="user"] [data-slot="attachment"]') && !button('Remove Forecast cell'),
        'Investigation creation did not transfer the one-turn attachment into saved history');
      button('Open second')?.click();
      await waitFor('local objective isolation', () => document.querySelector('#chat-title')?.textContent === other.title);
      check(!document.querySelector('.chat-message[data-role="user"]'), 'Local objective leaked to a second conversation');
      button('Open first')?.click();
      await waitFor('local objective reopened', () => document.querySelector('.chat-message[data-role="user"] .chat-message-body')?.textContent === objective);
      check(document.querySelectorAll('.chat-message[data-role="user"]').length === 1 && dispatches === 0,
        'Reopening duplicated the objective or sent inference');
      return;
    }
    if (planMode) {
      await waitFor('investigation plan', () => document.querySelector('[data-slot="investigation-plan"]'));
      check(selectedMode() === 'Ask', 'Plan existence changed the composer mode');
      if (planTimelineMode || planHistoryMode) {
        const transcript = document.querySelector('.chat-thread')!;
        const prior = transcript.querySelector('[data-slot="message-scroller-item"]:has(.chat-message[data-role="user"])');
        const plan = transcript.querySelector('[data-slot="investigation-plan"][data-investigation-id="synthetic-investigation"]');
        const reply = transcript.querySelector('[data-slot="message-scroller-item"]:has(.chat-message[data-role="assistant"])');
        check(prior && plan && reply && !!(prior.compareDocumentPosition(plan) & Node.DOCUMENT_POSITION_FOLLOWING) &&
          !!(plan.compareDocumentPosition(reply) & Node.DOCUMENT_POSITION_FOLLOWING),
          'Inline plan did not stay between the earlier message and originating turn');
        if (planHistoryMode) {
          const historical = await waitFor('historical plan', () => transcript.querySelector<HTMLElement>('[data-slot="investigation-plan"][data-investigation-id="historical-investigation"]'));
          check(historical.getAttribute('data-investigation-active') === 'false' &&
            !historical.querySelector('button[aria-label^="Plan actions"]')?.textContent?.includes('Cancel investigation') &&
            !historical.textContent?.includes('Suggest plan'), 'Historical plan exposed an active action');
          check(!historical.querySelector('button[aria-label="Suggest operation"]') &&
            !historical.querySelector('button[aria-label="Accept plan"]'), 'Historical plan exposed a decision');
          check(document.querySelector('[data-slot="chat-analytical-proposal"]')?.getAttribute('data-investigation-id') ===
            'historical-investigation', 'Historical proposal lost exact investigation identity');
          check(!button('Approve') && !button('Run analysis') &&
            document.querySelector('[data-slot="chat-analytical-proposal"]')?.textContent?.includes('Historical'),
            'Historical proposal remained actionable');
          historical.querySelector<HTMLButtonElement>('button[aria-label^="Plan actions"]')?.click();
          (await waitFor('retained draft action', () => menuItem('Draft 1 · rejected'))).click();
          await waitFor('retained draft selected', () => historical.textContent?.includes('Saved plan draft'));
          historical.querySelector<HTMLButtonElement>('[data-slot="trace-collapsible-trigger"]')?.click();
          await waitFor('retained draft content', () => historical.textContent?.includes('Retained draft step'));
          check(!historical.querySelector('button[aria-label="Accept plan"]') &&
            !historical.textContent?.includes('Review needed'), 'Retained draft exposed a decision');
        }
        return;
      }
      if (planDisclosureMode) {
        const composer = document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!;
        type(composer, 'A draft that should survive mode changes');
        await chooseMode('Investigate');
        await waitFor('Investigate selected', () => selectedMode() === 'Investigate');
        check(composer.value === 'A draft that should survive mode changes', 'Mode switch lost the draft');
        const planTab = document.querySelector<HTMLButtonElement>('.notebook-tool-tabs button[aria-label="Plan"]');
        const planPicker = [...document.querySelectorAll<HTMLButtonElement>('.notebook-tool-picker button')].find(item => item.textContent?.trim() === 'Plan');
        (planTab ?? planPicker)?.click();
        await choosePlanAction('Suggest plan');
        await waitFor('planned disclosure', () => document.querySelector('pre[aria-label="Message to send"]'));
        check(!button('Authorize and send') || button('Authorize and send')?.disabled,
          'Planned disclosure bypassed fresh consent');
        await chooseMode('Ask');
        await waitFor('stale disclosure closed', () => !document.querySelector('pre[aria-label="Message to send"]'));
        check(composer.value === 'A draft that should survive mode changes' && dispatches === 0,
          'Changing mode cleared the draft or sent a stale grant');
        return;
      }
      if (planErrorMode) {
        button('Plan actions')?.click();
        (await waitFor('revision action', () => menuItem('Revise plan'))).click();
        type((await waitFor('plan editor', () => document.querySelector<HTMLInputElement>('input[aria-label="Step 2 title"]'))), 'Inspect category leaders');
        button('Save draft')?.click();
        (await waitFor('plan draft', () => button('Reject'))).click();
        await waitFor('decision error', () => [...document.querySelectorAll('[role="alert"]')].some(item => item.textContent?.includes('Plan changed before this decision.')));
        type(document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!, 'Local follow-up');
        button('Prompt actions')?.click();
        (await waitFor('save locally', () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
          .find(item => item.textContent?.trim() === 'Save locally'))).click();
        await waitFor('reloaded plan without obsolete error', () =>
          document.body.textContent?.includes('Local follow-up') &&
          ![...document.querySelectorAll('[role="alert"]')].some(item => item.textContent?.includes('Plan changed before this decision.')));
        return;
      }
      check(document.body.textContent?.includes('Compare revenue by category') && document.body.textContent?.includes('1 of 2 done') &&
        document.body.textContent?.includes('After Group revenue'), 'Objective, progress, or dependency missing');
      check(!!button('View result') && !!document.querySelector('[data-plan-step-id="step-1"]'), 'Completed step did not link to the existing result');
      if (fixtureMode.has('inspect-initial')) return;
      button('View result')?.click();
      button('Plan actions')?.click();
      (await waitFor('revise plan action', () => menuItem('Revise plan'))).click();
      const title = await waitFor('step editor', () => document.querySelector<HTMLInputElement>('input[aria-label="Step 2 title"]'));
      if (fixtureMode.has('inspect-editor')) return;
      type(title, 'Inspect category leaders');
      button('Save draft')?.click();
      await waitFor('proposed plan', () => document.body.textContent?.includes('Proposed plan'));
      check(planState.revisions.length === 1 && dispatches === 0, 'Draft save changed the accepted plan or sent inference');
      button('Reject')?.click();
      await waitFor('rejected draft', () => planState.drafts.at(-1)?.status === 'rejected');
      check(planState.revisions.length === 1, 'Rejected draft changed accepted history');
      (await waitFor('refreshed plan after rejection', () => !button('Reject') && button('Plan actions'))).click();
      (await waitFor('revise again', () => menuItem('Revise plan'))).click();
      type((await waitFor('second editor', () => document.querySelector<HTMLInputElement>('input[aria-label="Step 2 title"]'))), 'Inspect category leaders');
      button('Save draft')?.click();
      await waitFor('second proposed plan', () => planState.drafts.at(-1)?.status === 'proposed' && button('Accept plan'));
      button('Accept plan')?.click();
      await waitFor('accepted revision', () => planState.revisions.length === 2 && document.body.textContent?.includes('Inspect category leaders'));
      check(dispatches === 0 && proposals[0].run_status === 'succeeded', 'Plan acceptance initiated inference or changed historical execution');
      (await waitFor('refreshed accepted plan', () => document.querySelector('[data-slot="investigation-plan"]')?.textContent?.includes('2/16 revisions') && button('Plan actions'))).click();
      (await waitFor('historical plan', () => [...document.querySelectorAll<HTMLElement>('[data-slot="menu-item"]')].find(item => item.textContent?.includes('Revision 1')))).click();
      await waitFor('historical title', () => document.body.textContent?.includes('Plan revision 1'));
      button('Plan actions')?.click();
      (await waitFor('objective action', () => menuItem('Edit objective'))).click();
      type((await waitFor('objective editor', () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Investigation objective"]'))), 'Compare net revenue by category');
      button('Save objective')?.click();
      await waitFor('stale objective', () => document.body.textContent?.includes('Objective changed. Review a new plan revision'));
      button('Plan actions')?.click();
      (await waitFor('cancel action', () => menuItem('Cancel investigation'))).click();
      (await waitFor('cancel confirmation', () => !button('Cancel investigation')?.disabled && button('Cancel investigation'))).click();
      await waitFor('archived plan', () => planState.investigation_status === 'archived' && document.body.textContent?.includes('Archived'));
      check(planState.revisions.length === 2 && dispatches === 0, 'Cancellation lost history or sent inference');
      return;
    }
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
        document.querySelector('.chat-scope-popover')?.textContent?.includes('The saved answer and results remain.'),
        'Regenerate bypassed exact disclosure or altered the original answer');
      const boxes = [...document.querySelectorAll<HTMLElement>(checkboxSelector)];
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
      const approve = await waitFor('combined approval', () => button('Approve & run'));
      check(!button('Approve') && !button('Run analysis'), 'Ordinary proposal exposed standalone approval or execution');
      approve.click();
      approve.click();
      await waitFor('running tool', () => document.querySelector('[data-slot="chat-proposal-tool"] [data-status="running"]'));
      check(combinedProposalCalls === 1 && ordinaryClaims === 1, 'Repeated activation did not produce exactly one combined claim');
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
    if (fixtureMode.has('proposal-recover-approval')) {
      (await waitFor('combined approval', () => button('Approve & run'))).click();
      const retry = await waitFor('explicit Run after committed approval', () => button('Run analysis'));
      check(combinedProposalCalls === 1 && ordinaryClaims === 0 && !button('Approve & run'), 'Committed approval was lost or automatically claimed');
      retry.click();
      await waitFor('recovered execution result', () => button('Result details'));
      check(combinedProposalCalls === 1 && Number(ordinaryClaims) === 1, 'Recovery did not claim the existing approval exactly once');
      return;
    }
    if (fixtureMode.has('proposal-stale')) {
      (await waitFor('combined approval', () => button('Approve & run'))).click();
      await waitFor('source invalidation', () => document.body.textContent?.includes('Invalidated'));
      check(combinedProposalCalls === 1 && ordinaryClaims === 0 && !button('Approve & run') && !button('Run analysis'), 'Stale proposal remained runnable');
      return;
    }
    if (fixtureMode.has('proposal-reopen')) {
      await waitFor('recovered interruption', () => document.body.textContent?.includes('Analytical operation interrupted'));
      check(!button('Approve & run') && !button('Run analysis') && !button('Stop analysis'), 'Recovered proposal exposed an execution action');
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
      check(button('Approve & run') && !button('Approve') && !button('Run analysis'), 'Proposal confirmation must have one primary action');
      (await waitFor('reject action', () => button('Reject'))).click();
      await waitFor('persisted rejection', () => card.textContent?.includes('Rejected'));
      check(!button('Approve & run') && !button('Reject') && ordinaryClaims === 0, 'Rejected proposal still has actions');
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
      check(getComputedStyle(document.querySelector('.chat-header')!).borderBottomWidth === '0px', 'Chat kept its static divider');
      await waitFor('long conversation rendered', () => document.querySelectorAll('.chat-message[data-role="user"],.chat-message[data-role="assistant"]').length === 90);
      check(document.querySelectorAll('[data-slot="chat-turn-trace"]').length === 45, 'Historical turns duplicated or omitted activity traces');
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
      const latest = await waitFor('jump to latest', () => document.querySelector<HTMLElement>('[data-slot="message-scroller-button"]'));
      const center = (node: Element) => {
        const rect = node.getBoundingClientRect();
        return [rect.left + rect.width / 2, rect.top + rect.height / 2];
      };
      check(Math.abs(center(latest)[0] - center(viewport)[0]) < 1 &&
        Math.abs(center(latest.querySelector('span')!)[1] - center(latest)[1]) < 1, 'Latest or its label is off center');
      if (CSS.supports('animation-timeline', 'scroll()')) {
        await waitFor('fade clears at the top', () => parseFloat(getComputedStyle(viewport).getPropertyValue('--scroll-fade-t')) === 0);
        viewport.scrollTop = 32;
        await waitFor('fade appears while scrolled', () => parseFloat(getComputedStyle(viewport).getPropertyValue('--scroll-fade-t')) > 0);
      }
      (document.querySelector<HTMLElement>('[data-slot="message-scroller-button"]'))?.click();
      await new Promise(resolve => requestAnimationFrame(resolve));
      viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -200, bubbles: true }));
      viewport.scrollTop = 0;
      viewport.dispatchEvent(new Event('scroll'));
      await new Promise(resolve => setTimeout(resolve, 350));
      check(viewport.scrollTop < 30, 'Cancelled smooth follow snapped back to the latest message');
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
    check(await waitFor('selected model', () => document.querySelector('.chat-composer-model[aria-label="Selected model: Synthetic model"]')),
      'Composer did not display the selected Codex model');
    check(selectedMode() === 'Ask',
      'Ask is not the default mode');
    const inputGroup = form.querySelector('[data-slot="input-group"]');
    const submit = button('Send to Codex');
    check(inputGroup && submit, 'Missing Prompt Input controls');
    check(composer.placeholder === 'Ask about your data… @ to mention sources', 'Prompt placeholder changed');
    check(submit.getBoundingClientRect().width === 28 && submit.getBoundingClientRect().height === 28 &&
      parseFloat(getComputedStyle(submit).borderTopLeftRadius) >= 14, 'Send should use the compact circular control');
    check(getComputedStyle(composer).fontSize === getComputedStyle(document.querySelector('.chat-mention-mirror')!).fontSize,
      'Prompt text no longer matches the caret mirror');
    check(inputGroup.getBoundingClientRect().width > 500, 'Prompt did not reach the shared conversation width');
    const unfocusedGroupColor = getComputedStyle(inputGroup).backgroundColor;
    const unfocusedTextColor = getComputedStyle(composer).backgroundColor;
    const unfocusedBorderColor = getComputedStyle(inputGroup).borderTopColor;
    composer.focus();
    check(document.activeElement === composer, 'Prompt did not receive focus');
    check(getComputedStyle(composer).outlineStyle === 'none', 'Focused textarea showed an outline');
    const focusedGroup = getComputedStyle(inputGroup);
    check(focusedGroup.backgroundColor === unfocusedGroupColor && getComputedStyle(composer).backgroundColor === unfocusedTextColor,
      'Prompt background changed on focus');
    await waitFor('composer focus border', () => getComputedStyle(inputGroup).borderTopColor !== unfocusedBorderColor);
    check(focusedGroup.boxShadow === 'none', 'Focused prompt introduced a ring');
    const promptActions = button('Prompt actions');
    check(promptActions, 'Missing prompt action button');
    const defaultButtonBorder = getComputedStyle(promptActions).borderTopColor;
    promptActions.focus();
    check(getComputedStyle(promptActions).borderTopColor === defaultButtonBorder,
      'Focused prompt action changed its border');
    composer.focus();
    const firstPromptRect = firstPrompt.getBoundingClientRect();
    const frameRect = frame.getBoundingClientRect();
    const formRect = form.getBoundingClientRect();
    check(Math.abs((firstPromptRect.top + formRect.bottom) - (frameRect.top + frameRect.bottom)) <= 4,
      'First prompt and composer were not centered together');
    if (fixtureMode.has('empty')) {
      await chooseMode('Analyze');
      await waitFor('analyze without dataset', () => selectedMode() === 'Analyze');
      check(button('Send to Codex')?.disabled && document.body.textContent?.includes('Attach or mention a dataset'),
        'Analyze mode sent without approved dataset context');
      await chooseMode('Ask');
      return;
    }
    if (fixtureMode.has('persistent-race')) return verifyPersistentRace();
    if (fixtureMode.has('persistent-context')) return verifyPersistent(composer);
    if (fixtureMode.has('attachments')) return verifyAttachments(composer);
    if (fixtureMode.has('analyze') || bigmartMode) {
      await chooseMode('Analyze');
      await waitFor('analyze mode', () => selectedMode() === 'Analyze');
      check(composer.placeholder === 'Ask about your data… @ to mention sources', 'Analyze changed the shared composer hint');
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
      check(!button('Authorize and send') || button('Authorize and send')?.disabled, 'Blocked provider exposed authorization');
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
    const boxes = [...document.querySelectorAll<HTMLElement>(checkboxSelector)];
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
      check(!button('Approve') && !button('Approve & run'), 'Invalid proposal became approvable');
      return;
    }
    if (fixtureMode.has('bigmart')) {
      const sent = await waitFor('pinned BigMart attachment', () => document.querySelector<HTMLElement>('.chat-message[data-role="user"] [data-slot="attachment"]'));
      check(sent.textContent?.includes('BigMart_Sales.csv'), 'Submitted BigMart snapshot is missing');
      await waitFor('cleared draft context', () => !button('Remove BigMart_Sales.csv'));
      check(composer.value === '', 'Accepted Analyze submission did not clear the draft');
      finish?.();
      const approve = await waitFor('generated BigMart proposal', () => button('Approve & run'));
      check(!!document.querySelector('[data-slot="chat-analytical-proposal"][data-arrival="proposal"]'), 'New proposal did not enter');
      check(document.body.textContent?.includes('Item_Type') && document.body.textContent?.includes('Item_Outlet_Sales'),
        'The typed proposal does not show BigMart grouping and revenue fields');
      approve.click();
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
    if (!fixtureMode.has('preflight')) await waitFor('provider turn started', () => document.querySelector('[data-slot="chat-turn-trace"][data-state="working"]'));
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
      const trace = await waitFor('worked duration', () => document.querySelector<HTMLElement>('[data-slot="chat-turn-trace"][data-state="completed"]'));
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
    document.documentElement.dataset.failure = error instanceof Error ? error.stack ?? String(error) : String(error);
    document.title = `FAIL · ${String(error)}`;
  });
}
