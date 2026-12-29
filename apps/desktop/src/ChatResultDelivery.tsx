import { useEffect, useId, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Ellipsis, ExternalLink, Info, NotebookPen, Settings2 } from 'lucide-react';
import type { AnalyticalProposal } from './ChatProposal';
import { conversationError } from './conversations';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from './components/ui/table';
import { Input } from './components/ui/input';
import { ChoiceSelect } from './components/ui/select';
import { Tabs, TabsContent, TabsList, TabsTrigger } from './components/ui/tabs';
import { AnalyticalChart } from './AnalyticalChart';
import { chartKinds, isNumeric, isVisualizationSeries, recommendChart, validateChart, type AnalyticalChartSpec } from './analyticalCharts';

export type ResultPreview = {
  schema_version: 1;
  columns: { name: string; data_type: string }[];
  rows: (string | null)[][];
  has_more: boolean;
  preview_truncated: boolean;
  presentation?: 'inline' | 'supporting';
};
export type ResultColumnRoles = Record<string, 'dimension' | 'count' | 'aggregate'>;
type ResultTablePresentation = { roles?: ResultColumnRoles; exact: boolean };
type ResultPage = { columns: ResultPreview['columns']; rows: ResultPreview['rows']; has_more: boolean };
type Evidence = { result_id: string | null; notebooks: { notebook_id: string; block_id: string }[] };

const groupedInteger = new Intl.NumberFormat(undefined, { maximumFractionDigits: 0 });
const aggregateDecimal = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });
const compactDecimal = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 2 });
const schemaDecimal = new Intl.NumberFormat(undefined, { maximumSignificantDigits: 6 });

function resultColumnLabel(name: string) {
  if (!/^[a-z][a-z0-9]*(?:_[a-z][a-z0-9]*)+$/i.test(name)) return name;
  const words = name.split('_').join(' ');
  return words[0].toUpperCase() + words.slice(1);
}

function displayResultValue(value: string, role: ResultColumnRoles[string] | undefined) {
  if (role === 'dimension') return value;
  if (/^[+-]?\d+$/.test(value)) {
    const integer = BigInt(value);
    if (role === 'aggregate' && Math.abs(Number(integer)) >= 1_000_000) return compactDecimal.format(integer);
    return groupedInteger.format(integer);
  }
  if (!/^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(value)) return value;
  const number = Number(value);
  if (!Number.isFinite(number) || (number === 0 && /[1-9]/.test(value.split(/e/i)[0]))) return value;
  if (role !== 'aggregate' || Math.abs(number) < 0.01) return schemaDecimal.format(number);
  return (Math.abs(number) >= 1_000_000 ? compactDecimal : aggregateDecimal).format(number);
}

function ResultTable({ columns, rows, presentation }: Pick<ResultPreview, 'columns' | 'rows'> & {
  presentation?: ResultTablePresentation;
}) {
  const formattedColumns = columns.map(column => ({ ...column,
    numeric: !!presentation && isVisualizationSeries({ ...column, id: column.name }),
    label: presentation && !presentation.exact ? resultColumnLabel(column.name) : column.name,
    role: presentation?.roles?.[column.name],
  }));
  return <div className="chat-result-table-scroll" role="region" aria-label="Analytical result table" tabIndex={0}>
    <Table className={presentation ? 'chat-native-result-table' : undefined}><TableHeader><TableRow>{formattedColumns.map((column, index) =>
      <TableHead key={`${column.name}-${index}`} scope="col" title={column.name} data-numeric={column.numeric || undefined}>
      <span>{column.label}</span><small>{column.data_type}</small>
    </TableHead>)}</TableRow></TableHeader><TableBody>{rows.map((row, index) => <TableRow key={index}>
      {row.map((value, index) => {
        const column = formattedColumns[index];
        const display = value != null && column?.numeric && !presentation?.exact ? displayResultValue(value, column.role) : value;
        return <TableCell key={index} title={value ?? 'Null'} data-numeric={column?.numeric || undefined}>
          {display ?? <span className="text-muted-foreground">null</span>}
        </TableCell>;
      })}
    </TableRow>)}</TableBody></Table>
    {!rows.length && <p className="chat-result-empty">No rows in this result.</p>}
  </div>;
}

