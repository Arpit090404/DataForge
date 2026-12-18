import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import Notebook from '../src/Notebook';
import '../src/tailwind.css';
import '../src/styles.css';

const timestamp = '2026-12-15T12:00:00Z';
const parameters = new URLSearchParams(location.search);
const interactions = parameters.has('interactions');
const dense = parameters.has('dense');
const pythonCompletions = parameters.has('python-completion');
const languageHelp = parameters.has('language-help');
const charts = parameters.has('chart');
const notebookSummary = parameters.has('notebook-summary');
const sqlChart = charts && parameters.has('clear-chart-output');
let chartOutput = sqlChart;
const count = charts ? 2 : pythonCompletions || languageHelp || notebookSummary ? 5 : interactions ? 199 : 200;
const chartExecution = {
  id: 'execution-sales', dataset_id: 'sales', operation_type: 'row_view', parameters: '{}', started_at: timestamp, completed_at: timestamp,
  status: 'succeeded', result_row_count: 3, error_summary: null, duckdb_version: '1.4.5', source_fingerprint: 'sales-content',
};
const chartPreview = {
  columns: [
    { id: 'c0', name: 'Week', data_type: 'BIGINT' },
    { id: 'c1', name: 'Sales', data_type: 'BIGINT' },
    { id: 'c2', name: 'Expenses', data_type: 'BIGINT' },
    { id: 'c3', name: 'Region', data_type: 'VARCHAR' },
  ],
  rows: [['1','10','2','North'],['2','20','4','West'],['3','15','7','South']],
};
let chartSettings: unknown = null;
const python = "def sample(amount: int):\n  # Estimate revenue\n  if amount > 2:\n    return 'revenue'\n  return 'refund'";
const sql = "SELECT product, sum(amount) AS revenue\nFROM sales\nWHERE amount > 10 AND region = 'West' -- review\nGROUP BY product";
const historyKey = 'dataforge-notebook-editor-fixture';
const saved = JSON.parse(sessionStorage.getItem(historyKey) ?? '{}') as Record<string, string>;
const calls: { command: string; args?: Record<string, unknown> }[] = [];
const blocks = Array.from({ length: count }, (_, index) => {
  const id = `cell-${index + 1}`;
  const text = index === 2;
  const language = index % 2 ? 'sql' : 'python';
  const source = language === 'python' ? python : interactions && index === 1 ? sql.replace('sum(amount)', 'sum(\n  amount\n)') : sql;
  const denseSource = dense ? Array.from({ length: 24 }, () => source).join(language === 'sql' ? ';\n' : '\n\n') : null;
  return { id, notebook_id: 'study', position: index, kind: text && !dense ? 'markdown' : 'code', language: text && !dense ? null : language,
    content: denseSource ?? saved[id] ?? (text ? '## Study notes' : index < 2 ? source : `${source}\n${language === 'python' ? '#' : '--'} Cell ${index + 1}`),
    ...charts && (index === 0 && sqlChart ? { kind: 'code', language: 'sql', content: sql } : { kind: 'result', language: null, content: '' }),
    ...notebookSummary && index === 4 && { kind: 'result', language: null, content: '' },
    execution_id: charts ? index === 0 ? sqlChart ? null : chartExecution.id : 'execution-too-large' :
      notebookSummary && index === 4 ? chartExecution.id : null, created_at: timestamp, updated_at: timestamp };
});
let activeRun: unknown = null;
let catalogGeneration = 0;
let delayedSchema: (() => void) | undefined;
let delayedPython: (() => void) | undefined;
let delayedSymbol: (() => void) | undefined;
let delayedSummary: (() => void) | undefined;
let holdSummary = false;
let summaryRevision = 0;
let kernelStatus = pythonCompletions || languageHelp ? 'stopped' : 'idle';
let kernelGeneration: string | null = notebookSummary ? 'summary-first' : null;
let observedKernelGeneration: string | null = null;
const catalogProject = 'editor-fixture';
const salesColumns = () => catalogGeneration === 0
  ? [{ name: 'customer_id', data_type: 'BIGINT' }, { name: 'net_revenue', data_type: 'DECIMAL(12,2)' }, { name: 'order "total"', data_type: 'DOUBLE' }]
  : [{ name: 'customer_id', data_type: 'BIGINT' }, { name: 'gross_revenue', data_type: 'DECIMAL(12,2)' }, { name: 'order "total"', data_type: 'DOUBLE' }];
