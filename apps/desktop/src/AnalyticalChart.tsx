import { Area, AreaChart, Bar, BarChart, CartesianGrid, Cell, Line, LineChart, Pie, PieChart, Scatter, ScatterChart, XAxis, YAxis } from 'recharts';
import type { ResultPreview } from './ChatResultDelivery';
import { chartRows, formatChartNumber, validateChart, validateVisualization, visualizationRows,
  type AnalyticalChartSpec, type NotebookVisualizationSpec, type VisualizationKind, type VisualizationPreview } from './analyticalCharts';
import { ChartContainer, ChartLegend, ChartLegendContent, ChartTooltip, ChartTooltipContent, type ChartConfig } from './components/ui/chart';

const seriesColors = ['var(--color-chart-1)', 'var(--color-chart-2)', 'var(--color-chart-3)',
  'var(--color-chart-4)', 'var(--color-chart-5)'];

type ChartProps = { preview: ResultPreview; config: AnalyticalChartSpec } |
  { preview: VisualizationPreview; config: NotebookVisualizationSpec };
type PlotRow = {
  category: number | string;
  rawCategory: string;
  rawValues: string[];
  values: number[];
};
type Plot = {
  kind: VisualizationKind;
  rows: PlotRow[];
  numericAxis: boolean;
  xLabel: string;
  yLabel: string;
  seriesNames: string[];
  showLegend: boolean;
  exactTooltipValues: boolean;
};

export function AnalyticalChart(props: ChartProps) {
  const { preview, config } = props;
  if ('x_column_id' in config) {
    const selected = preview as VisualizationPreview;
    const problem = validateVisualization(selected, config);
    if (problem) return <p className="inline-error" role="alert">{problem}</p>;
    const { rows, numericAxis, axisName, seriesNames } = visualizationRows(selected, config);
    return <ChartPlot kind={config.kind} rows={rows} numericAxis={numericAxis}
      xLabel={config.x_label || axisName} yLabel={config.y_label} seriesNames={seriesNames}
      showLegend={config.show_legend} exactTooltipValues/>;
  }
  const selected = preview as ResultPreview;
  const problem = validateChart(selected, config);
  if (problem) return <p className="inline-error" role="alert">{problem}</p>;
  const rows = chartRows(selected, config).map(row => ({
    category: row.category, rawCategory: row.category, rawValues: [String(row.value)], values: [row.value],
  }));
  return <ChartPlot kind={config.kind} rows={rows} numericAxis={false}
    xLabel={config.x_label || config.category} yLabel={config.y_label} seriesNames={[config.y_label || config.value]}
    showLegend={config.show_legend} exactTooltipValues={false}/>;
}

