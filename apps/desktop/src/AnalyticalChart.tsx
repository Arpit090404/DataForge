import { Area, AreaChart, Bar, BarChart, CartesianGrid, Cell, Line, LineChart, Pie, PieChart, XAxis, YAxis } from 'recharts';
import type { ResultPreview } from './ChatResultDelivery';
import { chartRows, formatChartNumber, validateChart, type AnalyticalChartSpec } from './analyticalCharts';
import { ChartContainer, ChartLegend, ChartLegendContent, ChartTooltip, ChartTooltipContent, type ChartConfig } from './components/ui/chart';

const seriesColor = 'var(--color-chart-1)';
const sliceColors = ['var(--color-chart-1)', 'var(--color-chart-2)', 'var(--color-chart-3)',
  'var(--color-chart-4)', 'var(--color-chart-5)'];

export function AnalyticalChart({ preview, config }: { preview: ResultPreview; config: AnalyticalChartSpec }) {
  const problem = validateChart(preview, config);
  if (problem) return <p className="inline-error" role="alert">{problem}</p>;
  const rows = chartRows(preview, config);
  const chartConfig = { value: { label: config.y_label || config.value, color: seriesColor } } satisfies ChartConfig;
  const tooltip = <ChartTooltip content={<ChartTooltipContent formatter={(value, _name, item) =>
    <span className="tabular-nums">{String((item.payload as { category?: unknown } | undefined)?.category ?? '')} · {formatChartNumber(Number(value))}</span>}/>}/>;
  const axis = { tickLine: false, axisLine: false, tickMargin: 8 };
  const cartesian = config.kind === 'bar' ? <BarChart accessibilityLayer data={rows} margin={{ left: 4, right: 12, top: 8 }}>
    <CartesianGrid vertical={false}/>
    <XAxis dataKey="category" {...axis}/>
    <YAxis {...axis} width={48} tickFormatter={formatChartNumber} label={config.y_label ? { value: config.y_label, angle: -90, position: 'insideLeft' } : undefined}/>
    {tooltip}{config.show_legend && <ChartLegend content={<ChartLegendContent/>}/>}<Bar dataKey="value" fill="var(--color-value)" radius={3}/>
  </BarChart> : config.kind === 'line' ? <LineChart accessibilityLayer data={rows} margin={{ left: 4, right: 12, top: 8 }}>
    <CartesianGrid vertical={false}/><XAxis dataKey="category" {...axis}/>
    <YAxis {...axis} width={48} tickFormatter={formatChartNumber} label={config.y_label ? { value: config.y_label, angle: -90, position: 'insideLeft' } : undefined}/>
    {tooltip}{config.show_legend && <ChartLegend content={<ChartLegendContent/>}/>}<Line dataKey="value" stroke="var(--color-value)" strokeWidth={2} dot={false} isAnimationActive={false}/>
  </LineChart> : config.kind === 'area' ? <AreaChart accessibilityLayer data={rows} margin={{ left: 4, right: 12, top: 8 }}>
    <CartesianGrid vertical={false}/><XAxis dataKey="category" {...axis}/>
    <YAxis {...axis} width={48} tickFormatter={formatChartNumber} label={config.y_label ? { value: config.y_label, angle: -90, position: 'insideLeft' } : undefined}/>
    {tooltip}{config.show_legend && <ChartLegend content={<ChartLegendContent/>}/>}<Area dataKey="value" stroke="var(--color-value)" fill="var(--color-value)" fillOpacity={0.18} isAnimationActive={false}/>
  </AreaChart> : <PieChart accessibilityLayer>
    {tooltip}<Pie data={rows} dataKey="value" nameKey="category" innerRadius="55%" outerRadius="78%" stroke="var(--color-app-bg)" isAnimationActive={false}>
      {rows.map((row, index) => <Cell key={row.category} fill={sliceColors[index % sliceColors.length]}/>)}
    </Pie>
  </PieChart>;
  return <div className="analytical-chart" role="img" aria-label={`${config.kind} chart of ${config.value} by ${config.category}`}>
    <ChartContainer config={chartConfig} className="analytical-chart-canvas">{cartesian}</ChartContainer>
    {config.kind === 'donut' && config.show_legend && <ul className="analytical-chart-legend">{rows.map((row, index) =>
      <li key={row.category}><span className="analytical-chart-swatch" style={{ backgroundColor: sliceColors[index % sliceColors.length] }}/>
        <span>{row.category}</span><strong>{formatChartNumber(row.value)}</strong></li>)}</ul>}
    {config.kind !== 'donut' && <p className="analytical-chart-axes">{config.x_label || config.category}</p>}
  </div>;
}
