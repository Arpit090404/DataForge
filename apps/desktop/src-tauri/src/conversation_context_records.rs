use std::{collections::BTreeSet, fs, io::{BufReader, Read}, path::Path};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::Selection;
use crate::{analytics::MAX_SOURCE_BYTES, evidence, source_schema, storage_error, Dataset, Result};

const RECORD_BYTES: usize = 16 * 1024;
const OUTPUT_BYTES: usize = 32 * 1024;
const MAX_INPUTS: usize = 8;
const PREVIEW_ROWS: usize = 12;

fn missing() -> Value {
    json!({"status":"missing", "limitations":["record_missing"]})
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn source_file_status(path: &Path, size: u64, modified: &str, fingerprint: &str) -> &'static str {
    let matches_registration = |meta: &fs::Metadata| {
        meta.len() == size && crate::modified_ns(meta).ok().map(|n| n.to_string()).as_deref() == Some(modified)
    };
    let Ok(before) = fs::metadata(path) else { return "missing" };
    if !before.is_file() { return "missing" }
    if !matches_registration(&before) { return "changed" }
    if size > MAX_SOURCE_BYTES { return "unverified" }
    let Ok(file) = fs::File::open(path) else { return "missing" };
    let mut reader = BufReader::new(file).take(size + 1);
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let Ok(read) = reader.read(&mut buffer) else { return "missing" };
        if read == 0 { break }
        hash.update(&buffer[..read]);
    }
    let Ok(after) = fs::metadata(path) else { return "missing" };
    if !after.is_file() { return "missing" }
    if reader.limit() != 1 || !matches_registration(&after) || format!("{:x}", hash.finalize()) != fingerprint {
        return "changed";
    }
    "ready"
}

