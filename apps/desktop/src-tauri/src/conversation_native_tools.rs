use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{chart::{self, ChartSpec}, connected, grants::ProjectSession, summary};
use crate::{analytics::{self, AnalyticsControl, AnalyticsRequest, AnalyticsResult, ResultColumn, ResultColumnRole},
    error, named_results, now, source_schema, storage_error, Result};

const PREVIEW_BYTES: usize = 48 * 1024;
const MAX_TOOL_ARGUMENT_BYTES: usize = 12 * 1024;
const MAX_PER_TURN: i64 = 8;
const MAX_ARTIFACTS: i64 = 100;

const DATASETS: &str = "dataforge_list_datasets";
const DESCRIBE: &str = "dataforge_describe_dataset";
const QUERY: &str = "dataforge_query";
const RESULTS: &str = "dataforge_list_results";
const CHART: &str = "dataforge_create_chart";

pub(crate) const INSTRUCTIONS: &str = "Use DataForge's typed analytics for registered data. Describe a mentioned dataset_id directly, or list datasets to find one. \
    Query its verified revision. For requested charts, use dataforge_create_chart for inline interactive output. \
    Keep registered analysis on that typed path. Use SVG and file links only for an explicitly requested export.\n\n\
    For follow-ups, find and reuse matching saved executions and charts through dataforge_list_results. Redisplay the chart or change its specification against the same data. \
    A dataset-only clarification changes the source for the referenced analysis; retain its measure, grouping and visualization unless the user changes them. \
    Treat earlier user messages supplied for continuity as context without repeating their actions. Clarify genuine ambiguity.\n\n\
    Use the fewest queries that answer the question. Combine measures and compatible grouping dimensions in one query. \
    Publish results inline when they add distinct value; when the query tool offers supporting presentation, use it for intermediate evidence. \
    Treat tool_rows_omitted as a limit on what you received, separate from has_more or preview_truncated on the saved result.\n\n\
    Lead with the business takeaway and why it matters. Answer simple questions directly. For interpretation or advice, highlight the strongest findings, \
    use one concise comparison table when useful, and use charts for meaningful comparisons or trends. Avoid repeating the same figures in several displays. \
    Give practical, prioritized actions and how to measure them against a baseline. Separate observed facts from interpretation and recommendations, and label proposed tests as hypotheses. \
    Compare like with like: separate mix and scale from performance, and keep claims at the level measured. \
    Limit causal, growth, and profit claims to the evidence. Use currency only when established. \
    Identify missing costs, margins, time periods, or other gaps that affect conclusions, and say which metrics would need to be collected.";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Presentation {
    #[default]
    Inline,
    Supporting,
}

impl Presentation {
    fn is_inline(&self) -> bool { *self == Self::Inline }
}

#[derive(Deserialize, Serialize)]
struct Preview {
    schema_version: u32,
    columns: Vec<ResultColumn>,
    rows: Vec<Vec<Option<String>>>,
    has_more: bool,
    preview_truncated: bool,
    #[serde(default, skip_serializing_if = "Presentation::is_inline")]
    presentation: Presentation,
}

