import type { ResultPreview } from './ChatResultDelivery';

export type ChartKind = 'bar' | 'line' | 'area' | 'donut';
export type AnalyticalChartSpec = {
  schema_version: 1;
  kind: ChartKind;
  category: string;
  value: string;
  x_label: string;
  y_label: string;
  show_legend: boolean;
};

export const chartKinds: { value: ChartKind; label: string }[] = [
  { value: 'bar', label: 'Bar' }, { value: 'line', label: 'Line' },
  { value: 'area', label: 'Area' }, { value: 'donut', label: 'Donut' },
];

export function isNumeric(type: string) {
  return /INT|DECIMAL|NUMERIC|DOUBLE|FLOAT|REAL/i.test(type);
}

function isOrdered(type: string) {
  return isNumeric(type) || /DATE|TIME/i.test(type);
}

export function validateChart(preview: ResultPreview, spec: AnalyticalChartSpec, donutLimit = 12): string | null {
  if (spec.schema_version !== 1) return 'Unsupported chart configuration.';
  if (spec.category === spec.value) return 'Choose different category and value columns.';
  if ([spec.x_label, spec.y_label].some(label => label.length > 80 || /[\u0000-\u001f]/.test(label))) {
    return 'Axis labels must be at most 80 characters.';
  }
  const x = preview.columns.findIndex(column => column.name === spec.category);
  const y = preview.columns.findIndex(column => column.name === spec.value);
  if (x < 0 || y < 0) return 'The selected columns are absent from the pinned result.';
  if (!isNumeric(preview.columns[y].data_type)) return 'The value column must be numeric.';
  if ((spec.kind === 'line' || spec.kind === 'area') && !isOrdered(preview.columns[x].data_type)) {
    return 'Line and area charts require a date, time, or numeric category.';
  }
  if (spec.kind === 'donut' && isOrdered(preview.columns[x].data_type)) return 'Donut charts require category labels.';
  const maximum = spec.kind === 'donut' ? donutLimit : 80;
  if (!preview.rows.length || preview.rows.length > maximum ||
      ((spec.kind === 'line' || spec.kind === 'area') && preview.rows.length < 2)) {
    const minimum = spec.kind === 'line' || spec.kind === 'area' ? 2 : 1;
    return `This chart needs ${minimum}–${maximum} saved rows.`;
  }
  const labels = new Set<string>();
  let positive = false;
  for (const row of preview.rows) {
    if (row.length !== preview.columns.length) return 'The pinned result contains incomplete rows.';
    const label = row[x];
    if (!label?.trim()) return 'The category column contains a missing value.';
    if (labels.has(label)) return 'Chart categories must be distinct.';
    labels.add(label);
    if ((spec.kind === 'line' || spec.kind === 'area') && isNumeric(preview.columns[x].data_type) &&
        !Number.isFinite(Number(label))) return 'The ordered category contains an invalid number.';
    const value = row[y];
    if (value == null || !value.trim() || !Number.isFinite(Number(value))) return 'The value column contains a missing or invalid number.';
    if (spec.kind === 'donut') {
      if (Number(value) < 0) return 'Donut chart values cannot be negative.';
      positive ||= Number(value) > 0;
    }
  }
  if (spec.kind === 'donut' && !positive) return 'A donut chart needs a positive value.';
  return null;
}

export function recommendChart(preview: ResultPreview): AnalyticalChartSpec | null {
  const values = preview.columns.filter(column => isNumeric(column.data_type));
  const categories = preview.columns.filter(column => !isNumeric(column.data_type));
  for (const category of [...categories, ...preview.columns.filter(column => isNumeric(column.data_type))]) {
    for (const value of values) {
      if (category.name === value.name) continue;
      const preferred: ChartKind = isOrdered(category.data_type) ? 'line' : 'bar';
      for (const kind of [preferred, 'bar'] as ChartKind[]) {
        const candidate: AnalyticalChartSpec = { schema_version: 1, kind, category: category.name,
          value: value.name, x_label: category.name, y_label: value.name, show_legend: true };
        if (!validateChart(preview, candidate)) return candidate;
      }
    }
  }
  return null;
}

