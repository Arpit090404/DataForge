import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Info } from 'lucide-react';
import { ChatResultView, type ResultColumnRoles, type ResultPreview } from './ChatResultDelivery';
import { validateChart, type AnalyticalChartSpec } from './analyticalCharts';
import { conversationError } from './conversations';
import { Button } from './components/ui/button';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';

export type NativeResult = {
  id: string;
  turn_id: string;
  title?: string;
  execution_id: string;
  dataset_id: string;
  dataset_name: string;
  named_result_id?: string | null;
  source_fingerprint: string;
  preview: ResultPreview;
  column_roles?: ResultColumnRoles;
  chart: AnalyticalChartSpec | null;
};

function validateNativeChart(preview: ResultPreview, config: AnalyticalChartSpec) {
  if (preview.preview_truncated) return 'Run a narrower query before charting this truncated preview.';
  if (preview.has_more && config.kind === 'donut') return 'Donut charts require the complete result.';
  return validateChart(preview, config, 80);
}

function combineNativeResults(results: NativeResult[]): NativeResult[] {
  const executions = new Map<string, NativeResult>();
  // The host lists artifacts in turn order. Keep the first card's position and title,
  // and use the latest chart's saved rows, provenance, and artifact ID together.
  for (const result of results) {
    const first = executions.get(result.execution_id);
    if (!first) executions.set(result.execution_id, result);
    else if (result.chart) executions.set(result.execution_id, {
      ...result, turn_id: first.turn_id, title: first.title ?? first.dataset_name,
    });
  }
  return [...executions.values()];
}

export function useNativeResults(projectId: string | undefined, id: string | undefined,
  updatedAt: string | undefined, token: string | undefined, resultsRevision: number | undefined) {
  const [state, setState] = useState<{ projectId: string; id: string; results: NativeResult[]; error?: string }>();
  useEffect(() => {
    if (!projectId || !id) return;
    let current = true;
    void invoke<NativeResult[]>('list_native_conversation_results_v1', { projectId, id })
      .then(results => {
        if (current) setState({ projectId, id, results: combineNativeResults(results) });
      }, cause => {
        if (current) setState(previous => ({ projectId, id,
          results: previous?.projectId === projectId && previous.id === id ? previous.results : [],
          error: conversationError(cause) }));
      });
    return () => { current = false; };
  }, [projectId, id, updatedAt, token, resultsRevision]);
  return state?.projectId === projectId && state?.id === id ? state : undefined;
}

export function NativeChatResult({ result, projectId, id }: { result: NativeResult; projectId: string; id: string }) {
  const chartId = result.chart ? result.id : null;
  const [selection, setSelection] = useState<{ chartId: string | null; view: 'table' | 'chart' }>();
  const [edited, setEdited] = useState<{ chartId: string; chart: AnalyticalChartSpec | null }>();
  const [saving, setSaving] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [exact, setExact] = useState(false);
  const [issue, setIssue] = useState<{ chartId: string; message: string }>();
  const chart = edited?.chartId === chartId ? edited.chart : result.chart;
  const view = selection?.chartId === chartId ? selection.view : chart ? 'chart' : 'table';
  const error = issue?.chartId === chartId ? issue.message : undefined;
  const partial = result.preview.has_more || result.preview.preview_truncated;

  async function saveChart(config: AnalyticalChartSpec) {
    if (saving || !chartId) return;
    const problem = validateNativeChart(result.preview, config);
    if (problem) { setIssue({ chartId, message: problem }); return; }
    setSaving(true);
    setIssue(undefined);
    try {
      const saved = await invoke<NativeResult>('save_native_conversation_chart_v1', {
        projectId, id, resultId: chartId, config,
      });
      setEdited({ chartId, chart: saved.chart });
    } catch (cause) { setIssue({ chartId, message: conversationError(cause) }); }
    finally { setSaving(false); }
  }

  return <section className="chat-result-delivery" aria-label="Native analytical result">
    <div className="chat-result-heading">
      <span>{result.title || result.dataset_name}</span>
      <span className="text-muted-foreground">{result.preview.rows.length} shown</span>
      {partial && <span className="chat-result-partial">Partial preview</span>}
    </div>
    <ChatResultView preview={result.preview} view={view} chartConfig={chart} chartReady={!result.preview.preview_truncated} chartBusy={saving}
      tablePresentation={{ roles: result.column_roles, exact }}
      validate={validateNativeChart} onTable={() => setSelection({ chartId, view: 'table' })}
      onChart={() => setSelection({ chartId, view: 'chart' })} onSave={next => void saveChart(next)}/>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {result.preview.has_more && <p className="chat-result-notice">The query returned a partial result.</p>}
    {result.preview.preview_truncated && <p className="chat-result-notice">The saved preview omits rows, columns, or long cell values.</p>}
    <div className="chat-result-actions">
      <Popover open={detailsOpen} onOpenChange={setDetailsOpen}><PopoverTrigger render={<Button variant="ghost" size="small" className="chat-result-details-action" aria-label="Result details"/>}>
        <Info aria-hidden="true"/> Result details
      </PopoverTrigger><PopoverContent><div className="chat-result-details"><PopoverTitle>Result details</PopoverTitle>
        <dl><div><dt>{result.named_result_id ? 'Session Result' : 'Dataset'}</dt><dd>{result.dataset_name}</dd></div>
          {result.named_result_id && <div><dt>Dataset ID</dt><dd>{result.dataset_id}</dd></div>}
          <div><dt>Source revision</dt><dd>{result.source_fingerprint}</dd></div>
          <div><dt>Execution ID</dt><dd>{result.execution_id}</dd></div></dl>
        <Button variant="secondary" size="small" className="mt-[var(--space-2)]" onClick={() => {
          setExact(!exact);
          setSelection({ chartId, view: 'table' });
          setDetailsOpen(false);
        }}>{exact ? 'Show formatted values' : 'Show exact values'}</Button>
      </div></PopoverContent></Popover>
    </div>
  </section>;
}
