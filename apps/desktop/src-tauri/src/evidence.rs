use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::{db, error, now, storage_error, Result};

const MAX_EVIDENCE: i64 = 200;
const MAX_FINDINGS: i64 = 200;
const MAX_CITATIONS: usize = 20;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FindingKind { Hypothesis, Finding }
impl FindingKind { fn as_str(self) -> &'static str { match self { Self::Hypothesis => "hypothesis", Self::Finding => "finding" } } }

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum EvidenceRole { Supports, Qualifies, Contradicts }
impl EvidenceRole { fn as_str(self) -> &'static str {
    match self { Self::Supports => "supports", Self::Qualifies => "qualifies", Self::Contradicts => "contradicts" }
} }

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CitationInput { evidence_id: String, role: EvidenceRole }

#[derive(Debug, Serialize)]
pub(super) struct NotebookAttachment {
    id: String, evidence_id: String, notebook_id: String, block_id: String, created_at: String,
    status: String,
}

#[derive(Debug, Serialize)]
pub(super) struct Evidence {
    id: String, investigation_id: String, execution_id: String, result_id: Option<String>, created_at: String,
    operation_type: String, parameters: serde_json::Value, dataset_id: String, source_fingerprint: String,
    representation_id: Option<String>, duckdb_version: Option<String>,
    pub(super) source_status: String, pub(super) output_status: String, result_alias_retired: bool,
    notebooks: Vec<NotebookAttachment>,
}

impl Evidence {
    pub(super) fn belongs_to(&self, investigation: &str) -> bool { self.investigation_id == investigation }
}

#[derive(Debug, Serialize)]
pub(super) struct Citation { evidence_id: String, role: String, source_status: String, output_status: String }

#[derive(Debug, Serialize)]
pub(super) struct Finding {
    id: String, investigation_id: String, kind: String, title: String, statement: String,
    limitations: String, created_at: String, support_status: String, citations: Vec<Citation>,
}

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE investigation_evidence (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
            execution_id TEXT NOT NULL REFERENCES executions(id), result_id TEXT REFERENCES named_results(id),
            created_at TEXT NOT NULL);
        CREATE INDEX investigation_evidence_order ON investigation_evidence(investigation_id,created_at,id);
        CREATE TABLE evidence_notebooks (
            id TEXT PRIMARY KEY, evidence_id TEXT NOT NULL REFERENCES investigation_evidence(id),
            notebook_id TEXT NOT NULL, block_id TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);
        CREATE INDEX evidence_notebooks_evidence ON evidence_notebooks(evidence_id,created_at,id);
        CREATE TABLE investigation_findings (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
            kind TEXT NOT NULL CHECK(kind IN ('hypothesis','finding')), title TEXT NOT NULL,
            statement TEXT NOT NULL, limitations TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE INDEX investigation_findings_order ON investigation_findings(investigation_id,created_at,id);
        CREATE TABLE finding_citations (
            finding_id TEXT NOT NULL REFERENCES investigation_findings(id),
            evidence_id TEXT NOT NULL REFERENCES investigation_evidence(id),
            role TEXT NOT NULL CHECK(role IN ('supports','qualifies','contradicts')),
            PRIMARY KEY(finding_id,evidence_id));")
        .map_err(|_| storage_error())
}

