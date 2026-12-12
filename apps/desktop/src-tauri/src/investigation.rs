use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::analytics::{self, AnalyticsControl, AnalyticsRequest, AnalyticsResult};
use crate::{db, error, now, Result};

#[path = "investigation_plan.rs"]
pub(super) mod plan;

const MAX_INVESTIGATIONS: i64 = 200;
const MAX_STEPS: i64 = 200;
const MAX_OBJECTIVE_REVISIONS: i64 = 100;
const MAX_STEP_REVISIONS: i64 = 1000;
const MAX_INTERVENTIONS: i64 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum InvestigationStatus { Draft, Active, AwaitingReview, Completed, Archived }

impl InvestigationStatus {
    fn as_str(self) -> &'static str {
        match self { Self::Draft => "draft", Self::Active => "active", Self::AwaitingReview => "awaiting_review",
            Self::Completed => "completed", Self::Archived => "archived" }
    }
    fn can_move_to(self, next: Self) -> bool {
        matches!((self, next),
            (Self::Draft, Self::Active | Self::Archived) |
            (Self::Active, Self::AwaitingReview | Self::Completed | Self::Archived) |
            (Self::AwaitingReview, Self::Active | Self::Completed | Self::Archived) |
            (Self::Completed, Self::Archived))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StepStatus { Proposed, AwaitingReview, Authorized, Running, Succeeded, Failed, CancelRequested, Cancelled, Interrupted }

impl StepStatus {
    fn as_str(self) -> &'static str {
        match self { Self::Proposed => "proposed", Self::AwaitingReview => "awaiting_review", Self::Authorized => "authorized",
            Self::Running => "running", Self::Succeeded => "succeeded", Self::Failed => "failed",
            Self::CancelRequested => "cancel_requested", Self::Cancelled => "cancelled", Self::Interrupted => "interrupted" }
    }
    fn can_move_to(self, next: Self) -> bool {
        matches!((self, next), (Self::Proposed, Self::AwaitingReview | Self::Cancelled) |
            (Self::AwaitingReview, Self::Proposed | Self::Cancelled) |
            (Self::Authorized, Self::Cancelled))
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum InterventionKind { Note, Direction }
impl InterventionKind { fn as_str(self) -> &'static str { match self { Self::Note => "note", Self::Direction => "direction" } } }

#[derive(Debug, Serialize)]
pub(super) struct InvestigationSummary {
    pub(super) id: String, project_id: String, title: String, objective: String, status: String,
    created_at: String, updated_at: String,
}
#[derive(Debug, Serialize)]
pub(super) struct ObjectiveRevision { id: String, investigation_id: String, version: i64, objective: String, created_at: String }
#[derive(Debug, Serialize)]
pub(super) struct PlanStep {
    pub(super) id: String, investigation_id: String, position: i64, title: String, description: String,
    status: String, authorized_dataset_id: Option<String>, authorized_request: Option<AnalyticsRequest>,
    active_execution_id: Option<String>, created_at: String, updated_at: String,
}
#[derive(Debug, Serialize)]
pub(super) struct PlanStepRevision {
    id: String, step_id: String, version: i64, position: i64, title: String, description: String, created_at: String,
}
#[derive(Debug, Serialize)]
pub(super) struct Intervention {
    id: String, investigation_id: String, kind: String, text: String, created_at: String,
}
#[derive(Debug, Serialize)]
pub(super) struct InvestigationExecution {
    id: String, plan_step_id: String, dataset_id: String, status: String, operation_type: String,
    parameters: String, source_fingerprint: String, representation_id: Option<String>,
    duckdb_version: Option<String>, started_at: String, completed_at: Option<String>,
    result_row_count: Option<i64>, error_summary: Option<String>,
}
#[derive(Debug, Serialize)]
pub(super) struct Investigation {
    #[serde(flatten)] pub(super) summary: InvestigationSummary,
    objective_revisions: Vec<ObjectiveRevision>, pub(super) plan_steps: Vec<PlanStep>,
    plan_step_revisions: Vec<PlanStepRevision>, interventions: Vec<Intervention>,
    executions: Vec<InvestigationExecution>, execution_count: i64,
}

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE investigations (
            id TEXT PRIMARY KEY, project_id TEXT NOT NULL, title TEXT NOT NULL, objective TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('draft','active','awaiting_review','completed','archived')),
            created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
        CREATE INDEX investigations_project ON investigations(project_id,updated_at,id);
        CREATE TABLE investigation_objectives (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
            version INTEGER NOT NULL, objective TEXT NOT NULL, created_at TEXT NOT NULL,
            UNIQUE(investigation_id,version));
        CREATE TABLE plan_steps (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
            position INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('proposed','awaiting_review','cancelled')),
            created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
            UNIQUE(investigation_id,position));
        CREATE TABLE plan_step_revisions (
            id TEXT PRIMARY KEY, step_id TEXT NOT NULL REFERENCES plan_steps(id), version INTEGER NOT NULL,
            position INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL, created_at TEXT NOT NULL,
            UNIQUE(step_id,version));
        CREATE TABLE investigation_interventions (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
            kind TEXT NOT NULL CHECK(kind IN ('note','direction')), text TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE INDEX investigation_interventions_order ON investigation_interventions(investigation_id,created_at,id);")
        .map_err(|_| crate::storage_error())
}

pub(super) fn migrate_v8_to_v9(conn: &Connection) -> Result<()> {
    conn.execute_batch("ALTER TABLE plan_steps ADD COLUMN run_status TEXT
            CHECK(run_status IN ('authorized','running','succeeded','failed','cancel_requested','cancelled','interrupted'));
        ALTER TABLE plan_steps ADD COLUMN authorized_dataset_id TEXT;
        ALTER TABLE plan_steps ADD COLUMN authorized_fingerprint TEXT;
        ALTER TABLE plan_steps ADD COLUMN authorized_request_json TEXT;
        ALTER TABLE plan_steps ADD COLUMN authorization_id TEXT;
        ALTER TABLE plan_steps ADD COLUMN active_execution_id TEXT;
        ALTER TABLE executions ADD COLUMN investigation_id TEXT;
        ALTER TABLE executions ADD COLUMN plan_step_id TEXT;
        CREATE INDEX executions_plan_step ON executions(plan_step_id,started_at,id);")
        .map_err(|_| crate::storage_error())
}

fn text(value: &str, max: usize, code: &'static str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > max || value.chars().any(|c| c.is_control() &&
        (code == "invalid_title" || c != '\n' && c != '\t')) {
        return Err(error(code, format!("Use 1–{max} bytes of nonempty text without control characters.")));
    }
    Ok(value.to_string())
}
fn project_id(conn: &Connection) -> Result<String> {
    conn.query_row("SELECT id FROM project LIMIT 1", [], |row| row.get(0)).map_err(|_| crate::storage_error())
}
fn authorized_request(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<AnalyticsRequest>> {
    row.get::<_,Option<String>>(index)?.map(|json| serde_json::from_str(&json)
        .map_err(|_| rusqlite::Error::InvalidQuery)).transpose()
}
fn summary(conn: &Connection, id: &str) -> Result<InvestigationSummary> {
    conn.query_row("SELECT i.id,i.project_id,i.title,i.objective,i.status,i.created_at,i.updated_at
        FROM investigations i JOIN project p ON p.id=i.project_id WHERE i.id=?1", [id], |row| Ok(InvestigationSummary {
            id: row.get(0)?, project_id: row.get(1)?, title: row.get(2)?, objective: row.get(3)?,
            status: row.get(4)?, created_at: row.get(5)?, updated_at: row.get(6)?,
        })).optional().map_err(|_| crate::storage_error())?
        .ok_or_else(|| error("investigation_missing", "This investigation is not in the active project."))
}
fn step(conn: &Connection, id: &str) -> Result<PlanStep> {
    conn.query_row("SELECT s.id,s.investigation_id,s.position,s.title,s.description,COALESCE(s.run_status,s.status),
        s.authorized_dataset_id,s.authorized_request_json,s.active_execution_id,s.created_at,s.updated_at
        FROM plan_steps s JOIN investigations i ON i.id=s.investigation_id JOIN project p ON p.id=i.project_id
        WHERE s.id=?1", [id], |row| Ok(PlanStep {
            id: row.get(0)?, investigation_id: row.get(1)?, position: row.get(2)?, title: row.get(3)?,
            description: row.get(4)?, status: row.get(5)?, authorized_dataset_id: row.get(6)?,
            authorized_request: authorized_request(row,7)?, active_execution_id: row.get(8)?,
            created_at: row.get(9)?, updated_at: row.get(10)?,
        })).optional().map_err(|_| crate::storage_error())?
        .ok_or_else(|| error("step_missing", "This plan step is not in the active project."))
}
fn current_investigation_status(item: &InvestigationSummary) -> Result<InvestigationStatus> {
    match item.status.as_str() {
        "draft" => Ok(InvestigationStatus::Draft), "active" => Ok(InvestigationStatus::Active),
        "awaiting_review" => Ok(InvestigationStatus::AwaitingReview), "completed" => Ok(InvestigationStatus::Completed),
        "archived" => Ok(InvestigationStatus::Archived), _ => Err(crate::storage_error()),
    }
}
fn current_step_status(item: &PlanStep) -> Result<StepStatus> {
    match item.status.as_str() {
        "proposed" => Ok(StepStatus::Proposed), "awaiting_review" => Ok(StepStatus::AwaitingReview),
        "authorized" => Ok(StepStatus::Authorized), "running" => Ok(StepStatus::Running),
        "succeeded" => Ok(StepStatus::Succeeded), "failed" => Ok(StepStatus::Failed),
        "cancel_requested" => Ok(StepStatus::CancelRequested), "cancelled" => Ok(StepStatus::Cancelled),
        "interrupted" => Ok(StepStatus::Interrupted), _ => Err(crate::storage_error()),
    }
}
fn editable(item: &InvestigationSummary) -> Result<()> {
    if matches!(current_investigation_status(item)?, InvestigationStatus::Completed | InvestigationStatus::Archived) {
        Err(error("investigation_closed", "Completed or archived investigations cannot be edited."))
    } else { Ok(()) }
}
fn touch(conn: &Connection, id: &str, timestamp: &str) -> Result<()> {
    conn.execute("UPDATE investigations SET updated_at=?1 WHERE id=?2", params![timestamp,id])
        .map_err(|_| crate::storage_error())?;
    Ok(())
}
fn record_step_revision(conn: &Connection, id: &str, timestamp: &str) -> Result<()> {
    let item = step(conn, id)?;
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM plan_step_revisions r JOIN plan_steps s ON s.id=r.step_id
        WHERE s.investigation_id=?1", [&item.investigation_id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if count >= MAX_STEP_REVISIONS { return Err(error("revision_limit", "This investigation has reached its plan revision limit.")); }
    let version: i64 = conn.query_row("SELECT COALESCE(MAX(version),0)+1 FROM plan_step_revisions WHERE step_id=?1",
        [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    conn.execute("INSERT INTO plan_step_revisions(id,step_id,version,position,title,description,created_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![uuid::Uuid::new_v4().to_string(),id,version,item.position,item.title,item.description,timestamp])
        .map_err(|_| crate::storage_error())?;
    Ok(())
}

pub(super) fn create(project: &Path, title: &str, objective: &str) -> Result<Investigation> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let id = insert(&tx, title, objective)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, &id)
}

pub(super) fn insert(tx: &Connection, title: &str, objective: &str) -> Result<String> {
    let title = text(title, 120, "invalid_title")?;
    let objective = text(objective, 4000, "invalid_objective")?;
    let owner = project_id(&tx)?;
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM investigations WHERE project_id=?1", [&owner], |r| r.get(0))
        .map_err(|_| crate::storage_error())?;
    if count >= MAX_INVESTIGATIONS { return Err(error("investigation_limit", "This project has reached its investigation limit.")); }
    let id = uuid::Uuid::new_v4().to_string();
    let revision_id = uuid::Uuid::new_v4().to_string();
    let timestamp = now();
    tx.execute("INSERT INTO investigations(id,project_id,title,objective,status,created_at,updated_at)
        VALUES(?1,?2,?3,?4,'draft',?5,?5)", params![id,owner,title,objective,timestamp])
        .map_err(|_| crate::storage_error())?;
    tx.execute("INSERT INTO investigation_objectives(id,investigation_id,version,objective,created_at)
        VALUES(?1,?2,1,?3,?4)", params![revision_id,id,objective,timestamp])
        .map_err(|_| crate::storage_error())?;
    Ok(id)
}
pub(super) fn list(project: &Path) -> Result<Vec<InvestigationSummary>> {
    let conn = db(project)?;
    let mut stmt = conn.prepare("SELECT i.id,i.project_id,i.title,i.objective,i.status,i.created_at,i.updated_at
        FROM investigations i JOIN project p ON p.id=i.project_id ORDER BY i.updated_at DESC,i.id DESC")
        .map_err(|_| crate::storage_error())?;
    let result = stmt.query_map([], |row| Ok(InvestigationSummary {
        id: row.get(0)?, project_id: row.get(1)?, title: row.get(2)?, objective: row.get(3)?,
        status: row.get(4)?, created_at: row.get(5)?, updated_at: row.get(6)?,
    })).map_err(|_| crate::storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| crate::storage_error());
    result
}
pub(super) fn get(project: &Path, id: &str) -> Result<Investigation> {
    let mut conn = db(project)?;
    let tx = conn.transaction().map_err(|_| crate::storage_error())?;
    let item = summary(&tx, id)?;
    let mut revisions = tx.prepare("SELECT id,investigation_id,version,objective,created_at FROM investigation_objectives
        WHERE investigation_id=?1 ORDER BY version").map_err(|_| crate::storage_error())?;
    let objective_revisions = revisions.query_map([id], |r| Ok(ObjectiveRevision {
        id:r.get(0)?, investigation_id:r.get(1)?, version:r.get(2)?, objective:r.get(3)?, created_at:r.get(4)?,
    })).map_err(|_| crate::storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| crate::storage_error())?;
    let mut steps = tx.prepare("SELECT id,investigation_id,position,title,description,COALESCE(run_status,status),
        authorized_dataset_id,authorized_request_json,active_execution_id,created_at,updated_at
        FROM plan_steps WHERE investigation_id=?1 ORDER BY position").map_err(|_| crate::storage_error())?;
    let plan_steps = steps.query_map([id], |r| Ok(PlanStep {
        id:r.get(0)?, investigation_id:r.get(1)?, position:r.get(2)?, title:r.get(3)?, description:r.get(4)?,
        status:r.get(5)?, authorized_dataset_id:r.get(6)?, authorized_request:authorized_request(r,7)?,
        active_execution_id:r.get(8)?, created_at:r.get(9)?, updated_at:r.get(10)?,
    })).map_err(|_| crate::storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| crate::storage_error())?;
    let mut revisions = tx.prepare("SELECT r.id,r.step_id,r.version,r.position,r.title,r.description,r.created_at
        FROM plan_step_revisions r JOIN plan_steps s ON s.id=r.step_id WHERE s.investigation_id=?1
        ORDER BY s.position,r.version").map_err(|_| crate::storage_error())?;
    let plan_step_revisions = revisions.query_map([id], |r| Ok(PlanStepRevision {
        id:r.get(0)?, step_id:r.get(1)?, version:r.get(2)?, position:r.get(3)?, title:r.get(4)?,
        description:r.get(5)?, created_at:r.get(6)?,
    })).map_err(|_| crate::storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| crate::storage_error())?;
    let mut interventions = tx.prepare("SELECT id,investigation_id,kind,text,created_at FROM investigation_interventions
        WHERE investigation_id=?1 ORDER BY created_at,id").map_err(|_| crate::storage_error())?;
    let interventions = interventions.query_map([id], |r| Ok(Intervention {
        id:r.get(0)?, investigation_id:r.get(1)?, kind:r.get(2)?, text:r.get(3)?, created_at:r.get(4)?,
    })).map_err(|_| crate::storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| crate::storage_error())?;
    let execution_count: i64 = tx.query_row("SELECT COUNT(*) FROM executions WHERE investigation_id=?1",
        [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    let mut runs = tx.prepare("SELECT id,plan_step_id,dataset_id,status,operation_type,parameters,
        source_fingerprint,representation_id,duckdb_version,started_at,completed_at,result_row_count,error_summary
        FROM executions WHERE investigation_id=?1 ORDER BY started_at DESC,id DESC LIMIT 200")
        .map_err(|_| crate::storage_error())?;
    let executions = runs.query_map([id], |r| Ok(InvestigationExecution {
        id:r.get(0)?, plan_step_id:r.get(1)?, dataset_id:r.get(2)?, status:r.get(3)?,
        operation_type:r.get(4)?, parameters:r.get(5)?, source_fingerprint:r.get(6)?,
        representation_id:r.get(7)?, duckdb_version:r.get(8)?, started_at:r.get(9)?,
        completed_at:r.get(10)?, result_row_count:r.get(11)?, error_summary:r.get(12)?,
    })).map_err(|_| crate::storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| crate::storage_error())?;
    Ok(Investigation { summary:item, objective_revisions, plan_steps, plan_step_revisions,
        interventions, executions, execution_count })
}
pub(super) fn revise_objective(project: &Path, id: &str, objective: &str) -> Result<Investigation> {
    let objective = text(objective, 4000, "invalid_objective")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = summary(&tx, id)?;
    editable(&item)?;
    if plan::is_managed(&tx, id)? { plan::ensure_editable(&tx, id)?; }
    if item.objective == objective { return Err(error("unchanged_objective", "The objective is unchanged.")); }
    let running: i64 = tx.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1
        AND run_status IN ('running','cancel_requested')", [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if running > 0 { return Err(error("execution_running", "Cancel or finish the active analytical step before changing the objective.")); }
    let version: i64 = tx.query_row("SELECT COALESCE(MAX(version),0)+1 FROM investigation_objectives WHERE investigation_id=?1",
        [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if version > MAX_OBJECTIVE_REVISIONS { return Err(error("revision_limit", "This investigation has reached its objective revision limit.")); }
    let timestamp = now();
    tx.execute("INSERT INTO investigation_objectives(id,investigation_id,version,objective,created_at)
        VALUES(?1,?2,?3,?4,?5)", params![uuid::Uuid::new_v4().to_string(),id,version,objective,timestamp])
        .map_err(|_| crate::storage_error())?;
    tx.execute("UPDATE plan_steps SET run_status=NULL,authorization_id=NULL,authorized_dataset_id=NULL,
        authorized_fingerprint=NULL,authorized_request_json=NULL,updated_at=?1
        WHERE investigation_id=?2 AND run_status='authorized'", params![timestamp,id])
        .map_err(|_| crate::storage_error())?;
    tx.execute("UPDATE investigations SET objective=?1,status=CASE WHEN status='active' THEN 'awaiting_review' ELSE status END,
        updated_at=?2 WHERE id=?3", params![objective,timestamp,id])
        .map_err(|_| crate::storage_error())?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, id)
}
pub(super) fn transition(project: &Path, id: &str, next: InvestigationStatus) -> Result<Investigation> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = summary(&tx, id)?;
    let current_status = current_investigation_status(&item)?;
    if !current_status.can_move_to(next) {
        return Err(error("invalid_transition", "This investigation status change is not allowed."));
    }
    if next != InvestigationStatus::Active {
        let running: i64 = tx.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1
            AND run_status IN ('running','cancel_requested')", [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
        if running > 0 { return Err(error("execution_running", "Cancel or finish the active analytical step first.")); }
    }
    if next == InvestigationStatus::Completed {
        if plan::is_managed(&tx, id)? {
            return Err(error("synthesis_required", "Review and accept a current synthesis to complete this investigation."));
        }
        let pending: i64 = tx.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1
            AND COALESCE(run_status,status) NOT IN ('cancelled','succeeded')",
            [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
        if pending > 0 { return Err(error("unfinished_plan", "Cancel or complete the remaining plan steps first.")); }
    }
    let timestamp = now();
    if plan::is_managed(&tx, id)? && matches!(next, InvestigationStatus::Completed | InvestigationStatus::Archived)
        && current_status != InvestigationStatus::Completed
    {
        plan::ensure_editable(&tx, id)?;
        tx.execute("UPDATE investigation_plan_drafts SET status='cancelled',decided_at=?1
            WHERE investigation_id=?2 AND status='proposed'", params![timestamp,id])
            .map_err(|_| crate::storage_error())?;
        tx.execute("UPDATE investigation_plans SET active=0,ended_at=?1 WHERE investigation_id=?2 AND active=1",
            params![timestamp,id]).map_err(|_| crate::storage_error())?;
    }
    if matches!(next, InvestigationStatus::AwaitingReview | InvestigationStatus::Archived) {
        tx.execute("UPDATE plan_steps SET run_status=NULL,authorization_id=NULL,authorized_dataset_id=NULL,
            authorized_fingerprint=NULL,authorized_request_json=NULL,updated_at=?1
            WHERE investigation_id=?2 AND run_status='authorized'", params![timestamp,id])
            .map_err(|_| crate::storage_error())?;
    }
    tx.execute("UPDATE investigations SET status=?1,updated_at=?2 WHERE id=?3", params![next.as_str(),timestamp,id])
        .map_err(|_| crate::storage_error())?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, id)
}
pub(super) fn add_step(project: &Path, investigation_id: &str, title: &str, description: &str) -> Result<Investigation> {
    let title = text(title, 120, "invalid_title")?;
    let description = text(description, 4000, "invalid_description")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    plan::require_unmanaged(&tx, investigation_id)?;
    editable(&summary(&tx, investigation_id)?)?;
    let position: i64 = tx.query_row("SELECT COALESCE(MAX(position),-1)+1 FROM plan_steps WHERE investigation_id=?1",
        [investigation_id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if position >= MAX_STEPS { return Err(error("step_limit", "This investigation has reached its 200-step limit.")); }
    let timestamp = now();
    let step_id = uuid::Uuid::new_v4().to_string();
    tx.execute("INSERT INTO plan_steps(id,investigation_id,position,title,description,status,created_at,updated_at)
        VALUES(?1,?2,?3,?4,?5,'proposed',?6,?6)",
        params![step_id,investigation_id,position,title,description,timestamp])
        .map_err(|_| crate::storage_error())?;
    record_step_revision(&tx, &step_id, &timestamp)?;
    touch(&tx, investigation_id, &timestamp)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, investigation_id)
}
pub(super) fn update_step(project: &Path, id: &str, title: &str, description: &str) -> Result<Investigation> {
    let title = text(title, 120, "invalid_title")?;
    let description = text(description, 4000, "invalid_description")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = step(&tx, id)?;
    plan::require_unmanaged(&tx, &item.investigation_id)?;
    editable(&summary(&tx, &item.investigation_id)?)?;
    if matches!(item.status.as_str(), "authorized" | "running" | "cancel_requested") {
        return Err(error("step_busy", "Finish or cancel the authorized run before editing this step."));
    }
    if item.title == title && item.description == description { return Err(error("unchanged_step", "The plan step is unchanged.")); }
    let timestamp = now();
    tx.execute("UPDATE plan_steps SET title=?1,description=?2,status=CASE WHEN run_status IN
        ('succeeded','failed','cancelled','interrupted') OR status='cancelled' THEN 'proposed' ELSE status END,
        run_status=NULL,authorization_id=NULL,authorized_dataset_id=NULL,authorized_fingerprint=NULL,
        authorized_request_json=NULL,active_execution_id=NULL,updated_at=?3 WHERE id=?4",
        params![title,description,timestamp,id]).map_err(|_| crate::storage_error())?;
    record_step_revision(&tx, id, &timestamp)?;
    touch(&tx, &item.investigation_id, &timestamp)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, &item.investigation_id)
}
pub(super) fn move_step(project: &Path, id: &str, direction: &str) -> Result<Investigation> {
    if direction != "up" && direction != "down" { return Err(error("invalid_direction", "Move a step up or down.")); }
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = step(&tx, id)?;
    plan::require_unmanaged(&tx, &item.investigation_id)?;
    editable(&summary(&tx, &item.investigation_id)?)?;
    if matches!(item.status.as_str(), "authorized" | "running" | "cancel_requested") {
        return Err(error("step_busy", "Finish or cancel the authorized run before moving this step."));
    }
    let other_position = item.position + if direction == "up" { -1 } else { 1 };
    let other: Option<String> = tx.query_row("SELECT id FROM plan_steps WHERE investigation_id=?1 AND position=?2",
        params![item.investigation_id,other_position], |r| r.get(0)).optional().map_err(|_| crate::storage_error())?;
    let other = other.ok_or_else(|| error("step_edge", "This step cannot move farther."))?;
    let timestamp = now();
    // Temporarily move outside the unique positions while swapping inside one transaction.
    tx.execute("UPDATE plan_steps SET position=-1 WHERE id=?1", [id]).map_err(|_| crate::storage_error())?;
    tx.execute("UPDATE plan_steps SET position=?1,updated_at=?2 WHERE id=?3", params![item.position,timestamp,other])
        .map_err(|_| crate::storage_error())?;
    tx.execute("UPDATE plan_steps SET position=?1,updated_at=?2 WHERE id=?3", params![other_position,timestamp,id])
        .map_err(|_| crate::storage_error())?;
    record_step_revision(&tx, id, &timestamp)?;
    record_step_revision(&tx, &other, &timestamp)?;
    touch(&tx, &item.investigation_id, &timestamp)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, &item.investigation_id)
}
pub(super) fn transition_step(project: &Path, id: &str, next: StepStatus) -> Result<Investigation> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = step(&tx, id)?;
    editable(&summary(&tx, &item.investigation_id)?)?;
    if !current_step_status(&item)?.can_move_to(next) {
        return Err(error("invalid_transition", "This plan step status change is not allowed."));
    }
    let timestamp = now();
    tx.execute("UPDATE plan_steps SET status=?1,run_status=NULL,authorization_id=NULL,
        authorized_dataset_id=NULL,authorized_fingerprint=NULL,authorized_request_json=NULL,updated_at=?2 WHERE id=?3",
        params![next.as_str(),timestamp,id])
        .map_err(|_| crate::storage_error())?;
    touch(&tx, &item.investigation_id, &timestamp)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, &item.investigation_id)
}
pub(super) fn record_intervention(project: &Path, investigation_id: &str, kind: InterventionKind, note: &str) -> Result<Investigation> {
    let note = text(note, 4000, "invalid_intervention")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    editable(&summary(&tx, investigation_id)?)?;
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM investigation_interventions WHERE investigation_id=?1",
        [investigation_id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if count >= MAX_INTERVENTIONS { return Err(error("intervention_limit", "This investigation has reached its intervention limit.")); }
    let timestamp = now();
    tx.execute("INSERT INTO investigation_interventions(id,investigation_id,kind,text,created_at)
        VALUES(?1,?2,?3,?4,?5)", params![uuid::Uuid::new_v4().to_string(),investigation_id,kind.as_str(),note,timestamp])
        .map_err(|_| crate::storage_error())?;
    touch(&tx, investigation_id, &timestamp)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, investigation_id)
}

#[derive(Clone)]
pub(super) struct AuthorizedLink { pub(super) step_id: String, pub(super) authorization_id: String }

pub(crate) fn claim_proposal_step(conn: &Connection, investigation_id: &str, dataset_id: &str,
    fingerprint: &str, request_json: &str, title: &str) -> Result<AuthorizedLink> {
    plan::require_unmanaged(conn, investigation_id)?;
    let investigation = summary(conn, investigation_id)?;
    match current_investigation_status(&investigation)? {
        InvestigationStatus::Draft => {
            conn.execute("UPDATE investigations SET status='active' WHERE id=?1", [investigation_id])
                .map_err(|_| crate::storage_error())?;
        }
        InvestigationStatus::Active => {}
        _ => return Err(error("investigation_inactive", "This investigation is not available for analysis.")),
    }
    let position: i64 = conn.query_row("SELECT COALESCE(MAX(position),-1)+1 FROM plan_steps WHERE investigation_id=?1",
        [investigation_id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if position >= MAX_STEPS { return Err(error("step_limit", "This investigation has reached its 200-step limit.")); }
    let timestamp = now();
    let link = AuthorizedLink { step_id: uuid::Uuid::new_v4().to_string(),
        authorization_id: uuid::Uuid::new_v4().to_string() };
    conn.execute("INSERT INTO plan_steps(id,investigation_id,position,title,description,status,run_status,
        authorized_dataset_id,authorized_fingerprint,authorized_request_json,authorization_id,created_at,updated_at)
        VALUES(?1,?2,?3,?4,'Approved analytical proposal','proposed','authorized',?5,?6,?7,?8,?9,?9)",
        params![link.step_id,investigation_id,position,title,dataset_id,fingerprint,request_json,
            link.authorization_id,timestamp]).map_err(|_| crate::storage_error())?;
    record_step_revision(conn, &link.step_id, &timestamp)?;
    touch(conn, investigation_id, &timestamp)?;
    Ok(link)
}

pub(crate) fn claim_planned_proposal_step(conn: &Connection, project_id: &str, conversation_id: &str,
    step_id: &str, revision_id: &str, revision_digest: &str, investigation_id: &str,
    dataset_id: &str, fingerprint: &str, request_json: &str) -> Result<AuthorizedLink> {
    let binding = plan::check_step_binding_for(conn, project_id, conversation_id, investigation_id, step_id)?;
    if binding.investigation_id != investigation_id || binding.revision_id != revision_id ||
        binding.revision_digest != revision_digest {
        return Err(error("plan_changed", "The accepted plan changed. Review a fresh proposal."));
    }
    let status: String = conn.query_row("SELECT status FROM investigations WHERE id=?1", [investigation_id], |r| r.get(0))
        .map_err(|_| crate::storage_error())?;
    if status == "draft" {
        conn.execute("UPDATE investigations SET status='active',updated_at=?1 WHERE id=?2",
            params![now(),investigation_id]).map_err(|_| crate::storage_error())?;
    }
    let link = AuthorizedLink { step_id: step_id.into(), authorization_id: uuid::Uuid::new_v4().to_string() };
    let timestamp = now();
    let changed = conn.execute("UPDATE plan_steps SET run_status='authorized',authorized_dataset_id=?1,
        authorized_fingerprint=?2,authorized_request_json=?3,authorization_id=?4,active_execution_id=NULL,updated_at=?5
        WHERE id=?6 AND investigation_id=?7 AND (run_status IS NULL OR run_status IN ('failed','cancelled','interrupted'))",
        params![dataset_id,fingerprint,request_json,link.authorization_id,timestamp,step_id,investigation_id])
        .map_err(|_| crate::storage_error())?;
    if changed != 1 { return Err(error("plan_step_busy", "This step is no longer available to run.")); }
    touch(conn,investigation_id,&timestamp)?;
    Ok(link)
}

pub(super) fn authorize_step(project: &Path, id: &str, dataset_id: &str, request: AnalyticsRequest) -> Result<Investigation> {
    let dataset = analytics::preflight_typed_request(project, dataset_id, &request)?;
    let request_json = serde_json::to_string(&request).map_err(|_| crate::storage_error())?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = step(&tx, id)?;
    plan::require_unmanaged(&tx, &item.investigation_id)?;
    let investigation = summary(&tx, &item.investigation_id)?;
    if current_investigation_status(&investigation)? != InvestigationStatus::Active {
        return Err(error("investigation_inactive", "Activate this investigation before authorizing analysis."));
    }
    if matches!(item.status.as_str(), "authorized" | "running" | "cancel_requested") {
        return Err(error("step_busy", "This step already has an authorized or active run."));
    }
    let timestamp = now();
    tx.execute("UPDATE plan_steps SET run_status='authorized',authorized_dataset_id=?1,
        authorized_fingerprint=?2,authorized_request_json=?3,authorization_id=?4,active_execution_id=NULL,
        updated_at=?5 WHERE id=?6",
        params![dataset_id,dataset.fingerprint,request_json,uuid::Uuid::new_v4().to_string(),timestamp,id])
        .map_err(|_| crate::storage_error())?;
    touch(&tx, &item.investigation_id, &timestamp)?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, &item.investigation_id)
}

pub(super) fn claim_run(conn: &Connection, link: &AuthorizedLink, dataset_id: &str,
    fingerprint: &str, request_json: &str, execution_id: &str) -> Result<String> {
    let item = step(conn, &link.step_id)?;
    let investigation = summary(conn, &item.investigation_id)?;
    if current_investigation_status(&investigation)? != InvestigationStatus::Active || item.status != "authorized" {
        return Err(error("not_authorized", "This investigation step is not authorized to run."));
    }
    let approved: Option<(String,String,String,String)> = conn.query_row("SELECT authorization_id,authorized_dataset_id,
        authorized_fingerprint,authorized_request_json FROM plan_steps WHERE id=?1", [&link.step_id],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_| crate::storage_error())?;
    if !matches!(approved, Some((ref authorization,ref dataset,ref source,ref request))
        if authorization == &link.authorization_id && dataset == dataset_id && source == fingerprint && request == request_json) {
        return Err(error("not_authorized", "The approved dataset or analytical parameters changed."));
    }
    let timestamp = now();
    conn.execute("UPDATE plan_steps SET run_status='running',active_execution_id=?1,updated_at=?2 WHERE id=?3",
        params![execution_id,timestamp,link.step_id]).map_err(|_| crate::storage_error())?;
    touch(conn, &item.investigation_id, &timestamp)?;
    Ok(item.investigation_id)
}

pub(super) fn settle_run(conn: &Connection, execution_id: &str) -> Result<()> {
    let record: Option<(String,String)> = conn.query_row("SELECT plan_step_id,status FROM executions
        WHERE id=?1 AND plan_step_id IS NOT NULL AND investigation_id IS NOT NULL", [execution_id],
        |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(|_| crate::storage_error())?;
    let Some((step_id,status)) = record else { return Ok(()); };
    if !matches!(status.as_str(), "succeeded" | "failed" | "cancelled" | "interrupted") {
        return Err(error("invalid_execution", "The analytical execution has not finished."));
    }
    let timestamp = now();
    let changed = conn.execute("UPDATE plan_steps SET run_status=?1,updated_at=?2 WHERE id=?3 AND active_execution_id=?4",
        params![status,timestamp,step_id,execution_id]).map_err(|_| crate::storage_error())?;
    if changed != 1 { return Err(error("invalid_execution", "The execution is no longer active for this step.")); }
    let item = step(conn, &step_id)?;
    touch(conn, &item.investigation_id, &timestamp)
}

pub(super) fn run_step(project: &Path, id: &str, execution_id: &str, control: &AnalyticsControl) -> Result<AnalyticsResult> {
    if uuid::Uuid::parse_str(execution_id).ok()
        .filter(|value| value.get_version_num() == 4 && value.to_string() == execution_id).is_none() {
        return Err(error("invalid_execution_id", "Expected a canonical version 4 execution ID."));
    }
    let conn = db(project)?;
    let item = step(&conn, id)?;
    let investigation = summary(&conn, &item.investigation_id)?;
    if current_investigation_status(&investigation)? != InvestigationStatus::Active || item.status != "authorized" {
        return Err(error("not_authorized", "This investigation step is not authorized to run."));
    }
    let (authorization_id,dataset_id,request_json): (String,String,String) = conn.query_row(
        "SELECT authorization_id,authorized_dataset_id,authorized_request_json FROM plan_steps WHERE id=?1", [id],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_| crate::storage_error())?;
    let request: AnalyticsRequest = serde_json::from_str(&request_json).map_err(|_| crate::storage_error())?;
    drop(conn);
    analytics::run_analytics_for_step(project, &dataset_id, request, control, execution_id.to_string(),
        AuthorizedLink { step_id:id.to_string(), authorization_id })
}

pub(super) fn cancel_run(project: &Path, step_id: &str, execution_id: &str, control: &AnalyticsControl) -> Result<()> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = step(&tx, step_id)?;
    if item.active_execution_id.as_deref() != Some(execution_id) ||
        !matches!(item.status.as_str(), "running" | "cancel_requested") {
        return Err(error("execution_missing", "This step has no matching running execution."));
    }
    let linked: Option<i64> = tx.query_row("SELECT 1 FROM executions e JOIN project p ON p.id=e.project_id
        WHERE e.id=?1 AND e.plan_step_id=?2 AND e.investigation_id=?3 AND e.status='running'",
        params![execution_id,step_id,item.investigation_id], |r| r.get(0)).optional().map_err(|_| crate::storage_error())?;
    if linked.is_none() { return Err(error("execution_missing", "This step has no matching running execution.")); }
    analytics::cancel_execution_inner(control, execution_id)?;
    tx.execute("UPDATE plan_steps SET run_status='cancel_requested',updated_at=?1
        WHERE id=?2 AND active_execution_id=?3 AND run_status='running'", params![now(),step_id,execution_id])
        .map_err(|_| crate::storage_error())?;
    tx.commit().map_err(|_| crate::storage_error())?;
    Ok(())
}

pub(super) fn recover(conn: &Connection) -> Result<()> {
    conn.execute_batch("UPDATE plan_steps SET run_status=(SELECT e.status FROM executions e
            WHERE e.id=plan_steps.active_execution_id AND e.plan_step_id=plan_steps.id)
        WHERE run_status IN ('running','cancel_requested') AND EXISTS (
            SELECT 1 FROM executions e WHERE e.id=plan_steps.active_execution_id
            AND e.plan_step_id=plan_steps.id AND e.status IN ('succeeded','failed','cancelled','interrupted'));
        UPDATE plan_steps SET run_status='interrupted'
        WHERE run_status IN ('running','cancel_requested');")
        .map_err(|_| crate::storage_error())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn fixture() -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("dataforge-investigation-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Study", root.to_str().unwrap()).unwrap();
        (root, PathBuf::from(project.project.path))
    }
    fn rows_request() -> AnalyticsRequest {
        serde_json::from_value(serde_json::json!({"kind":"rows","filters":null,"sort":[],
            "group_by":[],"aggregations":[],"limit":10,"offset":0})).unwrap()
    }
    fn source(root: &Path, project: &Path) -> String {
        let csv = root.join("source.csv");
        fs::write(&csv, "period,value\nA,1\nB,2\n").unwrap();
        crate::register_csv_inner(project, csv.to_str().unwrap()).unwrap().id
    }

    #[test]
    fn records_survive_reopen_with_stable_order_and_revisions() {
        let (root, project) = fixture();
        let created = create(&project, "Sales question", "Why did sales change?").unwrap();
        let id = created.summary.id;
        assert_eq!(created.summary.status, "draft");
        assert_eq!(created.objective_revisions[0].version, 1);
        let first = add_step(&project, &id, "Inspect", "Check source shape").unwrap().plan_steps[0].id.clone();
        let second = add_step(&project, &id, "Compare", "Compare periods").unwrap().plan_steps[1].id.clone();
        let revised = revise_objective(&project, &id, "Which period changed most?").unwrap();
        assert_eq!(revised.objective_revisions.len(), 2);
        assert_eq!(revised.objective_revisions[0].objective, "Why did sales change?");
        update_step(&project, &first, "Inspect sources", "Check missing values").unwrap();
        move_step(&project, &second, "up").unwrap();
        let recorded = record_intervention(&project, &id, InterventionKind::Direction, "Focus on the latest year").unwrap();
        assert_eq!(recorded.interventions.len(), 1);
        let original_created_at = recorded.summary.created_at.clone();
        drop(recorded);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let reopened = get(&project, &id).unwrap();
        assert_eq!(reopened.summary.created_at, original_created_at);
        assert_eq!(reopened.summary.objective, "Which period changed most?");
        assert_eq!(reopened.plan_steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec![second.as_str(), first.as_str()]);
        assert_eq!(reopened.plan_steps[1].title, "Inspect sources");
        assert_eq!(reopened.plan_step_revisions.iter().filter(|r| r.step_id == first).count(), 3);
        assert_eq!(reopened.plan_step_revisions.iter().find(|r| r.step_id == first && r.version == 1).unwrap().title, "Inspect");
        assert_eq!(list(&project).unwrap()[0].id, id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_invalid_inputs_transitions_and_foreign_ids() {
        let (root, project) = fixture();
        assert_eq!(create(&project, " ", "question").unwrap_err().code, "invalid_title");
        assert_eq!(create(&project, "bad\ntitle", "question").unwrap_err().code, "invalid_title");
        assert_eq!(create(&project, "Study", " ").unwrap_err().code, "invalid_objective");
        let id = create(&project, "Study", "Find the pattern").unwrap().summary.id;
        let step_id = add_step(&project, &id, "Inspect", "Check data").unwrap().plan_steps[0].id.clone();
        assert_eq!(transition(&project, &id, InvestigationStatus::Completed).unwrap_err().code, "invalid_transition");
        transition(&project, &id, InvestigationStatus::Active).unwrap();
        transition(&project, &id, InvestigationStatus::AwaitingReview).unwrap();
        transition(&project, &id, InvestigationStatus::Active).unwrap();
        assert_eq!(transition(&project, &id, InvestigationStatus::Completed).unwrap_err().code, "unfinished_plan");
        assert_eq!(transition_step(&project, &step_id, StepStatus::AwaitingReview).unwrap().plan_steps[0].status, "awaiting_review");
        assert_eq!(transition_step(&project, &step_id, StepStatus::Running).unwrap_err().code, "invalid_transition");
        assert_eq!(transition_step(&project, &step_id, StepStatus::Cancelled).unwrap().plan_steps[0].status, "cancelled");
        assert_eq!(transition_step(&project, &step_id, StepStatus::Proposed).unwrap_err().code, "invalid_transition");
        assert_eq!(move_step(&project, &step_id, "sideways").unwrap_err().code, "invalid_direction");
        assert_eq!(record_intervention(&project, &id, InterventionKind::Note, " ").unwrap_err().code, "invalid_intervention");
        transition(&project, &id, InvestigationStatus::Completed).unwrap();
        assert_eq!(revise_objective(&project, &id, "New question").unwrap_err().code, "investigation_closed");
        assert_eq!(transition(&project, &id, InvestigationStatus::Active).unwrap_err().code, "invalid_transition");
        let other = root.join("Other");
        fs::create_dir(&other).unwrap();
        let other_project = PathBuf::from(crate::create_project_inner("OtherStudy", other.to_str().unwrap()).unwrap().project.path);
        assert_eq!(get(&other_project, &id).unwrap_err().code, "investigation_missing");
        assert_eq!(update_step(&other_project, &step_id, "A", "B").unwrap_err().code, "step_missing");
        assert_eq!(add_step(&other_project, &id, "A", "B").unwrap_err().code, "investigation_missing");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_from_seven_preserves_project_and_old_records() {
        let (root, project) = fixture();
        let conn = db(&project).unwrap();
        plan::remove_owner_guards_for_legacy_fixture(&conn);
        conn.execute_batch("DROP TABLE finding_citations; DROP TABLE investigation_findings; DROP TABLE evidence_notebooks;
            DROP TABLE investigation_evidence; DROP TABLE investigation_interventions; DROP TABLE plan_step_revisions; DROP TABLE plan_steps;
            DROP TABLE investigation_objectives; DROP TABLE investigations;
            DROP INDEX executions_plan_step; ALTER TABLE executions DROP COLUMN plan_step_id;
            ALTER TABLE executions DROP COLUMN investigation_id; PRAGMA user_version = 7;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let conn = db(&project).unwrap();
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert!(conn.prepare("SELECT id FROM executions").is_ok());
        drop(conn);
        assert!(create(&project, "After migration", "Can the record be saved?").is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_from_eight_preserves_investigations() {
        let (root, project) = fixture();
        let id = create(&project, "Old plan", "What happened?").unwrap().summary.id;
        add_step(&project,&id,"Inspect","Check values").unwrap();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE finding_citations; DROP TABLE investigation_findings; DROP TABLE evidence_notebooks;
            DROP TABLE investigation_evidence; DROP INDEX executions_plan_step;
            ALTER TABLE executions DROP COLUMN plan_step_id; ALTER TABLE executions DROP COLUMN investigation_id;
            ALTER TABLE plan_steps DROP COLUMN active_execution_id;
            ALTER TABLE plan_steps DROP COLUMN authorization_id;
            ALTER TABLE plan_steps DROP COLUMN authorized_request_json;
            ALTER TABLE plan_steps DROP COLUMN authorized_fingerprint;
            ALTER TABLE plan_steps DROP COLUMN authorized_dataset_id;
            ALTER TABLE plan_steps DROP COLUMN run_status;
            PRAGMA user_version = 8;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let reopened = get(&project,&id).unwrap();
        assert_eq!(reopened.summary.objective,"What happened?");
        assert_eq!(reopened.plan_steps[0].status,"proposed");
        assert_eq!(db(&project).unwrap().pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(), crate::SCHEMA_VERSION);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn changed_source_blocks_an_approved_step_before_recording_execution() {
        let (root, project) = fixture();
        let dataset_id = source(&root,&project);
        let id = create(&project,"Source check","Is the source unchanged?").unwrap().summary.id;
        transition(&project,&id,InvestigationStatus::Active).unwrap();
        let step_id = add_step(&project,&id,"Read","Inspect rows").unwrap().plan_steps[0].id.clone();
        authorize_step(&project,&step_id,&dataset_id,rows_request()).unwrap();
        fs::write(root.join("source.csv"),"period,value\nA,99\nB,100\n").unwrap();
        let result = run_step(&project,&step_id,&uuid::Uuid::new_v4().to_string(),&AnalyticsControl::default());
        assert_eq!(result.unwrap_err().code,"file_changed");
        assert_eq!(get(&project,&id).unwrap().execution_count,0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn authorized_typed_run_links_one_execution_and_survives_reopen() {
        let (root, project) = fixture();
        let dataset_id = source(&root, &project);
        let id = create(&project, "Compare periods", "Which period is larger?").unwrap().summary.id;
        let step_id = add_step(&project, &id, "Compare", "Read the two periods").unwrap().plan_steps[0].id.clone();
        let control = AnalyticsControl::default();
        let execution_id = uuid::Uuid::new_v4().to_string();
        assert_eq!(run_step(&project, &step_id, &execution_id, &control).unwrap_err().code, "not_authorized");
        assert_eq!(authorize_step(&project, &step_id, &dataset_id, rows_request()).unwrap_err().code, "investigation_inactive");
        transition(&project, &id, InvestigationStatus::Active).unwrap();
        let approved = authorize_step(&project, &step_id, &dataset_id, rows_request()).unwrap();
        assert_eq!(approved.plan_steps[0].status, "authorized");
        assert!(approved.plan_steps[0].authorized_request.is_some());
        let original = fs::read(root.join("source.csv")).unwrap();
        let result = run_step(&project, &step_id, &execution_id, &control).unwrap();
        assert_eq!(serde_json::to_value(result).unwrap()["rows"].as_array().unwrap().len(),2);
        assert_eq!(fs::read(root.join("source.csv")).unwrap(),original);
        let finished = get(&project, &id).unwrap();
        assert_eq!(finished.plan_steps[0].status, "succeeded");
        assert_eq!(finished.execution_count, 1);
        assert_eq!(finished.executions[0].id, execution_id);
        assert_eq!(finished.executions[0].plan_step_id, step_id);
        assert_eq!(finished.executions[0].status, "succeeded");
        assert_eq!(finished.executions[0].source_fingerprint.len(), 64);
        assert!(finished.executions[0].representation_id.is_some());
        assert_eq!(run_step(&project, &step_id, &execution_id, &control).unwrap_err().code, "not_authorized");
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(get(&project, &id).unwrap().executions[0].id, execution_id);
        transition(&project, &id, InvestigationStatus::Completed).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unapproved_parameters_and_retries_after_recorded_failure() {
        let (root, project) = fixture();
        let dataset_id = source(&root, &project);
        let id = create(&project, "Check values", "Are values valid?").unwrap().summary.id;
        transition(&project, &id, InvestigationStatus::Active).unwrap();
        let step_id = add_step(&project, &id, "Check", "Inspect values").unwrap().plan_steps[0].id.clone();
        let control = AnalyticsControl::default();
        let invalid: AnalyticsRequest = serde_json::from_value(serde_json::json!({"kind":"sql","limit":10,"offset":0})).unwrap();
        assert_eq!(authorize_step(&project, &step_id, &dataset_id, invalid).unwrap_err().code, "unsupported_operation");
        assert_eq!(authorize_step(&project, &step_id, "foreign", rows_request()).unwrap_err().code, "dataset_missing");
        let bad_column: AnalyticsRequest = serde_json::from_value(serde_json::json!({"kind":"rows","filters":
            {"op":"eq","column":"missing","value":"1"},"limit":10,"offset":0})).unwrap();
        authorize_step(&project, &step_id, &dataset_id, bad_column).unwrap();
        let grant: String = db(&project).unwrap().query_row("SELECT authorization_id FROM plan_steps WHERE id=?1",
            [&step_id], |r| r.get(0)).unwrap();
        let forged = analytics::run_analytics_for_step(&project,&dataset_id,rows_request(),&control,
            uuid::Uuid::new_v4().to_string(),AuthorizedLink {step_id:step_id.clone(),authorization_id:grant});
        assert_eq!(forged.unwrap_err().code,"not_authorized");
        assert_eq!(get(&project,&id).unwrap().execution_count,0);
        let first = uuid::Uuid::new_v4().to_string();
        assert_eq!(run_step(&project, &step_id, &first, &control).unwrap_err().code, "unknown_column");
        let failed = get(&project, &id).unwrap();
        assert_eq!(failed.plan_steps[0].status, "failed");
        assert_eq!(failed.executions[0].status, "failed");
        authorize_step(&project, &step_id, &dataset_id, rows_request()).unwrap();
        assert_eq!(run_step(&project, &step_id, &first, &control).unwrap_err().code, "execution_exists");
        assert_eq!(get(&project, &id).unwrap().plan_steps[0].status, "authorized");
        let second = uuid::Uuid::new_v4().to_string();
        run_step(&project, &step_id, &second, &control).unwrap();
        let retried = get(&project, &id).unwrap();
        assert_eq!(retried.plan_steps[0].status, "succeeded");
        assert_eq!(retried.execution_count, 2);
        assert_eq!(retried.executions.iter().filter(|e| e.id == first).count(), 1);
        assert_eq!(retried.executions.iter().filter(|e| e.id == second).count(), 1);
        let edited = update_step(&project,&step_id,"Check again","Inspect changed values").unwrap();
        assert_eq!(edited.plan_steps[0].status,"proposed");
        assert_eq!(edited.execution_count,2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn objective_revision_revokes_approval_until_reviewed_again() {
        let (root, project) = fixture();
        let dataset_id = source(&root,&project);
        let id = create(&project,"Review","First question").unwrap().summary.id;
        transition(&project,&id,InvestigationStatus::Active).unwrap();
        let step_id = add_step(&project,&id,"Inspect","Read rows").unwrap().plan_steps[0].id.clone();
        authorize_step(&project,&step_id,&dataset_id,rows_request()).unwrap();
        assert_eq!(transition(&project,&id,InvestigationStatus::AwaitingReview).unwrap().plan_steps[0].status,"proposed");
        transition(&project,&id,InvestigationStatus::Active).unwrap();
        authorize_step(&project,&step_id,&dataset_id,rows_request()).unwrap();
        let revised = revise_objective(&project,&id,"Second question").unwrap();
        assert_eq!(revised.summary.status,"awaiting_review");
        assert_eq!(revised.plan_steps[0].status,"proposed");
        assert_eq!(run_step(&project,&step_id,&uuid::Uuid::new_v4().to_string(),&AnalyticsControl::default())
            .unwrap_err().code,"not_authorized");
        transition(&project,&id,InvestigationStatus::Active).unwrap();
        assert_eq!(authorize_step(&project,&step_id,&dataset_id,rows_request()).unwrap().plan_steps[0].status,"authorized");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reopening_reconciles_an_unfinished_linked_execution() {
        let (root, project) = fixture();
        let dataset_id = source(&root, &project);
        let id = create(&project, "Recover", "Can work resume?").unwrap().summary.id;
        transition(&project, &id, InvestigationStatus::Active).unwrap();
        let step_id = add_step(&project, &id, "Inspect", "Read data").unwrap().plan_steps[0].id.clone();
        authorize_step(&project, &step_id, &dataset_id, rows_request()).unwrap();
        let run_id = uuid::Uuid::new_v4().to_string();
        let conn = db(&project).unwrap();
        let grant: String = conn.query_row("SELECT authorization_id FROM plan_steps WHERE id=?1", [&step_id], |r| r.get(0)).unwrap();
        let request = serde_json::to_string(&rows_request()).unwrap();
        let fingerprint: String = conn.query_row("SELECT fingerprint FROM datasets WHERE id=?1", [&dataset_id], |r| r.get(0)).unwrap();
        claim_run(&conn, &AuthorizedLink {step_id:step_id.clone(),authorization_id:grant}, &dataset_id,
            &fingerprint,&request,&run_id).unwrap();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,
            started_at,status,schema_version,investigation_id,plan_step_id)
            VALUES(?1,(SELECT id FROM project),?2,?3,'rows',?4,?5,'running',1,?6,?7)",
            params![run_id,dataset_id,fingerprint,request,now(),id,step_id]).unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let recovered = get(&project, &id).unwrap();
        assert_eq!(recovered.plan_steps[0].status, "interrupted");
        assert_eq!(recovered.executions[0].status, "interrupted");
        assert_eq!(recovered.execution_count, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancellation_waits_for_the_execution_outcome_and_allows_retry() {
        use std::sync::{Arc, Barrier};
        let (root, project) = fixture();
        let dataset_id = source(&root, &project);
        let id = create(&project, "Cancel", "Can I interrupt the step?").unwrap().summary.id;
        transition(&project, &id, InvestigationStatus::Active).unwrap();
        let step_id = add_step(&project, &id, "Inspect", "Read rows").unwrap().plan_steps[0].id.clone();
        authorize_step(&project, &step_id, &dataset_id, rows_request()).unwrap();
        let control = AnalyticsControl::default();
        let ready = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        control.pause_after_record(ready.clone(), release.clone());
        let execution_id = uuid::Uuid::new_v4().to_string();
        let (run_project,run_step_id,run_id,run_control) = (project.clone(),step_id.clone(),execution_id.clone(),control.clone());
        let thread = std::thread::spawn(move || run_step(&run_project,&run_step_id,&run_id,&run_control));
        ready.wait();
        assert_eq!(get(&project, &id).unwrap().plan_steps[0].status, "running");
        cancel_run(&project, &step_id, &execution_id, &control).unwrap();
        assert_eq!(get(&project, &id).unwrap().plan_steps[0].status, "cancel_requested");
        release.wait();
        assert_eq!(thread.join().unwrap().unwrap_err().code, "cancelled");
        let cancelled = get(&project, &id).unwrap();
        assert_eq!(cancelled.plan_steps[0].status, "cancelled");
        assert_eq!(cancelled.executions[0].status, "cancelled");
        assert_eq!(cancelled.execution_count, 1);
        let retry = authorize_step(&project, &step_id, &dataset_id, rows_request()).unwrap();
        assert_eq!(retry.plan_steps[0].status, "authorized");
        fs::remove_dir_all(root).unwrap();
    }
}
