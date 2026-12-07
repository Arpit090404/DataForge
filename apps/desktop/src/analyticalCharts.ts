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

export function validateChart(preview: ResultPreview, spec: AnalyticalChartSpec): string | null {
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
  const maximum = spec.kind === 'donut' ? 12 : 80;
  if (!preview.rows.length || preview.rows.length > maximum ||
      ((spec.kind === 'line' || spec.kind === 'area') && preview.rows.length < 2)) {
    return `This chart needs ${spec.kind === 'donut' ? '1–12' : spec.kind === 'line' || spec.kind === 'area' ? '2–80' : '1–80'} saved rows.`;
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
