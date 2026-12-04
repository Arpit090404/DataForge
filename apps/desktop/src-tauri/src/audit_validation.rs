use std::{collections::{HashMap, HashSet}, path::Path};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{context::{self, ContextPackage, Material}, MAX_CELLS};
use crate::{db, error, now, storage_error, Result};

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ValidationInput {
    #[serde(default)]
    expectations: Vec<CellExpectation>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CellExpectation {
    cell_id: String,
    expected_rows: Option<u64>,
    #[serde(default)]
    candidate_key: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome { Passed, Failed, Inconclusive }

#[derive(Deserialize, Serialize)]
struct Finding {
    rule: String,
    rule_version: u32,
    outcome: Outcome,
    parameters: Value,
    evidence: Value,
    observation: Value,
    limitations: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ValidationReport {
    version: u32,
    audit_id: String,
    package_version: u32,
    package_hash: String,
    parameters: ValidationInput,
    findings: Vec<Finding>,
    finished_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunStatus { Completed, Failed, Cancelled, Interrupted }

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS audit_validation_reports (
        audit_id TEXT PRIMARY KEY REFERENCES audit_runs(id), payload TEXT NOT NULL
    );").map_err(|_| storage_error())
}

fn finding(rule: &str, outcome: Outcome, parameters: Value, evidence: Value,
    observation: Value, limitations: Vec<String>) -> Finding {
    Finding { rule: rule.into(), rule_version: 1, outcome, parameters, evidence, observation, limitations }
}

fn observed(defect: bool, complete: bool) -> Outcome {
    if defect { Outcome::Failed } else if complete { Outcome::Passed } else { Outcome::Inconclusive }
}

fn type_matches(value: &str, name: &str) -> Option<bool> {
    Some(match name.to_ascii_uppercase().as_str() {
        "BOOLEAN" | "BOOL" => matches!(value, "true" | "false" | "True" | "False"),
        "TINYINT" => value.parse::<i8>().is_ok(),
        "SMALLINT" => value.parse::<i16>().is_ok(),
        "INTEGER" | "INT" => value.parse::<i32>().is_ok(),
        "BIGINT" => value.parse::<i64>().is_ok(),
        "HUGEINT" => value.parse::<i128>().is_ok(),
        "UTINYINT" => value.parse::<u8>().is_ok(),
        "USMALLINT" => value.parse::<u16>().is_ok(),
        "UINTEGER" => value.parse::<u32>().is_ok(),
        "UBIGINT" => value.parse::<u64>().is_ok(),
        "UHUGEINT" => value.parse::<u128>().is_ok(),
        "FLOAT" | "REAL" | "DOUBLE" => value.parse::<f64>().is_ok(),
        "VARCHAR" | "TEXT" | "STRING" => true,
        _ => return None,
    })
}

fn check_table(cell: &Material, expectation: Option<&CellExpectation>, findings: &mut Vec<Finding>) {
    let execution = cell.execution.as_ref().unwrap_or(&Value::Null);
    let output = cell.output.as_ref().unwrap_or(&Value::Null);
    let primary = if output.get("value").is_some() { &output["value"] } else { output };
    let rows = primary["rows"].as_array();
    let columns = primary["columns"].as_array();
    let recorded = execution["row_count"].as_u64();
    let total = primary["total_rows"].as_u64();
    let saved = rows.map(|rows| rows.len() as u64);
    let python_display = primary["outputs"].is_array();
    let has_more = primary["has_more"].as_bool();
    let partial = has_more == Some(true) ||
        cell.limitations.iter().any(|s| matches!(s.as_str(), "output_truncated_by_package_limit" | "saved_output_partial")) ||
        saved.zip(total).is_some_and(|(saved, total)| saved < total);
    let count_conflict = recorded.zip(total).is_some_and(|(recorded, total)| recorded != total)
        || saved.zip(total.or(recorded)).is_some_and(|(saved, total)| saved > total || (has_more == Some(false) && saved != total) || (has_more == Some(true) && saved >= total));
    let revision_matches = !cell.limitations.iter().any(|s| s.starts_with("execution_revision_"));
    let succeeded = execution["status"] == "succeeded";
    let eligible = succeeded && revision_matches && !python_display;
    let complete = eligible && !partial && !count_conflict && saved.zip(total.or(recorded)).is_some_and(|(saved, total)| saved == total);
    let evidence = json!({"cell_id":cell.cell_id,"execution_id":cell.execution_id,"content_hash":cell.content_hash});
    let mut limits = cell.limitations.clone();
    if python_display { limits.push("Python display output does not preserve typed values or missingness.".into()); }
    if !complete { limits.push("Complete typed output could not be established.".into()); }
    let mut add = |rule, outcome, parameters, observation| findings.push(
        finding(rule, outcome, parameters, evidence.clone(), observation, limits.clone()));

    add("output_truncation", observed(partial, complete), json!({}),
        json!({"saved_rows":saved,"declared_has_more":has_more,"partial":partial}));

    let expected = expectation.and_then(|item| item.expected_rows);
    let actual = total.or(recorded);
    let unexpected = eligible && expected.zip(actual).is_some_and(|(expected, actual)| expected != actual);
    add("row_count", observed(count_conflict || unexpected, eligible && actual.is_some() && (complete || expected.is_some())),
        json!({"expected_rows":expected}), json!({"execution_rows":recorded,"output_total_rows":total,"saved_rows":saved}));

    let mut names = HashMap::new();
    let mut schema_errors = 0;
    if let Some(columns) = columns {
        if columns.is_empty() { schema_errors += 1; }
        for (index, col) in columns.iter().enumerate() {
            match (col["name"].as_str(), col["data_type"].as_str()) {
                (Some(name), Some(kind)) if !name.trim().is_empty() && !kind.trim().is_empty() => {
                    if names.insert(name.to_ascii_lowercase(), index).is_some() { schema_errors += 1; }
                }
                _ => schema_errors += 1,
            }
        }
    }
    let mut malformed = 0;
    let mut nulls = 0;
    let mut mismatches = 0;
    let mut unchecked_types = 0;
    let mut null_columns = vec![0; columns.map_or(0, Vec::len)];
    let mut mismatch_columns = vec![0; null_columns.len()];
    let mut duplicates = 0;
    let mut seen = HashSet::new();
    if let (Some(rows), Some(columns)) = (rows, columns) {
        for row in rows {
            let Some(values) = row.as_array().filter(|values| values.len() == columns.len()) else {
                malformed += 1;
                continue;
            };
            if values.iter().any(|value| !value.is_null() && !value.is_string()) {
                malformed += 1;
                continue;
            }
            let record: Vec<_> = values.iter().map(Value::as_str).collect();
            if !seen.insert(record) { duplicates += 1; }
            for (index, (value, col)) in values.iter().zip(columns).enumerate() {
                match value.as_str() {
                    None => { nulls += 1; null_columns[index] += 1; },
                    Some(value) => match type_matches(value, col["data_type"].as_str().unwrap_or_default()) {
                        Some(false) => { mismatches += 1; mismatch_columns[index] += 1; },
                        Some(true) => {}
                        None => unchecked_types += 1,
                    },
                }
            }
        }
    }
    add("output_schema", observed(eligible && schema_errors + malformed > 0, eligible && rows.is_some() && columns.is_some()),
        json!({"case_sensitive_names":false}), json!({"invalid_columns":schema_errors,"malformed_rows":malformed}));
    let complete_rows = complete && columns.is_some() && schema_errors == 0 && malformed == 0;
    add("data_types", observed(eligible && mismatches > 0, complete_rows && unchecked_types == 0),
        json!({"type_family":"boolean, integer, floating point, text"}),
        json!({"mismatches":mismatches,"mismatches_by_column_index":mismatch_columns,"unchecked_non_null_values":unchecked_types}));
    add("missing_values", observed(eligible && nulls > 0, complete_rows), json!({"missing":"null"}),
        json!({"null_values":nulls,"nulls_by_column_index":null_columns,"inspected_rows":seen.len()+duplicates}));
    add("duplicate_records", observed(eligible && duplicates > 0, complete_rows), json!({"equality":"exact saved values"}),
        json!({"duplicate_rows":duplicates,"inspected_rows":seen.len()+duplicates}));

    let explicit = expectation.filter(|item| !item.candidate_key.is_empty());
    let keys: Vec<Vec<&str>> = if let Some(item) = explicit {
        vec![item.candidate_key.iter().map(String::as_str).collect()]
    } else {
        columns.into_iter().flatten().filter_map(|col| col["name"].as_str()).filter(|name| {
            let name = name.to_ascii_lowercase();
            name == "id" || name.ends_with("_id")
        }).take(8).map(|name| vec![name]).collect()
    };
    if keys.is_empty() {
        add("candidate_key", Outcome::Inconclusive, json!({"columns":[]}), json!({"reason":"no_candidate_columns"}));
    }
    for key in keys {
        let positions: Option<Vec<_>> = key.iter().map(|name| names.get(&name.to_ascii_lowercase()).copied()).collect();
        let mut key_duplicates = 0;
        let mut key_nulls = 0;
        if let Some(positions) = &positions {
            let mut keys_seen = HashSet::new();
            for row in rows.into_iter().flatten().filter_map(Value::as_array) {
                let Some(values) = positions.iter().map(|&index| row.get(index)).collect::<Option<Vec<_>>>() else { continue };
                if values.iter().any(|value| !value.is_string() && !value.is_null()) { continue; }
                let values: Vec<_> = values.into_iter().map(Value::as_str).collect();
                if values.iter().any(Option::is_none) { key_nulls += 1; }
                else if !keys_seen.insert(values) { key_duplicates += 1; }
            }
        }
        add("candidate_key", observed(eligible && schema_errors == 0 && (key_duplicates + key_nulls > 0),
                complete_rows && positions.is_some() && saved != Some(0)),
            json!({"columns":key,"selection":if explicit.is_some() {"explicit"} else {"id_name_heuristic"}}),
            json!({"duplicate_keys":key_duplicates,"null_keys":key_nulls,"columns_found":positions.is_some()}));
    }
}

fn check_package(conn: &Connection, id: &str, package: &ContextPackage, input: &ValidationInput) -> Result<Vec<Finding>> {
    let mut findings = Vec::new();
    let mut schemas = HashMap::new();
    for cell in &package.cells {
        if state(conn, id)? != "running" { break; }
        let execution = cell.execution.as_ref().unwrap_or(&Value::Null);
        let evidence = json!({"cell_id":cell.cell_id,"execution_id":cell.execution_id,"content_hash":cell.content_hash,"role":cell.role});
        let status = execution["status"].as_str();
        findings.push(finding("execution_status", match status {
            Some("succeeded") => Outcome::Passed,
            Some("failed" | "cancelled" | "interrupted") => Outcome::Failed,
            _ => Outcome::Inconclusive,
        }, json!({}), evidence.clone(), json!({"status":status,"kind":cell.kind}), cell.limitations.clone()));

        let stale = cell.limitations.iter().any(|limit| matches!(limit.as_str(), "source_stale" | "source_missing"));
        let unavailable = cell.limitations.iter().any(|limit| limit.starts_with("source_") || limit == "sources_truncated");
        findings.push(finding("source_freshness", observed(stale, status.is_some() && !cell.sources.is_empty() && !unavailable),
            json!({"as_of":"scope_confirmation"}), evidence.clone(), json!({"source_count":cell.sources.len()}), cell.limitations.clone()));

        let gaps = cell.limitations.iter().filter(|limit| {
            limit.starts_with("source_") || limit.starts_with("execution_revision_") || limit.starts_with("execution_parameters_")
                || limit.starts_with("dataset_schema_") || matches!(limit.as_str(), "python_lineage_incomplete" |
                    "sources_truncated" | "named_result_input_missing" | "execution_input_truncated")
        }).collect::<Vec<_>>();
        let provenance_available = gaps.is_empty() && package.excluded_cell_ids.is_empty() && status.is_some()
            && execution["parameters"].is_object() && !cell.sources.is_empty();
        findings.push(finding("provenance", observed(false, provenance_available), json!({}), evidence.clone(),
            json!({"gaps":gaps,"excluded_cells":package.excluded_cell_ids}), cell.limitations.clone()));

        for source in &cell.sources {
            let schema = source["schema"].as_array();
            let mut names = HashSet::new();
            let malformed = schema.is_some_and(|columns| columns.is_empty() || columns.iter().any(|col| {
                col["name"].as_str().is_none_or(|name| name.trim().is_empty() || !names.insert(name.to_ascii_lowercase()))
                    || col["data_type"].as_str().is_none_or(|kind| kind.trim().is_empty())
            }));
            let key = source["representation_id"].as_str().zip(source["source_fingerprint"].as_str());
            let mismatch = match (key, schema) {
                (Some(key), Some(schema)) => schemas.entry(key).or_insert(schema) != &schema,
                _ => false,
            };
            findings.push(finding("pinned_source_schema", observed(malformed || mismatch, key.is_some() && schema.is_some()),
                json!({"compare":"same representation and fingerprint"}), json!({
                    "cell_id":cell.cell_id,"execution_id":cell.execution_id,"dataset_id":source["dataset_id"],
                    "representation_id":source["representation_id"],"source_fingerprint":source["source_fingerprint"]
                }), json!({"invalid_schema":malformed,"conflicting_schema":mismatch}), cell.limitations.clone()));
        }
        if cell.kind != "markdown" {
            check_table(cell, input.expectations.iter().find(|item| item.cell_id == cell.cell_id), &mut findings);
        }
    }
    for reference in &package.evidence {
        let output = reference["output_status"].as_str();
        let source = reference["source_status"].as_str();
        findings.push(finding("evidence_availability",
            observed(matches!(output, Some("missing" | "released" | "unavailable")) || matches!(source, Some("stale" | "missing")),
                matches!(output, Some("available" | "snapshot_available")) && source == Some("current")),
            json!({"as_of":"scope_confirmation"}), json!({"evidence_id":reference["id"],"execution_id":reference["execution_id"]}),
            json!({"output_status":output,"source_status":source}), vec!["Recorded evidence availability does not verify analytical correctness.".into()]));
    }
    Ok(findings)
}

fn validate_input(package: &ContextPackage, input: &ValidationInput) -> Result<()> {
    let mut cells = HashSet::new();
    if input.expectations.len() > MAX_CELLS || input.expectations.iter().any(|item| {
        item.cell_id.len() > 64 || !cells.insert(&item.cell_id) ||
            !package.cells.iter().any(|cell| cell.cell_id == item.cell_id && cell.kind != "markdown") ||
            item.candidate_key.len() > 8 || item.candidate_key.iter().any(|name| name.trim().is_empty() || name.len() > 256)
            || item.candidate_key.iter().map(|name| name.to_ascii_lowercase()).collect::<HashSet<_>>().len() != item.candidate_key.len()
    }) {
        return Err(error("invalid_audit_validation_input", "Use unique confirmed analytical cells and at most eight distinct key columns per cell."));
    }
    Ok(())
}

pub(in crate::audit) fn state(conn: &Connection, id: &str) -> Result<String> {
    conn.query_row("SELECT a.status FROM audit_runs a JOIN investigations i ON i.id=a.investigation_id
        JOIN project p ON p.id=i.project_id WHERE a.id=?1", [id], |row| row.get(0))
        .optional().map_err(|_| storage_error())?
        .ok_or_else(|| error("audit_missing", "The audit is not in the active project."))
}

fn claim(conn: &mut Connection, id: &str, input: &ValidationInput) -> Result<ContextPackage> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    if state(&tx, id)? != "ready" {
        return Err(error("invalid_audit_state", "Only a ready audit can start validation."));
    }
    let active: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM audit_runs WHERE status IN ('running','cancel_requested'))",
        [], |row| row.get(0)).map_err(|_| storage_error())?;
    if active { return Err(error("audit_busy", "Another audit is already running in this project.")); }
    let package = context::read_pinned(&tx, id)?;
    validate_input(&package, input)?;
    tx.execute("UPDATE audit_runs SET status='running', updated_at=?2 WHERE id=?1", params![id, now()])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(package)
}

fn finish(conn: &mut Connection, id: &str, report: Option<&str>) -> Result<RunStatus> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let update = |status| tx.execute("UPDATE audit_runs SET status=?2, updated_at=?3 WHERE id=?1",
        params![id, status, now()]).map_err(|_| storage_error());
    let result = match state(&tx, id)?.as_str() {
        "cancel_requested" => { update("cancelled")?; RunStatus::Cancelled }
        "interrupted" => return Ok(RunStatus::Interrupted),
        "running" => {
            if let Some(payload) = report {
                tx.execute("INSERT INTO audit_validation_reports(audit_id,payload) VALUES(?1,?2)", params![id,payload])
                    .map_err(|_| storage_error())?;
                update("completed")?;
                RunStatus::Completed
            } else {
                update("failed")?;
                RunStatus::Failed
            }
        }
        _ => return Err(error("invalid_audit_state", "This audit cannot publish validation findings.")),
    };
    tx.commit().map_err(|_| storage_error())?;
    Ok(result)
}

