import { useEffect, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChartNoAxesColumn, ChevronDown } from 'lucide-react';
import { Button } from './components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';

type Block = { id: string; kind: 'markdown' | 'code' | 'result' | 'chart' };
type Scope = { projectId: string; notebookId: string; python: string; generation: string };
type KernelStatus = 'idle' | 'running' | 'stopped' | 'unavailable' | 'restarting' | 'other environment';
type Variable = {
  name: string;
  type_name: string;
  scalar: string | null;
  length: number | null;
  dimensions: number[] | null;
};
type VariableReply = { generation: string | null; variables: Variable[]; truncated: boolean };

function SummarySection({ heading, children }: { heading: string; children: ReactNode }) {
  return <Collapsible className="notebook-summary-section" defaultOpen>
    <CollapsibleTrigger render={<Button variant="ghost" size="small" className="notebook-summary-disclosure"/>}>
      {heading}<ChevronDown aria-hidden="true"/>
    </CollapsibleTrigger>
    <CollapsibleContent className="notebook-summary-section-body">{children}</CollapsibleContent>
  </Collapsible>;
}

function Facts({ entries }: { entries: [string, string | number][] }) {
  return <dl className="notebook-summary-facts">{entries.map(([label, value]) =>
    <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>;
}

const unavailable: VariableReply = { generation: null, variables: [], truncated: false };

function variableDetail(variable: Variable) {
  if (variable.scalar !== null) return variable.scalar;
  if (variable.dimensions !== null) return variable.dimensions.length ? variable.dimensions.join(' × ') : '0 dimensions';
  if (variable.length !== null) return variable.length.toLocaleString() + (variable.length === 1 ? ' item' : ' items');
}

function Variables({ enabled, scope, status, executionRevision }: { enabled: boolean; scope: Scope | null; status: KernelStatus; executionRevision: number }) {
  const [snapshot, setSnapshot] = useState<{ scope: Scope; revision: number; reply: VariableReply }>();
  useEffect(() => {
    if (!enabled) return;
    if (!scope) {
      setSnapshot(undefined);
      return;
    }
    let current = true;
    void invoke<VariableReply>('notebook_python_variables_v1', scope).then(
      reply => reply.generation === scope.generation ? reply : unavailable,
      () => unavailable,
    ).then(reply => {
      if (current) setSnapshot({ scope, revision: executionRevision, reply });
    });
    return () => { current = false; };
  }, [enabled, scope, executionRevision]);

  const visible = snapshot?.scope === scope && snapshot?.revision === executionRevision ? snapshot.reply : null;
  if (!scope) return <p role="status">{status === 'running' || status === 'restarting' ? 'Variables refresh when Python is idle.'
    : status === 'stopped' ? 'Run a Python cell to see its variables.'
      : status === 'idle' ? 'Waiting for Python metadata…' : 'Variables are unavailable for this kernel.'}</p>;
  if (!visible) return <p role="status">Loading variables…</p>;
  if (visible.generation === null) return <p role="status">Variables are temporarily unavailable. Reopen Summary to try again.</p>;
  if (!visible.variables.length) return <p role="status">{visible.truncated ? 'No variables in the inspected portion of the namespace.' : 'No variables in this kernel.'}</p>;

  return <>
    <ul className="notebook-summary-variables" aria-label="Python variables">
      {visible.variables.map(variable => {
        const detail = variableDetail(variable);
        return <li key={variable.name}>
          <div><code><bdi>{variable.name}</bdi></code><span><bdi>{variable.type_name}</bdi></span></div>
          {detail !== undefined && <code className="notebook-summary-value"><bdi>{detail}</bdi></code>}
        </li>;
      })}
    </ul>
    {visible.truncated && <p>Only part of the namespace is shown.</p>}
  </>;
}

export function NotebookSummary({ blocks, outputCellCount, scope, kernelStatus, pythonVersion, executionRevision }: {
  blocks: Block[];
  outputCellCount: number;
  scope: Scope | null;
  kernelStatus: KernelStatus;
  pythonVersion: string | null;
  executionRevision: number;
}) {
  const [{ open, epoch }, setVisibility] = useState({ open: false, epoch: 0 });
  const counts = { markdown: 0, code: 0, result: 0, chart: 0 };
  for (const block of blocks) counts[block.kind]++;
  return <Popover open={open} onOpenChange={next => setVisibility(current => ({
    open: next, epoch: current.epoch + Number(next && !current.open),
  }))}>
    <PopoverTrigger render={<Button variant="ghost" size="small"/>}>
      <ChartNoAxesColumn aria-hidden="true"/> Summary
    </PopoverTrigger>
    <PopoverContent className="notebook-summary-popover" align="start">
      <PopoverTitle className="notebook-summary-title">Notebook summary</PopoverTitle>
      <SummarySection heading="Notebook statistics">
        <Facts entries={[[ 'Cells', blocks.length ], [ 'Code', counts.code ], [ 'Text', counts.markdown ]]}/>
      </SummarySection>
      <SummarySection heading="Python kernel">
        <Facts entries={[[ 'Status', kernelStatus[0].toUpperCase() + kernelStatus.slice(1) ],
          ...(pythonVersion ? [['Version', pythonVersion] as [string, string]] : [])]}/>
      </SummarySection>
      <SummarySection heading="Results">
        <Facts entries={[[ 'Result cells', counts.result ], [ 'Chart cells', counts.chart ], [ 'Code cells with output', outputCellCount ]]}/>
      </SummarySection>
      <SummarySection heading="Variables">
        <Variables key={epoch} enabled={open} scope={scope} executionRevision={executionRevision} status={kernelStatus}/>
      </SummarySection>
    </PopoverContent>
  </Popover>;
}

