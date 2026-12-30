import { useEffect, useState } from 'react';
import { CircleCheck, ClipboardCheck, Database, FileText, MessageSquare } from 'lucide-react';
import { mergeCheckpoint, type Operation } from './conversations';
import type { ConversationTurn, Conversations, TraceActivity } from './conversations';
import { Spinner } from './components/ui/spinner';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';

export type SavedRationale = { label: 'Plan rationale' | 'Recommendation rationale'; text: string };

type ActiveTurn = NonNullable<Conversations['reply']>;

function TraceNote({ label, text, kind }: { label: string; text: string; kind: string }) {
  return <TraceCollapsible data-trace-kind={kind}>
    <TraceCollapsibleTrigger><TraceLine><TraceIcon><FileText/></TraceIcon><TraceTitle>{label}</TraceTitle></TraceLine></TraceCollapsibleTrigger>
    <TraceCollapsibleContent className="chat-trace-note">{text}</TraceCollapsibleContent>
  </TraceCollapsible>;
}

function OperationLine({ op, active }: { op: Operation; active: boolean }) {
  const pending = op.status === 'running' || op.status === 'waiting';
  const status = pending && !active ? 'interrupted' : op.status;
  const label = status === 'waiting' ? 'Awaiting permission' : status[0].toUpperCase() + status.slice(1);
  const duration = op.durationMs;
  const Icon = op.kind === 'analytics' ? Database : op.kind === 'permission' ? ClipboardCheck : FileText;
  const line = <TraceLine status={pending && active ? 'running' : ['failed', 'denied'].includes(status) ? 'error' : undefined}>
    <TraceIcon>{pending && active ? <Spinner/> : <Icon/>}</TraceIcon>
    <TraceTitle className="whitespace-normal wrap-anywhere">{op.title}</TraceTitle>
    <TraceDescription>{label}{duration != null && ` / ${duration < 1000 ? duration + ' ms' : (duration / 1000).toFixed(1) + ' s'}`}</TraceDescription>
  </TraceLine>;
  if (!op.detail) return <div data-trace-kind="operation" data-operation-status={status}>{line}</div>;
  return <TraceCollapsible data-trace-kind="operation" data-operation-status={status}>
    <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger>
    <TraceCollapsibleContent className="chat-trace-note wrap-anywhere">{op.detail}</TraceCollapsibleContent>
  </TraceCollapsible>;
}

function ActivityLine({ item, processing }: { item: Exclude<TraceActivity, { kind: 'reasoning_summary' }>; processing: boolean }) {
  let title: string;
  let icon = ClipboardCheck;
  switch (item.kind) {
    case 'operation': return <OperationLine op={item.operation} active={processing}/>;
    case 'activity_limited': title = 'Some earlier activity details were omitted'; break;
    case 'context_pinned':
      if (!item.records) return null;
      title = `Context pinned · ${item.records} ${item.records === 1 ? 'record' : 'records'}`;
      icon = Database;
      break;
    case 'provider_started':
      title = 'Codex started the turn';
      icon = MessageSquare;
      break;
    case 'response_received':
      title = processing ? 'Response received · checking before saving' : 'Response received';
      icon = MessageSquare;
      break;
    case 'proposal_validated':
      title = `${item.count} operation ${item.count === 1 ? 'proposal' : 'proposals'} validated`;
      break;
    case 'plan_draft_validated': title = 'Plan draft validated'; break;
    case 'recommendation_validated': title = 'Recommendation validated'; break;
    case 'synthesis_validated': title = 'Synthesis validated'; break;
    case 'issue': title = item.message; break;
    default: return null;
  }
  const Icon = icon;
  return <TraceLine data-trace-kind={item.kind} status={item.kind === 'issue' ? 'error' : undefined}>
    {item.kind !== 'issue' && <TraceIcon><Icon/></TraceIcon>}
    <TraceTitle className="whitespace-normal wrap-anywhere">{title}</TraceTitle>
  </TraceLine>;
}

