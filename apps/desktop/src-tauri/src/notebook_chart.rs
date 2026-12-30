use std::{collections::HashSet, path::Path};

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{analytics, code_outputs, db, error, notebook, now, storage_error, Result};

const MAX_ROWS: usize = 80;
const MAX_BYTES: usize = 128 * 1024;
const MAX_SERIES: usize = 5;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ChartKind { Bar, Line, Area, Scatter, Donut }

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ChartConfig {
    schema_version: u32,
    kind: ChartKind,
    x_column_id: String,
    series_column_ids: Vec<String>,
    title: String,
    x_label: String,
    y_label: String,
    show_legend: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct Column { id: String, name: String, data_type: String }

#[derive(Debug, Deserialize, Serialize)]
struct Preview { columns: Vec<Column>, rows: Vec<Vec<Option<String>>> }

#[derive(Deserialize)]
struct StoredPreview {
    columns: Vec<analytics::ResultColumn>,
    rows: Vec<Vec<Option<String>>>,
    has_more: bool,
    #[serde(default)]
    preview_truncated: bool,
}

#[derive(Debug, Serialize)]
struct Source {
    execution_id: String,
    source_block_id: String,
    source_fingerprint: String,
    capture: String,
    preview_hash: String,
    current: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct Chart {
    schema_version: u32,
    source: Source,
    preview: Preview,
    config: Option<ChartConfig>,
}

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS notebook_charts (
        block_id TEXT PRIMARY KEY REFERENCES notebook_blocks(id) ON DELETE CASCADE,
        source_block_id TEXT NOT NULL,
        execution_id TEXT NOT NULL REFERENCES executions(id),
        source_fingerprint TEXT NOT NULL,
        capture TEXT NOT NULL CHECK(capture IN ('saved','replayed')),
        preview_hash TEXT NOT NULL REFERENCES code_output_blobs(hash),
        config_json TEXT CHECK(config_json IS NULL OR length(CAST(config_json AS BLOB)) <= 4096)
    );").map_err(|_| storage_error())
}

fn unavailable() -> crate::AppError {
    error("chart_result_unavailable", "The chart source or its saved preview is unavailable.")
}

fn too_large() -> crate::AppError {
    error("chart_result_limit", "Charts require a complete result of at most 80 rows and 128 KiB. Run a smaller query to create a chart.")
}

fn invalid(message: &'static str) -> crate::AppError { error("invalid_chart_config", message) }

fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn numeric(data_type: &str) -> bool {
    let kind = data_type.to_ascii_uppercase();
    let base = kind.split('(').next().unwrap_or_default().trim();
    !kind.ends_with(']') && matches!(base, "INTEGER" | "INT" | "INT8" | "INT16" | "INT32" | "INT64" | "INT128" |
        "TINYINT" | "SMALLINT" | "BIGINT" | "HUGEINT" | "UTINYINT" | "USMALLINT" |
        "UINTEGER" | "UBIGINT" | "UHUGEINT" | "DECIMAL" | "NUMERIC" | "DOUBLE" | "FLOAT" | "REAL" | "DOUBLE PRECISION")
}

fn category(data_type: &str) -> bool {
    matches!(data_type.to_ascii_uppercase().as_str(), "TEXT" | "VARCHAR" | "CHAR" | "STRING" | "BOOLEAN" | "BOOL")
}

fn temporal(data_type: &str) -> bool {
    let kind = data_type.to_ascii_uppercase();
    matches!(kind.as_str(), "DATE" | "TIME" | "TIMETZ" | "TIMESTAMP" | "TIMESTAMP_S" |
        "TIMESTAMP_MS" | "TIMESTAMP_NS" | "TIMESTAMP_TZ" | "TIME WITH TIME ZONE" | "TIMESTAMP WITH TIME ZONE")
}

fn number(cell: Option<&str>) -> Option<f64> {
    crate::chart_validation::finite_number(cell.map(str::trim))
        .filter(|number| number.abs() <= 9_007_199_254_740_991.0)
}

fn validate(config: &ChartConfig, preview: &Preview) -> Result<()> {
    if config.schema_version != 1 { return Err(invalid("This chart configuration version is unsupported.")); }
    if [&config.title, &config.x_label, &config.y_label].iter().any(|label|
        label.encode_utf16().count() > 80 || label.chars().any(char::is_control)) {
        return Err(invalid("The title and axis labels must be at most 80 characters without control characters."));
    }
    if config.series_column_ids.is_empty() || config.series_column_ids.len() > MAX_SERIES ||
        (config.kind == ChartKind::Donut && config.series_column_ids.len() != 1) {
        return Err(invalid("Choose up to five numeric series, or one series for a donut chart."));
    }
    let find_column = |id: &str| preview.columns.iter().position(|column| column.id == id)
        .ok_or_else(|| invalid("A configured column is absent from the pinned result."));
    let x = find_column(&config.x_column_id)?;
    let mut picked = HashSet::from([x]);
    let series = config.series_column_ids.iter().map(|id| {
        let index = find_column(id)?;
        if !picked.insert(index) || !numeric(&preview.columns[index].data_type) {
            return Err(invalid("Choose distinct numeric series that differ from the horizontal axis."));
        }
        Ok(index)
    }).collect::<Result<Vec<_>>>()?;
    let x_type = &preview.columns[x].data_type;
    let numeric_x = numeric(x_type);
    let ordered = temporal(x_type) || numeric_x;
    let allowed = match config.kind {
        ChartKind::Bar => ordered || category(x_type),
        ChartKind::Line | ChartKind::Area => ordered,
        ChartKind::Scatter => numeric_x,
        ChartKind::Donut => category(x_type),
    };
    if !allowed { return Err(invalid("The horizontal column type is incompatible with this chart.")); }
    let connected = matches!(config.kind, ChartKind::Line | ChartKind::Area);
    let max = if config.kind == ChartKind::Donut { 12 } else { MAX_ROWS };
    if !crate::chart_validation::bounded_rows(preview.rows.len(), max) || (connected && preview.rows.len() < 2) {
        return Err(invalid("The pinned result has an incompatible number of chart rows."));
    }
    let mut unique = HashSet::new();
    let mut positive = false;
    for row in &preview.rows {
        let label = row[x].as_deref().filter(|text| !text.trim().is_empty())
            .ok_or_else(|| invalid("The horizontal column contains a missing value."))?;
        let key = if numeric_x && (connected || config.kind == ChartKind::Scatter) {
            let value = number(Some(label)).ok_or_else(|| invalid("The horizontal column contains a missing or invalid number."))?;
            if value == 0.0 { "0".into() } else { value.to_string() }
        } else { label.into() };
        if config.kind != ChartKind::Scatter && !unique.insert(key) {
            return Err(invalid("The horizontal column must have distinct values for this chart."));
        }
        for &index in &series {
            let value = number(row[index].as_deref())
                .ok_or_else(|| invalid("A series contains a missing or invalid number."))?;
            if config.kind == ChartKind::Donut {
                if value < 0.0 { return Err(invalid("Donut values cannot be negative.")); }
                positive |= value > 0.0;
            }
        }
    }
    if config.kind == ChartKind::Donut && !positive { return Err(invalid("A donut chart needs a positive value.")); }
    Ok(())
}

pub(crate) fn source_current(conn: &Connection, notebook: &str, block: &str, execution: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM notebook_blocks b WHERE b.notebook_id=?1 AND b.id=?2 AND (
          (b.kind='result' AND b.execution_id=?3) OR
          (b.kind='code' AND b.language='sql' AND EXISTS(
           SELECT 1 FROM executions e JOIN code_execution_outputs o ON o.execution_id=e.id
           WHERE o.block_id=b.id AND e.id=?3 AND e.operation_type='sql'
             AND b.content=CASE WHEN json_valid(e.parameters) THEN json_extract(e.parameters,'$.sql') END
             AND e.id=(SELECT latest.id FROM executions latest JOIN code_execution_outputs output ON latest.id=output.execution_id
                 WHERE output.block_id=b.id ORDER BY latest.started_at DESC,latest.rowid DESC LIMIT 1)))))",
        params![notebook, block, execution], |row| row.get(0),
    ).map_err(|_| storage_error())
}

