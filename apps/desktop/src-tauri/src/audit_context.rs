use std::{collections::HashSet, path::Path};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{AuditRun, MAX_CELLS};
use crate::{db, error, storage_error, Result};

const RECORD_BYTES: usize = 16 * 1024;
const OUTPUT_BYTES: usize = 32 * 1024;
const MAX_INPUTS: usize = 8;

#[derive(Serialize, Deserialize)]
pub(in crate::audit) struct Material {
    pub(in crate::audit) cell_id: String,
    notebook_id: String,
    pub(in crate::audit) role: String,
    reason: Option<String>,
    pub(in crate::audit) kind: String,
    language: Option<String>,
    pub(in crate::audit) content_hash: Option<String>,
    saved_revision: Option<String>,
    pub(in crate::audit) execution_id: Option<String>,
    pub(in crate::audit) execution: Option<Value>,
    pub(in crate::audit) output: Option<Value>,
    pub(in crate::audit) sources: Vec<Value>,
    pub(in crate::audit) limitations: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ContextPackage {
    pub(in crate::audit) version: u32,
    audit_id: String,
    investigation_id: String,
    objective: String,
    pub(in crate::audit) cells: Vec<Material>,
    pub(in crate::audit) evidence: Vec<Value>,
    pub(in crate::audit) excluded_cell_ids: Vec<String>,
    freshness: String,
    freshness_reasons: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Suggestion {
    cell_id: String,
    reason: String,
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS audit_context_packages (
        audit_id TEXT PRIMARY KEY REFERENCES audit_runs(id), payload TEXT NOT NULL
    );").map_err(|_| storage_error())
}

fn parse(raw: Option<String>, label: &str, limitations: &mut Vec<String>) -> Option<Value> {
    match raw {
        None => limitations.push(format!("{label}_missing")),
        Some(raw) if raw.len() > RECORD_BYTES => limitations.push(format!("{label}_truncated")),
        Some(raw) => match serde_json::from_str(&raw) {
            Ok(value) => return Some(value),
            Err(_) => limitations.push(format!("{label}_unverifiable")),
        },
    }
    None
}

fn inputs(metadata: &Value) -> impl Iterator<Item = &Value> {
    metadata["inputs"].as_array().into_iter().flatten()
        .chain(metadata["result_inputs"].as_array().into_iter().flatten())
}

fn result_id(input: &Value) -> Option<&str> {
    input["result_id"].as_str().or_else(|| {
        if input["kind"] == "named_result" { input["id"].as_str() } else { None }
    })
}

fn source_id(input: &Value) -> Option<&str> {
    input["dataset_id"].as_str().or_else(|| match input["kind"].as_str() {
        Some("dataset" | "file_reference") => input["id"].as_str(),
        _ => None,
    })
}

fn execution_material(conn: &Connection, cell: &super::AuditCell, item: &mut Material, datasets: &[crate::Dataset]) -> Result<()> {
    let Some(id) = item.execution_id.as_deref() else {
        if cell.kind != "markdown" { item.limitations.push("execution_missing".into()); }
        return Ok(());
    };
    let row = conn.query_row(
        "SELECT operation_type,substr(parameters,1,16385),dataset_id,representation_id,source_fingerprint,
            started_at,completed_at,status,result_row_count,duckdb_version,substr(error_summary,1,2048)
         FROM executions WHERE id=?1 AND project_id=(SELECT id FROM project)",
        [id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,Option<String>>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,
            r.get::<_,Option<String>>(6)?,r.get::<_,String>(7)?,r.get::<_,Option<i64>>(8)?,
            r.get::<_,Option<String>>(9)?,r.get::<_,Option<String>>(10)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((kind, raw, dataset, representation, fingerprint, started, completed, status, count, engine, failure)) = row else {
        item.limitations.push("execution_missing".into());
        return Ok(());
    };
    let metadata = parse(Some(raw), "execution_parameters", &mut item.limitations).unwrap_or(Value::Null);
    if status != "succeeded" { item.limitations.push(format!("execution_{status}")); }
    if kind == "python" || cell.language.as_deref() == Some("python") { item.limitations.push("python_lineage_incomplete".into()); }
    if cell.kind == "code" {
        let executed = metadata[if kind == "sql" { "sql" } else { "code" }].as_str();
        match executed {
            None => item.limitations.push("execution_revision_unverifiable".into()),
            Some(code) if Some(code) != cell.content.as_deref() || cell.language.as_deref() != Some(kind.as_str()) => {
                item.limitations.push("execution_revision_stale".into());
            }
            _ => {}
        }
    }
    let primary = json!({"dataset_id": dataset, "representation_id": representation, "source_fingerprint": fingerprint});
    let sources = inputs(&metadata).filter(|input| source_id(input).is_some())
        .chain((!dataset.is_empty() && !inputs(&metadata).any(|input| source_id(input) == Some(dataset.as_str()))).then_some(&primary));
    for (index, input) in sources.enumerate() {
        if index == MAX_INPUTS { item.limitations.push("sources_truncated".into()); break; }
        let schema = match input["representation_id"].as_str() {
            Some(id) => conn.query_row(
                "SELECT substr(schema_json,1,16385) FROM representations WHERE id=?1 AND dataset_id=?2 AND source_fingerprint=?3",
                params![id, source_id(input), input["source_fingerprint"].as_str()], |r| r.get(0),
            ).optional().map_err(|_| storage_error())?,
            None => None,
        };
        let schema = parse(schema, "dataset_schema", &mut item.limitations);
        item.sources.push(json!({"dataset_id": source_id(input), "representation_id": input["representation_id"],
            "source_fingerprint": input["source_fingerprint"], "schema": schema}));
    }
    let source_status = crate::evidence::source_status(&metadata, &dataset, &fingerprint, datasets);
    if source_status != "current" { item.limitations.push(format!("source_{source_status}")); }
    for input in inputs(&metadata).filter(|input| result_id(input).is_some()).take(MAX_INPUTS) {
        let result = result_id(input).unwrap_or_default();
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM named_results n JOIN code_output_blobs b ON b.hash=n.payload_hash
             WHERE n.id=?1 AND n.project_id=(SELECT id FROM project) AND n.deleted_at IS NULL)",
            [result], |r| r.get(0),
        ).map_err(|_| storage_error())?;
        if !exists { item.limitations.push("named_result_input_missing".into()); }
    }
    if inputs(&metadata).any(|input| input["has_more"] == true) { item.limitations.push("execution_input_truncated".into()); }
    item.execution = Some(json!({"operation_type":kind, "parameters":metadata, "started_at":started,
        "completed_at":completed,"status":status,"row_count":count,"engine":engine,"error":failure}));

    let blob = conn.query_row(
        "SELECT hash,length(payload),CASE WHEN length(payload)<=?2 THEN payload END
         FROM code_output_blobs WHERE hash=COALESCE(
           (SELECT payload_hash FROM code_execution_outputs WHERE execution_id=?1),
           (SELECT payload_hash FROM named_results WHERE execution_id=?1 AND payload_hash IS NOT NULL
              GROUP BY execution_id HAVING count(*)=1))",
        params![id, OUTPUT_BYTES], |r| Ok((r.get::<_,String>(0)?,r.get::<_,usize>(1)?,r.get::<_,Option<Vec<u8>>>(2)?)),
    ).optional().map_err(|_| storage_error())?;
    match blob {
        Some((_, size, _)) if size > OUTPUT_BYTES => item.limitations.push("output_truncated_by_package_limit".into()),
        Some((hash, _, Some(bytes))) if format!("{:x}", Sha256::digest(&bytes)) == hash => {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) => {
                    if value["value"]["has_more"] == true || value["value"]["truncated"] == true ||
                        value["value"]["outputs"].as_array().into_iter().flatten().any(|o| o.get("data_ref").is_some() || o["truncated"] == true) {
                        item.limitations.push("saved_output_partial".into());
                    }
                    item.output = Some(value);
                }
                Err(_) => item.limitations.push("output_unverifiable".into()),
            }
        }
        Some(_) => item.limitations.push("output_unverifiable".into()),
        None => item.limitations.push("saved_output_missing".into()),
    }
    Ok(())
}