export function chartRows(preview: ResultPreview, spec: AnalyticalChartSpec) {
  const x = preview.columns.findIndex(column => column.name === spec.category);
  const y = preview.columns.findIndex(column => column.name === spec.value);
  const rows = preview.rows.map(row => ({ category: row[x]!, value: Number(row[y]) }));
  if (spec.kind === 'line' || spec.kind === 'area') {
    const numeric = isNumeric(preview.columns[x].data_type);
    rows.sort((a, b) => numeric ? Number(a.category) - Number(b.category) : a.category.localeCompare(b.category));
  }
  return rows;
}

export const formatChartNumber = (value: number) => new Intl.NumberFormat(undefined, { maximumSignificantDigits: 6 }).format(value);

export type VisualizationKind = ChartKind | 'scatter';

export type NotebookVisualizationSpec = {
  schema_version: 1;
  kind: VisualizationKind;
  x_column_id: string;
  series_column_ids: string[];
  title: string;
  x_label: string;
  y_label: string;
  show_legend: boolean;
};

export type VisualizationColumn = { id: string; name: string; data_type: string };
export type VisualizationPreview = {
  columns: VisualizationColumn[];
  rows: (string | null)[][];
  has_more?: boolean;
  preview_truncated?: boolean;
};

export const visualizationKinds: { value: VisualizationKind; label: string }[] = [
  ...chartKinds.slice(0, 3), { value: 'scatter', label: 'Scatter' }, chartKinds[3],
];

const scalarNumber = /^(?:U?(?:TINY|SMALL|BIG|HUGE)INT|INT|U?INTEGER|INT(?:8|16|32|64|128)|DECIMAL(?:\(\d+,\s*\d+\))?|NUMERIC(?:\(\d+,\s*\d+\))?|DOUBLE(?: PRECISION)?|FLOAT|REAL)$/i;
const temporal = /^(?:DATE|TIME(?:TZ| WITH TIME ZONE)?|TIMESTAMP(?:_(?:S|MS|NS|TZ)| WITH TIME ZONE)?)$/i;
const categorical = /^(?:TEXT|STRING|VARCHAR|CHAR|BOOLEAN|BOOL)$/i;
const numericLiteral = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i;

function numericCell(value: string | null | undefined) {
  return value != null && numericLiteral.test(value.trim()) &&
    Number.isFinite(Number(value)) && Math.abs(Number(value)) <= Number.MAX_SAFE_INTEGER;
}

export function isVisualizationSeries(column: VisualizationColumn) {
  return scalarNumber.test(column.data_type);
}

export function isVisualizationAxis(column: VisualizationColumn, kind: VisualizationKind) {
  const number = isVisualizationSeries(column);
  const time = temporal.test(column.data_type);
  const category = categorical.test(column.data_type);
  if (kind === 'scatter') return number;
  if (kind === 'line' || kind === 'area') return number || time;
  if (kind === 'donut') return category;
  return number || time || category;
}

function getColumnIndexes(preview: VisualizationPreview, spec: NotebookVisualizationSpec) {
  return {
    x: preview.columns.findIndex(column => column.id === spec.x_column_id),
    series: spec.series_column_ids.map(id => preview.columns.findIndex(column => column.id === id)),
  };
}