const title = 'Notebook editor verification';
const summary = { id: 'study', title, updated_at: timestamp, block_count: blocks.length };
const otherSummary = { id: 'other-study', title: 'Other notebook', updated_at: timestamp, block_count: 1 };

const ipynb = parameters.has('ipynb');
let ipynbImportRequests = 0;
const importedSummary = { id: 'ipynb-imported', title: 'Imported α notebook', updated_at: timestamp, block_count: 3 };
const importedBlocks = [
  { kind: 'markdown', language: null, content: '# Unicode 東京\n' },
  { kind: 'code', language: 'python', content: 'for α in range(2):\n    print(α)\n' },
  { kind: 'code', language: 'sql', content: "SELECT '東京';\n" },
].map((block, position) => ({
  ...block, id: 'imported-' + position, position, notebook_id: importedSummary.id,
  execution_id: null, created_at: timestamp, updated_at: timestamp,
}));
const fixture = {
  calls, blocks, initialCount: count, finishSql: undefined as (() => void) | undefined,
  finishPython: undefined as (() => void) | undefined,
  finishRestart: undefined as (() => void) | undefined,
  schemaPending: () => Boolean(delayedSchema),
  pythonPending: () => Boolean(delayedPython),
  symbolPending: () => Boolean(delayedSymbol),
  releaseSymbol: () => { delayedSymbol?.(); delayedSymbol = undefined; },
  summaryPending: () => Boolean(delayedSummary),
  holdNextSummary: () => { holdSummary = true; },
  releaseSummary: () => { delayedSummary?.(); delayedSummary = undefined; },
  observedKernelGeneration: () => observedKernelGeneration,
  releasePython: () => { delayedPython?.(); delayedPython = undefined; },
  setKernel: (status: string, generation: string | null) => { kernelStatus = status; kernelGeneration = generation; },
  releaseSchema: () => { delayedSchema?.(); delayedSchema = undefined; },
};
Object.assign(window, { notebookEditorFixture: fixture });
Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  async invoke(command: string, args?: Record<string, unknown>) {
    if (command !== 'notebook_python_status' && command !== 'active_execution') calls.push({ command, args });
    switch (command) {

      case 'import_notebook_ipynb_v1':
        if (!ipynb || args?.projectId !== catalogProject) throw new Error('Unexpected Jupyter import scope');
        ipynbImportRequests++;
        if (ipynbImportRequests === 1) return null;
        if (ipynbImportRequests === 2) throw { code: 'notebook_ipynb_invalid', message: 'Invalid Jupyter notebook fixture.' };
        return { notebook_id: importedSummary.id, imported_cells: 3, omissions: ['Unsupported raw cell 4'] };
      case 'export_notebook_ipynb_v1':
        if (!ipynb || args?.projectId !== catalogProject || args.notebookId !== importedSummary.id) throw new Error('Unexpected Jupyter export scope');
        return { exported_cells: 3, omissions: ['Chart block omitted'] };
      case 'list_notebooks': return notebookSummary ? [summary, otherSummary] : ipynb && ipynbImportRequests > 2 ? [summary, importedSummary] : [summary];
      case 'get_notebook': return structuredClone(ipynb && args?.id === importedSummary.id
        ? { ...importedSummary, created_at: timestamp, blocks: importedBlocks } : notebookSummary && args?.id === otherSummary.id ?
        { ...otherSummary, created_at: timestamp, blocks: [{ ...blocks[2], id: 'other-cell', notebook_id: otherSummary.id, position: 0 }] } :
        { ...summary, created_at: timestamp, blocks });
      case 'close_notebook_python': return;
      case 'notebook_output_usage': return { total_bytes: 0, reclaimable_bytes: 0, reclaimable_blobs: 0 };
      case 'list_executions': return charts ? [
        sqlChart ? { ...chartExecution, operation_type: 'sql', parameters: JSON.stringify({ code_block_id: 'cell-1', sql }) } : chartExecution,
        { ...chartExecution, id: 'execution-too-large', result_row_count: 81 },
      ] : notebookSummary ? [chartExecution] : [];
      case 'list_audits_for_notebook_v1': return [];
      case 'get_notebook_code_outputs': return chartOutput ? [{
        block_id: 'cell-1', execution_id: chartExecution.id, kind: 'sql', code: sql, status: 'succeeded',
        value: { ...chartPreview, has_more: false, total_rows: chartPreview.rows.length },
      }] : [];
      case 'clear_notebook_code_outputs':
        if (!sqlChart || args?.id !== 'study' || args?.blockId !== 'cell-1') throw new Error('Unexpected chart output clear');
        chartOutput = false;
        return;
      case 'add_notebook_chart_v1': {
        if (args?.executionId === 'execution-too-large') throw { message: 'Charts require a complete result with at most 80 rows.' };
        if (!charts || args?.notebookId !== 'study' || args.executionId !== chartExecution.id || args.sourceBlockId !== 'cell-1') {
          throw new Error('Unexpected chart source binding');
        }
        const block = { id: 'chart-1', notebook_id: 'study', position: 1, kind: 'chart', content: '',
          language: null, execution_id: chartExecution.id, created_at: timestamp, updated_at: timestamp };
        blocks.splice(1, 0, block);
        return structuredClone(block);
      }
      case 'save_notebook_chart_v1': case 'get_notebook_chart_v1':
        if (!charts || args?.notebookId !== 'study' || args.blockId !== 'chart-1') throw new Error('Unexpected chart scope');
        if (command === 'save_notebook_chart_v1') chartSettings = structuredClone(args.config);
        return structuredClone({ schema_version: 1, preview: chartPreview, config: chartSettings,
          source: { execution_id: chartExecution.id, source_block_id: 'cell-1', preview_hash: 'sales-chart-snapshot', capture: 'saved',
            current: sqlChart ? chartOutput : !parameters.has('stale'), source_fingerprint: 'sales-content' } });
      case 'python_environments': return [{ path: 'fixture-python', version: '3.13' }];
      case 'notebook_python_status':
        if (notebookSummary && args?.notebookId === otherSummary.id) return { status: 'stopped', python: null, environment: null, generation: null };
        observedKernelGeneration = kernelGeneration;
        return { status: kernelStatus, python: '3.13', environment: 'fixture-python', generation: kernelGeneration };
      case 'restart_notebook_python':
        if (notebookSummary) {
          await new Promise<void>(resolve => { fixture.finishRestart = resolve; });
          fixture.finishRestart = undefined;
        }
        kernelGeneration = 'second';
        return;
      case 'notebook_python_completion_v1': {
        if (!(pythonCompletions || languageHelp) || args?.projectId !== catalogProject || args.notebookId !== 'study' || args.python !== 'fixture-python') {
          throw new Error('Unexpected Python completion scope');
        }
        const generation = kernelGeneration;
        if (kernelStatus !== 'idle' || args.generation !== generation) return { generation: null, items: [] };
        const prefix = typeof args.prefix === 'string' ? args.prefix : '';
        if (prefix === 'stale_') await new Promise<void>(resolve => { delayedPython = resolve; });
        const values = args.mode === 'members' && args.target === 'model'
          ? [['fit', 'method'], ['score', 'property']]
          : args.mode === 'columns' && args.target === 'sales' ? [['Gross sales', 'column']]
          : args.mode === 'names' ? [['run_forecast', 'variable'], ['math_module', 'module'],
            [generation === 'first' ? 'stale_generation' : 'fresh_generation', 'variable']] : [];
        return { generation, items: values.filter(([name]) => name.startsWith(prefix)).map(([name, kind]) => ({ name, kind })) };
      }
      case 'notebook_python_symbol_v1': {
        if (!languageHelp || args?.projectId !== catalogProject || args.notebookId !== 'study' || args.python !== 'fixture-python') {
          throw new Error('Unexpected Python symbol scope');
        }
        const generation = kernelGeneration;
        if (kernelStatus !== 'idle' || args.generation !== generation) return { generation: null, symbol: null };
        if (args.target !== 'model' || !['fit', 'pending'].includes(String(args.name))) return { generation, symbol: null };
        if (args.name === 'pending') await new Promise<void>(resolve => { delayedSymbol = resolve; });
        return { generation, symbol: {
          name: args.name,
          parameters: [
            { name: 'features', kind: 'positional_or_keyword', optional: false },
            { name: 'weight', kind: 'keyword_only', optional: true },
          ],
          documentation: args.name === 'fit' ? 'Fit the fixture model using the supplied features.' : 'Obsolete fixture documentation.',
        } };
      }
      case 'notebook_python_variables_v1': {
        if (!notebookSummary || args?.projectId !== catalogProject || args.notebookId !== 'study' || args.python !== 'fixture-python') {
          throw new Error('Unexpected Python variable scope');
        }
        const generation = kernelGeneration;
        if (kernelStatus !== 'idle' || args.generation !== generation) return { generation: null, variables: [], truncated: false };
        const waiting = holdSummary;
        const revision = summaryRevision;
        if (waiting) {
          holdSummary = false;
          await new Promise<void>(resolve => { delayedSummary = resolve; });
        }
        const first = waiting ? 'obsolete_summary' : generation === 'summary-second' ? 'new_generation' : revision ? 'after_execution' : 'before_execution';
        const variables = [
          { name: first, type_name: 'int', scalar: '42', length: null, dimensions: null },
          { name: 'pinned_frame', type_name: 'DataFrame', scalar: null, length: null, dimensions: [12, 4] },
          { name: 'safe_list', type_name: 'list', scalar: null, length: 7, dimensions: null },
          ...Array.from({ length: 37 }, (_, index) => ({
            name: 'fixture_var_' + index, type_name: 'str', scalar: '<script>literal</script>', length: null, dimensions: null,
          })),
        ];
        return { generation, variables, truncated: true };
      }
      case 'run_notebook_python': {
        if (!notebookSummary || args?.notebookId !== 'study') throw new Error('Unexpected fixture Python execution');
        activeRun = args.executionId;
        await new Promise<void>(resolve => { fixture.finishPython = resolve; });
        fixture.finishPython = undefined;
        activeRun = null;
        summaryRevision++;
        kernelStatus = 'idle';
        return { execution_id: args.executionId, status: 'succeeded', count: 1, outputs: [{ kind: 'stdout', text: 'Fixture output' }], duration_ms: 2, python: '3.13' };
      }
      case 'active_execution': return activeRun;
      case 'sql_completion_catalog_v1':
        if (args?.projectId !== catalogProject) throw new Error('Unexpected catalog scope');
        return { project_id: catalogProject, relations: [
          { name: 'sales', kind: 'table', schema_key: 'sales:' + catalogGeneration, columns: salesColumns() },
          { name: 'Archived Sales', kind: 'view', schema_key: 'archive', columns: [{ name: 'snapshot_id', data_type: 'BIGINT' }] },
          { name: 'Pending Sales', kind: 'table', schema_key: 'pending:' + catalogGeneration, columns: null },
        ], truncated: false };
      case 'sql_completion_schema_v1': {
        const key = args?.schemaKey;
        if (args?.projectId !== catalogProject || (key !== 'pending:0' && key !== 'pending:1')) throw new Error('Unexpected schema scope');
        if (key === 'pending:0') await new Promise<void>(resolve => { delayedSchema = resolve; });
        return { project_id: catalogProject, schema_key: key, columns: [
          { name: key === 'pending:0' ? 'obsolete_pending_id' : 'current_pending_id', data_type: 'BIGINT' },
        ] };
      }
      case 'run_notebook_sql': {
        activeRun = args?.executionId;
        await new Promise<void>(resolve => { fixture.finishSql = resolve; });
        fixture.finishSql = undefined;
        activeRun = null;
        return {
          execution: { id: args?.executionId, status: 'succeeded', parameters: '{}', operation_type: 'sql' },
          columns: [], rows: [], total_rows: 0, has_more: false,
        };
      }
      case 'update_block': {
        const block = blocks.find(item => item.id === args?.id);
        if (!block || typeof args?.content !== 'string') throw new Error('Invalid fixture update');
        block.content = args.content;
        saved[block.id] = block.content;
        sessionStorage.setItem(historyKey, JSON.stringify(saved));
        return structuredClone(block);
      }
      case 'add_block': {
        if (blocks.length >= 200) throw new Error('Fixture cell limit reached');
        const reference = blocks.findIndex(block => block.id === args?.relativeTo);
        const position = reference + (args?.placement === 'before' ? 0 : 1);
        const block = { id: `inserted-${calls.length}`, notebook_id: 'study', position, kind: 'markdown', language: null,
          content: '', execution_id: null, created_at: timestamp, updated_at: timestamp };
        blocks.splice(position, 0, block);
        return structuredClone(block);
      }
      case 'delete_block': {
        blocks.splice(blocks.findIndex(block => block.id === args?.id), 1);
        return;
      }
      default: throw new Error(`Unexpected fixture command: ${command}`);
    }
  },
} });