fn source_execution(conn: &Connection, execution: &str) -> Result<(String, String, Option<u64>)> {
    conn.query_row("SELECT operation_type,source_fingerprint,result_row_count FROM executions
        WHERE id=?1 AND project_id=(SELECT id FROM project LIMIT 1) AND status='succeeded'",
        [execution], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional().map_err(|_| storage_error())?.ok_or_else(unavailable)
}

fn capture(conn: &Connection, project: &Path, execution: &str, operation: &str, control: &analytics::AnalyticsControl)
    -> Result<(StoredPreview, &'static str)> {
    if operation == "sql" {
        if let Some(saved) = code_outputs::read_sql_preview(conn, execution)? {
            return Ok((serde_json::from_value(saved).map_err(|_| unavailable())?, "saved"));
        }
        let id: String = conn.query_row(
            "SELECT n.id FROM named_results n JOIN code_output_blobs b ON b.hash=n.payload_hash
             WHERE n.execution_id=?1 AND n.project_id=(SELECT id FROM project LIMIT 1)
               AND n.deleted_at IS NULL AND n.row_count<=?2 AND length(b.payload)<=?3
             ORDER BY n.created_at DESC,n.id DESC LIMIT 1", params![execution,MAX_ROWS,MAX_BYTES],
            |row| row.get(0),
        ).optional().map_err(|_| storage_error())?.ok_or_else(unavailable)?;
        let (_, table) = crate::named_results::resolve(conn, &format!("result_{}", id.replace('-', "")))?;
        return Ok((StoredPreview { columns: table.columns, rows: table.rows, has_more: false, preview_truncated: false }, "saved"));
    }
    let stored: Option<String> = conn.query_row(
        "SELECT result_preview_json FROM conversation_proposals WHERE execution_id=?1 AND run_status='succeeded'
         AND result_preview_json IS NOT NULL LIMIT 1", [execution], |row| row.get(0))
        .optional().map_err(|_| storage_error())?;
    if let Some(stored) = stored {
        let preview: StoredPreview = serde_json::from_str(&stored).map_err(|_| unavailable())?;
        if !preview.has_more && !preview.preview_truncated { return Ok((preview, "saved")); }
    }
    let result = analytics::get_execution_result_inner(project, execution, None, control)?;
    Ok((StoredPreview { columns: result.columns, rows: result.rows, has_more: result.has_more, preview_truncated: false }, "replayed"))
}

fn check_preview(preview: &Preview) -> Result<()> {
    if preview.rows.is_empty() { return Err(error("chart_result_empty", "The result has no rows to chart.")); }
    if preview.rows.len() > MAX_ROWS { return Err(too_large()); }
    if preview.columns.len() < 2 || preview.columns.len() > crate::MAX_COLUMNS ||
        preview.rows.iter().any(|row| row.len() != preview.columns.len()) ||
        preview.columns.iter().enumerate().any(|(index, column)| column.id != format!("c{index}")) {
        return Err(error("chart_result_incompatible", "A chart requires a complete table with at least two columns."));
    }
    if !preview.columns.iter().any(|column| numeric(&column.data_type)) {
        return Err(error("chart_result_incompatible", "A chart requires at least one numeric column."));
    }
    Ok(())
}

pub(super) fn add(project: &Path, notebook_id: &str, source_block: &str, execution: &str, control: &analytics::AnalyticsControl)
    -> Result<notebook::NotebookBlock> {
    let mut conn = db(project)?;
    if !source_current(&conn, notebook_id, source_block, execution)? { return Err(unavailable()); }
    let (operation, fingerprint, rows) = source_execution(&conn, execution)?;
    if rows.is_some_and(|count| count > MAX_ROWS as u64) { return Err(too_large()); }
    let (preview, capture_kind) = capture(&conn, project, execution, &operation, control)?;
    if preview.has_more || preview.preview_truncated { return Err(too_large()); }
    if rows != Some(preview.rows.len() as u64) { return Err(unavailable()); }
    let preview = Preview {
        columns: preview.columns.into_iter().enumerate().map(|(index, column)| Column {
            id: format!("c{index}"), name: column.name, data_type: column.data_type,
        }).collect(),
        rows: preview.rows,
    };
    check_preview(&preview)?;
    let bytes = serde_json::to_vec(&preview).map_err(|_| storage_error())?;
    if bytes.len() > MAX_BYTES { return Err(too_large()); }
    let hash = digest(&bytes);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    if !source_current(&tx, notebook_id, source_block, execution)? ||
        source_execution(&tx, execution)? != (operation, fingerprint.clone(), rows) {
        return Err(unavailable());
    }
    let block = notebook::insert_chart(&tx, notebook_id, source_block, execution)?;
    tx.execute("INSERT OR IGNORE INTO code_output_blobs(hash,payload) VALUES(?1,?2)", params![hash, bytes])
        .map_err(|_| storage_error())?;
    tx.execute("INSERT INTO notebook_charts(block_id,source_block_id,execution_id,source_fingerprint,capture,preview_hash)
        VALUES(?1,?2,?3,?4,?5,?6)", params![block.id,source_block,execution,fingerprint,capture_kind,hash])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(block)
}

fn load(conn: &Connection, notebook: &str, block: &str) -> Result<Chart> {
    let (source_block_id, execution_id, source_fingerprint, capture, preview_hash, bytes, config):
        (String, String, String, String, String, Vec<u8>, Option<String>) = conn.query_row(
        "SELECT c.source_block_id,c.execution_id,c.source_fingerprint,c.capture,c.preview_hash,p.payload,c.config_json
         FROM notebook_charts c JOIN notebook_blocks b ON b.id=c.block_id
         JOIN executions e ON e.id=c.execution_id AND e.status='succeeded' AND e.source_fingerprint=c.source_fingerprint
         JOIN code_output_blobs p ON p.hash=c.preview_hash
         WHERE b.notebook_id=?1 AND b.id=?2 AND b.kind='chart' AND b.execution_id=c.execution_id
           AND e.project_id=(SELECT id FROM project LIMIT 1) AND length(p.payload)<=?3",
        params![notebook, block, MAX_BYTES], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?)),
    ).optional().map_err(|_| storage_error())?.ok_or_else(unavailable)?;
    if digest(&bytes) != preview_hash { return Err(unavailable()); }
    let preview: Preview = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    check_preview(&preview)?;
    let config: Option<ChartConfig> = config.map(|json| serde_json::from_str(&json)).transpose().map_err(|_| unavailable())?;
    if let Some(config) = &config { validate(config, &preview)?; }
    let current = source_current(conn, notebook, &source_block_id, &execution_id)?;
    Ok(Chart { schema_version: 1, source: Source {
        execution_id, source_block_id, source_fingerprint, capture, preview_hash, current,
    }, preview, config })
}

pub(super) fn get(project: &Path, notebook: &str, block: &str) -> Result<Chart> {
    load(&db(project)?, notebook, block)
}

fn save_in(tx: &Transaction<'_>, notebook: &str, block: &str, config: ChartConfig) -> Result<Chart> {
    let mut chart = load(tx, notebook, block)?;
    validate(&config, &chart.preview)?;
    let json = serde_json::to_string(&config).map_err(|_| storage_error())?;
    tx.execute("UPDATE notebook_charts SET config_json=?1 WHERE block_id=?2", params![json,block])
        .map_err(|_| storage_error())?;
    let timestamp = now();
    tx.execute("UPDATE notebook_blocks SET updated_at=?1 WHERE id=?2", params![timestamp,block]).map_err(|_| storage_error())?;
    tx.execute("UPDATE notebooks SET updated_at=?1 WHERE id=?2", params![timestamp,notebook]).map_err(|_| storage_error())?;
    chart.config = Some(config);
    Ok(chart)
}

pub(super) fn save(project: &Path, notebook: &str, block: &str, config: ChartConfig) -> Result<Chart> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let chart = save_in(&tx, notebook, block, config)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(chart)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn fixture() -> (std::path::PathBuf, std::path::PathBuf, String, String, String) {
        let root = std::env::temp_dir().join(format!("dataforge-chart-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Charts", root.to_str().unwrap()).unwrap();
        let path: std::path::PathBuf = project.project.path.into();
        let notebook = serde_json::to_value(notebook::create_notebook_inner(&path, "Charts").unwrap()).unwrap();
        let note_id = notebook["id"].as_str().unwrap().to_string();
        let code = notebook::add_block_inner(&path, &note_id, "SELECT 1", "SELECT 1", None, None, None, Some("sql"));
        assert!(code.is_err());
        let code = notebook::add_block_inner(&path, &note_id, "code", "SELECT 1", None, None, None, Some("sql")).unwrap();
        (root, path, project.project.id, note_id, code.id)
    }

    fn record(path: &Path, project: &str, block: &str, execution: &str, preview: &Value, count: usize) {
        let conn = db(path).unwrap();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,
            parameters,started_at,status,schema_version,result_row_count)
            VALUES(?1,?2,'','revision','sql','{\"sql\":\"SELECT 1\"}',?3,'succeeded',3,?4)",
            params![execution,project,now(),count]).unwrap();
        code_outputs::store(&conn, block, execution, "sql", preview).unwrap();
    }

    fn preview(rows: Value, has_more: bool) -> Value {
        json!({"columns":[{"name":"Period","data_type":"integer"},{"name":"Revenue","data_type":"decimal"}],
            "rows":rows,"has_more":has_more})
    }

    fn spec(kind: ChartKind) -> ChartConfig {
        ChartConfig { schema_version: 1, kind, x_column_id: "c0".into(), series_column_ids: vec!["c1".into()],
            title: "Revenue".into(), x_label: "".into(), y_label: "Revenue".into(), show_legend: true }
    }

    #[test]
    fn saved_output_pin_survives_reopening_edits_and_cleanup() {
        let (root,path,project,note,code) = fixture();
        record(&path,&project,&code,"run",&preview(json!([["1","4"],["2","8"]]),false),2);
        let other = serde_json::to_value(notebook::create_notebook_inner(&path,"Other").unwrap()).unwrap();
        let other = other["id"].as_str().unwrap();

        // Upgrade with preexisting Code output, then verify block identity and references.
        db(&path).unwrap().pragma_update(None,"user_version",34).unwrap();
        assert_eq!(code_outputs::load(&path,&note).unwrap()[0].block_id, code);
        let control = analytics::AnalyticsControl::default();
        assert_eq!(add(&path,other,&code,"run",&control).unwrap_err().code,"chart_result_unavailable");
        assert_eq!(add(&path,&note,&code,"wrong",&control).unwrap_err().code,"chart_result_unavailable");

        let result = notebook::add_block_inner(&path,&note,"result","",Some("run"),None,None,None).unwrap();
        let result_chart = add(&path,&note,&result.id,"run",&control).unwrap();
        let chart = add(&path,&note,&code,"run",&control).unwrap();
        assert!(get(&path,&note,&chart.id).unwrap().config.is_none());
        assert!(get(&path,&note,&result_chart.id).unwrap().source.current);
        assert!(get(&path,other,&chart.id).is_err());
        assert!(save(&path,&note,&chart.id,spec(ChartKind::Line)).is_ok());
        let mut bad = spec(ChartKind::Line);
        bad.series_column_ids = vec!["missing".into()];
        assert_eq!(save(&path,&note,&chart.id,bad).unwrap_err().code,"invalid_chart_config");

        notebook::update_block_inner(&path,&code,"SELECT 2",Some("sql")).unwrap();
        assert!(add(&path,&note,&code,"run",&control).is_err());
        code_outputs::clear(&path,&note,Some(&code)).unwrap();
        code_outputs::cleanup(&path).unwrap();
        let chart_data = get(&path,&note,&chart.id).unwrap();
        assert!(!chart_data.source.current);
        assert_eq!(chart_data.source.execution_id,"run");
        assert_eq!(chart_data.source.capture,"saved");
        assert_eq!(chart_data.source.source_fingerprint,"revision");
        assert_eq!(chart_data.config.unwrap().title,"Revenue");
        assert_eq!(chart_data.preview.rows[0][1].as_deref(),Some("4"));
        assert_eq!(chart_data.source.preview_hash,get(&path,&note,&result_chart.id).unwrap().source.preview_hash);
        notebook::delete_block_inner(&path,&chart.id).unwrap();
        notebook::delete_block_inner(&path,&result_chart.id).unwrap();
        let usage = code_outputs::cleanup(&path).unwrap();
        assert_eq!(usage.reclaimable_blobs,1);
        assert!(get(&path,&note,&chart.id).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn partial_empty_and_oversized_artifacts_are_rejected_before_insertion() {
        let (root,path,project,note,code) = fixture();
        let control = analytics::AnalyticsControl::default();
        for (run, data, count, code_expected) in [
            ("partial",preview(json!([["1","2"]]),true),1,"chart_result_limit"),
            ("large",preview(json!([["1","2"]]),false),81,"chart_result_limit"),
            ("empty",preview(json!([]),false),0,"chart_result_empty"),
            ("bytes",preview(json!([["1","0".repeat(MAX_BYTES)]]),false),1,"chart_result_limit"),
        ] {
            record(&path,&project,&code,run,&data,count);
            assert_eq!(add(&path,&note,&code,run,&control).unwrap_err().code,code_expected);
        }
        let reopened = serde_json::to_value(notebook::get_notebook_inner(&path,&note).unwrap()).unwrap();
        assert_eq!(reopened["blocks"].as_array().unwrap().len(),1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn typed_replay_preserves_the_saved_request_and_requires_a_complete_result() {
        let (root,path,_,note,_) = fixture();
        let source = root.join("source.csv");
        std::fs::write(&source,"Name,Value\nFirst,10\nSecond,20\nThird,30\n").unwrap();
        let dataset = crate::register_csv_inner(&path,source.to_str().unwrap()).unwrap();
        let control = analytics::AnalyticsControl::default();
        let request = |limit, offset| serde_json::from_value(json!({"kind":"rows",
            "sort":[{"column":"Value","direction":"asc","nulls":"last"}],"limit":limit,"offset":offset})).unwrap();
        let result = analytics::run_analytics_inner(&path,&dataset.id,request(2,1),&control).unwrap();
        let execution = serde_json::to_value(&result.execution).unwrap();
        let execution = execution["id"].as_str().unwrap();
        let source = notebook::add_block_inner(&path,&note,"result","",Some(execution),None,None,None).unwrap();
        let chart = add(&path,&note,&source.id,execution,&control).unwrap();
        let pinned = get(&path,&note,&chart.id).unwrap();
        assert_eq!(pinned.preview.rows,result.rows);
        assert_eq!(pinned.preview.rows[0][0].as_deref(),Some("Second"));
        assert_eq!(pinned.source.capture,"replayed");
        let partial = analytics::run_analytics_inner(&path,&dataset.id,request(2,0),&control).unwrap();
        assert!(partial.has_more);
        let execution = serde_json::to_value(&partial.execution).unwrap();
        let execution = execution["id"].as_str().unwrap();
        let source = notebook::add_block_inner(&path,&note,"result","",Some(execution),None,None,None).unwrap();
        assert_eq!(add(&path,&note,&source.id,execution,&control).unwrap_err().code,"chart_result_limit");
        assert_eq!(analytics::list_executions_inner(&path).unwrap().len(),2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn kind_validation_handles_duplicate_axes_multiple_series_and_incompatible_values() {
        let result = Preview {
            columns: vec![
                Column {id:"c0".into(),name:"X".into(),data_type:"double".into()},
                Column {id:"c1".into(),name:"Y".into(),data_type:"integer".into()},
                Column {id:"c2".into(),name:"Bucket".into(),data_type:"text".into()},
                Column {id:"c3".into(),name:"Extra".into(),data_type:"decimal".into()},
            ],
            rows: vec![
                vec![Some("1".into()),Some("2".into()),Some("A".into()),Some("3".into())],
                vec![Some("1.0".into()),Some("4".into()),Some("B".into()),Some("5".into())],
            ],
        };
        assert!(validate(&spec(ChartKind::Scatter),&result).is_ok());
        assert!(validate(&spec(ChartKind::Line),&result).is_err());
        let mut bar = spec(ChartKind::Bar);
        bar.x_column_id = "c2".into();
        bar.series_column_ids.push("c3".into());
        assert!(validate(&bar,&result).is_ok());
        bar.kind = ChartKind::Donut;
        assert!(validate(&bar,&result).is_err());
        bar.series_column_ids.pop();
        assert!(validate(&bar,&result).is_ok());
        assert!(!temporal("TIMESTAMP[]"));
        assert!(!numeric("DECIMAL(10,3)[]"));
        assert!(number(Some("9007199254740992")).is_none());
    }
}