export function validateVisualization(preview: VisualizationPreview, spec: NotebookVisualizationSpec): string | null {
  if (spec.schema_version !== 1 || !visualizationKinds.some(kind => kind.value === spec.kind)) return 'Unsupported chart configuration.';
  if ([spec.title, spec.x_label, spec.y_label].some(label => label.length > 80 || /[\u0000-\u001f\u007f-\u009f]/.test(label))) {
    return 'The title and axis labels must each be at most 80 characters and contain no control characters.';
  }
  const count = spec.series_column_ids.length;
  if (!count || count > 5 || (spec.kind === 'donut' && count !== 1)) {
    return spec.kind === 'donut' ? 'Choose one numeric series for the donut chart.' : 'Choose one to five numeric series.';
  }
  if (new Set([spec.x_column_id, ...spec.series_column_ids]).size !== count + 1) {
    return 'Choose different columns for the horizontal axis and each series.';
  }
  if (preview.has_more || preview.preview_truncated) return 'This result is incomplete. Use a complete result to create a chart.';
  const minimum = spec.kind === 'line' || spec.kind === 'area' ? 2 : 1;
  const maximum = spec.kind === 'donut' ? 12 : 80;
  if (preview.rows.length < minimum || preview.rows.length > maximum) {
    return 'This chart needs ' + minimum + '–' + maximum + ' complete result rows.';
  }
  const { x, series } = getColumnIndexes(preview, spec);
  if (x < 0 || series.includes(-1)) return 'The selected columns are absent from the pinned result.';
  const xColumn = preview.columns[x];
  if (!isVisualizationAxis(xColumn, spec.kind)) {
    if (spec.kind === 'scatter') return 'Scatter charts require a numeric horizontal axis.';
    if (minimum === 2) return 'Line and area charts require a date, time, or numeric horizontal axis.';
    if (spec.kind === 'donut') return 'Donut charts require category labels.';
    return 'The selected column cannot be used as a category.';
  }
  if (!series.every(index => isVisualizationSeries(preview.columns[index]))) return 'Series columns must be numeric.';
  if (preview.rows.some(row => row.length !== preview.columns.length)) return 'The pinned result contains incomplete rows.';
  const axisProblem = validateAxisValues(preview, x, spec.kind);
  if (axisProblem) return axisProblem;
  let positive = false;
  for (const row of preview.rows) {
    if (series.some(index => !numericCell(row[index]))) return 'A series contains a missing, invalid, or out-of-range number.';
    if (spec.kind === 'donut') {
      const value = Number(row[series[0]]);
      if (value < 0) return 'Donut chart values cannot be negative.';
      positive ||= value > 0;
    }
  }
  if (spec.kind === 'donut' && !positive) return 'A donut chart needs a positive value.';
  return null;
}

function validateAxisValues(preview: VisualizationPreview, x: number, kind: VisualizationKind) {
  const numeric = isVisualizationSeries(preview.columns[x]) && (kind === 'line' || kind === 'area' || kind === 'scatter');
  const categories = new Set<string | number>();
  for (const row of preview.rows) {
    const category = row[x];
    if (!category?.trim()) return 'The horizontal axis contains a missing value.';
    if (numeric && !numericCell(category)) return 'The horizontal axis contains an invalid or out-of-range number.';
    const key = numeric ? Number(category) : category;
    if (kind !== 'scatter' && categories.has(key)) return 'Chart categories must be distinct.';
    categories.add(key);
  }
  return null;
}

export function recommendVisualization(preview: VisualizationPreview): NotebookVisualizationSpec | null {
  if (preview.has_more || preview.preview_truncated || !preview.rows.length || preview.rows.length > 80 ||
      preview.rows.some(row => row.length !== preview.columns.length)) return null;
  const values = preview.columns.filter((column, index) => isVisualizationSeries(column) &&
    preview.rows.every(row => numericCell(row[index])));
  if (!values.length) return null;
  for (const kind of ['line', 'bar', 'scatter'] as const) {
    if (kind === 'line' && preview.rows.length < 2) continue;
    for (const [index, category] of preview.columns.entries()) {
      if (!isVisualizationAxis(category, kind) || validateAxisValues(preview, index, kind)) continue;
      const value = values.find(column => column.id !== category.id);
      if (value) return {
        schema_version: 1, kind, x_column_id: category.id, series_column_ids: [value.id],
        title: '', x_label: '', y_label: '', show_legend: true,
      };
    }
  }
  return null;
}

export function visualizationColumnLabel(columns: VisualizationColumn[], column: VisualizationColumn) {
  const duplicates = columns.filter(item => item.name === column.name);
  return duplicates.length > 1 ? column.name + ' (' + (columns.findIndex(item => item.id === column.id) + 1) + ')' : column.name;
}

export function visualizationRows(preview: VisualizationPreview, spec: NotebookVisualizationSpec) {
  const { x, series } = getColumnIndexes(preview, spec);
  const ordered = spec.kind === 'line' || spec.kind === 'area';
  const numericAxis = isVisualizationSeries(preview.columns[x]) && (ordered || spec.kind === 'scatter');
  const rows = preview.rows.map(row => {
    const rawCategory = row[x]!;
    const rawValues = series.map(index => row[index]!);
    return { category: numericAxis ? Number(rawCategory) : rawCategory, rawCategory, rawValues, values: rawValues.map(Number) };
  });
  if (ordered) {
    rows.sort((a, b) => numericAxis ? Number(a.category) - Number(b.category) : String(a.category).localeCompare(String(b.category)));
  }
  const label = (index: number) => visualizationColumnLabel(preview.columns, preview.columns[index]);
  return { rows, numericAxis, axisName: label(x), seriesNames: series.map(label) };
}