function Fixture() {
  const [active, setActive] = useState(true);
  const [open, setOpen] = useState(false);
  const [catalogRevision, setCatalogRevision] = useState(0);
  return <>
    {parameters.has('sql-completion') && <button id="change-catalog" type="button" onClick={() => {
      catalogGeneration += 1;
      setCatalogRevision(catalogGeneration);
    }}>Refresh fixture catalog</button>}
    <button type="button" id="switch-mode" onClick={() => setActive(value => !value)}>Switch fixture mode</button>
    <main style={{ height: 'calc(100vh - 32px)', minHeight: 0, display: active ? 'flex' : 'none', flexDirection: 'column' }}>
      <Notebook active={active} onDirtyChange={() => {}} onResultsChange={() => {}}
        projectId={catalogProject} projectName="Editor fixture" catalogRevision={catalogRevision}
        sources={[{ id: 'sales', name: 'sales', status: 'ready' }]}
        auditReportOpen={open} setAuditReportOpen={setOpen} />
    </main>
  </>;
}

const root = createRoot(document.getElementById('root')!);
if (parameters.has('standalone')) {
  // Keep this import optional when measuring the original textarea checkout.
  const url = '/src/components/CodeEditor.tsx';
  const { CodeEditor, CodePreview } = await import(/* @vite-ignore */ url) as typeof import('../src/components/CodeEditor');
  function StandaloneEditor() {
    const language = parameters.has('sql') ? 'sql' : 'python';
    const [source, setSource] = useState(language === 'sql' ? 'SELECT (' : python);
    return <>
      <CodeEditor source={source} language={language} label="Standalone code editor" onChange={setSource}/>
      <button type="button" id="after-editor">After editor</button>
      <div id="standalone-preview"><CodePreview source={source} language={language}/></div>
    </>;
  }
  root.render(<StandaloneEditor/>);
} else {
  root.render(<Fixture/>);
}