#[derive(Serialize)]
pub(crate) struct NativeResult {
    id: String,
    turn_id: String,
    execution_id: String,
    dataset_id: String,
    dataset_name: String,
    named_result_id: Option<String>,
    source_result_id: Option<String>,
    source_fingerprint: String,
    title: String,
    preview: Preview,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    column_roles: BTreeMap<String, ResultColumnRole>,
    chart: Option<ChartSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DatasetArgs { dataset_id: String }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryArgs {
    dataset_id: String,
    source_fingerprint: String,
    title: String,
    request: AnalyticsRequest,
    #[serde(default)]
    presentation: Presentation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChartArgs {
    result_id: Option<String>,
    named_result_id: Option<String>,
    chart_id: Option<String>,
    title: Option<String>,
    chart: Option<ChartSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS conversation_native_results (
        id TEXT PRIMARY KEY,
        turn_id TEXT NOT NULL REFERENCES conversation_turns(id) ON DELETE CASCADE,
        execution_id TEXT REFERENCES executions(id),
        source_result_id TEXT REFERENCES conversation_native_results(id) ON DELETE CASCADE,
        named_result_id TEXT REFERENCES named_results(id) ON DELETE CASCADE,
        dataset_name TEXT,
        preview_json TEXT CHECK(length(CAST(preview_json AS BLOB))<=49152),
        chart_json TEXT CHECK(length(CAST(chart_json AS BLOB))<=1024),
        title TEXT NOT NULL CHECK(length(CAST(title AS BLOB))<=120),
        created_at TEXT NOT NULL,
        CHECK (
          (source_result_id IS NULL AND execution_id IS NOT NULL AND dataset_name IS NOT NULL
            AND preview_json IS NOT NULL AND (named_result_id IS NULL)=(chart_json IS NULL))
          OR (source_result_id IS NOT NULL AND execution_id IS NULL AND named_result_id IS NULL
            AND dataset_name IS NULL AND preview_json IS NULL AND chart_json IS NOT NULL)
        )
    );
    CREATE INDEX IF NOT EXISTS conversation_native_results_turn ON conversation_native_results(turn_id);")
        .map_err(|_| storage_error())
}

pub(crate) fn specs() -> Value {
    fn object(fields: Value, required: &[&str]) -> Value {
        json!({"type":"object","properties":fields,"required":required,"additionalProperties":false})
    }
    fn tool(name: &str, description: &str, schema: Value) -> Value {
        json!({"type":"function","name":name,"description":description,"inputSchema":schema,"deferLoading":false})
    }
    let text = json!({"type":"string"});
    let names = json!({"type":"array","items":{"type":"string"},"maxItems":3});
    let sort = object(json!({"column":text,"direction":{"enum":["asc","desc"]},"nulls":{"enum":["first","last"]}}),
        &["column","direction","nulls"]);
    let aggregation = object(json!({"op":{"enum":["count","sum","average","min","max","distinct_count"]},
        "column":{"type":["string","null"]},"alias":text}), &["op","column","alias"]);
    let request = object(json!({"kind":{"enum":["rows","group"]},"group_by":names,
        "aggregations":{"type":"array","items":aggregation,"maxItems":6},
        "sort":{"type":"array","items":sort,"maxItems":3},"limit":{"type":"integer","minimum":1,"maximum":80},
        "offset":{"type":"integer","minimum":0}}), &["kind","limit"]);
    let chart = object(json!({"schema_version":{"const":1},"kind":{"enum":["bar","line","area","donut"]},
        "category":text,"value":text,"x_label":text,"y_label":text,"show_legend":{"type":"boolean"}}),
        &["schema_version","kind","category","value","x_label","y_label","show_legend"]);
    json!([
        tool(DATASETS, "List the active project's registered datasets. Use DataForge tools for analytical results and inline charts.", object(json!({}), &[])),
        tool(DESCRIBE, "Read the registered dataset schema and revision token before querying it.", object(json!({"dataset_id":text}), &["dataset_id"])),
        tool(QUERY, "Run read-only typed DuckDB rows or grouped summaries on one registered revision. Combine totals, distinct counts, and other measures in one grouped query when useful. Every result is saved with provenance. Set presentation to 'supporting' for expandable intermediate evidence; inline is the default for useful results. Use dataforge_create_chart for an interactive chart.",
            object(json!({"dataset_id":text,"source_fingerprint":text,"title":text,"request":request,
                "presentation":{"enum":["inline","supporting"]}}), &["dataset_id","source_fingerprint","title","request"])),
        tool(RESULTS, "Find saved charts, query results and published Session Results. Reuse the matching chart or result for a follow-up without running another query.",
            object(json!({}), &[])),
        tool(CHART, "Render an interactive chart directly in Chat. Pass chart_id alone to show a saved chart again, or add a replacement chart specification to transform it with the same data. For a new chart pass result_id or named_result_id, title and chart using exact saved columns. Choose exactly one ID.",
            object(json!({"chart_id":text,"result_id":text,"named_result_id":text,"title":text,"chart":chart}), &[]))
    ])
}

pub(crate) fn read_only(tool: &str) -> bool {
    matches!(tool, DATASETS | DESCRIBE | RESULTS)
}

fn args<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| error("native_tool_arguments", "The DataForge tool arguments are invalid. Use the advertised schema."))
}

fn parsed_id(id: &str) -> Result<()> {
    if !Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id) {
        return Err(error("native_tool_arguments", "Use an exact identifier returned by a DataForge tool."));
    }
    Ok(())
}

fn title(value: String) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 120 || value.chars().any(char::is_control) {
        return Err(error("native_tool_arguments", "The result title must be 1 to 120 bytes without control characters."));
    }
    Ok(trimmed.into())
}

fn check_cancel(cancel: &impl Fn() -> bool) -> Result<()> {
    if cancel() { return Err(error("cancelled", "The analytical operation was cancelled.")); }
    Ok(())
}

fn available(conn: &Connection, conversation_id: &str, turn_id: &str) -> Result<()> {
    let active: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM conversation_turns t
        JOIN conversation_native_turns n ON n.turn_id=t.id
        WHERE t.conversation_id=?1 AND t.id=?2 AND t.status='running' AND n.native_turn_id IS NOT NULL)",
        params![conversation_id, turn_id], |row| row.get(0)).map_err(|_| storage_error())?;
    if !active { return Err(error("native_tool_turn", "This tool requires the active native Chat turn.")); }
    Ok(())
}

fn capacity(conn: &Connection, conversation_id: &str, turn_id: &str) -> Result<()> {
    let (total, current): (i64, i64) = conn.query_row("SELECT count(*),coalesce(sum(r.turn_id=?2),0)
        FROM conversation_native_results r JOIN conversation_turns t ON t.id=r.turn_id
        WHERE t.conversation_id=?1", params![conversation_id, turn_id],
        |row| Ok((row.get(0)?,row.get(1)?))).map_err(|_| storage_error())?;
    if total >= MAX_ARTIFACTS || current >= MAX_PER_TURN {
        return Err(error("native_tool_limit", "The saved native result limit was reached."));
    }
    Ok(())
}

fn owner_conn(owner: &ProjectSession, conversation_id: &str) -> Result<Connection> {
    let conn = connected(owner.path(), owner.project_id())?;
    summary(&conn, owner.project_id(), conversation_id)?;
    Ok(conn)
}

