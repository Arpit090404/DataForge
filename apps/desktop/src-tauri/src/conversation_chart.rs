use std::{collections::HashSet, path::Path};

use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{error, now, storage_error, Result};

use super::{connected, summary};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChartKind { Bar, Line, Area, Donut }

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChartSpec {
    schema_version: u32,
    kind: ChartKind,
    category: String,
    value: String,
    x_label: String,
    y_label: String,
    show_legend: bool,
}

#[derive(Deserialize)]
struct Preview {
    columns: Vec<Column>,
    rows: Vec<Vec<Option<String>>>,
}

#[derive(Deserialize)]
struct Column { name: String, data_type: String }

fn numeric(data_type: &str) -> bool {
    let kind = data_type.to_ascii_uppercase();
    ["INT", "DECIMAL", "NUMERIC", "DOUBLE", "FLOAT", "REAL"].iter().any(|part| kind.contains(part))
}

fn ordered(data_type: &str) -> bool {
    let kind = data_type.to_ascii_uppercase();
    numeric(&kind) || kind.contains("DATE") || kind.contains("TIME")
}

fn invalid(message: &'static str) -> crate::AppError { error("invalid_chart_config", message) }

const DONUT_ROWS: usize = 12;
const MAX_CHART_ROWS: usize = 80;

fn validate_with_donut_limit(config: &ChartSpec, preview: &Preview, donut_limit: usize) -> Result<()> {
    if config.schema_version != 1 { return Err(invalid("This chart configuration version is unsupported.")); }
    if config.category == config.value { return Err(invalid("Choose different category and value columns.")); }
    if [config.x_label.as_str(), config.y_label.as_str()].iter().any(|label|
        label.len() > 80 || label.chars().any(char::is_control)) {
        return Err(invalid("Axis labels must be at most 80 characters without control characters."));
    }
    let category = preview.columns.iter().position(|column| column.name == config.category)
        .ok_or_else(|| invalid("The category column is absent from the pinned result."))?;
    let value = preview.columns.iter().position(|column| column.name == config.value)
        .ok_or_else(|| invalid("The value column is absent from the pinned result."))?;
    if !numeric(&preview.columns[value].data_type) {
        return Err(invalid("The chart value column must be numeric."));
    }
    if matches!(config.kind, ChartKind::Line | ChartKind::Area) && !ordered(&preview.columns[category].data_type) {
        return Err(invalid("Line and area charts require a date, time, or numeric category column."));
    }
    if matches!(config.kind, ChartKind::Donut) && ordered(&preview.columns[category].data_type) {
        return Err(invalid("Donut charts require a categorical label column."));
    }
    let max_rows = if config.kind == ChartKind::Donut { donut_limit } else { MAX_CHART_ROWS };
    if !crate::chart_validation::bounded_rows(preview.rows.len(), max_rows) ||
        (matches!(config.kind, ChartKind::Line | ChartKind::Area) && preview.rows.len() < 2) {
        return Err(invalid("The pinned result has an incompatible number of chart rows."));
    }
    let mut categories = HashSet::new();
    let mut positive = false;
    for row in &preview.rows {
        if row.len() != preview.columns.len() { return Err(invalid("The pinned result has incomplete chart rows.")); }
        let label = row[category].as_deref().filter(|label| !label.trim().is_empty())
            .ok_or_else(|| invalid("The chart category contains a missing value."))?;
        if !categories.insert(label) { return Err(invalid("Chart categories must be distinct in the pinned result.")); }
        if matches!(config.kind, ChartKind::Line | ChartKind::Area) && numeric(&preview.columns[category].data_type) &&
            crate::chart_validation::finite_number(Some(label)).is_none() {
            return Err(invalid("The ordered chart category contains an invalid number."));
        }
        let number = crate::chart_validation::finite_number(row[value].as_deref())
            .ok_or_else(|| invalid("The chart value contains a missing or invalid number."))?;
        if config.kind == ChartKind::Donut {
            if number < 0.0 { return Err(invalid("Donut chart values cannot be negative.")); }
            positive |= number > 0.0;
        }
    }
    if config.kind == ChartKind::Donut && !positive { return Err(invalid("A donut chart needs at least one positive value.")); }
    Ok(())
}

fn validate(config: &ChartSpec, preview: &Preview) -> Result<()> {
    validate_with_donut_limit(config, preview, DONUT_ROWS)
}

pub(super) fn validate_native_preview(config: &ChartSpec, preview: &str, has_more: bool) -> Result<()> {
    if has_more && config.kind == ChartKind::Donut {
        return Err(invalid("Donut charts require the complete result."));
    }
    let preview = serde_json::from_str(preview).map_err(|_| storage_error())?;
    validate_with_donut_limit(config, &preview, MAX_CHART_ROWS)
}

pub(crate) fn create_tables(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS analytical_chart_configs (
        evidence_id TEXT PRIMARY KEY REFERENCES investigation_evidence(id) ON DELETE CASCADE,
        execution_id TEXT NOT NULL UNIQUE REFERENCES executions(id),
        source_fingerprint TEXT NOT NULL,
        preview_hash TEXT NOT NULL,
        config_json TEXT NOT NULL CHECK(length(CAST(config_json AS BLOB)) <= 1024),
        updated_at TEXT NOT NULL
    );").map_err(|_| storage_error())
}

fn pinned_preview(conn: &rusqlite::Connection, conversation_id: &str, proposal_id: &str,
    execution_id: &str, evidence_id: &str) -> Result<(String, String, Preview)> {
    let row: Option<(String, String, String)> = conn.query_row(
        "SELECT p.source_fingerprint,p.result_preview_json,p.run_status FROM conversation_proposals p
         WHERE p.conversation_id=?1 AND p.id=?2 AND p.execution_id=?3 AND p.evidence_id=?4",
        params![conversation_id, proposal_id, execution_id, evidence_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|_| storage_error())?;
    let (fingerprint, preview_json, status) = row.ok_or_else(|| error("chart_result_unavailable", "This pinned result is not available in the selected conversation."))?;
    if status != "succeeded" { return Err(error("chart_result_unavailable", "Only a successful saved result can be charted.")); }
    let preview: Preview = serde_json::from_str(&preview_json).map_err(|_| storage_error())?;
    let hash = format!("{:x}", Sha256::digest(preview_json.as_bytes()));
    Ok((fingerprint, hash, preview))
}

pub(crate) fn get(project: &Path, project_id: &str, conversation_id: &str, proposal_id: &str,
    execution_id: &str, evidence_id: &str) -> Result<Option<ChartSpec>> {
    let conn = connected(project, project_id)?;
    summary(&conn, project_id, conversation_id)?;
    let (fingerprint, hash, preview) = pinned_preview(&conn, conversation_id, proposal_id, execution_id, evidence_id)?;
    let saved: Option<(String, String, String)> = conn.query_row(
        "SELECT source_fingerprint,preview_hash,config_json FROM analytical_chart_configs
         WHERE evidence_id=?1 AND execution_id=?2", params![evidence_id, execution_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((source, saved_hash, json)) = saved else { return Ok(None); };
    if source != fingerprint || saved_hash != hash { return Ok(None); }
    let config: ChartSpec = serde_json::from_str(&json).map_err(|_| storage_error())?;
    validate(&config, &preview)?;
    Ok(Some(config))
}

pub(crate) fn save(project: &Path, project_id: &str, conversation_id: &str, proposal_id: &str,
    execution_id: &str, evidence_id: &str, config: ChartSpec) -> Result<ChartSpec> {
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    summary(&tx, project_id, conversation_id)?;
    let (fingerprint, hash, preview) = pinned_preview(&tx, conversation_id, proposal_id, execution_id, evidence_id)?;
    validate(&config, &preview)?;
    let json = serde_json::to_string(&config).map_err(|_| storage_error())?;
    tx.execute("INSERT INTO analytical_chart_configs(evidence_id,execution_id,source_fingerprint,preview_hash,config_json,updated_at)
        VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT(evidence_id) DO UPDATE SET source_fingerprint=excluded.source_fingerprint,
            preview_hash=excluded.preview_hash,config_json=excluded.config_json,updated_at=excluded.updated_at",
        params![evidence_id, execution_id, fingerprint, hash, json, now()]).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview() -> Preview {
        serde_json::from_str(r#"{"columns":[{"name":"Item_Type","data_type":"VARCHAR"},{"name":"total_revenue","data_type":"DOUBLE"}],"rows":[["Dairy","30.0"],["Snack Foods","20.0"]]}"#).unwrap()
    }

    fn spec(kind: ChartKind) -> ChartSpec {
        ChartSpec { schema_version: 1, kind, category: "Item_Type".into(), value: "total_revenue".into(),
            x_label: "Item type".into(), y_label: "Revenue".into(), show_legend: true }
    }

    #[test]
    fn native_donut_accepts_complete_item_type_groups_within_the_saved_row_bound() {
        let mut preview = serde_json::json!({
            "columns":[{"name":"Item_Type","data_type":"VARCHAR"},{"name":"total_revenue","data_type":"DOUBLE"}],
            "rows":(1..=16).map(|i| [format!("Item {i}"), i.to_string()]).collect::<Vec<_>>(),
        });
        let donut = spec(ChartKind::Donut);
        let raw = preview.to_string();
        assert!(validate_native_preview(&donut, &raw, false).is_ok());
        assert!(validate_native_preview(&donut, &raw, true).is_err());
        assert!(validate_native_preview(&spec(ChartKind::Line), &raw, false).is_err());
        assert!(validate_native_preview(&spec(ChartKind::Area), &raw, false).is_err());
        assert!(validate(&donut, &serde_json::from_str(&raw).unwrap()).is_err());
        preview["rows"] = serde_json::json!((1..=81).map(|i| [format!("Item {i}"), i.to_string()]).collect::<Vec<_>>());
        assert!(validate_native_preview(&donut, &preview.to_string(), false).is_err());
    }

    #[test]
    fn validates_chart_semantics_against_saved_rows() {
        let rows = preview();
        assert!(validate(&spec(ChartKind::Bar), &rows).is_ok());
        assert!(validate(&spec(ChartKind::Donut), &rows).is_ok());
        assert_eq!(validate(&spec(ChartKind::Line), &rows).unwrap_err().code, "invalid_chart_config");
        let mut bad = spec(ChartKind::Bar);
        bad.value = "Item_Type".into();
        assert_eq!(validate(&bad, &rows).unwrap_err().code, "invalid_chart_config");
        let mut negative = preview();
        negative.rows[0][1] = Some("-2".into());
        assert_eq!(validate(&spec(ChartKind::Donut), &negative).unwrap_err().code, "invalid_chart_config");
        let mut duplicate = preview();
        duplicate.rows[1][0] = Some("Dairy".into());
        assert_eq!(validate(&spec(ChartKind::Bar), &duplicate).unwrap_err().code, "invalid_chart_config");
    }
}
