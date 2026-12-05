import { ClipboardCheck, FileCheck2, Link2, ShieldCheck, Sparkles, Timer, type LucideIcon } from 'lucide-react';
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from './components/ui/trace';
import type { AdvisoryProgress } from './notebookAudit';

const stages: { phase: AdvisoryProgress; active: string; done: string; icon: LucideIcon }[] = [
  { phase: 'preflight', active: 'Checking subscription', done: 'Checked account and subscription', icon: ShieldCheck },
  { phase: 'claimed', active: 'Starting Codex review', done: 'Started Codex review', icon: Timer },
  { phase: 'connected', active: 'Connected to Codex', done: 'Connected to Codex', icon: Link2 },
  { phase: 'reviewing', active: 'Reviewing approved context', done: 'Reviewed approved context', icon: Sparkles },
  { phase: 'response_received', active: 'Waiting for Codex to finish', done: 'Received the response', icon: FileCheck2 },
  { phase: 'finishing', active: 'Validating evidence', done: 'Validated findings and evidence', icon: ClipboardCheck },
];

function workLabel(durationMs: number | undefined) {
  if (durationMs == null) return 'Review completed';
  if (durationMs < 1000) return 'Worked for <1s';
  const seconds = Math.floor(durationMs / 1000);
  const minutes = Math.floor(seconds / 60);
  const remainder = seconds % 60;
  if (!minutes) return `Worked for ${seconds}s`;
  return remainder ? `Worked for ${minutes}m ${remainder}s` : `Worked for ${minutes}m`;
}

function StageLine({ stage, running = false }: { stage: typeof stages[number]; running?: boolean }) {
  return <TraceLine status={running ? 'running' : undefined} role={running ? 'status' : undefined}>
    <TraceIcon><stage.icon/></TraceIcon>
    <TraceTitle>{running ? stage.active : stage.done}</TraceTitle>
  </TraceLine>;
}

export function NotebookAdvisoryTrace({ phase, completed = false, durationMs, compact = false }: {
  phase?: AdvisoryProgress; completed?: boolean; durationMs?: number; compact?: boolean;
}) {
  if (completed) {
    const summary = <TraceLine><TraceTitle>{workLabel(durationMs)}</TraceTitle></TraceLine>;
    return <Trace>{compact ? summary : <TraceCollapsible>
      <TraceCollapsibleTrigger>{summary}</TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        <Trace>{stages.map(stage => <StageLine key={stage.phase} stage={stage}/>)}</Trace>
      </TraceCollapsibleContent>
    </TraceCollapsible>}</Trace>;
  }

  const current = stages.findIndex(stage => stage.phase === phase);
  if (current === -1) return <Trace><TraceLine status="running" role="status">
    <TraceIcon><Sparkles/></TraceIcon><TraceTitle>Review in progress</TraceTitle>
  </TraceLine></Trace>;

  return <Trace>{stages.slice(compact ? current : 0, current + 1).map(stage =>
    <StageLine key={stage.phase} stage={stage} running={stage.phase === phase}/>)}</Trace>;
}
