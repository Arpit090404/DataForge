import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AnalyticalChart } from './AnalyticalChart';
import { isVisualizationAxis, isVisualizationSeries, recommendVisualization, validateVisualization, visualizationColumnLabel, visualizationKinds } from './analyticalCharts';
import type { NotebookVisualizationSpec, VisualizationPreview } from './analyticalCharts';
import { Button } from './components/ui/button';
import { Input } from './components/ui/input';
import { Select } from './components/ui/select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from './components/ui/table';
import { ToggleGroup, ToggleGroupItem } from './components/ui/toggle-group';

type ChartRecord = {
  schema_version: 1;
  source: { execution_id: string; source_block_id: string; capture: 'saved' | 'replayed'; preview_hash: string; source_fingerprint: string; current: boolean };
  preview: VisualizationPreview;
  config: NotebookVisualizationSpec | null;
};

export function notebookChartError(error: unknown) {
  if (typeof error === 'string') {
    try { return notebookChartError(JSON.parse(error)); } catch { return error; }
  }
  return error && typeof error === 'object' && 'message' in error && typeof error.message === 'string'
    ? error.message : 'The chart could not be loaded or saved.';
}

export function NotebookChartBlock({ notebookId, blockId, revision }: {
  notebookId: string;
  blockId: string;
  revision: string;
}) {
  const [record, setRecord] = useState<ChartRecord>();
  const [draft, setDraft] = useState<NotebookVisualizationSpec | null>(null);
  const [settings, setSettings] = useState(false);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const [view, setView] = useState('chart');
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError('');
    void invoke<ChartRecord>('get_notebook_chart_v1', { notebookId, blockId }).then(value => {
      if (!active) return;
      setRecord(value);
      setDraft(current => current ?? value.config ?? recommendVisualization(value.preview));
    }).catch(failure => {
      if (!active) return;
      setRecord(undefined);
      setError(notebookChartError(failure));
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [notebookId, blockId, revision, attempt]);

  if (!record) return <div className="notebook-output notebook-chart-block">
    {loading ? <p role="status">Loading pinned chart…</p> : <><p role="alert">{error}</p>
      <Button variant="secondary" size="small" onClick={() => setAttempt(value => value + 1)}>Retry chart</Button></>}
  </div>;

  const { preview, source, config } = record;
  const label = (column: VisualizationPreview['columns'][number]) => visualizationColumnLabel(preview.columns, column);
  const selected = settings ? draft : config ?? draft;
  const invalid = selected ? validateVisualization(preview, selected) : 'No compatible columns could be charted.';
  const numeric = preview.columns.filter(isVisualizationSeries);
  const update = (patch: Partial<NotebookVisualizationSpec>) => setDraft(current => current && ({ ...current, ...patch }));
  async function save() {
    if (!draft || invalid || saving) return;
    setSaving(true);
    setError('');
    try {
      const value = await invoke<ChartRecord>('save_notebook_chart_v1', { notebookId, blockId, config: draft });
      setRecord(value);
      setDraft(value.config);
      setSettings(false);
      settingsButton.current?.focus();
    } catch (failure) {
      setError(notebookChartError(failure));
    } finally {
      setSaving(false);
    }
  }
  return <div className="notebook-output notebook-chart-block">
    <div className="notebook-chart-heading">
      <strong>{selected?.title.trim() || 'Visualization'}</strong>
      <div className="notebook-chart-actions">
        <ToggleGroup value={[view]} onValueChange={values => { if (values[0]) setView(values[0]); }} aria-label="Visualization display">
          <ToggleGroupItem value="chart">Chart</ToggleGroupItem>
          <ToggleGroupItem value="table">Table</ToggleGroupItem>
        </ToggleGroup>
        {draft && <Button ref={settingsButton} variant="secondary" size="small" aria-disabled={saving || undefined} aria-expanded={settings}
          onClick={() => {
            if (saving) return;
            if (settings) setDraft(config ?? recommendVisualization(preview));
            setSettings(!settings);
            setError('');
          }}>{settings ? 'Cancel settings' : config ? 'Chart settings' : 'Configure chart'}</Button>}
      </div>
    </div>
    {settings && draft && <form className="notebook-chart-settings" aria-label="Chart settings"
      onSubmit={event => { event.preventDefault(); void save(); }}>
      <label>Chart type <Select value={draft.kind} disabled={saving} onChange={event => {
        const kind = event.target.value as NotebookVisualizationSpec['kind'];
        update({ kind, series_column_ids: kind === 'donut' ? draft.series_column_ids.slice(0, 1) : draft.series_column_ids });
      }}>{visualizationKinds.map(kind => <option key={kind.value} value={kind.value}>{kind.label}</option>)}</Select></label>
      <label>{draft.kind === 'donut' ? 'Category' : 'X-axis column'} <Select value={draft.x_column_id} disabled={saving}
        onChange={event => {
          const id = event.target.value;
          update({ x_column_id: id, series_column_ids: draft.series_column_ids.filter(series => series !== id) });
        }}>
        {preview.columns.filter(column => column.id === draft.x_column_id || isVisualizationAxis(column, draft.kind))
          .map(column => <option key={column.id} value={column.id} disabled={!isVisualizationAxis(column, draft.kind)}>{label(column)}</option>)}
      </Select></label>
      <label>Title <Input value={draft.title} maxLength={80} disabled={saving} onChange={event => update({ title: event.target.value })}/></label>
      {draft.kind !== 'donut' && <><label>X-axis label <Input value={draft.x_label} maxLength={80} disabled={saving}
        onChange={event => update({ x_label: event.target.value })}/></label>
      <label>Y-axis label <Input value={draft.y_label} maxLength={80} disabled={saving}
        onChange={event => update({ y_label: event.target.value })}/></label></>}
      <label className="notebook-chart-legend"><input type="checkbox" checked={draft.show_legend} disabled={saving}
        onChange={event => update({ show_legend: event.target.checked })}/> Show legend</label>
      <fieldset className="notebook-chart-series" disabled={saving}>
        <legend>{draft.kind === 'donut' ? 'Value column' : 'Series'}</legend>
        {numeric.map(column => <label key={column.id}><input type={draft.kind === 'donut' ? 'radio' : 'checkbox'}
          name={blockId + '-series'} checked={draft.series_column_ids.includes(column.id)}
          disabled={column.id === draft.x_column_id || (draft.series_column_ids.length >= 5 && !draft.series_column_ids.includes(column.id))}
          onChange={event => {
            if (draft.kind === 'donut') update({ series_column_ids: [column.id] });
            else update({ series_column_ids: event.target.checked
              ? [...draft.series_column_ids, column.id] : draft.series_column_ids.filter(id => id !== column.id) });
          }}/>{label(column)}</label>)}
      </fieldset>
      <div className="notebook-chart-save">
        {invalid && <span role="status">{invalid}</span>}
        <Button type="submit" size="small" disabled={!!invalid || saving}>{saving ? 'Saving…' : 'Save chart'}</Button>
      </div>
    </form>}
    {error && <p role="alert">{error}</p>}
    {view === 'table' ? <div className="table-scroll"><Table>
      <TableHeader><TableRow>{preview.columns.map(column => <TableHead key={column.id}>{label(column)}<small>{column.data_type}</small></TableHead>)}</TableRow></TableHeader>
      <TableBody>{preview.rows.map((row, index) => <TableRow key={index}>{row.map((value, column) => <TableCell key={preview.columns[column].id}>
        {value ?? <span className="null-value">null</span>}
      </TableCell>)}</TableRow>)}</TableBody>
    </Table></div> : selected && !invalid ? <AnalyticalChart preview={preview} config={selected}/> : <p role="status">{invalid}</p>}
    <p className="notebook-muted">Pinned {source.capture === 'replayed' ? 'replayed result' : 'saved result'} · {preview.rows.length} rows
      {source.current === false && ' · The source cell has changed or is unavailable.'}</p>
    <details><summary>Source provenance</summary><small>Execution ID {source.execution_id}<br/>
      Source cell ID {source.source_block_id}<br/>Source fingerprint {source.source_fingerprint}<br/>Snapshot hash {source.preview_hash}</small></details>
  </div>;
}