function ChartPlot({ kind, rows, numericAxis, xLabel, yLabel, seriesNames, showLegend, exactTooltipValues }: Plot) {
  const series = seriesNames.map((name, index) => ({
    key: 'series' + index, name, color: seriesColors[index],
  }));
  const chartConfig: ChartConfig = Object.fromEntries(series.map(item => [item.key, { label: item.name, color: item.color }]));
  const data = rows.map(row => ({ ...row, ...Object.fromEntries(series.map((item, index) => [item.key, row.values[index]])) }));
  const tooltip = <ChartTooltip content={<ChartTooltipContent hideLabel formatter={(value, name, item) => {
    const index = series.findIndex(entry => entry.key === item.dataKey);
    const row = item.payload as PlotRow & { seriesName?: string } | undefined;
    return <span className="tabular-nums">{row?.rawCategory} · {series.length > 1 ? (row?.seriesName ?? name) + ' ' : ''}
      {exactTooltipValues ? row?.rawValues[index] ?? String(value) : formatChartNumber(Number(value))}
    </span>;
  }}/>}/>;
  const axis = { tickLine: false, axisLine: false, tickMargin: 8 };
  const xAxis = numericAxis
    ? <XAxis dataKey="category" type="number" domain={['dataMin', 'dataMax']} tickFormatter={formatChartNumber} {...axis}/>
    : <XAxis dataKey="category" {...axis}/>;
  const yAxis = <YAxis {...axis} width={48} tickFormatter={formatChartNumber}
    label={yLabel ? { value: yLabel, angle: -90, position: 'insideLeft' } : undefined}/>;
  const grid = <CartesianGrid vertical={false}/>;
  const cartesianParts = <>{grid}{xAxis}{yAxis}{tooltip}
    {!exactTooltipValues && showLegend && <ChartLegend content={<ChartLegendContent/>}/>}</>;
  const margin = { left: 4, right: 12, top: 8 };
  const plot = kind === 'bar' ? <BarChart accessibilityLayer data={data} margin={margin}>
    {cartesianParts}{series.map(item => <Bar key={item.key} name={item.name} dataKey={item.key} fill={item.color} radius={3}/>)}
  </BarChart> : kind === 'line' ? <LineChart accessibilityLayer data={data} margin={margin}>
    {cartesianParts}{series.map(item => <Line key={item.key} name={item.name} dataKey={item.key} stroke={item.color}
      strokeWidth={2} dot={false} isAnimationActive={false}/>)}
  </LineChart> : kind === 'area' ? <AreaChart accessibilityLayer data={data} margin={margin}>
    {cartesianParts}{series.map(item => <Area key={item.key} name={item.name} dataKey={item.key} stroke={item.color}
      fill={item.color} fillOpacity={0.18} isAnimationActive={false}/>)}
  </AreaChart> : kind === 'scatter' ? <ScatterChart accessibilityLayer margin={margin}>
    {grid}{xAxis}<YAxis {...axis} type="number" dataKey="point" width={48} tickFormatter={formatChartNumber}
      label={yLabel ? { value: yLabel, angle: -90, position: 'insideLeft' } : undefined}/>
    <ChartTooltip content={<ChartTooltipContent hideLabel formatter={(value, _name, item) => {
      const row = item.payload as PlotRow & { seriesName: string; rawPoint: string } | undefined;
      return <span className="tabular-nums">{item.dataKey === 'category' ? xLabel : row?.seriesName}{' '}
        {item.dataKey === 'category' ? row?.rawCategory ?? String(value) : row?.rawPoint ?? String(value)}
      </span>;
    }}/>}/>
    {series.map((item, index) => <Scatter key={item.key} name={item.name} fill={item.color} isAnimationActive={false}
      data={rows.map(row => ({ category: row.category, rawCategory: row.rawCategory, seriesName: item.name,
        point: row.values[index], rawPoint: row.rawValues[index] }))}/>)}
  </ScatterChart> : <PieChart accessibilityLayer>
    {tooltip}<Pie data={data} dataKey={series[0].key} nameKey="category" innerRadius="55%" outerRadius="78%"
      stroke="var(--color-app-bg)" isAnimationActive={false}>
      {rows.map((row, index) => <Cell key={row.category} fill={seriesColors[index % seriesColors.length]}/>)}
    </Pie>
  </PieChart>;
  return <div className="analytical-chart" role="group" aria-label={kind + ' chart of ' + seriesNames.join(', ') + ' by ' + xLabel}>
    <ChartContainer config={chartConfig} className="analytical-chart-canvas">{plot}</ChartContainer>
    {kind === 'donut' && showLegend && <ul className="analytical-chart-legend">{rows.map((row, index) =>
      <li key={row.category}><span className="analytical-chart-swatch" style={{ backgroundColor: seriesColors[index % seriesColors.length] }}/>
        <span>{row.category}</span><strong>{exactTooltipValues ? row.rawValues[0] : formatChartNumber(row.values[0])}</strong></li>)}</ul>}
    {kind !== 'donut' && exactTooltipValues && showLegend && <ul className="analytical-chart-legend">{series.map(item =>
      <li key={item.key}><span className="analytical-chart-swatch" style={{ backgroundColor: item.color }}/>{item.name}</li>)}</ul>}
    {kind !== 'donut' && <p className="analytical-chart-axes">{xLabel}</p>}
  </div>;
}