pub(crate) fn run(project: &Path, id: &str, input: ValidationInput) -> Result<RunStatus> {
    let mut conn = db(project)?;
    let package = claim(&mut conn, id, &input)?;
    let work = (|| {
        let bytes = serde_json::to_vec(&package).map_err(|_| storage_error())?;
        let findings = check_package(&conn, id, &package, &input)?;
        let report = ValidationReport { version: 1, audit_id: id.into(), package_version: package.version,
            package_hash: format!("{:x}", Sha256::digest(bytes)), parameters: input, findings, finished_at: now() };
        serde_json::to_string(&report).map_err(|_| storage_error())
    })();
    match work {
        Ok(report) => match finish(&mut conn, id, Some(&report)) {
            Ok(status) => Ok(status),
            Err(failure) => match finish(&mut conn, id, None)? {
                RunStatus::Failed => Err(failure),
                status => Ok(status),
            },
        },
        Err(failure) => match finish(&mut conn, id, None)? {
            RunStatus::Failed => Err(failure),
            status => Ok(status),
        },
    }
}

pub(crate) fn get(project: &Path, id: &str) -> Result<Option<ValidationReport>> {
    let conn = db(project)?;
    state(&conn, id)?;
    read(&conn, id)
}

pub(in crate::audit) fn read(conn: &Connection, id: &str) -> Result<Option<ValidationReport>> {
    let payload: Option<String> = conn.query_row("SELECT payload FROM audit_validation_reports WHERE audit_id=?1", [id], |r| r.get(0))
        .optional().map_err(|_| storage_error())?;
    payload.map(|payload| serde_json::from_str(&payload).map_err(|_| storage_error())).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{self, tests::{fixture, input}};

    fn outcomes(findings: &[Finding], rule: &str, cell: &str) -> Vec<Outcome> {
        findings.iter().filter(|finding| finding.rule == rule && finding.evidence["cell_id"] == cell)
            .map(|finding| finding.outcome).collect()
    }

    #[test]
    fn pinned_defects_and_expectations_persist_after_notebook_edit() {
        let (root, project, investigation, cell, support) = fixture();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE audit_validation_reports; PRAGMA user_version=12;").unwrap();
        drop(conn);
        let conn = db(&project).unwrap();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,result_row_count,schema_version)
            VALUES('first',(SELECT id FROM project),'missing-source','fingerprint','sql',?1,'2026-01-01','succeeded',4,3)",
            [json!({"code_block_id":cell,"sql":"SELECT 1"}).to_string()]).unwrap();
        crate::code_outputs::store(&conn, &cell, "first", "sql", &json!({
            "columns":[{"name":"id","data_type":"INTEGER"},{"name":"value","data_type":"INTEGER"}],
            "rows":[["1","3"],["1","3"],["2",null],["3","oops"]],"has_more":false,"total_rows":4
        })).unwrap();
        drop(conn);
        let draft = audit::create(&project, input(&investigation, &cell, &support)).unwrap();
        assert!(run(&project, &draft.id, ValidationInput::default()).is_err());
        audit::confirm(&project, &draft.id).unwrap();
        crate::notebook::update_block_inner(&project, &cell, "SELECT 42", None).unwrap();
        let expectations = ValidationInput { expectations: vec![CellExpectation {
            cell_id: cell.clone(), expected_rows: Some(5), candidate_key: vec!["id".into()],
        }] };
        assert!(matches!(run(&project, &draft.id, expectations).unwrap(), RunStatus::Completed));
        assert!(run(&project, &draft.id, ValidationInput::default()).is_err());
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let report = get(&project, &draft.id).unwrap().unwrap();
        for rule in ["missing_values","duplicate_records","candidate_key","data_types","row_count","source_freshness"] {
            assert_eq!(outcomes(&report.findings, rule, &cell), [Outcome::Failed], "{rule}");
        }
        assert_eq!(outcomes(&report.findings, "output_schema", &cell), [Outcome::Passed]);
        assert_eq!(outcomes(&report.findings, "execution_status", &cell), [Outcome::Passed]);
        assert_eq!(outcomes(&report.findings, "provenance", &cell), [Outcome::Inconclusive]);
        assert_eq!(report.package_hash.len(), 64);
        assert_eq!(audit::get(&project, &draft.id).unwrap().freshness, "outdated");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn partial_output_never_passes_table_wide_checks() {
        let mut material: Material = serde_json::from_value(json!({
            "cell_id":"test","notebook_id":"n","role":"target","kind":"code","execution_id":"first",
            "limitations":["saved_output_partial"],"sources":[],
            "execution":{"status":"succeeded","row_count":100},
            "output":{"value":{"columns":[{"name":"id","data_type":"INTEGER"}],"rows":[["1"]],"has_more":true,"total_rows":100}}
        })).unwrap();
        let mut findings = Vec::new();
        check_table(&material, None, &mut findings);
        for rule in ["missing_values","duplicate_records","candidate_key","data_types","row_count"] {
            assert_eq!(outcomes(&findings, rule, "test"), [Outcome::Inconclusive], "{rule}");
        }
        assert_eq!(outcomes(&findings, "output_truncation", "test"), [Outcome::Failed]);
        material.limitations.clear();
        material.execution = Some(json!({"status":"succeeded","row_count":1}));
        let output = &mut material.output.as_mut().unwrap()["value"];
        output["total_rows"] = json!(1);
        output["has_more"] = json!(false);
        findings.clear();
        check_table(&material, None, &mut findings);
        for rule in ["missing_values","duplicate_records","candidate_key","data_types","row_count","output_truncation"] {
            assert_eq!(outcomes(&findings, rule, "test"), [Outcome::Passed], "{rule}");
        }
        material.output.as_mut().unwrap()["value"]["rows"] = json!([["1", "extra column"]]);
        findings.clear();
        check_table(&material, None, &mut findings);
        assert_eq!(outcomes(&findings, "output_schema", "test"), [Outcome::Failed]);
    }

    #[test]
    fn cancellation_and_recovery_prevent_late_publication() {
        let (root, project, investigation, cell, support) = fixture();
        let first = audit::create(&project, input(&investigation, &cell, &support)).unwrap();
        let second = audit::create(&project, input(&investigation, &cell, &support)).unwrap();
        for run in [&first, &second] { audit::confirm(&project, &run.id).unwrap(); }
        let mut conn = db(&project).unwrap();
        claim(&mut conn, &first.id, &ValidationInput::default()).unwrap();
        assert!(claim(&mut conn, &second.id, &ValidationInput::default()).is_err());
        audit::request_cancel(&project, &first.id).unwrap();
        assert_eq!(state(&conn, &first.id).unwrap(), "cancel_requested");
        assert!(matches!(finish(&mut conn, &first.id, Some("{}")).unwrap(), RunStatus::Cancelled));
        assert!(get(&project, &first.id).unwrap().is_none());
        claim(&mut conn, &second.id, &ValidationInput::default()).unwrap();
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert!(matches!(finish(&mut conn, &second.id, Some("{}")).unwrap(), RunStatus::Interrupted));
        assert!(get(&project, &second.id).unwrap().is_none());
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn storage_failure_cannot_leave_completed_status_or_findings() {
        let (root, project, investigation, cell, support) = fixture();
        let draft = audit::create(&project, input(&investigation, &cell, &support)).unwrap();
        audit::confirm(&project, &draft.id).unwrap();
        let conn = db(&project).unwrap();
        conn.execute_batch("CREATE TRIGGER reject_audit_completion BEFORE UPDATE ON audit_runs
            WHEN NEW.status='completed' BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
        assert!(run(&project, &draft.id, ValidationInput::default()).is_err());
        assert_eq!(state(&conn, &draft.id).unwrap(), "failed");
        assert!(get(&project, &draft.id).unwrap().is_none());
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }
}
