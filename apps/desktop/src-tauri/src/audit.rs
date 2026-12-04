#[path = "audit_context.rs"]
pub(super) mod context;
#[path = "audit_validation.rs"]
pub(super) mod validation;
#[path = "audit_advisory.rs"]
pub(super) mod advisory;

use std::{collections::HashSet, path::Path};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{db, error, now, storage_error, Result};

const MAX_CELLS: usize = 40;
const MAX_EVIDENCE: usize = 40;
const MAX_AUDITS: i64 = 200;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AuditContextInput { pub(super) cell_id: String, pub(super) reason: String }

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DraftAuditInput {
    pub(super) investigation_id: String,
    pub(super) objective: String,
    pub(super) targets: Vec<String>,
    pub(super) context: Vec<AuditContextInput>,
    pub(super) evidence_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AuditDraftEditInput {
    pub(super) objective: String,
    pub(super) targets: Vec<String>,
    pub(super) context: Vec<AuditContextInput>,
}

#[derive(Debug, Serialize)]
pub(super) struct AuditCell {
    cell_id: String, notebook_id: String, role: String, reason: Option<String>,
    kind: String, content: Option<String>, language: Option<String>, content_hash: Option<String>,
    execution_id: Option<String>, latest_execution_id: Option<String>, availability: String,
}

#[derive(Debug, Serialize)]
pub(super) struct AuditRun {
    id: String, investigation_id: String, objective: String, status: String,
    created_at: String, confirmed_at: Option<String>, updated_at: String,
    cells: Vec<AuditCell>, evidence_ids: Vec<String>, freshness: String, freshness_reasons: Vec<String>,
}

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS audit_runs (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
            objective TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN
              ('draft','ready','running','cancel_requested','completed','failed','cancelled','interrupted')),
            created_at TEXT NOT NULL, confirmed_at TEXT, updated_at TEXT NOT NULL,
            availability_hash TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS audit_runs_investigation ON audit_runs(investigation_id,created_at,id);
        CREATE TABLE IF NOT EXISTS audit_cells (
            audit_id TEXT NOT NULL REFERENCES audit_runs(id), cell_id TEXT NOT NULL,
            notebook_id TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('target','context')),
            reason TEXT, kind TEXT NOT NULL, content TEXT, language TEXT, content_hash TEXT,
            execution_id TEXT, latest_execution_id TEXT,
            PRIMARY KEY(audit_id,cell_id));
        CREATE INDEX IF NOT EXISTS audit_cells_notebook ON audit_cells(notebook_id,audit_id);
        CREATE TABLE IF NOT EXISTS audit_evidence (
            audit_id TEXT NOT NULL REFERENCES audit_runs(id), evidence_id TEXT NOT NULL REFERENCES investigation_evidence(id),
            PRIMARY KEY(audit_id,evidence_id));")
        .map_err(|_| storage_error())
}

pub(super) fn recover(conn: &Connection) -> Result<()> {
    conn.execute("UPDATE audit_runs SET status='interrupted',updated_at=?1 WHERE status IN ('running','cancel_requested')",[now()])
        .map_err(|_|storage_error())?;
    Ok(())
}

fn valid_text(value: &str, max: usize) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && trimmed.len() <= max && !trimmed.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

fn validate_scope(objective: &str, targets: &[String], context: &[AuditContextInput], evidence_ids: &[String]) -> Result<()> {
    if !valid_text(objective, 2000) || targets.is_empty() ||
        targets.len()+context.len()>MAX_CELLS || evidence_ids.len()>MAX_EVIDENCE {
        return Err(error("invalid_audit_scope","Use a review objective and 1–40 selected cells."));
    }
    let mut seen=HashSet::new();
    if targets.iter().chain(context.iter().map(|c|&c.cell_id)).any(|id|!seen.insert(id.clone())) ||
        context.iter().any(|c|!valid_text(&c.reason,500)) ||
        evidence_ids.iter().collect::<HashSet<_>>().len()!=evidence_ids.len() {
        return Err(error("invalid_audit_scope","Selected cells and evidence must be unique; context needs a reason."));
    }
    Ok(())
}

fn project_id(conn: &Connection) -> Result<String> {
    conn.query_row("SELECT id FROM project LIMIT 1",[],|r|r.get(0)).map_err(|_|storage_error())
}