fn dataset_record(conn: &Connection, id: &str) -> Result<Option<Dataset>> {
    let row = conn.query_row(
        "SELECT name,path,size_bytes,modified_ns,fingerprint,registered_at FROM datasets WHERE id=?1",
        [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, u64>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((name, path, size_bytes, modified, fingerprint, registered_at)) = row else { return Ok(None) };
    let status = source_file_status(Path::new(&path), size_bytes, &modified, &fingerprint);
    Ok(Some(Dataset { id: id.into(), name, path: String::new(), size_bytes, registered_at, fingerprint,
        status: status.into(), project_relative_path: None }))
}

fn schema(conn: &Connection, record: &Dataset, limitations: &mut Vec<&'static str>) -> Result<Option<Value>> {
    let id = &record.id;
    let fingerprint = &record.fingerprint;
    // Dataset metadata describes the registered revision, independently of any later execution.
    // Result and execution evidence continue to pin their original DuckDB representations.
    let columns = match source_schema::cached(conn, id, fingerprint)? {
        Some(columns) => columns,
        None => {
            let path: String = conn.query_row(
                "SELECT path FROM datasets WHERE id=?1 AND fingerprint=?2", params![id, fingerprint], |r| r.get(0),
            ).map_err(|_| storage_error())?;
            let file = fs::File::open(path)
                .map_err(|_| crate::error("source_unreadable", "The registered source could not be reopened. Check the file and try again."))?;
            let raw = source_schema::probe(file, record.size_bytes, fingerprint, || Ok(()))?;
            source_schema::store(conn, id, fingerprint, raw.as_deref())?;
            raw.as_deref().and_then(source_schema::parse)
        }
    };
    if columns.is_none() { limitations.push("cached_schema_unavailable"); }
    Ok(columns.map(|columns| json!({"columns":columns})))
}

fn dataset(conn: &Connection, id: &str) -> Result<Value> {
    let Some(record) = dataset_record(conn, id)? else { return Ok(missing()) };
    let mut limitations = Vec::new();
    let status = match record.status.as_str() {
        "ready" => "current",
        "changed" => { limitations.push("source_changed_since_registration"); "stale" }
        "missing" => { limitations.push("registered_file_missing"); "missing" }
        _ => { limitations.push("source_fingerprint_not_reverified_size_limit"); "unverifiable" }
    };
    let cached_schema = if status == "current" { schema(conn, &record, &mut limitations)? } else { None };
    Ok(json!({"status":status,"dataset_id":id,"name":record.name,"size_bytes":record.size_bytes,
        "source_fingerprint":record.fingerprint,"cached_schema":cached_schema,
        "limitations":limitations}))
}

fn cell(conn: &Connection, id: &str) -> Result<Value> {
    let row = conn.query_row(
        "SELECT b.notebook_id,b.kind,b.content,b.language,b.execution_id FROM notebook_blocks b
         JOIN notebooks n ON n.id=b.notebook_id WHERE b.id=?1",
        [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((notebook, kind, content, language, execution)) = row else { return Ok(missing()) };
    // Match the revision identity used by Analytical Audit.
    let revision = digest(format!("{kind}\0{}\0{content}", language.as_deref().unwrap_or("")).as_bytes());
    let mut limitations = Vec::new();
    let content = if content.len() <= RECORD_BYTES { Some(content) } else {
        limitations.push("saved_revision_truncated");
        None
    };
    Ok(json!({"status":"current","cell_id":id,"notebook_id":notebook,"kind":kind,"language":language,
        "content_hash":revision,"saved_revision":content,"linked_execution_id":execution,"limitations":limitations}))
}

struct Execution {
    id: String,
    kind: String,
    status: String,
    row_count: Option<i64>,
    completed_at: Option<String>,
    dataset: String,
    fingerprint: String,
    representation: Option<String>,
    raw_parameters: Option<String>,
}

fn execution(conn: &Connection, project: &str, id: &str) -> Result<Option<Execution>> {
    conn.query_row(
        "SELECT id,operation_type,status,result_row_count,completed_at,dataset_id,source_fingerprint,representation_id,
            CASE WHEN length(CAST(parameters AS BLOB))<=?3 THEN parameters END
         FROM executions WHERE id=?1 AND project_id=?2",
        params![id, project, RECORD_BYTES], |r| Ok(Execution { id:r.get(0)?,kind:r.get(1)?,status:r.get(2)?,
            row_count:r.get(3)?,completed_at:r.get(4)?,dataset:r.get(5)?,fingerprint:r.get(6)?,
            representation:r.get(7)?,raw_parameters:r.get(8)? }),
    ).optional().map_err(|_| storage_error())
}

fn sources(conn: &Connection, run: &Execution, parameters: &Value, limitations: &mut Vec<&'static str>) -> Result<Value> {
    let mut pins = Vec::new();
    let mut ids = BTreeSet::new();
    if !run.dataset.is_empty() && !run.fingerprint.is_empty() {
        ids.insert(run.dataset.as_str());
        pins.push(json!({"dataset_id":run.dataset,"source_fingerprint":run.fingerprint,"representation_id":run.representation}));
    }
    for input in parameters["inputs"].as_array().into_iter().flatten() {
        let id = input["dataset_id"].as_str().or_else(|| {
            matches!(input["kind"].as_str(), Some("dataset" | "file_reference")).then(|| input["id"].as_str()).flatten()
        });
        let (Some(id), Some(hash)) = (id, input["source_fingerprint"].as_str()) else { continue };
        if pins.len() == MAX_INPUTS { limitations.push("source_provenance_truncated"); break }
        if uuid::Uuid::parse_str(id).is_err() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            limitations.push("source_provenance_unverifiable");
            continue;
        }
        if ids.insert(id) || !pins.iter().any(|pin| pin["dataset_id"] == id && pin["source_fingerprint"] == hash) {
            pins.push(json!({"dataset_id":id,"source_fingerprint":hash,"representation_id":input["representation_id"].as_str()
                .filter(|value|uuid::Uuid::parse_str(value).is_ok())}));
        }
    }
    let mut datasets = Vec::new();
    let mut unverified = false;
    for id in ids {
        if let Some(mut record) = dataset_record(conn, id)? {
            if record.status == "unverified" {
                unverified = true;
                record.status = "ready".into(); // The helper still compares the registered fingerprint.
            }
            datasets.push(record);
        }
    }
    let mut status = evidence::source_status(&json!({"inputs":pins}), "", "", &datasets);
    if unverified { limitations.push("source_fingerprint_not_reverified_size_limit"); }
    if status == "current" && (unverified || limitations.iter().any(|item| item.starts_with("source_provenance_"))) {
        status = "unverifiable".into();
    }
    if parameters["inputs"].as_array().into_iter().flatten().any(|input| input["has_more"] == true) {
        limitations.push("execution_input_truncated");
    }
    Ok(json!({"status":status,"sources":pins}))
}

fn provenance(conn: &Connection, run: &Execution, limitations: &mut Vec<&'static str>) -> Result<(Value, Value)> {
    let parameters = run.raw_parameters.as_deref().and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    if parameters.is_none() { limitations.push("execution_provenance_unverifiable_or_truncated"); }
    if run.kind == "python" { limitations.push("python_lineage_incomplete"); }
    let parameters = parameters.unwrap_or(Value::Null);
    let sources = sources(conn, run, &parameters, limitations)?;
    let mut result_inputs = Vec::new();
    for input in parameters["result_inputs"].as_array().into_iter().flatten() {
        if result_inputs.len() == MAX_INPUTS { limitations.push("result_provenance_truncated"); break }
        let Some(id) = input["result_id"].as_str().filter(|id| uuid::Uuid::parse_str(id).is_ok()) else { continue };
        let stored = conn.query_row("SELECT n.execution_id,b.hash IS NOT NULL FROM named_results n
             LEFT JOIN code_output_blobs b ON b.hash=n.payload_hash WHERE n.id=?1 AND n.project_id=(SELECT id FROM project)",
            [id], |r| Ok((r.get::<_, String>(0)?,r.get::<_, bool>(1)?)),
        ).optional().map_err(|_| storage_error())?;
        let (producer, status) = match stored {
            Some((producer, available)) if input["execution_id"] == producer && available => (Some(producer), "available"),
            Some((producer, false)) if input["execution_id"] == producer => (Some(producer), "unavailable"),
            Some(_) => (None, "unverifiable"),
            None => (None, "missing"),
        };
        result_inputs.push(json!({"result_id":id,"execution_id":producer,"status":status}));
    }
    Ok((json!({"execution_id":run.id,"operation":run.kind,"execution_status":run.status,
        "completed_at":run.completed_at,"row_count":run.row_count,"source_provenance":sources,
        "recorded_result_inputs":result_inputs}), parameters))
}

type Blob = (Option<String>, Option<usize>, Option<Vec<u8>>);

fn blob_value((hash, length, bytes): Blob, limitations: &mut Vec<&'static str>) -> Option<Value> {
    let Some(length) = length else { limitations.push("stored_output_missing"); return None };
    if length > OUTPUT_BYTES { limitations.push("stored_output_truncated_by_byte_limit"); return None }
    if let (Some(hash), Some(bytes)) = (hash, bytes) {
        if digest(&bytes) == hash {
            if let Ok(value) = serde_json::from_slice(&bytes) { return Some(value) }
        }
    }
    limitations.push("stored_output_unverifiable");
    None
}

fn table(value: &Value, limitations: &mut Vec<&'static str>) -> Option<Value> {
    let (Some(columns), Some(rows)) = (value["columns"].as_array(), value["rows"].as_array()) else {
        limitations.push("stored_table_unverifiable"); return None
    };
    let columns = columns.iter().map(|column| {
        if let Some(name) = column.as_str() { return Some(json!({"name":name})) }
        let name = column["name"].as_str()?;
        let data_type = column["data_type"].as_str()?;
        Some(json!({"name":name,"data_type":data_type}))
    }).collect::<Option<Vec<_>>>();
    let Some(columns) = columns else { limitations.push("stored_table_unverifiable"); return None };
    let valid_rows = rows.iter().all(|row| row.as_array().is_some_and(|cells| {
        cells.len() == columns.len() && cells.iter().all(|cell| cell.is_string() || cell.is_null())
    }));
    if columns.is_empty() || !valid_rows { limitations.push("stored_table_unverifiable"); return None }
    let truncated = rows.len() > PREVIEW_ROWS || value["has_more"] == true ||
        value["truncated"] == true || value["preview_truncated"] == true;
    if truncated { limitations.push("stored_table_preview_partial"); }
    Some(json!({"columns":columns,"rows":rows.iter().take(PREVIEW_ROWS).collect::<Vec<_>>(),"truncated":truncated}))
}

fn output(conn: &Connection, run: &Execution, metadata: &Value, record: &mut Value, limitations: &mut Vec<&'static str>) -> Result<()> {
    let row = conn.query_row(
        "SELECT o.block_id,o.payload_hash,length(b.payload),CASE WHEN length(b.payload)<=?2 THEN b.payload END,
            c.content,c.language,c.notebook_id FROM code_execution_outputs o LEFT JOIN code_output_blobs b ON b.hash=o.payload_hash
         LEFT JOIN notebook_blocks c ON c.id=o.block_id AND c.kind='code' WHERE o.execution_id=?1",
        params![run.id, OUTPUT_BYTES], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<usize>>(2)?, r.get::<_, Option<Vec<u8>>>(3)?, r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((block, hash, length, bytes, current_code, current_language, notebook_id)) = row else {
        limitations.push("stored_output_missing"); return Ok(())
    };
    record["output_hash"] = json!(hash);
    record["producer_cell_id"] = json!(block);
    record["notebook_id"] = json!(notebook_id);
    let saved_code = metadata[if run.kind == "sql" { "sql" } else { "code" }].as_str();
    match (saved_code, current_code.as_deref()) {
        (_, None) => limitations.push("producer_cell_missing"),
        (None, _) => limitations.push("execution_revision_unverifiable"),
        (Some(saved), Some(current)) if saved != current || current_language.as_deref() != Some(run.kind.as_str()) => {
            limitations.push("execution_revision_stale");
        }
        _ => {}
    }
    let Some(snapshot) = blob_value((hash, length, bytes), limitations) else { return Ok(()) };
    if snapshot["version"] != 1 || snapshot["kind"] != run.kind {
        limitations.push("stored_output_unverifiable"); return Ok(())
    }
    match run.kind.as_str() {
        "sql" if run.status == "succeeded" => { record["table"] = json!(table(&snapshot["value"], limitations)); }
        "python" => {
            let Some(outputs) = snapshot["value"]["outputs"].as_array() else {
                limitations.push("stored_output_unverifiable"); return Ok(())
            };
            let mut included = Vec::new();
            let mut skipped = false;
            if outputs.len() > PREVIEW_ROWS { limitations.push("stored_output_items_truncated"); }
            for item in outputs.iter().take(PREVIEW_ROWS) {
                let projection = match item["kind"].as_str() {
                    Some("stdout" | "result") => item["text"].as_str().map(|text| {
                        if item["truncated"] == true { limitations.push("stored_text_output_partial"); }
                        json!({"kind":item["kind"],"text":text})
                    }),
                    Some("table") => table(item, limitations).map(|data| json!({"kind":"table","table":data})),
                    _ => None,
                };
                if let Some(projection) = projection { included.push(projection) } else { skipped = true; }
            }
            if skipped { limitations.push("non_text_or_diagnostic_output_omitted"); }
            record["outputs"] = json!(included);
        }
        _ => limitations.push("non_successful_or_unsupported_output_omitted"),
    }
    Ok(())
}

fn result(conn: &Connection, project: &str, id: &str) -> Result<Value> {
    let named = conn.query_row(
        "SELECT n.execution_id,n.name,n.row_count,n.payload_hash,length(b.payload),CASE WHEN length(b.payload)<=?3 THEN b.payload END
         FROM named_results n JOIN executions e ON e.id=n.execution_id AND e.project_id=n.project_id
         LEFT JOIN code_output_blobs b ON b.hash=n.payload_hash WHERE n.id=?1 AND n.project_id=?2",
        params![id, project, OUTPUT_BYTES], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<i64>>(2)?, (r.get(3)?, r.get(4)?, r.get(5)?))),
    ).optional().map_err(|_| storage_error())?;
    let execution_id = named.as_ref().map_or(id, |(execution, ..)| execution);
    let Some(run) = execution(conn, project, execution_id)? else { return Ok(missing()) };
    if named.is_none() && !matches!(run.kind.as_str(), "rows" | "group") { return Ok(missing()) }
    let mut limitations = Vec::new();
    let (mut record, _) = provenance(conn, &run, &mut limitations)?;
    if let Some((_, name, row_count, blob)) = named {
        record["result_id"] = json!(id);
        record["name"] = json!(name);
        record["row_count"] = json!(row_count);
        record["output_hash"] = json!(blob.0);
        if let Some(value) = blob_value(blob, &mut limitations) {
            let table_value = if value["version"] == 1 && value["kind"] == "sql" { &value["value"] } else { &value };
            record["table"] = json!(table(table_value, &mut limitations));
        }
    } else {
        let saved: Option<String> = conn.query_row(
            "SELECT p.result_preview_json FROM conversation_proposals p
             WHERE p.execution_id=?1 AND p.conversation_id IN
               (SELECT id FROM conversations WHERE project_id=?2)
               AND p.run_status='succeeded'",
            params![id,project], |r| r.get(0),
        ).optional().map_err(|_| storage_error())?.flatten();
        if let Some(raw) = saved {
            match serde_json::from_str::<Value>(&raw) {
                Ok(preview) if preview["schema_version"] == 1 => {
                    record["table"] = json!(table(&preview,&mut limitations));
                }
                _ => limitations.push("stored_table_unverifiable"),
            }
        } else { limitations.push("execution_rows_not_retained"); }
    }
    Ok(finish(record, limitations))
}

fn finish(mut record: Value, mut limitations: Vec<&'static str>) -> Value {
    record["status"] = if limitations.iter().any(|item| matches!(*item, "execution_revision_stale" | "producer_cell_missing")) {
        json!("stale")
    } else if limitations.contains(&"stored_output_missing") {
        json!("missing")
    } else if limitations.contains(&"stored_output_unverifiable") {
        json!("unverifiable")
    } else { record["source_provenance"]["status"].clone() };
    limitations.sort_unstable();
    limitations.dedup();
    record["limitations"] = json!(limitations);
    record
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn fixture() -> (PathBuf, String, Connection) {
        let root = std::env::temp_dir().join(format!("chat-records-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Context", root.to_str().unwrap()).unwrap().project;
        let path = PathBuf::from(project.path);
        let conn = crate::db(&path).unwrap();
        (path, project.id, conn)
    }

    fn saved_execution(conn: &Connection, project: &str, kind: &str, parameters: Value) -> String {
        let id = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,
            started_at,status,schema_version) VALUES(?1,?2,'','',?3,?4,?5,'succeeded',1)",
            params![id, project, kind, parameters.to_string(), crate::now()]).unwrap();
        id
    }

    #[test]
    fn registered_dataset_projects_cached_schema_and_refreshes_selected_source_status() {
        let (path, project, conn) = fixture();
        let csv = path.join("sales.csv");
        fs::write(&csv, "amount\n1\n").unwrap();
        let source = crate::register_csv_inner(&path, csv.to_str().unwrap()).unwrap();
        let selected = Selection::Dataset { id: source.id.clone() };
        let current = resolve(&conn, &project, &selected).unwrap();
        assert_eq!(current["status"], "current");
        assert_eq!(current["cached_schema"]["columns"], json!([{"name":"amount","data_type":"integer"}]));
        assert!(current.get("path").is_none());
        assert!(matches!(source_schema::cached(&conn, &source.id, &source.fingerprint).unwrap(), Some(Some(_))));
        conn.execute("DELETE FROM dataset_source_schemas WHERE dataset_id=?1", [&source.id]).unwrap();
        assert!(source_schema::cached(&conn, &source.id, &source.fingerprint).unwrap().is_none());
        assert_eq!(resolve(&conn, &project, &selected).unwrap(), current);
        assert!(matches!(source_schema::cached(&conn, &source.id, &source.fingerprint).unwrap(), Some(Some(_))));
        conn.execute("INSERT INTO representations(id,dataset_id,source_fingerprint,table_name,duckdb_version,
            materializer_version,schema_json,created_at,status) VALUES(?1,?2,?3,'internal_table','1','1',?4,?5,'ready')",
            params![Uuid::new_v4().to_string(), source.id, source.fingerprint,
                json!([{"name":"amount","data_type":"integer","physical":"internal_column"}]).to_string(), crate::now()]).unwrap();
        assert_eq!(resolve(&conn, &project, &selected).unwrap(), current);
        fs::write(&csv, "amount\n42\n").unwrap();
        let changed = resolve(&conn, &project, &selected).unwrap();
        assert_eq!(changed["status"], "stale");
        assert!(changed["cached_schema"].is_null());
        fs::remove_file(csv).unwrap();
        let missing = resolve(&conn, &project, &selected).unwrap();
        assert_eq!(missing["status"], "missing");
        assert!(missing["cached_schema"].is_null());
    }

    #[test]
    fn previewable_csv_without_an_analytical_schema_reports_the_limitation() {
        let (path, project, conn) = fixture();
        let csv = path.join("duplicate.csv");
        fs::write(&csv, "amount,Amount\n1,2\n").unwrap();
        let source = crate::register_csv_inner(&path, csv.to_str().unwrap()).unwrap();
        assert!(matches!(source_schema::cached(&conn, &source.id, &source.fingerprint).unwrap(), Some(None)));
        let current = resolve(&conn, &project, &Selection::Dataset { id: source.id }).unwrap();
        assert_eq!(current["status"], "current");
        assert!(current["cached_schema"].is_null());
        assert_eq!(current["limitations"], json!(["cached_schema_unavailable"]));
    }

    #[test]
    fn retained_python_excludes_diagnostics_and_images_and_marks_edited_code() {
        let (path, project, conn) = fixture();
        let notebook = serde_json::to_value(crate::notebook::create_notebook_inner(&path, "Output").unwrap()).unwrap();
        let block = serde_json::to_value(crate::notebook::add_block_inner(&path, notebook["id"].as_str().unwrap(),
            "code", "print(2)", None, None, None, Some("python")).unwrap()).unwrap();
        let id = block["id"].as_str().unwrap();
        let execution = saved_execution(&conn, &project, "python", json!({"code":"print(1)", "private_path":"DO_NOT_SEND"}));
        crate::code_outputs::store(&conn, id, &execution, "python", &json!({"outputs":[
            {"kind":"stdout","text":"1","truncated":true},
            {"kind":"table","columns":["value"],"rows":[["1"]],"truncated":true},
            {"kind":"image","text":"DO_NOT_SEND","data":"DO_NOT_SEND"},
            {"kind":"error","text":"DO_NOT_SEND"}
        ]})).unwrap();
        let selected = Selection::RetainedOutput { id: execution };
        let material = resolve(&conn, &project, &selected).unwrap();
        assert_eq!(material["status"], "stale");
        assert_eq!(material["outputs"][0]["text"], "1");
        assert_eq!(material["outputs"][1]["table"]["rows"], json!([["1"]]));
        assert!(material["limitations"].as_array().unwrap().contains(&json!("stored_text_output_partial")));
        assert!(material["limitations"].as_array().unwrap().contains(&json!("stored_table_preview_partial")));
        assert!(!material.to_string().contains("DO_NOT_SEND"));
    }

    #[test]
    fn named_result_uses_exact_id_and_reports_release_and_unretained_execution() {
        let (path, project, conn) = fixture();
        let id = saved_execution(&conn, &project, "rows", json!({"kind":"rows"}));
        let table = crate::named_results::Table {
            columns: vec![crate::analytics::ResultColumn { name:"region".into(), data_type:"text".into() }],
            rows: vec![vec![Some("west".into())]],
        };
        let first = crate::named_results::publish(&conn, "Regions", &id, &table, None).unwrap();
        let second_id = saved_execution(&conn, &project, "rows", json!({"kind":"rows"}));
        crate::named_results::publish(&conn, "Regions", &second_id, &crate::named_results::Table {
            rows: vec![vec![Some("east".into())]], columns: table.columns,
        }, None).unwrap();
        let selected = Selection::AnalyticalResult { id: first.id.clone() };
        let material = resolve(&conn, &project, &selected).unwrap();
        assert_eq!(material["execution_id"], id);
        assert_eq!(material["table"]["rows"], json!([["west"]]));
        assert_eq!(resolve(&conn, "another-project", &selected).unwrap()["status"], "missing");
        crate::named_results::release(&path, &first.id).unwrap();
        let released = resolve(&conn, &project, &selected).unwrap();
        assert_eq!(released["status"], "missing");
        assert!(released.get("table").is_none());
        let execution = resolve(&conn, &project, &Selection::AnalyticalResult { id }).unwrap();
        assert!(execution["limitations"].as_array().unwrap().contains(&json!("execution_rows_not_retained")));
        assert!(execution.get("table").is_none());
    }
}

pub(super) fn resolve(conn: &Connection, project: &str, selection: &Selection) -> Result<Value> {
    let belongs: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM project WHERE id=?1)",[project],|r|r.get(0))
        .map_err(|_|storage_error())?;
    if !belongs { return Ok(missing()) }
    match selection {
        Selection::Dataset { id } => dataset(conn, id),
        Selection::NotebookCell { id } => cell(conn, id),
        Selection::AnalyticalResult { id } => result(conn, project, id),
        Selection::RetainedOutput { id } => {
            let Some(run) = execution(conn, project, id)? else { return Ok(missing()) };
            if !matches!(run.kind.as_str(), "sql" | "python") { return Ok(missing()) }
            let mut limitations = Vec::new();
            let (mut record, metadata) = provenance(conn, &run, &mut limitations)?;
            output(conn, &run, &metadata, &mut record, &mut limitations)?;
            Ok(finish(record, limitations))
        }
    }
}