pub(in crate::audit) fn pin(conn: &Connection, project: &Path, run: &AuditRun, mut excluded: Vec<String>) -> Result<()> {
    excluded.sort();
    excluded.dedup();
    if excluded.len() > MAX_CELLS || excluded.iter().any(|id| uuid::Uuid::parse_str(id).is_err() || run.cells.iter().any(|cell| cell.cell_id == *id)) {
        return Err(error("invalid_audit_scope", "Invalid excluded audit context."));
    }
    for id in &excluded {
        super::cell_snapshot(conn, &super::project_id(conn)?, id, "context", None)?;
    }
    let datasets = crate::list_datasets_inner(conn)?;
    let mut cells = Vec::new();
    for cell in &run.cells {
        let mut item = Material {
            cell_id: cell.cell_id.clone(), notebook_id: cell.notebook_id.clone(), role: cell.role.clone(),
            reason: cell.reason.clone(), kind: cell.kind.clone(), language: cell.language.clone(),
            content_hash: cell.content_hash.clone(), saved_revision: cell.content.clone(),
            execution_id: cell.latest_execution_id.clone(), execution: None, output: None,
            sources: Vec::new(), limitations: Vec::new(),
        };
        if item.saved_revision.as_ref().is_some_and(|code| code.len() > RECORD_BYTES) {
            item.saved_revision = None;
            item.limitations.push("saved_revision_truncated".into());
        }
        if cell.language.as_deref() == Some("python") && item.execution_id.is_none() {
            item.limitations.push("python_lineage_incomplete".into());
        }
        execution_material(conn, cell, &mut item, &datasets)?;
        cells.push(item);
    }
    let mut evidence = Vec::new();
    for id in &run.evidence_ids {
        let reference = match crate::evidence::read(conn, id, &datasets, project) {
            Ok(record) if record.belongs_to(&run.investigation_id) => {
                let mut reference = serde_json::to_value(record).map_err(|_| storage_error())?;
                reference.as_object_mut().ok_or_else(storage_error)?.remove("parameters");
                reference.as_object_mut().ok_or_else(storage_error)?.remove("notebooks");
                reference
            }
            Ok(_) => return Err(error("invalid_audit_scope", "Evidence belongs to another investigation.")),
            Err(failure) if failure.code == "evidence_missing" => json!({"id":id,"output_status":"missing"}),
            Err(failure) => return Err(failure),
        };
        evidence.push(reference);
    }
    let package = ContextPackage { version: 1, audit_id: run.id.clone(), investigation_id: run.investigation_id.clone(),
        objective: run.objective.clone(), cells, evidence, excluded_cell_ids: excluded, freshness: "current".into(), freshness_reasons: Vec::new() };
    let payload = serde_json::to_string(&package).map_err(|_| storage_error())?;
    if payload.len() > 12 * 1024 * 1024 {
        return Err(error("audit_package_limit", "Audit context exceeds 12 MiB. Confirm fewer cells."));
    }
    conn.execute("INSERT INTO audit_context_packages(audit_id,payload) VALUES(?1,?2)", params![run.id,payload])
        .map_err(|_| storage_error())?;
    Ok(())
}