export function TurnActivityTrace({ turn, reply, rationales, verifiedCitations = 0, showSavedIssue = false }: {
  turn?: ConversationTurn; reply?: ActiveTurn | null; rationales?: SavedRationale[]; verifiedCitations?: number;
  showSavedIssue?: boolean;
}) {
  const [clock, setClock] = useState(Date.now);
  const active = !!reply;
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [active]);
  const start = reply?.startedAt ?? Date.parse(turn?.created_at ?? '');
  const end = reply ? clock : Date.parse(turn?.updated_at ?? '');
  const elapsed = Number.isFinite(start) && Number.isFinite(end) ? `${Math.max(0, Math.floor((end - start) / 1000))}s` : '';
  const status = turn?.status;
  const working = !!reply?.trace.some(item => item.kind === 'provider_started');
  const title = reply?.stopping ? 'Stopping' : reply?.approval ? 'Awaiting permission' : active ? working ? 'Working' : 'Preparing'
    : status === 'completed' ? `Worked for ${elapsed}` : status === 'cancelled' ? `Stopped after ${elapsed}`
    : status === 'failed' ? `Failed after ${elapsed}` : status === 'outcome_unknown' ? `Outcome unknown after ${elapsed}`
    : status === 'interrupted' ? `Interrupted after ${elapsed}` : 'Preparing';
  const failed = status === 'failed' || status === 'outcome_unknown' || status === 'interrupted';
  const origin = reply?.origin ?? turn?.request_origin;
  const purpose = reply?.purpose ?? turn?.purpose;
  const action = origin === 'plan_tool' ? purpose === 'plan' ? 'Plan suggestion requested'
    : purpose === 'step_proposal' ? 'Operation suggestion requested' : purpose === 'progress' ? 'Progress evaluation requested'
    : purpose === 'synthesis' ? 'Synthesis requested' : 'Investigation request' : null;
  const savedActivity = turn?.trace ?? [];
  const native = !!reply?.native || savedActivity.some(item => item.kind === 'native_turn' || item.kind === 'operation');
  const activity = (reply?.trace.reduce<TraceActivity[]>(mergeCheckpoint, savedActivity) ?? savedActivity)
    .filter(item => !native || ['operation', 'issue', 'activity_limited'].includes(item.kind));
  const visibleIssues = showSavedIssue && failed && !active;
  const published = !active && status === 'completed';
  const summaries = published && !native ? savedActivity.flatMap(item => item.kind === 'reasoning_summary' ? [item.text] : []) : [];
  const headline = action ? `${action} · ${title}` : title;

  return <Trace className="chat-turn-trace" data-slot="chat-turn-trace" data-origin={origin}
    data-state={reply?.stopping ? 'cancelling' : active ? working ? 'working' : 'preparing' : status}>
    {native && !activity.some(item => item.kind !== 'issue' || !visibleIssues)
      ? <TraceLine status={failed ? 'error' : active ? 'running' : undefined}>
          {active && <TraceIcon><Spinner aria-hidden="true" className="motion-reduce:animate-none"/></TraceIcon>}
          <TraceTitle>{headline}</TraceTitle>{active && <TraceDescription>{elapsed}</TraceDescription>}
        </TraceLine>
      : <TraceCollapsible key={active ? 'active' : status} defaultOpen={active}>
      <TraceCollapsibleTrigger aria-label={headline}>
        <TraceLine status={failed ? 'error' : active ? 'running' : undefined}>
          {published && <TraceIcon><CircleCheck/></TraceIcon>}
          {active && <TraceIcon><Spinner aria-hidden="true" className="motion-reduce:animate-none"/></TraceIcon>}
          <TraceTitle>{headline}</TraceTitle>{active && <TraceDescription>{elapsed}</TraceDescription>}
        </TraceLine>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        <Trace aria-live={active ? 'polite' : undefined}>
          {activity.map((item, index) => item.kind !== 'reasoning_summary' && (!visibleIssues || item.kind !== 'issue') &&
            <ActivityLine key={item.kind === 'operation' ? item.operation.itemId : `${item.kind}-${index}`} item={item} processing={active}/>) }
          {active && !native && !activity.some(item => item.kind === 'provider_started') &&
            <TraceLine><TraceTitle>{reply?.stage === 'provider_starting' ? 'Starting Codex…'
              : reply?.stage === 'subscription_check' ? 'Checking subscription…' : 'Preparing request…'}</TraceTitle></TraceLine>}
          {reply?.stopping && <TraceLine><TraceTitle>Stop requested</TraceTitle></TraceLine>}
          {published && verifiedCitations > 0 && <TraceLine data-trace-kind="evidence_links">
            <TraceIcon><ClipboardCheck/></TraceIcon><TraceTitle>{verifiedCitations} evidence {verifiedCitations === 1 ? 'link' : 'links'} matched the disclosure</TraceTitle>
          </TraceLine>}
          {summaries.length > 0 && <TraceNote kind="reasoning_summary" label="Codex reasoning summary" text={summaries.join('\n\n')}/>}
          {published && rationales?.map(item => <TraceNote key={item.label} kind="analytical_rationale" label={item.label} text={item.text}/>)}
          {published && !native && <TraceLine><TraceTitle>Codex reply received and saved</TraceTitle></TraceLine>}
          {!native && !active && !published && !activity.some(item => item.kind === 'issue') &&
            <TraceLine status={failed ? 'error' : undefined}><TraceTitle>{title}</TraceTitle></TraceLine>}
        </Trace>
      </TraceCollapsibleContent>
    </TraceCollapsible>}
    {visibleIssues && savedActivity.map((item, index) => item.kind === 'issue' &&
      <ActivityLine key={index} item={item} processing={false}/>)}
  </Trace>;
}