fn authored_text(input: &str, max: usize, code: &'static str, multiline: bool) -> Result<String> {
    let value = input.trim();
    if value.is_empty() || value.len() > max || value.chars().any(|c| c.is_control() && (!multiline || c != '\n' && c != '\t')) {
        return Err(error(code, format!("Use 1–{max} bytes of nonempty text without unsupported control characters.")));
    }
    Ok(value.to_string())
}
fn editable_investigation(conn: &Connection, id: &str) -> Result<()> {
    let status: Option<String> = conn.query_row("SELECT i.status FROM investigations i JOIN project p ON p.id=i.project_id
        WHERE i.id=?1", [id], |r| r.get(0)).optional().map_err(|_| storage_error())?;
    match status.as_deref() {
        None => Err(error("investigation_missing", "This investigation is not in the active project.")),
        Some("completed" | "archived") => Err(error("investigation_closed", "Completed or archived investigations cannot be edited.")),
        Some(_) => Ok(()),
    }
}
fn evidence_owner(conn: &Connection, id: &str) -> Result<String> {
    conn.query_row("SELECT v.investigation_id FROM investigation_evidence v
        JOIN investigations i ON i.id=v.investigation_id JOIN project p ON p.id=i.project_id
        WHERE v.id=?1", [id], |r| r.get(0)).optional().map_err(|_| storage_error())?
        .ok_or_else(|| error("evidence_missing", "This evidence is not in the active project."))
}

pub(super) fn record(project: &Path, investigation_id: &str, execution_id: &str, result_id: Option<&str>) -> Result<Evidence> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let id = record_in_tx(&tx, project, investigation_id, execution_id, result_id)?;
    tx.commit().map_err(|_| storage_error())?;
    get(project, &id)
}

pub(super) fn record_in_tx(tx: &rusqlite::Transaction<'_>, project: &Path, investigation_id: &str,
    execution_id: &str, result_id: Option<&str>) -> Result<String> {
    editable_investigation(tx, investigation_id)?;
    let execution: Option<(Option<String>,String)> = tx.query_row("SELECT e.investigation_id,e.status FROM executions e
        JOIN project p ON p.id=e.project_id WHERE e.id=?1", [execution_id],
        |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(|_| storage_error())?;
    let Some((owner,status)) = execution else { return Err(error("execution_missing", "This execution is not in the active project.")); };
    if status != "succeeded" { return Err(error("invalid_execution", "Only a successful execution can be recorded as evidence.")); }
    if owner.as_deref().is_some_and(|id| id != investigation_id) {
        return Err(error("invalid_execution", "This execution belongs to another investigation."));
    }
    let inspectable:(bool,bool,bool)=tx.query_row("SELECT
        COALESCE((e.schema_version=1 AND e.representation_id IN (SELECT id FROM representations WHERE status='ready')),0),
        EXISTS(SELECT 1 FROM code_execution_outputs o JOIN code_output_blobs b ON b.hash=o.payload_hash WHERE o.execution_id=e.id),
        EXISTS(SELECT 1 FROM named_results n JOIN code_output_blobs b ON b.hash=n.payload_hash WHERE n.execution_id=e.id)
        FROM executions e WHERE e.id=?1",[execution_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .map_err(|_|storage_error())?;
    if !((inspectable.0 && project.join("analytics.duckdb").is_file()) || inspectable.1 || inspectable.2) {
        return Err(error("evidence_unavailable","The successful execution has no inspectable analytical result."));
    }
    if let Some(result_id) = result_id {
        let valid: Option<i64> = tx.query_row("SELECT 1 FROM named_results n JOIN project p ON p.id=n.project_id
            WHERE n.id=?1 AND n.execution_id=?2", params![result_id,execution_id], |r| r.get(0))
            .optional().map_err(|_| storage_error())?;
        if valid.is_none() { return Err(error("result_missing", "This named result does not come from the selected execution.")); }
        let handle = format!("result_{}", result_id.replace('-', ""));
        crate::named_results::resolve(tx, &handle)?;
    }
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM investigation_evidence WHERE investigation_id=?1",
        [investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if count >= MAX_EVIDENCE { return Err(error("evidence_limit", "This investigation has reached its 200-evidence limit.")); }
    let duplicate: Option<String> = tx.query_row("SELECT id FROM investigation_evidence
        WHERE investigation_id=?1 AND execution_id=?2 AND result_id IS ?3",
        params![investigation_id,execution_id,result_id], |r| r.get(0)).optional().map_err(|_| storage_error())?;
    if duplicate.is_some() { return Err(error("evidence_exists", "This execution and result are already recorded as evidence.")); }
    let id = uuid::Uuid::new_v4().to_string();
    tx.execute("INSERT INTO investigation_evidence(id,investigation_id,execution_id,result_id,created_at)
        VALUES(?1,?2,?3,?4,?5)", params![id,investigation_id,execution_id,result_id,now()])
        .map_err(|_| storage_error())?;
    Ok(id)
}

pub(super) fn source_status(parameters: &serde_json::Value, dataset_id: &str, fingerprint: &str,
    datasets: &[crate::Dataset]) -> String {
    let mut pins = Vec::new();
    if !dataset_id.is_empty() && !fingerprint.is_empty() { pins.push((dataset_id.to_string(),fingerprint.to_string())); }
    if let Some(inputs) = parameters.get("inputs").and_then(|v| v.as_array()) {
        for input in inputs {
            let kind = input.get("kind").and_then(|v|v.as_str());
            let id = input.get("dataset_id").or_else(|| if matches!(kind,Some("dataset"|"file_reference")) { input.get("id") } else { None })
                .and_then(|v|v.as_str());
            let hash = input.get("source_fingerprint").and_then(|v|v.as_str());
            if let (Some(id),Some(hash)) = (id,hash) { pins.push((id.to_string(),hash.to_string())); }
        }
    }
    if pins.is_empty() { return "unattributed".into(); }
    if pins.iter().any(|(id,_)| datasets.iter().find(|d|d.id==*id).is_none_or(|d|d.status=="missing")) { return "missing".into(); }
    if pins.iter().any(|(id,hash)| datasets.iter().find(|d|d.id==*id).is_none_or(|d|d.status!="ready" || d.fingerprint!=*hash)) {
        return "stale".into();
    }
    "current".into()
}

fn attachments(conn: &Connection, evidence_id: &str) -> Result<Vec<NotebookAttachment>> {
    let mut stmt = conn.prepare("SELECT a.id,a.evidence_id,a.notebook_id,a.block_id,a.created_at,
        CASE WHEN n.id IS NULL OR b.id IS NULL THEN 'missing'
             WHEN b.kind!='result' OR b.execution_id!=v.execution_id THEN 'retargeted'
             ELSE 'linked' END
        FROM evidence_notebooks a JOIN investigation_evidence v ON v.id=a.evidence_id
        LEFT JOIN notebooks n ON n.id=a.notebook_id
        LEFT JOIN notebook_blocks b ON b.id=a.block_id AND b.notebook_id=a.notebook_id
        WHERE a.evidence_id=?1 ORDER BY a.created_at,a.id").map_err(|_| storage_error())?;
    let rows = stmt.query_map([evidence_id], |r| Ok(NotebookAttachment {
        id:r.get(0)?, evidence_id:r.get(1)?, notebook_id:r.get(2)?, block_id:r.get(3)?,
        created_at:r.get(4)?, status:r.get(5)?,
    })).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    Ok(rows)
}

pub(super) fn read(conn: &Connection, id: &str, datasets: &[crate::Dataset], project: &Path) -> Result<Evidence> {
    let row: Option<(String,String,String,Option<String>,String,String,String,String,String,Option<String>,Option<String>,i64)> =
        conn.query_row("SELECT v.id,v.investigation_id,v.execution_id,v.result_id,v.created_at,
            e.operation_type,e.parameters,e.dataset_id,e.source_fingerprint,e.representation_id,e.duckdb_version,e.schema_version
            FROM investigation_evidence v JOIN investigations i ON i.id=v.investigation_id
            JOIN project p ON p.id=i.project_id JOIN executions e ON e.id=v.execution_id AND e.project_id=p.id
            WHERE v.id=?1 AND e.status='succeeded'", [id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,
                r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?,r.get(10)?,r.get(11)?)))
            .optional().map_err(|_| storage_error())?;
    let Some((id,investigation_id,execution_id,result_id,created_at,operation_type,parameters,
        dataset_id,source_fingerprint,representation_id,duckdb_version,schema_version)) = row else {
        return Err(error("evidence_missing", "This evidence is not in the active project."));
    };
    let parameters: serde_json::Value = serde_json::from_str(&parameters).unwrap_or(serde_json::Value::Null);
    let source_status = source_status(&parameters,&dataset_id,&source_fingerprint,datasets);
    let (output_status,result_alias_retired) = if let Some(result_id) = &result_id {
        let result: Option<(Option<String>,Option<String>,Option<String>,bool)> = conn.query_row(
            "SELECT n.name,n.payload_hash,n.deleted_at,b.hash IS NOT NULL FROM named_results n
             LEFT JOIN code_output_blobs b ON b.hash=n.payload_hash WHERE n.id=?1 AND n.execution_id=?2
             AND n.project_id=(SELECT id FROM project LIMIT 1)", params![result_id,execution_id],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_| storage_error())?;
        match result {
            None => ("unavailable".into(),false),
            Some((name,hash,deleted,blob)) => {
                let handle=format!("result_{}",result_id.replace('-',""));
                let status = if deleted.is_some() || hash.is_none() { "released" }
                    else if !blob || crate::named_results::resolve(conn,&handle).is_err() { "unavailable" }
                    else { "available" };
                (status.into(),name.is_none())
            }
        }
    } else if schema_version == 1 && representation_id.as_ref().is_some_and(|rep| {
        conn.query_row("SELECT 1 FROM representations WHERE id=?1 AND status='ready'", [rep], |r|r.get::<_,i64>(0))
            .optional().ok().flatten().is_some()
    }) && project.join("analytics.duckdb").is_file() { ("replay_available".into(),false) }
    else {
        let saved: Option<i64> = conn.query_row("SELECT 1 FROM code_execution_outputs o
            JOIN code_output_blobs b ON b.hash=o.payload_hash WHERE o.execution_id=?1", [&execution_id],
            |r|r.get(0)).optional().map_err(|_| storage_error())?;
        (if saved.is_some() {"snapshot_available"} else {"unavailable"}.into(),false)
    };
    Ok(Evidence { id:id.clone(),investigation_id,execution_id,result_id,created_at,operation_type,
        parameters,dataset_id,source_fingerprint,representation_id,duckdb_version,source_status,
        output_status,result_alias_retired,notebooks:attachments(conn,&id)? })
}

pub(super) fn get(project: &Path, id: &str) -> Result<Evidence> {
    let conn = db(project)?;
    let datasets = crate::list_datasets_inner(&conn)?;
    read(&conn,id,&datasets,project)
}
pub(super) fn list(project: &Path, investigation_id: &str) -> Result<Vec<Evidence>> {
    let conn = db(project)?;
    let datasets = crate::list_datasets_inner(&conn)?;
    let exists: Option<i64> = conn.query_row("SELECT 1 FROM investigations i JOIN project p ON p.id=i.project_id
        WHERE i.id=?1", [investigation_id], |r|r.get(0)).optional().map_err(|_| storage_error())?;
    if exists.is_none() { return Err(error("investigation_missing", "This investigation is not in the active project.")); }
    let ids: Vec<String> = {
        let mut stmt = conn.prepare("SELECT id FROM investigation_evidence WHERE investigation_id=?1 ORDER BY created_at,id")
            .map_err(|_| storage_error())?;
        let rows=stmt.query_map([investigation_id], |r|r.get(0)).map_err(|_| storage_error())?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
        rows
    };
    ids.iter().map(|id|read(&conn,id,&datasets,project)).collect()
}

pub(super) fn attach(project: &Path, evidence_id: &str, notebook_id: Option<&str>,
    new_notebook_title: Option<&str>) -> Result<Evidence> {
    if notebook_id.is_some() == new_notebook_title.is_some() {
        return Err(error("invalid_notebook", "Select one existing notebook or provide a new notebook title."));
    }
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let owner = evidence_owner(&tx, evidence_id)?;
    editable_investigation(&tx, &owner)?;
    let (execution_id, schema_version, representation_id, status): (String,i64,Option<String>,String) = tx.query_row(
        "SELECT e.id,e.schema_version,e.representation_id,e.status FROM investigation_evidence v
         JOIN executions e ON e.id=v.execution_id AND e.project_id=(SELECT id FROM project LIMIT 1)
         WHERE v.id=?1", [evidence_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))
        .map_err(|_| storage_error())?;
    let replay_ready=representation_id.as_deref().is_some_and(|id| tx.query_row(
        "SELECT 1 FROM representations WHERE id=?1 AND status='ready'",[id],|r|r.get::<_,i64>(0))
        .optional().ok().flatten().is_some()) && project.join("analytics.duckdb").is_file();
    if status != "succeeded" || schema_version != 1 || !replay_ready {
        return Err(error("result_unavailable", "This execution cannot be replayed in a Notebook Result block."));
    }
    let notebook_id = if let Some(id) = notebook_id {
        let exists: Option<i64> = tx.query_row("SELECT 1 FROM notebooks WHERE id=?1", [id], |r|r.get(0))
            .optional().map_err(|_|storage_error())?;
        if exists.is_none() { return Err(error("notebook_missing", "This notebook is not in the active project.")); }
        id.to_string()
    } else { crate::notebook::create_in_connection(&tx,new_notebook_title.unwrap())? };
    let block_id = crate::notebook::add_result_in_connection(&tx,&notebook_id,&execution_id)?;
    tx.execute("INSERT INTO evidence_notebooks(id,evidence_id,notebook_id,block_id,created_at)
        VALUES(?1,?2,?3,?4,?5)",params![uuid::Uuid::new_v4().to_string(),evidence_id,notebook_id,block_id,now()])
        .map_err(|_|storage_error())?;
    tx.commit().map_err(|_|storage_error())?;
    get(project,evidence_id)
}

pub(super) fn publish_result(project: &Path, evidence_id: &str, name: &str,
    control: &crate::analytics::AnalyticsControl) -> Result<Evidence> {
    let evidence=get(project,evidence_id)?;
    if evidence.result_id.is_some() {return Err(error("result_exists","This evidence already references a named result."));}
    if evidence.source_status!="current" || evidence.output_status!="replay_available" {
        return Err(error("result_unavailable","The evidence source or replay result is unavailable or stale."));
    }
    let replay=crate::analytics::get_execution_result_inner(project,&evidence.execution_id,None,control)?;
    if replay.has_more {return Err(error("result_incomplete","Only a complete bounded result can be published."));}
    let table=crate::named_results::Table{columns:replay.columns,rows:replay.rows};
    let mut conn=db(project)?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|storage_error())?;
    editable_investigation(&tx,&evidence.investigation_id)?;
    let current:Option<Option<String>>=tx.query_row("SELECT result_id FROM investigation_evidence WHERE id=?1 AND execution_id=?2",
        params![evidence_id,evidence.execution_id],|r|r.get(0)).optional().map_err(|_|storage_error())?;
    if current!=Some(None) {return Err(error("result_exists","This evidence already references a named result."));}
    let published=crate::named_results::publish_in_transaction(&tx,&evidence.execution_id,
        &[(name.to_string(),table,None)])?.remove(0);
    tx.execute("UPDATE investigation_evidence SET result_id=?1 WHERE id=?2",params![published.id,evidence_id])
        .map_err(|_|storage_error())?;
    tx.commit().map_err(|_|storage_error())?;
    get(project,evidence_id)
}

fn read_finding(conn: &Connection, id: &str, datasets: &[crate::Dataset], project: &Path) -> Result<Finding> {
    let row: Option<(String,String,String,String,String,String,String)> = conn.query_row(
        "SELECT f.id,f.investigation_id,f.kind,f.title,f.statement,f.limitations,f.created_at
         FROM investigation_findings f JOIN investigations i ON i.id=f.investigation_id
         JOIN project p ON p.id=i.project_id WHERE f.id=?1",[id],|r|
        Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)))
        .optional().map_err(|_|storage_error())?;
    let Some((id,investigation_id,kind,title,statement,limitations,created_at))=row else {
        return Err(error("finding_missing","This finding is not in the active project."));
    };
    let mut stmt=conn.prepare("SELECT evidence_id,role FROM finding_citations WHERE finding_id=?1 ORDER BY evidence_id")
        .map_err(|_|storage_error())?;
    let references:Vec<(String,String)>=stmt.query_map([&id],|r|Ok((r.get(0)?,r.get(1)?)))
        .map_err(|_|storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_|storage_error())?;
    let citations=references.into_iter().map(|(evidence_id,role)| {
        let evidence=read(conn,&evidence_id,datasets,project)?;
        Ok(Citation{evidence_id,role,source_status:evidence.source_status,output_status:evidence.output_status})
    }).collect::<Result<Vec<_>>>()?;
    let supporting:Vec<&Citation>=citations.iter().filter(|c|c.role=="supports").collect();
    let inspectable=|c:&&Citation|matches!(c.output_status.as_str(),"available"|"replay_available"|"snapshot_available");
    let support_status=if kind=="hypothesis" {"hypothesis"}
        else if supporting.iter().any(|c|inspectable(c) && c.source_status=="current") {"current"}
        else if supporting.iter().any(inspectable) {"stale"}
        else {"unavailable"};
    Ok(Finding{id,investigation_id,kind,title,statement,limitations,created_at,
        support_status:support_status.into(),citations})
}

pub(super) fn create_finding(project: &Path, investigation_id: &str, kind: FindingKind,
    title: &str, statement: &str, limitations: &str, citations: &[CitationInput]) -> Result<Finding> {
    let title=authored_text(title,120,"invalid_title",false)?;
    let statement=authored_text(statement,4000,"invalid_statement",true)?;
    if limitations.len()>4000 || limitations.chars().any(|c|c.is_control() && c!='\n' && c!='\t') {
        return Err(error("invalid_limitations","Limitations must be at most 4000 bytes of text."));
    }
    if citations.len()>MAX_CITATIONS { return Err(error("citation_limit","A finding can cite at most 20 evidence records.")); }
    if matches!(kind,FindingKind::Finding) && !citations.iter().any(|c|matches!(c.role,EvidenceRole::Supports)) {
        return Err(error("citation_required","A finding needs at least one supporting evidence citation."));
    }
    let mut conn=db(project)?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|storage_error())?;
    editable_investigation(&tx,investigation_id)?;
    let count:i64=tx.query_row("SELECT COUNT(*) FROM investigation_findings WHERE investigation_id=?1",
        [investigation_id],|r|r.get(0)).map_err(|_|storage_error())?;
    if count>=MAX_FINDINGS {return Err(error("finding_limit","This investigation has reached its 200-finding limit."));}
    let mut seen=std::collections::HashSet::new();
    let datasets=crate::list_datasets_inner(&tx)?;
    let mut inspectable_support=false;
    for citation in citations {
        if !seen.insert(&citation.evidence_id) {return Err(error("duplicate_citation","Cite each evidence record only once."));}
        if evidence_owner(&tx,&citation.evidence_id)? != investigation_id {
            return Err(error("invalid_citation","Evidence belongs to another investigation."));
        }
        if matches!(kind,FindingKind::Finding) && matches!(citation.role,EvidenceRole::Supports) {
            let evidence=read(&tx,&citation.evidence_id,&datasets,project)?;
            inspectable_support |= matches!(evidence.output_status.as_str(),"available"|"replay_available"|"snapshot_available");
        }
    }
    if matches!(kind,FindingKind::Finding) && !inspectable_support {
        return Err(error("citation_unavailable","A finding needs inspectable supporting evidence; record this as a hypothesis."));
    }
    let id=uuid::Uuid::new_v4().to_string();
    tx.execute("INSERT INTO investigation_findings(id,investigation_id,kind,title,statement,limitations,created_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,investigation_id,kind.as_str(),title,statement,limitations.trim(),now()])
        .map_err(|_|storage_error())?;
    for citation in citations {
        tx.execute("INSERT INTO finding_citations(finding_id,evidence_id,role) VALUES(?1,?2,?3)",
            params![id,citation.evidence_id,citation.role.as_str()]).map_err(|_|storage_error())?;
    }
    tx.commit().map_err(|_|storage_error())?;
    get_finding(project,&id)
}
pub(super) fn get_finding(project: &Path, id: &str) -> Result<Finding> {
    let conn=db(project)?;
    let datasets=crate::list_datasets_inner(&conn)?;
    read_finding(&conn,id,&datasets,project)
}
pub(super) fn list_findings(project: &Path, investigation_id: &str) -> Result<Vec<Finding>> {
    let conn=db(project)?;
    let datasets=crate::list_datasets_inner(&conn)?;
    let exists:Option<i64>=conn.query_row("SELECT 1 FROM investigations i JOIN project p ON p.id=i.project_id WHERE i.id=?1",
        [investigation_id],|r|r.get(0)).optional().map_err(|_|storage_error())?;
    if exists.is_none() {return Err(error("investigation_missing","This investigation is not in the active project."));}
    let ids:Vec<String>={let mut stmt=conn.prepare("SELECT id FROM investigation_findings WHERE investigation_id=?1 ORDER BY created_at,id")
        .map_err(|_|storage_error())?;
        let rows=stmt.query_map([investigation_id],|r|r.get(0)).map_err(|_|storage_error())?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(|_|storage_error())?;
        rows};
    ids.iter().map(|id|read_finding(&conn,id,&datasets,project)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs,path::PathBuf};
    use crate::{analytics::{AnalyticsControl,AnalyticsRequest}, investigation::{self,InvestigationStatus}};

    fn fixture() -> (PathBuf,PathBuf,String,String,String) {
        let root=std::env::temp_dir().join(format!("dataforge-evidence-{}",uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let project=PathBuf::from(crate::create_project_inner("Study",root.to_str().unwrap()).unwrap().project.path);
        let csv=root.join("source.csv");fs::write(&csv,"period,value\nA,1\nB,2\n").unwrap();
        let dataset=crate::register_csv_inner(&project,csv.to_str().unwrap()).unwrap().id;
        let investigation=investigation::create(&project,"Question","Which values occur?").unwrap().summary.id;
        investigation::transition(&project,&investigation,InvestigationStatus::Active).unwrap();
        let step=investigation::add_step(&project,&investigation,"Inspect","Read rows").unwrap().plan_steps[0].id.clone();
        (root,project,dataset,investigation,step)
    }
    fn rows(limit: usize) -> AnalyticsRequest {
        serde_json::from_value(serde_json::json!({"kind":"rows","limit":limit,"offset":0})).unwrap()
    }
    fn run(project:&Path,dataset:&str,step:&str,limit:usize) -> String {
        investigation::authorize_step(project,step,dataset,rows(limit)).unwrap();
        let id=uuid::Uuid::new_v4().to_string();
        investigation::run_step(project,step,&id,&AnalyticsControl::default()).unwrap();
        id
    }
    #[test]
    fn evidence_publication_findings_and_notebooks_survive_reopen_and_release() {
        let (root,project,dataset,investigation,step)=fixture();
        let execution=run(&project,&dataset,&step,10);
        let first=record(&project,&investigation,&execution,None).unwrap();
        assert_eq!(first.source_status,"current");
        assert_eq!(first.output_status,"replay_available");
        assert_eq!(record(&project,&investigation,&execution,None).unwrap_err().code,"evidence_exists");
        let first=publish_result(&project,&first.id,"first_values",&AnalyticsControl::default()).unwrap();
        let result_id=first.result_id.clone().unwrap();
        assert_eq!(first.output_status,"available");
        let rerun_id=uuid::Uuid::new_v4().to_string();
        let rerun=crate::analytics::run_analytics_with_id(&project,&dataset,rows(10),&AnalyticsControl::default(),rerun_id.clone()).unwrap();
        let table=crate::named_results::Table{columns:rerun.columns,rows:rerun.rows};
        crate::named_results::publish(&db(&project).unwrap(),"first_values",&rerun_id,&table,None).unwrap();
        let historical=get(&project,&first.id).unwrap();
        assert!(historical.result_alias_retired);
        assert_eq!(historical.output_status,"available");
        assert!(crate::named_results::resolve(&db(&project).unwrap(),&format!("result_{}",result_id.replace('-',""))).is_ok());
        let first=attach(&project,&first.id,None,Some("Evidence notebook")).unwrap();
        let notebook_id=first.notebooks[0].notebook_id.clone();
        let block_id=first.notebooks[0].block_id.clone();
        assert_eq!(first.notebooks[0].status,"linked");
        assert_eq!(crate::notebook::update_result_block_inner(&project,&block_id,"other").unwrap_err().code,"evidence_linked");
        let second=attach(&project,&first.id,Some(&notebook_id),None).unwrap();
        assert_eq!(second.notebooks.len(),2);
        let citation=CitationInput{evidence_id:first.id.clone(),role:EvidenceRole::Supports};
        let finding=create_finding(&project,&investigation,FindingKind::Finding,"Observed values","Two periods appear.","Only two rows.",&[citation]).unwrap();
        assert_eq!(finding.citations[0].evidence_id,first.id);
        assert_eq!(finding.support_status,"current");
        assert_eq!(create_finding(&project,&investigation,FindingKind::Finding,"Unsupported","Claim","",&[]).unwrap_err().code,"citation_required");
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(get(&project,&first.id).unwrap().result_id,Some(result_id.clone()));
        assert_eq!(list_findings(&project,&investigation).unwrap()[0].id,finding.id);
        crate::named_results::release(&project,&result_id).unwrap();
        crate::code_outputs::cleanup(&project).unwrap();
        assert_eq!(get(&project,&first.id).unwrap().output_status,"released");
        let released_finding=get_finding(&project,&finding.id).unwrap();
        assert_eq!(released_finding.citations[0].evidence_id,first.id);
        assert_eq!(released_finding.support_status,"unavailable");
        crate::notebook::delete_block_inner(&project,&block_id).unwrap();
        assert!(get(&project,&first.id).unwrap().notebooks.iter().any(|a|a.status=="missing"));
        fs::write(root.join("source.csv"),"period,value\nA,9\n").unwrap();
        assert_eq!(get(&project,&first.id).unwrap().source_status,"stale");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_foreign_failed_incomplete_and_cross_investigation_citations() {
        let (root,project,dataset,investigation,step)=fixture();
        let other=investigation::create(&project,"Other","Another question").unwrap().summary.id;
        let execution=run(&project,&dataset,&step,1);
        let evidence=record(&project,&investigation,&execution,None).unwrap();
        assert_eq!(publish_result(&project,&evidence.id,"partial",&AnalyticsControl::default()).unwrap_err().code,"result_incomplete");
        assert_eq!(record(&project,&other,&execution,None).unwrap_err().code,"invalid_execution");
        assert_eq!(record(&project,&investigation,"missing",None).unwrap_err().code,"execution_missing");
        let failed=uuid::Uuid::new_v4().to_string();
        db(&project).unwrap().execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,
            parameters,started_at,status,schema_version) VALUES(?1,(SELECT id FROM project),?2,'','rows','{}',?3,'failed',1)",
            params![failed,dataset,now()]).unwrap();
        assert_eq!(record(&project,&investigation,&failed,None).unwrap_err().code,"invalid_execution");
        let empty=uuid::Uuid::new_v4().to_string();
        db(&project).unwrap().execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,
            parameters,started_at,status,schema_version) VALUES(?1,(SELECT id FROM project),?2,'','rows','{}',?3,'succeeded',1)",
            params![empty,dataset,now()]).unwrap();
        assert_eq!(record(&project,&investigation,&empty,None).unwrap_err().code,"evidence_unavailable");
        assert_eq!(record(&project,&investigation,&execution,Some("missing")).unwrap_err().code,"result_missing");
        assert_eq!(attach(&project,&evidence.id,None,None).unwrap_err().code,"invalid_notebook");
        let citation=CitationInput{evidence_id:evidence.id.clone(),role:EvidenceRole::Supports};
        assert_eq!(create_finding(&project,&other,FindingKind::Finding,"Foreign","Claim","",&[citation]).unwrap_err().code,"invalid_citation");
        let other_root=root.join("Other");fs::create_dir(&other_root).unwrap();
        let other_project=PathBuf::from(crate::create_project_inner("Other",other_root.to_str().unwrap()).unwrap().project.path);
        assert_eq!(get(&other_project,&evidence.id).unwrap_err().code,"evidence_missing");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn schema_nine_migrates_without_losing_investigations() {
        let (root,project,_,investigation,_)=fixture();
        let conn=db(&project).unwrap();
        conn.execute_batch("DROP TABLE finding_citations; DROP TABLE investigation_findings;
            DROP TABLE evidence_notebooks; DROP TABLE investigation_evidence; PRAGMA user_version=9;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(db(&project).unwrap().pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(), crate::SCHEMA_VERSION);
        assert!(list(&project,&investigation).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