pub(crate) fn get(project: &Path, id: &str) -> Result<ContextPackage> {
    let conn = db(project)?;
    let run = super::load(&conn, project, id)?;
    let mut package = read_pinned(&conn, id)?;
    package.freshness = run.freshness;
    package.freshness_reasons = run.freshness_reasons;
    Ok(package)
}

pub(in crate::audit) fn read_pinned(conn: &Connection, id: &str) -> Result<ContextPackage> {
    let payload: String = conn.query_row("SELECT payload FROM audit_context_packages WHERE audit_id=?1", [id], |r| r.get(0))
        .optional().map_err(|_| storage_error())?
        .ok_or_else(|| error("audit_context_missing", "Confirm a new audit scope to create a context package."))?;
    if payload.len() > 12 * 1024 * 1024 {
        return Err(error("audit_package_limit", "The pinned package exceeds its byte budget."));
    }
    let package: ContextPackage = serde_json::from_str(&payload).map_err(|_| storage_error())?;
    if package.version != 1 || package.audit_id != id || package.cells.len() > MAX_CELLS {
        return Err(error("invalid_audit_package", "The pinned package does not match the supported audit scope."));
    }
    Ok(package)
}

pub(crate) fn suggest(project: &Path, notebook: &str, targets: &[String]) -> Result<Vec<Suggestion>> {
    if targets.is_empty() { return Ok(Vec::new()); }
    if targets.len() > MAX_CELLS { return Err(error("invalid_audit_scope", "Select at most 40 targets.")); }
    let conn = db(project)?;
    let owner = super::project_id(&conn)?;
    let mut suggestions: Vec<(bool, Suggestion)> = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for target in targets {
        let cell = super::cell_snapshot(&conn, &owner, target, "target", None)?;
        if cell.notebook_id != notebook { return Err(error("invalid_audit_scope", "Targets must belong to this notebook.")); }
        let Some(id) = cell.latest_execution_id else { continue };
        let execution = conn.query_row(
            "SELECT started_at,substr(parameters,1,16385),dataset_id FROM executions WHERE id=?1 AND project_id=?2",
            params![id,owner], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)),
        ).optional().map_err(|_| storage_error())?;
        let Some((started, raw, dataset)) = execution else { continue };
        let metadata = parse(Some(raw), "execution_parameters", &mut Vec::new()).unwrap_or(Value::Null);
        let mut producers = HashSet::new();
        let mut sources: HashSet<&str> = inputs(&metadata).filter_map(source_id).collect();
        if !dataset.is_empty() { sources.insert(&dataset); }
        for input in inputs(&metadata) {
            if let Some(id) = input["execution_id"].as_str() { producers.insert(id.to_owned()); }
            if let Some(result) = result_id(input) {
                if let Some(id) = conn.query_row("SELECT execution_id FROM named_results WHERE id=?1 AND project_id=?2",
                    params![result,owner], |r| r.get::<_,String>(0)).optional().map_err(|_| storage_error())? {
                    producers.insert(id);
                }
            }
            if input["kind"] == "sql_result" {
                if let Some(id) = input["id"].as_str() { producers.insert(id.to_owned()); }
            }
        }
        let mut stmt = conn.prepare(
            "SELECT b.id,e.id,substr(e.parameters,1,16385),e.dataset_id,e.started_at FROM executions e JOIN notebook_blocks b ON
              (b.execution_id=e.id OR b.id=CASE WHEN json_valid(e.parameters) THEN json_extract(e.parameters,'$.code_block_id') END)
             WHERE b.notebook_id=?1 AND e.project_id=?2 AND e.started_at<=?3 AND e.id<>?4 AND e.status='succeeded'
             ORDER BY e.started_at DESC,e.id,b.id LIMIT 200"
        ).map_err(|_| storage_error())?;
        let rows = stmt.query_map(params![notebook,owner,started,id], |r| {
            Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?))
        }).map_err(|_| storage_error())?;
        for row in rows {
            let (cell_id, execution, raw, dataset, candidate_started) = row.map_err(|_| storage_error())?;
            if targets.contains(&cell_id) { continue; }
            let params: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
            let explicit = producers.contains(&execution);
            let reason = if explicit {
                "An earlier execution of this cell produced a recorded input. Check that the saved revision still matches."
            } else if candidate_started < started && (sources.contains(dataset.as_str()) || inputs(&params).filter_map(source_id).any(|id| sources.contains(id))) {
                "An earlier execution of this cell used a shared source. This does not establish a dependency."
            } else { continue };
            match seen.get(&cell_id).copied() {
                Some((index, false)) if explicit => {
                    suggestions[index] = (true, Suggestion { cell_id: cell_id.clone(), reason: reason.into() });
                    seen.insert(cell_id, (index, true));
                }
                Some(_) => {}
                None => {
                    seen.insert(cell_id.clone(), (suggestions.len(), explicit));
                    suggestions.push((explicit, Suggestion { cell_id, reason: reason.into() }));
                }
            }
        }
    }
    suggestions.sort_by_key(|(explicit, _)| !explicit);
    Ok(suggestions.into_iter().take(MAX_CELLS).map(|(_, suggestion)| suggestion).collect())
}