export function ChatResultDelivery({ proposal, projectId, arrival, onDiscuss, onPublished, onNotebook, onOpenSessionResult,
  onPreviewLoaded }: {
  proposal: AnalyticalProposal; projectId: string; arrival?: boolean;
  onDiscuss: (proposal: AnalyticalProposal) => void;
  onPublished: (id: string) => void;
  onNotebook: (notebookId: string, blockId: string) => void;
  onOpenSessionResult: (id: string) => void;
  onPreviewLoaded: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [page, setPage] = useState(0);
  const [full, setFull] = useState<ResultPage | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [resultId, setResultId] = useState(proposal.result_id);
  const [view, setView] = useState<'table' | 'chart'>('table');
  const [chartConfig, setChartConfig] = useState<AnalyticalChartSpec | null>(null);
  const [chartReady, setChartReady] = useState(false);
  const [chartBusy, setChartBusy] = useState(false);
  const [chartError, setChartError] = useState('');
  const preview = proposal.preview;
  const previewIdentity = preview ? JSON.stringify(preview) : '';
  const executionId = proposal.execution_id;
  const evidenceId = proposal.evidence_id;
  const limit = proposal.request.limit ?? 100;
  const offset = proposal.request.offset ?? 0;
  useEffect(() => setResultId(proposal.result_id), [proposal.result_id]);
  useEffect(() => {
    if (!preview || !executionId || !evidenceId) return;
    let live = true;
    setChartReady(false); setChartError(''); setView('table');
    void invoke<AnalyticalChartSpec | null>('get_analytical_chart_v1', {
      projectId, id: proposal.conversation_id, proposalId: proposal.id, executionId, evidenceId,
    }).then(saved => {
      if (!live) return;
      const next = saved ?? recommendChart(preview);
      setChartConfig(next);
      setChartReady(true);
    }, cause => { if (live) { setChartReady(true); setChartError(conversationError(cause)); } });
    return () => { live = false; };
  }, [projectId, proposal.conversation_id, proposal.id, executionId, evidenceId, previewIdentity]);
  useEffect(() => {
    if (!open || !executionId) return;
    let live = true;
    setLoading(true); setError(''); setFull(null);
    void invoke<ResultPage>('get_execution_result', { executionId,
      page: { offset: offset + page * 50, limit: Math.min(50, limit - page * 50) } })
      .then(value => { if (live) setFull(value); }, cause => { if (live) setError(conversationError(cause)); })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [open, executionId, offset, page, limit]);

  async function publish() {
    if (!evidenceId || !executionId || busy || resultId || preview?.has_more) return;
    setBusy(true); setError('');
    try {
      const saved = await invoke<Evidence>('publish_investigation_evidence_result_v1', {
        evidenceId, name: `Analysis_${executionId.replaceAll('-', '').slice(0, 12)}`,
      });
      if (!saved.result_id) throw Error('The session result was not recorded.');
      setResultId(saved.result_id);
      onPublished(saved.result_id);
    } catch (cause) { setError(conversationError(cause)); }
    finally { setBusy(false); }
  }

  async function addToNotebook() {
    if (!evidenceId || busy) return;
    setBusy(true); setError('');
    try {
      const saved = await invoke<Evidence>('attach_investigation_evidence_v1', {
        evidenceId, notebookId: null, newNotebookTitle: `Analysis result ${executionId?.slice(0, 8) ?? ''}`,
      });
      const added = saved.notebooks.at(-1);
      if (!added) throw Error('The Notebook result cell was not recorded.');
      onNotebook(added.notebook_id, added.block_id);
    } catch (cause) { setError(conversationError(cause)); }
    finally { setBusy(false); }
  }

  async function loadHistoricalPreview() {
    if (busy || !executionId || !evidenceId) return;
    setBusy(true); setError('');
    try {
      await invoke('pin_conversation_result_preview_v1', { projectId, id: proposal.conversation_id,
        turnId: proposal.turn_id, proposalId: proposal.id });
      onPreviewLoaded();
    } catch (cause) { setError(conversationError(cause)); }
    finally { setBusy(false); }
  }

  async function saveChart(next: AnalyticalChartSpec, openChart = true) {
    if (!preview || !executionId || !evidenceId || chartBusy) return;
    const problem = validateChart(preview, next);
    if (problem) { setChartError(problem); return; }
    setChartBusy(true); setChartError('');
    try {
      const saved = await invoke<AnalyticalChartSpec>('save_analytical_chart_v1', {
        projectId, id: proposal.conversation_id, proposalId: proposal.id, executionId, evidenceId, config: next,
      });
      setChartConfig(saved);
      if (openChart) setView('chart');
    } catch (cause) { setChartError(conversationError(cause)); }
    finally { setChartBusy(false); }
  }

  if (!preview || !executionId || !evidenceId) return <div className="chat-result-delivery" data-arrival={arrival ? 'result' : undefined}>
    <p className="chat-result-notice">The execution and evidence remain recorded. Load a bounded preview from the saved representation to discuss this historical result.</p>
    {!!executionId && !!evidenceId && <Button size="small" variant="secondary" disabled={busy} onClick={() => void loadHistoricalPreview()}>Load historical preview</Button>}
    {error && <p className="inline-error" role="alert">{error}</p>}
  </div>;
  const partial = preview.has_more || preview.preview_truncated;
  return <section className="chat-result-delivery" data-arrival={arrival ? 'result' : undefined} aria-label="Analytical result">
    <div className="chat-result-heading"><span>Result preview</span><span className="text-muted-foreground">
      {preview.rows.length} shown{proposal.result_row_count != null ? ` · ${proposal.result_row_count} recorded` : ''}
    </span>{partial && <span className="chat-result-partial">Partial preview</span>}</div>
    <ChatResultView preview={preview} view={view} chartConfig={chartConfig} chartReady={chartReady}
      chartBusy={chartBusy} onTable={() => setView('table')} onChart={() => { if (chartConfig) void saveChart(chartConfig); }}
      onSave={next => void saveChart(next)}/>
    {chartError && <p className="inline-error" role="alert">{chartError}</p>}
    {preview.has_more && <p className="chat-result-notice">The approved operation reached its row limit. More matching rows may exist.</p>}
    {preview.preview_truncated && <p className="chat-result-notice">The saved preview omits rows, columns, or long cell values. Open the result to inspect the approved output.</p>}
    <div className="chat-result-actions">
      <Button size="small" variant="secondary" className="chat-result-discuss" onClick={() => onDiscuss(proposal)}>Discuss</Button>
      <Button size="small" variant="ghost" onClick={() => { setPage(0); setOpen(true); }}><ExternalLink aria-hidden="true"/> Open Result</Button>
      <DropdownMenu><DropdownMenuTrigger render={<Button variant="icon" aria-label="More result actions" title="More result actions" disabled={busy} />}>
        <Ellipsis aria-hidden="true"/>
      </DropdownMenuTrigger><DropdownMenuContent align="start">
        <DropdownMenuItem onClick={() => void addToNotebook()}><NotebookPen aria-hidden="true"/> Add to Notebook</DropdownMenuItem>
        {resultId ? <DropdownMenuItem onClick={() => onOpenSessionResult(resultId)}><ExternalLink aria-hidden="true"/> Open Session Result</DropdownMenuItem>
          : <DropdownMenuItem disabled={preview.has_more} title={preview.has_more ? 'Only a complete result can enter Session Results.' : undefined}
            onClick={() => void publish()}>Save to Session Results</DropdownMenuItem>}
      </DropdownMenuContent></DropdownMenu>
      <Popover><PopoverTrigger render={<Button variant="ghost" size="small" className="chat-result-details-action" aria-label="Result details" />}>
        <Info aria-hidden="true"/> Result details
      </PopoverTrigger><PopoverContent><div className="chat-result-details"><PopoverTitle>Result details</PopoverTitle>
        <dl><div><dt>Source revision</dt><dd>{proposal.source_fingerprint}</dd></div>
          <div><dt>Execution ID</dt><dd>{executionId}</dd></div>
          <div><dt>Evidence ID</dt><dd>{evidenceId}</dd></div></dl>
      </div></PopoverContent></Popover>
    </div>
    {error && !open && <p className="inline-error" role="alert">{error}</p>}
    <Dialog open={open} onOpenChange={setOpen}><DialogContent className="chat-result-dialog">
      <DialogHeader><DialogTitle>Analytical result</DialogTitle></DialogHeader>
      <DialogBody>
        <p className="chat-result-notice">Recorded execution {executionId}.</p>
        {loading ? <p role="status">Loading result page…</p> : full ? <ResultTable columns={full.columns} rows={full.rows}/> : null}
        {error && <p className="inline-error" role="alert">{error}</p>}
        {full && <p className="chat-result-notice">{full.rows.length
          ? `Rows ${offset + page * 50 + 1}–${offset + page * 50 + full.rows.length} within the approved ${limit}-row bound.`
          : 'No rows in this result.'}</p>}
      </DialogBody>
      <DialogFooter><Button variant="secondary" disabled={loading || page === 0} onClick={() => setPage(value => value - 1)}>Previous</Button>
        <Button variant="secondary" disabled={loading || !full?.has_more || (page + 1) * 50 >= limit} onClick={() => setPage(value => value + 1)}>Next</Button>
        <Button onClick={() => setOpen(false)}>Close</Button></DialogFooter>
    </DialogContent></Dialog>
  </section>;
}

export function ChatResultView({ preview, view, chartConfig, chartReady, chartBusy, onTable, onChart, onSave, tablePresentation,
  validate = validateChart }: {
  preview: ResultPreview; view: 'table' | 'chart'; chartConfig: AnalyticalChartSpec | null;
  chartReady: boolean; chartBusy: boolean; onTable: () => void; onChart: () => void;
  validate?: typeof validateChart;
  tablePresentation?: ResultTablePresentation;
  onSave: (config: AnalyticalChartSpec) => void;
}) {
  const xLabel = chartConfig?.x_label ?? '';
  const yLabel = chartConfig?.y_label ?? '';
  const [draftXLabel, setDraftXLabel] = useState(xLabel);
  const [draftYLabel, setDraftYLabel] = useState(yLabel);
  useEffect(() => { setDraftXLabel(xLabel); setDraftYLabel(yLabel); }, [xLabel, yLabel]);
  const numericColumns = preview.columns.filter(column => isNumeric(column.data_type));
  const typeHintId = useId();
  const typeChoices = chartConfig ? chartKinds.map(item => ({ ...item,
    reason: validate(preview, { ...chartConfig, kind: item.value }) })) : [];
  const typeHints = [...new Set(typeChoices.flatMap(item => item.reason ? [item.reason] : []))];
  return (
    <Tabs value={view} onValueChange={next => {
      if (next === 'table') onTable();
      else if (next === 'chart' && chartConfig) onChart();
    }}>
    <div className="chat-result-view-row">
      <TabsList variant="line" aria-label="Result view">
        <TabsTrigger value="table" aria-label="Table view">Table</TabsTrigger>
        <TabsTrigger value="chart" aria-label="Chart view" disabled={!chartReady || !chartConfig || chartBusy}>Chart</TabsTrigger>
      </TabsList>
      {view === 'chart' && chartConfig && <Popover>
        <PopoverTrigger render={<Button variant="icon" aria-label="Chart settings" title="Chart settings" disabled={chartBusy} />}>
          <Settings2 aria-hidden="true"/>
        </PopoverTrigger>
        <PopoverContent className="chat-chart-settings-popover"><div className="chat-chart-settings"><PopoverTitle>Chart settings</PopoverTitle>
          <div className="chat-chart-controls">
        <ChoiceSelect aria-label="Chart type" aria-describedby={typeHints.length ? typeHintId : undefined}
          size="small" items={typeChoices.map(item => ({ ...item, disabled: !!item.reason }))} value={chartConfig.kind}
          disabled={chartBusy} onValueChange={kind => onSave({ ...chartConfig, kind: kind as AnalyticalChartSpec['kind'] })}/>
        {typeHints.length > 0 && <p id={typeHintId} className="chat-result-notice">{typeHints.join(' ')}</p>}
        <ChoiceSelect aria-label="Category column" size="small" items={preview.columns.map(column => ({ value: column.name, label: column.name,
          disabled: !!validate(preview, { ...chartConfig, category: column.name }) }))} value={chartConfig.category}
          disabled={chartBusy} onValueChange={category => onSave({ ...chartConfig, category, x_label: category })}/>
        <ChoiceSelect aria-label="Value column" size="small" items={numericColumns.map(column => ({ value: column.name, label: column.name,
          disabled: !!validate(preview, { ...chartConfig, value: column.name }) }))} value={chartConfig.value}
          disabled={chartBusy} onValueChange={value => onSave({ ...chartConfig, value, y_label: value })}/>
        <label className="chat-chart-legend-toggle"><input type="checkbox" checked={chartConfig.show_legend} disabled={chartBusy}
          onChange={event => onSave({ ...chartConfig, show_legend: event.target.checked })}/> Legend</label>
          </div>
      {chartConfig.kind !== 'donut' && <div className="chat-chart-axis-controls">
        <label>X label <Input value={draftXLabel} maxLength={80} disabled={chartBusy} onChange={event => setDraftXLabel(event.target.value)}
          onBlur={() => { if (draftXLabel !== chartConfig.x_label) onSave({ ...chartConfig, x_label: draftXLabel }); }}/></label>
        <label>Y label <Input value={draftYLabel} maxLength={80} disabled={chartBusy} onChange={event => setDraftYLabel(event.target.value)}
          onBlur={() => { if (draftYLabel !== chartConfig.y_label) onSave({ ...chartConfig, y_label: draftYLabel }); }}/></label>
      </div>}</div></PopoverContent>
      </Popover>}
    </div>
    <TabsContent value="table"><ResultTable columns={preview.columns} rows={preview.rows} presentation={tablePresentation}/></TabsContent>
    <TabsContent value="chart">{chartConfig && <AnalyticalChart preview={preview} config={chartConfig} validate={validate}/>}</TabsContent>
    </Tabs>
  );
}