fn latest_execution(conn: &Connection, project: &str, cell: &str) -> Result<Option<String>> {
    conn.query_row("SELECT id FROM executions WHERE project_id=?1 AND operation_type IN ('sql','python')
        AND json_valid(parameters) AND json_extract(parameters,'$.code_block_id')=?2
        ORDER BY started_at DESC,id DESC LIMIT 1",params![project,cell],|r|r.get(0))
        .optional().map_err(|_|storage_error())
}

fn execution_source_status(conn: &Connection, id: &str, datasets: &[crate::Dataset]) -> Result<String> {
    let row:Option<(String,String,String)>=conn.query_row("SELECT parameters,dataset_id,source_fingerprint FROM executions
        WHERE id=?1 AND project_id=(SELECT id FROM project LIMIT 1)",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .optional().map_err(|_|storage_error())?;
    let Some((parameters,dataset_id,fingerprint))=row else {return Ok("unavailable".into())};
    let parameters=serde_json::from_str(&parameters).unwrap_or(serde_json::Value::Null);
    Ok(crate::evidence::source_status(&parameters,&dataset_id,&fingerprint,datasets))
}

fn availability_hash(conn: &Connection, project: &Path, cells: &[String], evidence_ids: &[String]) -> Result<String> {
    let datasets=crate::list_datasets_inner(conn)?;
    let owner=project_id(conn)?;
    let mut hasher=Sha256::new();
    let mut cells=cells.to_vec(); cells.sort();
    for id in &cells {
        let cell=cell_snapshot(conn,&owner,id,"target",None)?;
        hasher.update(id.as_bytes());
        if let Some(execution)=cell.latest_execution_id {
            hasher.update(execution_source_status(conn,&execution,&datasets)?.as_bytes());
        }
    }
    let mut evidence_ids=evidence_ids.to_vec(); evidence_ids.sort();
    for id in &evidence_ids {
        let evidence=crate::evidence::read(conn,id,&datasets,project)?;
        hasher.update(id.as_bytes());
        hasher.update(evidence.source_status.as_bytes());
        hasher.update(evidence.output_status.as_bytes());
    }
    Ok(format!("{:x}",hasher.finalize()))
}

fn cell_snapshot(conn: &Connection, project: &str, id: &str, role: &str, reason: Option<String>) -> Result<AuditCell> {
    let row: Option<(String,String,String,String,Option<String>,Option<String>)>=conn.query_row(
        "SELECT b.notebook_id,b.kind,b.content,b.id,b.language,b.execution_id FROM notebook_blocks b JOIN notebooks n ON n.id=b.notebook_id WHERE b.id=?1",
        [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))
        .optional().map_err(|_|storage_error())?;
    let Some((notebook_id,kind,content,_,language,execution_id))=row else {
        return Err(error("audit_cell_missing","A selected cell is not in the active project."));
    };
    let latest_execution_id=if kind=="code" {latest_execution(conn,project,id)?} else {execution_id.clone()};
    let hash=format!("{:x}",Sha256::digest(format!("{kind}\0{}\0{content}",language.as_deref().unwrap_or("")).as_bytes()));
    Ok(AuditCell { cell_id:id.to_owned(), notebook_id, role:role.to_owned(), reason,
        kind, content:Some(content), language, content_hash:Some(hash), execution_id,
        latest_execution_id, availability:"available".into() })
}

fn store_cells(conn: &Connection, owner: &str, audit_id: &str, targets: &[String], context: &[AuditContextInput]) -> Result<()> {
    for (cell_id,role,reason) in targets.iter().map(|id|(id,"target",None))
        .chain(context.iter().map(|c|(&c.cell_id,"context",Some(c.reason.clone())))) {
        let cell=cell_snapshot(conn,owner,cell_id,role,reason)?;
        conn.execute("INSERT INTO audit_cells(audit_id,cell_id,notebook_id,role,reason,kind,content,language,content_hash,execution_id,latest_execution_id)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![audit_id,cell_id,cell.notebook_id,role,cell.reason,cell.kind,cell.content,cell.language,cell.content_hash,cell.execution_id,cell.latest_execution_id]).map_err(|_|storage_error())?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn create(project: &Path, input: DraftAuditInput) -> Result<AuditRun> {
    create_with_investigation(project, input, None)
}

pub(super) fn create_with_investigation(project: &Path, mut input: DraftAuditInput, title: Option<&str>) -> Result<AuditRun> {
    validate_scope(&input.objective,&input.targets,&input.context,&input.evidence_ids)?;
    let mut conn=db(project)?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|storage_error())?;
    if let Some(title) = title {
        input.investigation_id = crate::investigation::insert(&tx, title, &input.objective)?;
    }
    let owner=project_id(&tx)?;
    let valid:i64=tx.query_row("SELECT COUNT(*) FROM investigations WHERE id=?1 AND project_id=?2",params![input.investigation_id,owner],|r|r.get(0)).map_err(|_|storage_error())?;
    if valid==0 {return Err(error("investigation_missing","The investigation is not in the active project."));}
    let count:i64=tx.query_row("SELECT COUNT(*) FROM audit_runs WHERE investigation_id=?1",[&input.investigation_id],|r|r.get(0)).map_err(|_|storage_error())?;
    if count>=MAX_AUDITS {return Err(error("audit_limit","This investigation has reached its 200-audit limit."));}
    for id in &input.evidence_ids {
        let valid:i64=tx.query_row("SELECT COUNT(*) FROM investigation_evidence WHERE id=?1 AND investigation_id=?2",params![id,input.investigation_id],|r|r.get(0)).map_err(|_|storage_error())?;
        if valid==0 {return Err(error("audit_evidence_missing","Selected evidence is not in this investigation."));}
    }
    let id=uuid::Uuid::new_v4().to_string(); let timestamp=now();
    let selected:Vec<String>=input.targets.iter().chain(input.context.iter().map(|c|&c.cell_id)).cloned().collect();
    let availability_hash=availability_hash(&tx,project,&selected,&input.evidence_ids)?;
    tx.execute("INSERT INTO audit_runs(id,investigation_id,objective,status,created_at,updated_at,availability_hash) VALUES(?1,?2,?3,'draft',?4,?4,?5)",
        params![id,input.investigation_id,input.objective,timestamp,availability_hash]).map_err(|_|storage_error())?;
    store_cells(&tx,&owner,&id,&input.targets,&input.context)?;
    for evidence_id in &input.evidence_ids {
        tx.execute("INSERT INTO audit_evidence(audit_id,evidence_id) VALUES(?1,?2)",params![id,evidence_id]).map_err(|_|storage_error())?;
    }
    let run = load(&tx, project, &id)?;
    tx.commit().map_err(|_|storage_error())?;
    Ok(run)
}

pub(super) fn update_draft(project: &Path, id: &str, input: AuditDraftEditInput) -> Result<AuditRun> {
    let mut conn=db(project)?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|storage_error())?;
    let owner=project_id(&tx)?;
    let status:Option<String>=tx.query_row("SELECT a.status FROM audit_runs a JOIN investigations i ON i.id=a.investigation_id
        WHERE a.id=?1 AND i.project_id=?2",params![id,owner],|r|r.get(0)).optional().map_err(|_|storage_error())?;
    if status.as_deref()!=Some("draft") {return Err(error("invalid_audit_state","Only a draft audit can be edited."));}
    let evidence_ids:Vec<String>={
        let mut stmt=tx.prepare("SELECT evidence_id FROM audit_evidence WHERE audit_id=?1 ORDER BY evidence_id").map_err(|_|storage_error())?;
        let rows=stmt.query_map([id],|r|r.get(0)).map_err(|_|storage_error())?.collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
        rows
    };
    validate_scope(&input.objective,&input.targets,&input.context,&evidence_ids)?;
    let selected:Vec<String>=input.targets.iter().chain(input.context.iter().map(|c|&c.cell_id)).cloned().collect();
    let hash=availability_hash(&tx,project,&selected,&evidence_ids)?;
    tx.execute("DELETE FROM audit_cells WHERE audit_id=?1",[id]).map_err(|_|storage_error())?;
    store_cells(&tx,&owner,id,&input.targets,&input.context)?;
    tx.execute("UPDATE audit_runs SET objective=?1,updated_at=?2,availability_hash=?3 WHERE id=?4",
        params![input.objective,now(),hash,id]).map_err(|_|storage_error())?;
    tx.commit().map_err(|_|storage_error())?;
    get(project,id)
}

#[cfg(test)]
fn confirm(project: &Path, id: &str) -> Result<AuditRun> {
    confirm_with_exclusions(project, id, Vec::new())
}

pub(super) fn confirm_with_exclusions(project: &Path, id: &str, excluded: Vec<String>) -> Result<AuditRun> {
    let mut conn=db(project)?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|storage_error())?;
    let owner=project_id(&tx)?;
    let status:Option<(String,String)>=tx.query_row("SELECT a.status,a.availability_hash FROM audit_runs a JOIN investigations i ON i.id=a.investigation_id WHERE a.id=?1 AND i.project_id=?2",
        params![id,owner],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|_|storage_error())?;
    let Some((state,original_availability))=status else {return Err(error("invalid_audit_state","Only a draft audit can be confirmed."));};
    if state!="draft" {return Err(error("invalid_audit_state","Only a draft audit can be confirmed."));}
    let cells:Vec<(String,String,Option<String>,String,Option<String>,Option<String>)>={
        let mut stmt=tx.prepare("SELECT cell_id,role,reason,content_hash,execution_id,latest_execution_id FROM audit_cells WHERE audit_id=?1 ORDER BY cell_id").map_err(|_|storage_error())?;
        let rows=stmt.query_map([id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).map_err(|_|storage_error())?
            .collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
        rows
    };
    for (cell_id,role,reason,hash,execution,latest) in cells {
        let cell=cell_snapshot(&tx,&owner,&cell_id,&role,reason)?;
        if cell.content_hash.as_deref()!=Some(hash.as_str()) || cell.execution_id!=execution || cell.latest_execution_id!=latest {
            return Err(error("audit_scope_changed","Selected material changed after the draft was created. Create a new draft."));
        }
    }
    let selected:Vec<String>={
        let mut stmt=tx.prepare("SELECT cell_id FROM audit_cells WHERE audit_id=?1 ORDER BY cell_id").map_err(|_|storage_error())?;
        let rows=stmt.query_map([id],|r|r.get(0)).map_err(|_|storage_error())?.collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
        rows
    };
    let evidence_ids:Vec<String>={
        let mut stmt=tx.prepare("SELECT evidence_id FROM audit_evidence WHERE audit_id=?1 ORDER BY evidence_id").map_err(|_|storage_error())?;
        let rows=stmt.query_map([id],|r|r.get(0)).map_err(|_|storage_error())?.collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
        rows
    };
    if availability_hash(&tx,project,&selected,&evidence_ids)?!=original_availability {
        return Err(error("audit_scope_changed","Selected source or evidence availability changed after the draft was created. Create a new draft."));
    }
    let run = load(&tx, project, id)?;
    context::pin(&tx, project, &run, excluded)?;
    let timestamp=now();
    tx.execute("UPDATE audit_runs SET status='ready',confirmed_at=?1,updated_at=?1 WHERE id=?2",params![timestamp,id]).map_err(|_|storage_error())?;
    tx.commit().map_err(|_|storage_error())?;
    get(project,id)
}

fn load(conn: &Connection, project: &Path, id: &str) -> Result<AuditRun> {
    let mut run=conn.query_row("SELECT a.id,a.investigation_id,a.objective,a.status,a.created_at,a.confirmed_at,a.updated_at
        FROM audit_runs a JOIN investigations i ON i.id=a.investigation_id JOIN project p ON p.id=i.project_id WHERE a.id=?1",
        [id],|r|Ok(AuditRun{id:r.get(0)?,investigation_id:r.get(1)?,objective:r.get(2)?,status:r.get(3)?,
            created_at:r.get(4)?,confirmed_at:r.get(5)?,updated_at:r.get(6)?,cells:Vec::new(),evidence_ids:Vec::new(),freshness:"unconfirmed".into(),freshness_reasons:Vec::new()}))
        .map_err(|_|error("audit_missing","The audit is not in the active project."))?;
    let owner=project_id(conn)?;
    let mut stmt=conn.prepare("SELECT cell_id,notebook_id,role,reason,kind,content,language,content_hash,execution_id,latest_execution_id FROM audit_cells WHERE audit_id=?1 ORDER BY role DESC,cell_id")
        .map_err(|_|storage_error())?;
    run.cells=stmt.query_map([id],|r|Ok(AuditCell{cell_id:r.get(0)?,notebook_id:r.get(1)?,role:r.get(2)?,reason:r.get(3)?,kind:r.get(4)?,content:r.get(5)?,language:r.get(6)?,content_hash:r.get(7)?,execution_id:r.get(8)?,latest_execution_id:r.get(9)?,availability:"available".into()}))
        .map_err(|_|storage_error())?.collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
    let mut stmt=conn.prepare("SELECT evidence_id FROM audit_evidence WHERE audit_id=?1 ORDER BY evidence_id").map_err(|_|storage_error())?;
    run.evidence_ids=stmt.query_map([id],|r|r.get(0)).map_err(|_|storage_error())?
        .collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
    if run.confirmed_at.is_some() {
        run.freshness="current".into();
        let datasets=crate::list_datasets_inner(conn)?;
        for cell in &mut run.cells {
            match cell_snapshot(conn,&owner,&cell.cell_id,&cell.role,cell.reason.clone()) {
                Err(e) if e.code=="audit_cell_missing" => {cell.availability="unavailable".into();run.freshness_reasons.push(format!("cell_removed:{}",cell.cell_id));},
                Err(e)=>return Err(e),
                Ok(current)=>{
                    if current.notebook_id!=cell.notebook_id || current.content_hash!=cell.content_hash {
                        run.freshness_reasons.push(format!("cell_changed:{}",cell.cell_id));
                    }
                    if current.latest_execution_id!=cell.latest_execution_id || current.execution_id!=cell.execution_id {
                        run.freshness_reasons.push(format!("execution_changed:{}",cell.cell_id));
                    }
                }
            }
            if let Some(execution_id)=&cell.latest_execution_id {
                let source=execution_source_status(conn,execution_id,&datasets)?;
                if source=="stale" || source=="missing" || source=="unavailable" {
                    run.freshness_reasons.push(format!("execution_source_{source}:{}",cell.cell_id));
                }
            }
        }
        for evidence_id in &run.evidence_ids {
            match crate::evidence::read(conn,evidence_id,&datasets,project) {
                Ok(evidence)=>{
                    if evidence.source_status!="current" && evidence.source_status!="unattributed" {
                        run.freshness_reasons.push(format!("evidence_source_{}:{evidence_id}",evidence.source_status));
                    }
                    if !matches!(evidence.output_status.as_str(),"available"|"replay_available"|"snapshot_available") {
                        run.freshness_reasons.push(format!("evidence_output_{}:{evidence_id}",evidence.output_status));
                    }
                },
                Err(e) if e.code=="evidence_missing"=>run.freshness_reasons.push(format!("evidence_unavailable:{evidence_id}")),
                Err(e)=>return Err(e),
            }
        }
        if !run.freshness_reasons.is_empty() {run.freshness="outdated".into();}
    }
    Ok(run)
}

pub(super) fn get(project: &Path, id: &str) -> Result<AuditRun> { load(&db(project)?,project,id) }

pub(super) fn list(project: &Path, investigation_id: &str) -> Result<Vec<AuditRun>> {
    let conn=db(project)?;
    let owner=project_id(&conn)?;
    let valid:i64=conn.query_row("SELECT COUNT(*) FROM investigations WHERE id=?1 AND project_id=?2",params![investigation_id,owner],|r|r.get(0)).map_err(|_|storage_error())?;
    if valid==0 {return Err(error("investigation_missing","The investigation is not in the active project."));}
    let mut stmt=conn.prepare("SELECT id FROM audit_runs WHERE investigation_id=?1 ORDER BY created_at,id").map_err(|_|storage_error())?;
    let ids:Vec<String>=stmt.query_map([investigation_id],|r|r.get(0)).map_err(|_|storage_error())?
        .collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
    ids.iter().map(|id|load(&conn,project,id)).collect()
}

pub(super) fn list_for_notebook(project: &Path, notebook_id: &str) -> Result<Vec<AuditRun>> {
    let conn=db(project)?;
    let exists:Option<i64>=conn.query_row("SELECT 1 FROM notebooks WHERE id=?1",[notebook_id],|r|r.get(0)).optional().map_err(|_|storage_error())?;
    if exists.is_none() {return Err(error("notebook_missing","This notebook is not in the active project."));}
    let mut stmt=conn.prepare("SELECT a.id FROM audit_runs a
        JOIN investigations i ON i.id=a.investigation_id JOIN project p ON p.id=i.project_id
        WHERE EXISTS(SELECT 1 FROM audit_cells c WHERE c.audit_id=a.id AND c.notebook_id=?1)
        ORDER BY a.created_at DESC,a.id DESC").map_err(|_|storage_error())?;
    let ids:Vec<String>=stmt.query_map([notebook_id],|r|r.get(0)).map_err(|_|storage_error())?
        .collect::<rusqlite::Result<_>>().map_err(|_|storage_error())?;
    ids.iter().map(|id|load(&conn,project,id)).collect()
}

pub(super) fn request_cancel(project: &Path, id: &str) -> Result<AuditRun> {
    let mut conn=db(project)?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|storage_error())?;
    let status=validation::state(&tx,id)?;
    let next=match status.as_str() {"draft"|"ready"=>"cancelled","running"=>"cancel_requested", "cancel_requested"|"cancelled"=>return load(&tx,project,id),
        _=>return Err(error("invalid_audit_state","This audit can no longer be cancelled."))};
    tx.execute("UPDATE audit_runs SET status=?1,updated_at=?2 WHERE id=?3 AND status=?4",params![next,now(),id,status]).map_err(|_|storage_error())?;
    tx.commit().map_err(|_|storage_error())?;
    load(&conn,project,id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    pub(super) fn fixture() -> (PathBuf, PathBuf, String, String, String) {
        let root=std::env::temp_dir().join(format!("dataforge-audit-{}",uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        crate::create_project_inner("Audit test",root.to_str().unwrap()).unwrap();
        let project=root.join("Audit test");
        let investigation=crate::investigation::create(&project,"Review","Why?").unwrap().summary.id;
        crate::notebook::create_notebook_inner(&project,"Analysis").unwrap();
        let conn=db(&project).unwrap();
        let notebook:String=conn.query_row("SELECT id FROM notebooks LIMIT 1",[],|r|r.get(0)).unwrap();
        crate::notebook::add_block_inner(&project,&notebook,"code","SELECT 1",None,None,None,Some("sql")).unwrap();
        crate::notebook::add_block_inner(&project,&notebook,"markdown","Context",None,None,None,None).unwrap();
        let target:String=conn.query_row("SELECT id FROM notebook_blocks WHERE kind='code'",[],|r|r.get(0)).unwrap();
        let context:String=conn.query_row("SELECT id FROM notebook_blocks WHERE kind='markdown'",[],|r|r.get(0)).unwrap();
        (root,project,investigation,target,context)
    }
    pub(super) fn input(investigation: &str, target: &str, context: &str) -> DraftAuditInput {
        DraftAuditInput { investigation_id:investigation.into(),objective:"Check this calculation".into(),targets:vec![target.into()],
            context:vec![AuditContextInput{cell_id:context.into(),reason:"Defines the expected measure".into()}],evidence_ids:vec![] }
    }
    #[test]
    fn scope_persists_and_freshness_does_not_rewrite_history() {
        let (root,project,investigation,target,context)=fixture();
        let draft=create(&project,input(&investigation,&target,&context)).unwrap();
        assert_eq!(draft.status,"draft");
        let ready=confirm(&project,&draft.id).unwrap();
        assert_eq!(ready.status,"ready"); assert_eq!(ready.freshness,"current");
        assert_eq!(ready.cells.len(),2); assert!(ready.cells.iter().any(|c|c.role=="target" && c.latest_execution_id.is_none()));
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(get(&project,&draft.id).unwrap().freshness,"current");
        crate::notebook::update_block_inner(&project,&target,"SELECT 2",None).unwrap();
        let stale=get(&project,&draft.id).unwrap();
        assert_eq!(stale.freshness,"outdated"); assert!(stale.freshness_reasons.iter().any(|r|r.starts_with("cell_changed:")));
        assert_eq!(stale.cells.iter().find(|c|c.cell_id==target).unwrap().content.as_deref(),Some("SELECT 1"));
        assert_eq!(list(&project,&investigation).unwrap().len(),1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_draft_rejected_and_cancelled_scope_cannot_confirm() {
        let (root,project,investigation,target,context)=fixture();
        let mut invalid=input(&investigation,&target,&context);
        invalid.evidence_ids.push(uuid::Uuid::new_v4().to_string());
        assert_eq!(create(&project,invalid).unwrap_err().code,"audit_evidence_missing");
        let draft=create(&project,input(&investigation,&target,&context)).unwrap();
        crate::notebook::update_block_inner(&project,&target,"SELECT 2",None).unwrap();
        assert_eq!(confirm(&project,&draft.id).unwrap_err().code,"audit_scope_changed");
        assert_eq!(get(&project,&draft.id).unwrap().status,"draft");
        assert_eq!(request_cancel(&project,&draft.id).unwrap().status,"cancelled");
        assert_eq!(confirm(&project,&draft.id).unwrap_err().code,"invalid_audit_state");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_execution_is_pinned_and_rerun_outdates_review() {
        let (root,project,investigation,target,context)=fixture();
        let conn=db(&project).unwrap(); let owner=project_id(&conn).unwrap();
        let first=uuid::Uuid::new_v4().to_string();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES(?1,?2,'','','sql',?3,'2026-01-01','failed',3)",params![first,owner,serde_json::json!({"code_block_id":target,"sql":"SELECT 1"}).to_string()]).unwrap();
        let draft=create(&project,input(&investigation,&target,&context)).unwrap();
        let ready=confirm(&project,&draft.id).unwrap();
        assert_eq!(ready.cells.iter().find(|c|c.cell_id==target).unwrap().latest_execution_id.as_deref(),Some(first.as_str()));
        let second=uuid::Uuid::new_v4().to_string();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES(?1,?2,'','','sql',?3,'2026-01-02','succeeded',3)",params![second,owner,serde_json::json!({"code_block_id":target,"sql":"SELECT 1"}).to_string()]).unwrap();
        let current=get(&project,&draft.id).unwrap();
        assert_eq!(current.freshness,"outdated");
        assert!(current.freshness_reasons.iter().any(|r|r==&format!("execution_changed:{target}")));
        assert_eq!(current.cells.iter().find(|c|c.cell_id==target).unwrap().latest_execution_id.as_deref(),Some(first.as_str()));
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_source_requires_new_scope_confirmation() {
        let (root,project,investigation,target,context)=fixture();
        let source=root.join("input.csv");
        fs::write(&source,"value\n1\n").unwrap();
        let dataset=crate::register_csv_inner(&project,source.to_str().unwrap()).unwrap();
        let conn=db(&project).unwrap();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES(?1,(SELECT id FROM project),?2,?3,'sql',?4,'2026-01-01','succeeded',3)",
            params![uuid::Uuid::new_v4().to_string(),dataset.id,dataset.fingerprint,
                serde_json::json!({"code_block_id":target}).to_string()]).unwrap();
        drop(conn);
        let draft=create(&project,input(&investigation,&target,&context)).unwrap();
        fs::write(&source,"value\n2\n").unwrap();
        assert_eq!(confirm(&project,&draft.id).unwrap_err().code,"audit_scope_changed");
        assert_eq!(get(&project,&draft.id).unwrap().status,"draft");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn draft_edit_repins_scope_and_reopens_without_changing_identity() {
        let (root,project,investigation,target,context)=fixture();
        let draft=create(&project,input(&investigation,&target,&context)).unwrap();
        crate::notebook::update_block_inner(&project,&target,"SELECT 2",None).unwrap();
        assert_eq!(update_draft(&project,&draft.id,AuditDraftEditInput {
            objective:"Invalid duplicate".into(),targets:vec![target.clone()],
            context:vec![AuditContextInput{cell_id:target.clone(),reason:"Duplicate".into()}],
        }).unwrap_err().code,"invalid_audit_scope");
        assert_eq!(get(&project,&draft.id).unwrap().objective,"Check this calculation");
        let edited=update_draft(&project,&draft.id,AuditDraftEditInput {
            objective:"Review the revised calculation".into(),targets:vec![target.clone()],
            context:vec![AuditContextInput{cell_id:context.clone(),reason:"Comparison note".into()}],
        }).unwrap();
        assert_eq!(edited.id,draft.id);
        assert_eq!(edited.objective,"Review the revised calculation");
        assert_eq!(edited.cells.iter().find(|cell|cell.cell_id==target).unwrap().content.as_deref(),Some("SELECT 2"));
        assert_eq!(edited.cells.iter().find(|cell|cell.cell_id==context).unwrap().reason.as_deref(),Some("Comparison note"));
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let notebook_id=edited.cells[0].notebook_id.clone();
        assert_eq!(list_for_notebook(&project,&notebook_id).unwrap()[0].id,draft.id);
        assert_eq!(confirm(&project,&draft.id).unwrap().status,"ready");
        assert_eq!(update_draft(&project,&draft.id,AuditDraftEditInput {
            objective:"Too late".into(),targets:vec![target],context:vec![],
        }).unwrap_err().code,"invalid_audit_state");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn new_investigation_rolls_back_when_audit_insert_fails() {
        let (root, project, _, target, support) = fixture();
        let conn = db(&project).unwrap();
        conn.execute_batch("CREATE TRIGGER reject_audit BEFORE INSERT ON audit_runs
            BEGIN SELECT RAISE(ABORT, 'test audit insert failure'); END;").unwrap();
        assert!(create_with_investigation(&project, input("", &target, &support), Some("New audit")).is_err());
        for table in ["investigations", "investigation_objectives"] {
            let count: i64 = conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(count, 1);
        }
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn context_pins_schema_output_revision_and_records_excluded_producer() {
        let (root, project, investigation, target, support) = fixture();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE audit_context_packages; PRAGMA user_version=11;").unwrap();
        drop(conn);
        let conn = db(&project).unwrap();
        let notebook: String = conn.query_row("SELECT id FROM notebooks", [], |r| r.get(0)).unwrap();
        crate::notebook::add_block_inner(&project, &notebook, "code", "SELECT 0", None, None, None, Some("sql")).unwrap();
        let producer: String = conn.query_row("SELECT id FROM notebook_blocks WHERE content='SELECT 0'", [], |r| r.get(0)).unwrap();
        conn.execute_batch("INSERT INTO representations VALUES('rep','dataset','fingerprint','table','engine','version','[]','2026-01-01','ready');").unwrap();
        for (execution, cell, started, metadata) in [
            ("first", &producer, "2026-01-01", serde_json::json!({"sql":"SELECT 0"})),
            ("second", &target, "2026-01-02", serde_json::json!({"sql":"SELECT 1","result_inputs":[{"execution_id":"first"}]})),
        ] {
            let mut metadata = metadata;
            metadata["code_block_id"] = serde_json::json!(cell);
            conn.execute("INSERT INTO executions(id,project_id,dataset_id,representation_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
                VALUES(?1,(SELECT id FROM project),'dataset','rep','fingerprint','sql',?2,?3,'succeeded',3)",
                params![execution,metadata.to_string(),started]).unwrap();
        }
        crate::code_outputs::store(&conn, &target, "second", "sql", &serde_json::json!({"rows":[["1"]],"has_more":true})).unwrap();
        let suggestions = serde_json::to_value(context::suggest(&project, &notebook, &[target.clone()]).unwrap()).unwrap();
        assert_eq!(suggestions[0]["cell_id"], producer);
        assert!(suggestions[0]["reason"].as_str().unwrap().contains("produced"));
        let evidence = uuid::Uuid::new_v4().to_string();
        conn.execute("INSERT INTO investigation_evidence(id,investigation_id,execution_id,created_at)
            VALUES(?1,?2,'first','2026-01-02')", params![evidence,investigation]).unwrap();
        let mut scope = input(&investigation, &target, &support);
        scope.evidence_ids.push(evidence.clone());
        let draft = create(&project, scope).unwrap();
        assert!(context::get(&project, &draft.id).is_err());
        assert!(confirm_with_exclusions(&project, &draft.id, vec![target.clone()]).is_err());
        assert_eq!(get(&project, &draft.id).unwrap().status, "draft");
        confirm_with_exclusions(&project, &draft.id, vec![producer.clone()]).unwrap();
        let package = serde_json::to_value(context::get(&project, &draft.id).unwrap()).unwrap();
        assert_eq!(package["version"], 1);
        assert_eq!(package["evidence"][0]["id"], evidence);
        assert_eq!(package["evidence"][0]["output_status"], "unavailable");
        conn.execute("UPDATE executions SET status='failed' WHERE id='first'", []).unwrap();
        let stale = serde_json::to_value(context::get(&project, &draft.id).unwrap()).unwrap();
        assert!(stale["freshness_reasons"].as_array().unwrap().contains(&serde_json::json!(format!("evidence_unavailable:{evidence}"))));
        assert_eq!(package["excluded_cell_ids"][0], producer);
        assert_eq!(package["cells"][0]["saved_revision"], "SELECT 1");
        assert_eq!(package["cells"][0]["sources"][0]["schema"], serde_json::json!([]));
        assert_eq!(package["cells"][0]["output"]["value"]["rows"][0][0], "1");
        assert!(package["cells"][0]["limitations"].as_array().unwrap().contains(&serde_json::json!("saved_output_partial")));
        assert!(package["cells"][0]["limitations"].as_array().unwrap().contains(&serde_json::json!("source_missing")));
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }
}