fn datasets(conn: &Connection) -> Result<Value> {
    let mut stmt = conn.prepare("SELECT id,name,substr(fingerprint,1,64),size_bytes FROM datasets
        ORDER BY registered_at DESC,id LIMIT 64").map_err(|_| storage_error())?;
    let rows = stmt.query_map([], |row| Ok(json!({
        "dataset_id": row.get::<_, String>(0)?,
        "name": row.get::<_, String>(1)?.chars().take(120).collect::<String>(),
        "source_fingerprint": row.get::<_, String>(2)?,
        "size_bytes": row.get::<_, u64>(3)?,
    }))).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    Ok(json!({"datasets":rows}))
}

fn describe(conn: &Connection, id: &str, cancel: &impl Fn() -> bool) -> Result<Value> {
    parsed_id(id)?;
    let source: Option<(String, String, String, u64)> = conn.query_row(
        "SELECT name,path,fingerprint,size_bytes FROM datasets WHERE id=?1", [id],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
    ).optional().map_err(|_| storage_error())?;
    let (name, path, fingerprint, size) = source.ok_or_else(|| error("dataset_missing", "This dataset is not registered in the active project."))?;
    let columns = match source_schema::cached(conn, id, &fingerprint)? {
        Some(Some(columns)) => {
            let file = File::open(&path).map_err(|_| error("source_unreadable", "The registered source could not be opened."))?;
            let metadata = file.metadata().map_err(|_| error("source_unreadable", "The registered source could not be inspected."))?;
            if !metadata.is_file() || size > analytics::MAX_SOURCE_BYTES || metadata.len() != size ||
                crate::hash_reader(BufReader::new(file).take(size + 1), || check_cancel(cancel))? != fingerprint {
                return Err(error("file_changed", "The registered source revision changed. Inspect it again before querying."));
            }
            Some(columns)
        }
        Some(None) => None,
        None => {
            let file = File::open(path).map_err(|_| error("source_unreadable", "The registered source could not be opened."))?;
            let raw = source_schema::probe(file, size, &fingerprint, || check_cancel(cancel))?;
            raw.as_deref().and_then(source_schema::parse)
        }
    };
    let columns = columns.ok_or_else(|| error("source_schema_unavailable", "A bounded schema is unavailable for the registered revision."))?;
    Ok(json!({"dataset_id":id,"name":name,"source_fingerprint":fingerprint,"columns":columns}))
}

fn preview(result: AnalyticsResult, presentation: Presentation) -> Result<String> {
    let mut preview = Preview {
        schema_version: 1,
        preview_truncated: result.rows.len() > 80,
        columns: result.columns,
        rows: result.rows.into_iter().take(80).collect(),
        has_more: result.has_more,
        presentation,
    };
    loop {
        let text = serde_json::to_string(&preview).map_err(|_| storage_error())?;
        if text.len() <= PREVIEW_BYTES { return Ok(text); }
        preview.preview_truncated = true;
        if preview.rows.pop().is_none() { return Err(error("native_tool_limit", "The result is too wide to present in Chat.")); }
    }
}

const RESULT_FIELDS: &str = "SELECT a.id,a.turn_id,e.id,e.dataset_id,b.dataset_name,e.source_fingerprint,
    a.title,b.preview_json,a.chart_json,b.named_result_id,a.source_result_id,
    CASE WHEN e.operation_type='group' THEN e.parameters END
    FROM conversation_native_results a JOIN conversation_turns t ON t.id=a.turn_id
    JOIN conversation_native_results b ON b.id=coalesce(a.source_result_id,a.id)
    JOIN conversation_turns origin ON origin.id=b.turn_id AND origin.conversation_id=t.conversation_id
    JOIN executions e ON e.id=b.execution_id
    WHERE t.conversation_id=?1 AND e.status='succeeded'
      AND e.project_id=(SELECT id FROM project LIMIT 1)
      AND (b.named_result_id IS NULL OR EXISTS(
        SELECT 1 FROM named_results n JOIN code_output_blobs payload ON payload.hash=n.payload_hash
        WHERE n.id=b.named_result_id AND n.deleted_at IS NULL AND n.project_id=e.project_id AND n.execution_id=e.id
      ))";

fn read_result(row: &rusqlite::Row<'_>) -> rusqlite::Result<NativeResult> {
    fn decode<T: DeserializeOwned>(index: usize, text: String) -> rusqlite::Result<T> {
        serde_json::from_str(&text).map_err(|cause| rusqlite::Error::FromSqlConversionFailure(index,
            rusqlite::types::Type::Text, Box::new(cause)))
    }
    let preview: Preview = decode(7,row.get(7)?)?;
    // Historical previews are still usable when optional presentation metadata cannot be recovered.
    let request = row.get::<_,Option<String>>(11)?
        .and_then(|raw| serde_json::from_str::<AnalyticsRequest>(&raw).ok());
    let column_roles = request.into_iter().flat_map(|request| preview.columns.iter().filter_map(move |column|
        request.group_column_role(&column.name).map(|role| (column.name.clone(), role))
    )).collect();
    Ok(NativeResult {
        id:row.get(0)?, turn_id:row.get(1)?, execution_id:row.get(2)?, dataset_id:row.get(3)?,
        dataset_name:row.get(4)?, source_fingerprint:row.get(5)?, title:row.get(6)?,
        preview,
        column_roles,
        chart:row.get::<_,Option<String>>(8)?.map(|raw| decode(8,raw)).transpose()?,
        named_result_id:row.get(9)?,
        source_result_id:row.get(10)?,
    })
}

fn by_id(conn: &Connection, conversation_id: &str, id: &str) -> Result<NativeResult> {
    conn.query_row(&format!("{RESULT_FIELDS} AND a.id=?2"), params![conversation_id,id], read_result)
        .optional().map_err(|_| storage_error())?.ok_or_else(|| error("native_result_missing", "That saved result is unavailable in this conversation."))
}

pub(crate) fn list(owner: &ProjectSession, conversation_id: &str) -> Result<Vec<NativeResult>> {
    let _scope = owner.guard()?;
    let conn = owner_conn(owner, conversation_id)?;
    let mut stmt = conn.prepare(&format!("{RESULT_FIELDS} ORDER BY t.sequence,a.created_at,a.id LIMIT {MAX_ARTIFACTS}"))
        .map_err(|_| storage_error())?;
    let rows = stmt.query_map([conversation_id], read_result).map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    Ok(rows)
}

fn summaries(conn: &Connection, conversation_id: &str) -> Result<Value> {
    let mut stmt = conn.prepare(&format!("{RESULT_FIELDS} AND a.chart_json IS NULL ORDER BY t.sequence DESC,a.created_at DESC LIMIT 16"))
        .map_err(|_| storage_error())?;
    let rows = stmt.query_map([conversation_id], read_result).map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    let mut stmt = conn.prepare(&format!("{RESULT_FIELDS} AND a.chart_json IS NOT NULL ORDER BY t.sequence DESC,a.created_at DESC LIMIT 16"))
        .map_err(|_| storage_error())?;
    let charts = stmt.query_map([conversation_id], read_result).map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    let named = named_results::completion_metadata(conn,None,12,2048)?;
    Ok(json!({"charts":charts.iter().map(chart_summary).collect::<Vec<_>>(),"results":rows.into_iter().map(|row|json!({
        "result_id":row.id,"title":row.title,"dataset_name":row.dataset_name,
        "dataset_id":row.dataset_id,"source_fingerprint":row.source_fingerprint,
        "columns":row.preview.columns.iter().take(16).collect::<Vec<_>>(),"has_more":row.preview.has_more,
        "preview_truncated":row.preview.preview_truncated,"presentation":row.preview.presentation
    })).collect::<Vec<_>>(),"named_results":named.into_iter().filter_map(|entry|Some(json!({
        "named_result_id":entry.id,"name":entry.name,"columns":entry.columns?
    }))).collect::<Vec<_>>()}))
}

fn chart_summary(saved: &NativeResult) -> Value {
    let result_id = saved.source_result_id.as_deref().filter(|_| saved.named_result_id.is_none());
    json!({"chart_id":saved.id,"result_id":result_id,"named_result_id":saved.named_result_id,
        "execution_id":saved.execution_id,"dataset_id":saved.dataset_id,"dataset_name":saved.dataset_name,
        "source_fingerprint":saved.source_fingerprint,"title":saved.title,"chart":saved.chart})
}

fn validate_chart(config: &ChartSpec, saved: &NativeResult) -> Result<()> {
    if saved.preview.preview_truncated {
        return Err(error("native_chart_truncated", "The stored preview is truncated. Run a narrower query before charting it."));
    }
    let raw = serde_json::to_string(&saved.preview).map_err(|_| storage_error())?;
    chart::validate_native_preview(config, &raw, saved.preview.has_more)
}

fn named_preview(conn: &Connection, id: &str, config: &ChartSpec) -> Result<(String, String, String)> {
    parsed_id(id)?;
    if named_results::completion_metadata(conn,Some(id),1,source_schema::MAX_SCHEMA_BYTES)?.is_empty() {
        return Err(error("native_result_missing", "That published result is unavailable in the active project."));
    }
    let alias = format!("result_{}", id.replace('-', ""));
    let (published, table) = named_results::resolve(conn, &alias)?;
    // The existing reader accepts names and generated aliases. Enforce the exact requested ID.
    if published.id != id { return Err(error("native_result_missing", "That published result is unavailable.")); }
    let preview = Preview { schema_version:1, columns:table.columns, rows:table.rows,
        has_more:false, preview_truncated:false, presentation:Presentation::Inline };
    if preview.rows.len() > 80 {
        return Err(error("native_chart_truncated", "This saved result exceeds the chart row limit."));
    }
    let preview = serde_json::to_string(&preview).map_err(|_| storage_error())?;
    if preview.len() > PREVIEW_BYTES {
        return Err(error("native_chart_truncated", "This saved result exceeds the chart size limit."));
    }
    chart::validate_native_preview(config, &preview, false)?;
    Ok((published.execution_id,published.name.unwrap_or_else(|| "Session result".into()),preview))
}

pub(crate) fn save_chart(owner: &ProjectSession, conversation_id: &str, result_id: &str, config: ChartSpec) -> Result<NativeResult> {
    let _scope = owner.guard()?;
    let mut conn = owner_conn(owner, conversation_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let saved = by_id(&tx, conversation_id, result_id)?;
    if saved.chart.is_none() { return Err(error("native_result_missing", "Select an existing chart to edit.")); }
    validate_chart(&config, &saved)?;
    let raw = serde_json::to_string(&config).map_err(|_| storage_error())?;
    tx.execute("UPDATE conversation_native_results SET chart_json=?1 WHERE id=?2", params![raw,result_id])
        .map_err(|_| storage_error())?;
    let updated = by_id(&tx, conversation_id, result_id)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(updated)
}

pub(crate) fn call(owner: &ProjectSession, conversation_id: &str, turn_id: &str, tool: &str,
    arguments: Value, cancel: &(impl Fn() -> bool + Sync), control: &AnalyticsControl) -> Result<Value> {
    check_cancel(cancel)?;
    if arguments.to_string().len() > MAX_TOOL_ARGUMENT_BYTES {
        return Err(error("native_tool_arguments", "The DataForge tool arguments exceed the size limit."));
    }
    let mut conn = {
        let _scope = owner.guard()?;
        let conn = owner_conn(owner, conversation_id)?;
        available(&conn, conversation_id, turn_id)?;
        conn
    };
    if read_only(tool) {
        let output = match tool {
            DATASETS => { let _: EmptyArgs = args(arguments)?; datasets(&conn)? }
            DESCRIBE => { let input: DatasetArgs = args(arguments)?; describe(&conn, &input.dataset_id, cancel)? }
            RESULTS => { let _: EmptyArgs = args(arguments)?; summaries(&conn, conversation_id)? }
            _ => unreachable!(),
        };
        let _scope = owner.guard()?;
        check_cancel(cancel)?;
        available(&conn, conversation_id, turn_id)?;
        return Ok(output);
    }
    match tool {
        QUERY => {
            let input: QueryArgs = args(arguments)?;
            parsed_id(&input.dataset_id)?;
            let title = title(input.title)?;
            capacity(&conn, conversation_id, turn_id)?;
            let name: Option<String> = conn.query_row("SELECT name FROM datasets WHERE id=?1 AND fingerprint=?2",
                params![input.dataset_id,input.source_fingerprint], |row| row.get(0)).optional().map_err(|_| storage_error())?;
            let name = name.ok_or_else(|| error("file_changed","The registered source revision changed. Inspect it again before querying."))?;
            let execution_id = Uuid::new_v4().to_string();
            let result = analytics::run_native_analytics(owner.path(), &input.dataset_id, &input.source_fingerprint,
                input.request, control, execution_id.clone(), cancel)?;
            let raw = preview(result, input.presentation)?;
            let _scope = owner.guard()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
            check_cancel(cancel)?;
            available(&tx, conversation_id, turn_id)?;
            capacity(&tx, conversation_id, turn_id)?;
            let investigation = summary(&tx, owner.project_id(), conversation_id)?.investigation_id;
            let evidence_id = crate::evidence::record_in_tx(&tx, owner.path(), &investigation, &execution_id, None)?;
            tx.execute("INSERT INTO conversation_native_results(id,turn_id,execution_id,dataset_name,preview_json,title,created_at)
                VALUES(?1,?2,?1,?3,?4,?5,?6)", params![execution_id,turn_id,name,raw,title,now()])
                .map_err(|_| storage_error())?;
            let result = by_id(&tx, conversation_id, &execution_id)?;
            tx.commit().map_err(|_| storage_error())?;
            let mut bytes = 0;
            let rows = result.preview.rows.iter().take(8).take_while(|row| {
                bytes += serde_json::to_string(row).map_or(6145, |raw| raw.len());
                bytes <= 6144
            }).collect::<Vec<_>>();
            Ok(json!({"result_id":result.id,"execution_id":result.execution_id,"evidence_id":evidence_id,"title":result.title,
                "columns":result.preview.columns,"rows":rows,
                "has_more":result.preview.has_more,"preview_truncated":result.preview.preview_truncated,
                "presentation":result.preview.presentation,"saved_row_count":result.preview.rows.len(),
                "tool_rows_omitted":result.preview.rows.len()-rows.len()}))
        }
        CHART => {
            let input: ChartArgs = args(arguments)?;
            let _scope = owner.guard()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
            check_cancel(cancel)?;
            available(&tx, conversation_id, turn_id)?;
            capacity(&tx, conversation_id, turn_id)?;
            let id = Uuid::new_v4().to_string();
            let reuse = input.chart_id.is_some();
            match (input.result_id, input.named_result_id, input.chart_id) {
                (Some(source_id), None, None) | (None, None, Some(source_id)) => {
                    parsed_id(&source_id)?;
                    let saved = by_id(&tx, conversation_id, &source_id)?;
                    let (config, chart_title) = match (reuse, saved.chart.as_ref()) {
                        (true, Some(config)) => (input.chart.as_ref().unwrap_or(config),
                            input.title.map(title).transpose()?.unwrap_or_else(|| saved.title.clone())),
                        (false, None) => new_chart_fields(input.chart.as_ref(), input.title)?,
                        _ => return Err(error("native_tool_arguments", "Use chart_id for a saved chart or result_id for a saved query.")),
                    };
                    validate_chart(config, &saved)?;
                    let chart = serde_json::to_string(config).map_err(|_| storage_error())?;
                    let root_id = saved.source_result_id.as_deref().unwrap_or(&source_id);
                    tx.execute("INSERT INTO conversation_native_results(id,turn_id,source_result_id,chart_json,title,created_at)
                        VALUES(?1,?2,?3,?4,?5,?6)", params![id,turn_id,root_id,chart,chart_title,now()])
                        .map_err(|_| storage_error())?;
                }
                (None, Some(named_id), None) => {
                    let (config, chart_title) = new_chart_fields(input.chart.as_ref(), input.title)?;
                    let (execution, name, preview) = named_preview(&tx, &named_id, config)?;
                    let chart = serde_json::to_string(config).map_err(|_| storage_error())?;
                    tx.execute("INSERT INTO conversation_native_results(id,turn_id,execution_id,named_result_id,
                        dataset_name,preview_json,chart_json,title,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                        params![id,turn_id,execution,named_id,name,preview,chart,chart_title,now()]).map_err(|_| storage_error())?;
                }
                _ => return Err(error("native_tool_arguments", "Choose exactly one chart ID, result ID or named result ID.")),
            }
            let saved = by_id(&tx, conversation_id, &id)?;
            check_cancel(cancel)?;
            tx.commit().map_err(|_| storage_error())?;
            let mut output = chart_summary(&saved);
            output["displayed_inline"] = json!(true);
            Ok(output)
        }
        _ => Err(error("native_tool_unknown", "This DataForge tool is unavailable.")),
    }
}

fn new_chart_fields(config: Option<&ChartSpec>, chart_title: Option<String>) -> Result<(&ChartSpec, String)> {
    let (Some(config), Some(chart_title)) = (config, chart_title) else {
        return Err(error("native_tool_arguments", "A new chart requires a title and chart specification."));
    };
    Ok((config, title(chart_title)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(conn: &Connection, chat: &str, sequence: i64) -> String {
        let turn = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns
            (id,conversation_id,sequence,status,created_at,updated_at,request_origin,purpose,request_text,payload_snapshot)
            VALUES(?1,?2,?3,'running',?4,?4,'analyst','ask','fixture','fixture')",
            params![turn,chat,sequence,now()]).unwrap();
        conn.execute("INSERT INTO conversation_native_turns
            (turn_id,thread_id,native_turn_id,harness,account_digest,wire_digest)
            VALUES(?1,?2,?1,'fixture',zeroblob(32),zeroblob(32))", params![turn,chat]).unwrap();
        turn
    }

    #[test]
    fn native_bigmart_query_and_follow_up_chart_reopen_with_execution_provenance() {
        verify_bigmart_charts(None, [15.0, 12.0, 4.0]);
    }

    #[test]
    #[ignore = "requires DATAFORGE_BIGMART_CSV pointing to the original BigMart Sales dataset"]
    fn native_actual_bigmart_chart_acceptance_without_inference() {
        let csv = std::env::var_os("DATAFORGE_BIGMART_CSV").expect("set DATAFORGE_BIGMART_CSV");
        let path = std::path::Path::new(&csv);
        verify_bigmart_charts(Some(path), [4_482_059.072, 6_472_313.7064, 7_636_752.632]);
        verify_supporting_query(Some(path));
    }

    #[test]
    fn native_supporting_query_retains_rows_roles_and_execution_provenance() {
        verify_supporting_query(None);
    }

    fn verify_supporting_query(csv: Option<&std::path::Path>) {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let fixture = temp.join(format!("dataforge-native-supporting-{}", Uuid::new_v4()));
        std::fs::create_dir(&fixture).unwrap();
        let project = crate::create_project_inner("Supporting results", fixture.to_str().unwrap()).unwrap().project;
        let path = std::path::PathBuf::from(&project.path);
        let owner = ProjectSession::new(path.clone(), project.id.clone());
        let conn = connected(&path, &project.id).unwrap();
        let chat = super::super::create(&path, &project.id).unwrap().summary.id;
        let data = fixture.join("BigMart_Sales.csv");
        if let Some(csv) = csv {
            std::fs::copy(csv, &data).unwrap();
        } else {
            let mut rows = "Outlet_Location_Type,Outlet_Type,Outlet_Identifier,Item_Outlet_Sales\n".to_owned();
            for tier in 1..=3 {
                for format in 1..=3 {
                    rows.push_str(&format!("Tier {tier},Format {format},Store {tier}-{format},100\n"));
                }
            }
            std::fs::write(&data, rows).unwrap();
        }
        let dataset = crate::register_csv_inner(&path, data.to_str().unwrap()).unwrap();
        let control = AnalyticsControl::default();
        let turn = running(&conn, &chat, 1);
        let response = call(&owner, &chat, &turn, QUERY, json!({
            "dataset_id":dataset.id, "source_fingerprint":dataset.fingerprint,
            "title":"Revenue and outlet mix by tier", "presentation":"supporting",
            "request":{"kind":"group","group_by":["Outlet_Location_Type","Outlet_Type"],"aggregations":[
                {"op":"sum","column":"Item_Outlet_Sales","alias":"revenue_count"},
                {"op":"distinct_count","column":"Outlet_Identifier","alias":"outlets"}],
                "sort":[{"column":"Outlet_Location_Type","direction":"asc","nulls":"last"},
                        {"column":"Outlet_Type","direction":"asc","nulls":"last"}],"limit":20}
        }), &|| false, &control).unwrap();
        assert_eq!(response["presentation"], "supporting");
        assert_eq!(response["has_more"], false);
        assert_eq!(response["preview_truncated"], false);
        assert_eq!(response["saved_row_count"], if csv.is_some() { 7 } else { 9 });
        assert_eq!(response["tool_rows_omitted"], if csv.is_some() { 0 } else { 1 });
        assert_eq!(response["rows"].as_array().unwrap().len(), if csv.is_some() { 7 } else { 8 });
        let reopened = ProjectSession::new(path, project.id);
        let saved = list(&reopened, &chat).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].preview.presentation, Presentation::Supporting);
        assert_eq!(saved[0].preview.rows.len(), if csv.is_some() { 7 } else { 9 });
        assert_eq!(response["execution_id"], saved[0].execution_id);
        assert_eq!(serde_json::to_value(&saved[0].column_roles).unwrap(), json!({
            "Outlet_Location_Type":"dimension","Outlet_Type":"dimension","revenue_count":"aggregate","outlets":"count"
        }));
        let catalog = call(&reopened, &chat, &turn, RESULTS, json!({}), &|| false, &control).unwrap();
        assert_eq!(catalog["results"][0]["result_id"], response["result_id"]);
        assert_eq!(catalog["results"][0]["presentation"], "supporting");
        let evidence: String = conn.query_row("SELECT id FROM investigation_evidence WHERE execution_id=?1",
            [&saved[0].execution_id], |row| row.get(0)).unwrap();
        assert_eq!(response["evidence_id"], evidence);
        assert_eq!(conn.query_row("SELECT count(*) FROM executions", [], |row| row.get::<_,i64>(0)).unwrap(), 1);
        if csv.is_some() {
            let expected = [("Tier 1", "Grocery Store", 179_694.0936, "1"),
                ("Tier 1", "Supermarket Type1", 4_302_364.9784, "2"),
                ("Tier 2", "Supermarket Type1", 6_472_313.7064, "3"),
                ("Tier 3", "Grocery Store", 188_340.1724, "1"),
                ("Tier 3", "Supermarket Type1", 2_142_663.5782, "1"),
                ("Tier 3", "Supermarket Type2", 1_851_822.8300, "1"),
                ("Tier 3", "Supermarket Type3", 3_453_926.0514, "1")];
            for (row, (tier, format, revenue, outlets)) in saved[0].preview.rows.iter().zip(expected) {
                assert_eq!(row[0].as_deref(), Some(tier));
                assert_eq!(row[1].as_deref(), Some(format));
                assert!((row[2].as_deref().unwrap().parse::<f64>().unwrap() - revenue).abs() < 0.00001);
                assert_eq!(row[3].as_deref(), Some(outlets));
            }
        }
        drop(conn);
        let resolved = fixture.canonicalize().unwrap();
        assert_eq!(resolved, fixture);
        std::fs::remove_dir_all(resolved).unwrap();
    }

    fn verify_bigmart_charts(csv: Option<&std::path::Path>, expected_revenue: [f64; 3]) {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let fixture = temp.join(format!("dataforge-native-tools-{}",Uuid::new_v4()));
        std::fs::create_dir(&fixture).unwrap();
        let project = crate::create_project_inner("Native BigMart", fixture.to_str().unwrap()).unwrap().project;
        let path = std::path::PathBuf::from(&project.path);
        let owner = ProjectSession::new(path.clone(), project.id.clone());
        let conn = connected(owner.path(),owner.project_id()).unwrap();
        let chat = super::super::create(&path, &project.id).unwrap().summary.id;
        let other = super::super::create(&path, &project.id).unwrap().summary.id;
        let data = fixture.join("BigMart_Sales.csv");
        if let Some(csv) = csv {
            std::fs::copy(csv, &data).unwrap();
        } else {
            std::fs::write(&data, "Outlet_Location_Type,Item_Outlet_Sales\nTier 1,10\nTier 2,12\nTier 1,5\nTier 3,4\n").unwrap();
        }
        let dataset = crate::register_csv_inner(&path, data.to_str().unwrap()).unwrap();
        let control = AnalyticsControl::default();
        let first = running(&conn,&chat,1);
        let invoke = |turn, tool, payload| call(&owner,&chat,turn,tool,payload,&|| false,&control);
        let inputs = invoke(&first,DATASETS,json!({})).unwrap();
        assert_eq!(inputs["datasets"][0]["dataset_id"],dataset.id);
        let described = invoke(&first,DESCRIBE,json!({"dataset_id":dataset.id})).unwrap();
        assert!(described.to_string().contains("Outlet_Location_Type"));
        assert!(described.get("path").is_none());
        let mut query = json!({"dataset_id":dataset.id,
            "source_fingerprint":"stale","title":"BigMart revenue by city tier",
            "request":{"kind":"group","group_by":["Outlet_Location_Type"],"aggregations":[
                {"op":"sum","column":"Item_Outlet_Sales","alias":"revenue"}],
                "sort":[{"column":"Outlet_Location_Type","direction":"asc","nulls":"last"}],"limit":20}});
        assert_eq!(invoke(&first,QUERY,query.clone()).unwrap_err().code,"file_changed");
        query["source_fingerprint"] = described["source_fingerprint"].clone();
        let answer = invoke(&first,QUERY,query.clone()).unwrap();
        let rows = answer["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for ((row, tier), revenue) in rows.iter().zip(["Tier 1", "Tier 2", "Tier 3"]).zip(expected_revenue) {
            assert_eq!(row[0], tier);
            assert!((row[1].as_str().unwrap().parse::<f64>().unwrap() - revenue).abs() < 0.00001);
        }
        let result_id = answer["result_id"].as_str().unwrap();
        assert_eq!(call(&owner,&chat,&first,QUERY,query,&|| true,&control).unwrap_err().code,"cancelled");
        conn.execute("UPDATE conversation_turns SET status='cancelled' WHERE id=?1",[&first]).unwrap();
        let second = running(&conn,&chat,2);
        let saved = invoke(&second,RESULTS,json!({})).unwrap();
        assert_eq!(saved["results"][0]["result_id"],result_id);
        let spec = json!({"schema_version":1,"kind":"bar","category":"Outlet_Location_Type",
            "value":"revenue","show_legend":false,"x_label":"City tier","y_label":"Revenue"});
        let chart = json!({"result_id":result_id,"title":"Revenue bar chart","chart":spec});
        let foreign_turn = running(&conn,&other,1);
        assert_eq!(call(&owner,&other,&foreign_turn,CHART,chart.clone(),&||false,&control).unwrap_err().code,
            "native_result_missing");
        let created = invoke(&second,CHART,chart).unwrap();
        conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1",[&second]).unwrap();
        assert_eq!(invoke(&second,RESULTS,json!({})).unwrap_err().code,"native_tool_turn");
        let reopened = ProjectSession::new(path.clone(),project.id);
        let results = list(&reopened,&chat).unwrap();
        assert_eq!(results.len(),2);
        assert_eq!(results[0].id,result_id);
        assert_eq!(results[0].preview.presentation, Presentation::Inline);
        assert_eq!(serde_json::to_value(&results[0].column_roles).unwrap(),
            json!({"Outlet_Location_Type":"dimension","revenue":"aggregate"}));
        let recorded: String = conn.query_row("SELECT id FROM investigation_evidence WHERE execution_id=?1",
            [result_id], |row| row.get(0)).unwrap();
        assert_eq!(answer["evidence_id"], recorded);
        assert_eq!(results[0].turn_id,first);
        assert_eq!(created["chart_id"],results[1].id);
        assert_eq!(results[1].turn_id,second);
        assert_eq!(results[1].execution_id,result_id);
        assert_eq!(described["source_fingerprint"],results[1].source_fingerprint);
        assert_eq!(serde_json::to_value(&results[1].chart).unwrap(),spec);
        assert!(list(&reopened,&other).unwrap().is_empty());
        let persisted = analytics::get_execution_result_inner(&path,result_id,None,&control).unwrap();
        assert_eq!(persisted.rows,results[1].preview.rows);
        let mut edit = spec.clone();
        edit["y_label"] = json!("Sales");
        let updated = save_chart(&reopened,&chat,&results[1].id,serde_json::from_value(edit.clone()).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(updated.chart).unwrap(),edit);

        let published = named_results::publish(&conn, "bigmart_city_revenue", result_id,
            &named_results::Table { columns:persisted.columns, rows:persisted.rows }, None).unwrap();
        let third = running(&conn,&chat,3);
        let catalog = invoke(&third,RESULTS,json!({})).unwrap();
        assert_eq!(catalog["charts"][0]["chart_id"], created["chart_id"]);
        assert_eq!(catalog["charts"][0]["result_id"], result_id);
        assert_eq!(catalog["charts"][0]["dataset_id"], dataset.id);
        assert_eq!(catalog["charts"][0]["source_fingerprint"], described["source_fingerprint"]);
        assert_eq!(catalog["charts"][0]["chart"], edit);
        let redisplayed = invoke(&third, CHART, json!({"chart_id":created["chart_id"]})).unwrap();
        assert_eq!(redisplayed["execution_id"], result_id);
        let mut donut = spec.clone();
        donut["kind"] = json!("donut");
        let converted = invoke(&third, CHART, json!({"chart_id":created["chart_id"],
            "title":"Revenue donut chart","chart":donut})).unwrap();
        assert_eq!(converted["execution_id"], result_id);
        assert_eq!(call(&owner,&other,&foreign_turn,CHART,json!({"chart_id":created["chart_id"]}),
            &||false,&control).unwrap_err().code, "native_result_missing");
        let restored = list(&reopened, &chat).unwrap();
        for (output, expected) in [(redisplayed, edit), (converted, donut)] {
            let card = restored.iter().find(|r| output["chart_id"] == r.id).unwrap();
            assert_eq!(card.turn_id, third);
            assert_eq!(card.execution_id, result_id);
            assert_eq!(card.source_fingerprint, results[0].source_fingerprint);
            assert_eq!(card.preview.rows, results[0].preview.rows);
            assert_eq!(serde_json::to_value(&card.chart).unwrap(), expected);
        }
        assert_eq!(conn.query_row("SELECT count(*) FROM executions", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(catalog["named_results"][0]["named_result_id"], published.id);
        let named_chart = json!({"named_result_id":published.id,"title":"Chart of saved Session Result","chart":spec});
        let named = invoke(&third,CHART,named_chart.clone()).unwrap();
        assert_eq!(named["named_result_id"],published.id);
        let visible = list(&reopened,&chat).unwrap();
        assert_eq!(visible.len(),5);
        let published_chart = visible.iter().find(|r| named["chart_id"] == r.id).unwrap();
        assert_eq!(published_chart.execution_id,result_id);
        assert_eq!(published_chart.named_result_id.as_deref(), Some(published.id.as_str()));
        assert_eq!(published_chart.preview.rows,visible[0].preview.rows);
        let again = invoke(&third, CHART, json!({"chart_id":named["chart_id"]})).unwrap();
        assert_eq!(again["named_result_id"], published.id);
        assert_eq!(again["execution_id"], result_id);
        named_results::release(&path,&published.id).unwrap();
        assert_eq!(list(&reopened,&chat).unwrap().len(),4);
        assert_eq!(invoke(&third,CHART,json!({"chart_id":again["chart_id"]})).unwrap_err().code,"native_result_missing");
        assert_eq!(invoke(&third,CHART,named_chart).unwrap_err().code,"native_result_missing");
        let mut modified = std::fs::read(&data).unwrap();
        modified[0] = b'X';
        std::fs::write(&data, &modified).unwrap();
        assert_eq!(invoke(&third,DESCRIBE,json!({"dataset_id":dataset.id})).unwrap_err().code,"file_changed");
        std::fs::remove_file(&data).unwrap();
        assert_eq!(invoke(&third,DESCRIBE,json!({"dataset_id":dataset.id})).unwrap_err().code,"source_unreadable");
        drop(conn);
        let _ = std::fs::remove_dir_all(fixture);
    }

}
