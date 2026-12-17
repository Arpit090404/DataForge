const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const esbuild = require('esbuild');

const filename = path.resolve(__dirname, '../src/analyticalCharts.ts');
const chartModule = new Module(filename, module);
chartModule.filename = filename;
chartModule.paths = Module._nodeModulePaths(path.dirname(filename));
chartModule._compile(esbuild.transformSync(fs.readFileSync(filename, 'utf8'), { loader: 'ts', format: 'cjs' }).code, filename);
const { isVisualizationSeries, validateVisualization, recommendVisualization, visualizationRows } = chartModule.exports;

const preview = {
  columns: [
    { id: 'c0', name: 'Measure', data_type: 'INTEGER' },
    { id: 'c1', name: 'Measure', data_type: 'DECIMAL(9, 2)' },
    { id: 'c2', name: 'Measure', data_type: 'DOUBLE' },
    { id: 'c3', name: 'Category', data_type: 'text' },
    { id: 'c4', name: 'Day', data_type: 'DATE' },
  ],
  rows: [['10', '2.50', '-5', 'North', '2025-01-02'], ['2', '3.00', '6', 'South', '2025-01-01']],
};
const config = {
  schema_version: 1, kind: 'line', x_column_id: 'c0', series_column_ids: ['c1', 'c2'],
  title: 'Payouts', x_label: '', y_label: '', show_legend: true,
};

assert.equal(validateVisualization(preview, config), null);
const plot = visualizationRows(preview, config);
assert.equal(plot.numericAxis, true);
assert.equal(plot.axisName, 'Measure (1)');
assert.deepEqual(plot.seriesNames, ['Measure (2)', 'Measure (3)']);
assert.deepEqual(plot.rows.map(row => [row.category, ...row.values]), [[2, 3, 6], [10, 2.5, -5]]);
assert.deepEqual(plot.rows[0].rawValues, ['3.00', '6']);
assert.deepEqual(preview.rows.map(row => row[0]), ['10', '2']);
const temporal = visualizationRows(preview, { ...config, kind: 'area', x_column_id: 'c4' });
assert.deepEqual(temporal.rows.map(row => row.category), ['2025-01-01', '2025-01-02']);
assert.equal(validateVisualization(preview, { ...config, kind: 'bar', x_column_id: 'c3' }), null);
assert.equal(validateVisualization(preview, { ...config, kind: 'donut', x_column_id: 'c3', series_column_ids: ['c1'] }), null);
assert.match(validateVisualization(preview, { ...config, kind: 'donut', x_column_id: 'c3', series_column_ids: ['c2'] }), /negative/);
assert.match(validateVisualization(preview, { ...config, kind: 'donut', x_column_id: 'c3' }), /one numeric/);
assert.match(validateVisualization(preview, { ...config, kind: 'scatter', x_column_id: 'c3' }), /numeric horizontal/);
assert.match(validateVisualization(preview, { ...config, x_column_id: 'absent' }), /absent/);
assert.match(validateVisualization(preview, { ...config, series_column_ids: ['c1', 'c1'] }), /different columns/);
assert.match(validateVisualization(preview, { ...config, x_label: 'x'.repeat(81) }), /80 characters/);
assert.match(validateVisualization(preview, { ...config, schema_version: 2 }), /Unsupported/);
assert.match(validateVisualization({ ...preview, rows: [] }, config), /complete result rows/);
assert.match(validateVisualization({ ...preview, rows: Array(81).fill(preview.rows[0]) }, config), /complete result rows/);
assert.match(validateVisualization({ ...preview, has_more: true }, config), /incomplete/);
assert.equal(recommendVisualization({ ...preview, preview_truncated: true }), null);
assert.ok(recommendVisualization(preview));
assert.equal(isVisualizationSeries({ data_type: 'INTEGER[]' }), false);
assert.equal(isVisualizationSeries({ data_type: 'INTERVAL' }), false);
assert.equal(isVisualizationSeries({ data_type: 'UBIGINT' }), true);

const duplicates = { ...preview, rows: [preview.rows[0], ['1e1', '3.00', '6', 'South', '2025-01-01']] };
assert.match(validateVisualization(duplicates, config), /distinct/);
assert.equal(validateVisualization(duplicates, { ...config, kind: 'scatter' }), null);
assert.deepEqual(visualizationRows(duplicates, { ...config, kind: 'scatter' }).rows.map(row => row.category), [10, 10]);
for (const bad of [null, 'Infinity', '0x15', '9007199254740993']) {
  const invalid = { ...preview, rows: [['10', bad, '-5', 'North', '2025-01-02'], preview.rows[1]] };
  assert.match(validateVisualization(invalid, config), /series contains/);
}
console.log('Notebook visualization types, stable columns, bounds, exact tooltips, and chart-specific validation passed.');
