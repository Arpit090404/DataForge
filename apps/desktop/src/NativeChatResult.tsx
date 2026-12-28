import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Info } from 'lucide-react';
import { ChatResultView, type ResultPreview } from './ChatResultDelivery';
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
  chart: AnalyticalChartSpec | null;
};

function validateNativeChart(preview: ResultPreview, config: AnalyticalChartSpec) {
  if (preview.preview_truncated) return 'Run a narrower query before charting this truncated preview.';
  if (preview.has_more && config.kind === 'donut') return 'Donut charts require the complete result.';
  return validateChart(preview, config);
}

export function useNativeResults(projectId: string | undefined, id: string | undefined,
  updatedAt: string | undefined, token: string | undefined, resultsRevision: number | undefined) {
  const [state, setState] = useState<{ projectId: string; id: string; results: NativeResult[]; error?: string }>();
  useEffect(() => {
    if (!projectId || !id) return;
    let current = true;
    void invoke<NativeResult[]>('list_native_conversation_results_v1', { projectId, id })
      .then(results => {
        if (current) setState({ projectId, id, results });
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
  const [view, setView] = useState<'table' | 'chart'>(result.chart ? 'chart' : 'table');
  const [edited, setEdited] = useState<AnalyticalChartSpec | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const chart = edited ?? result.chart;
  const partial = result.preview.has_more || result.preview.preview_truncated;

  async function saveChart(config: AnalyticalChartSpec) {
    if (saving) return;
    const problem = validateNativeChart(result.preview, config);
    if (problem) { setError(problem); return; }
    setSaving(true);
    setError('');
    try {
      const saved = await invoke<NativeResult>('save_native_conversation_chart_v1', {
        projectId, id, resultId: result.id, config,
      });
      setEdited(saved.chart);
    } catch (cause) { setError(conversationError(cause)); }
    finally { setSaving(false); }
  }

  return <section className="chat-result-delivery" aria-label="Native analytical result">
    <div className="chat-result-heading">
      <span>{result.title || result.dataset_name}</span>
      <span className="text-muted-foreground">{result.preview.rows.length} shown</span>
      {partial && <span className="chat-result-partial">Partial preview</span>}
    </div>
    <ChatResultView preview={result.preview} view={view} chartConfig={chart} chartReady={!result.preview.preview_truncated} chartBusy={saving}
      validate={validateNativeChart} onTable={() => setView('table')} onChart={() => setView('chart')} onSave={next => void saveChart(next)}/>
    {error && <p className="inline-error" role="alert">{error}</p>}
    {result.preview.has_more && <p className="chat-result-notice">The query returned a partial result.</p>}
    {result.preview.preview_truncated && <p className="chat-result-notice">The saved preview omits rows, columns, or long cell values.</p>}
    <div className="chat-result-actions">
      <Popover><PopoverTrigger render={<Button variant="ghost" size="small" className="chat-result-details-action" aria-label="Result details"/>}>
        <Info aria-hidden="true"/> Result details
      </PopoverTrigger><PopoverContent><div className="chat-result-details"><PopoverTitle>Result details</PopoverTitle>
        <dl><div><dt>{result.named_result_id ? 'Session Result' : 'Dataset'}</dt><dd>{result.dataset_name}</dd></div>
          {result.named_result_id && <div><dt>Dataset ID</dt><dd>{result.dataset_id}</dd></div>}
          <div><dt>Source revision</dt><dd>{result.source_fingerprint}</dd></div>
          <div><dt>Execution ID</dt><dd>{result.execution_id}</dd></div></dl>
      </div></PopoverContent></Popover>
    </div>
  </section>;
}
