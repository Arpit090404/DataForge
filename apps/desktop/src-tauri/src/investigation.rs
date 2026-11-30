use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::{db, error, now, Result};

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
pub(super) enum StepStatus { Proposed, AwaitingReview, Cancelled }

impl StepStatus {
    fn as_str(self) -> &'static str {
        match self { Self::Proposed => "proposed", Self::AwaitingReview => "awaiting_review", Self::Cancelled => "cancelled" }
    }
    fn can_move_to(self, next: Self) -> bool {
        matches!((self, next), (Self::Proposed, Self::AwaitingReview | Self::Cancelled) |
            (Self::AwaitingReview, Self::Proposed | Self::Cancelled))
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum InterventionKind { Note, Direction }
impl InterventionKind { fn as_str(self) -> &'static str { match self { Self::Note => "note", Self::Direction => "direction" } } }

#[derive(Debug, Serialize)]
pub(super) struct InvestigationSummary {
    id: String, project_id: String, title: String, objective: String, status: String,
    created_at: String, updated_at: String,
}
#[derive(Debug, Serialize)]
pub(super) struct ObjectiveRevision { id: String, investigation_id: String, version: i64, objective: String, created_at: String }
#[derive(Debug, Serialize)]
pub(super) struct PlanStep {
    id: String, investigation_id: String, position: i64, title: String, description: String,
    status: String, created_at: String, updated_at: String,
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
pub(super) struct Investigation {
    #[serde(flatten)] summary: InvestigationSummary,
    objective_revisions: Vec<ObjectiveRevision>, plan_steps: Vec<PlanStep>,
    plan_step_revisions: Vec<PlanStepRevision>, interventions: Vec<Intervention>,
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
fn summary(conn: &Connection, id: &str) -> Result<InvestigationSummary> {
    conn.query_row("SELECT i.id,i.project_id,i.title,i.objective,i.status,i.created_at,i.updated_at
        FROM investigations i JOIN project p ON p.id=i.project_id WHERE i.id=?1", [id], |row| Ok(InvestigationSummary {
            id: row.get(0)?, project_id: row.get(1)?, title: row.get(2)?, objective: row.get(3)?,
            status: row.get(4)?, created_at: row.get(5)?, updated_at: row.get(6)?,
        })).optional().map_err(|_| crate::storage_error())?
        .ok_or_else(|| error("investigation_missing", "This investigation is not in the active project."))
}
fn step(conn: &Connection, id: &str) -> Result<PlanStep> {
    conn.query_row("SELECT s.id,s.investigation_id,s.position,s.title,s.description,s.status,s.created_at,s.updated_at
        FROM plan_steps s JOIN investigations i ON i.id=s.investigation_id JOIN project p ON p.id=i.project_id
        WHERE s.id=?1", [id], |row| Ok(PlanStep {
            id: row.get(0)?, investigation_id: row.get(1)?, position: row.get(2)?, title: row.get(3)?,
            description: row.get(4)?, status: row.get(5)?, created_at: row.get(6)?, updated_at: row.get(7)?,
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
        "cancelled" => Ok(StepStatus::Cancelled), _ => Err(crate::storage_error()),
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
    let title = text(title, 120, "invalid_title")?;
    let objective = text(objective, 4000, "invalid_objective")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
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
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, &id)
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
    let mut steps = tx.prepare("SELECT id,investigation_id,position,title,description,status,created_at,updated_at
        FROM plan_steps WHERE investigation_id=?1 ORDER BY position").map_err(|_| crate::storage_error())?;
    let plan_steps = steps.query_map([id], |r| Ok(PlanStep {
        id:r.get(0)?, investigation_id:r.get(1)?, position:r.get(2)?, title:r.get(3)?, description:r.get(4)?,
        status:r.get(5)?, created_at:r.get(6)?, updated_at:r.get(7)?,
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
    Ok(Investigation { summary:item, objective_revisions, plan_steps, plan_step_revisions, interventions })
}
pub(super) fn revise_objective(project: &Path, id: &str, objective: &str) -> Result<Investigation> {
    let objective = text(objective, 4000, "invalid_objective")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = summary(&tx, id)?;
    editable(&item)?;
    if item.objective == objective { return Err(error("unchanged_objective", "The objective is unchanged.")); }
    let version: i64 = tx.query_row("SELECT COALESCE(MAX(version),0)+1 FROM investigation_objectives WHERE investigation_id=?1",
        [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
    if version > MAX_OBJECTIVE_REVISIONS { return Err(error("revision_limit", "This investigation has reached its objective revision limit.")); }
    let timestamp = now();
    tx.execute("INSERT INTO investigation_objectives(id,investigation_id,version,objective,created_at)
        VALUES(?1,?2,?3,?4,?5)", params![uuid::Uuid::new_v4().to_string(),id,version,objective,timestamp])
        .map_err(|_| crate::storage_error())?;
    tx.execute("UPDATE investigations SET objective=?1,updated_at=?2 WHERE id=?3", params![objective,timestamp,id])
        .map_err(|_| crate::storage_error())?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, id)
}
pub(super) fn transition(project: &Path, id: &str, next: InvestigationStatus) -> Result<Investigation> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
    let item = summary(&tx, id)?;
    if !current_investigation_status(&item)?.can_move_to(next) {
        return Err(error("invalid_transition", "This investigation status change is not allowed."));
    }
    if next == InvestigationStatus::Completed {
        let pending: i64 = tx.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1 AND status!='cancelled'",
            [id], |r| r.get(0)).map_err(|_| crate::storage_error())?;
        if pending > 0 { return Err(error("unfinished_plan", "Cancel or complete the remaining plan steps first.")); }
    }
    tx.execute("UPDATE investigations SET status=?1,updated_at=?2 WHERE id=?3", params![next.as_str(),now(),id])
        .map_err(|_| crate::storage_error())?;
    tx.commit().map_err(|_| crate::storage_error())?;
    get(project, id)
}
pub(super) fn add_step(project: &Path, investigation_id: &str, title: &str, description: &str) -> Result<Investigation> {
    let title = text(title, 120, "invalid_title")?;
    let description = text(description, 4000, "invalid_description")?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| crate::storage_error())?;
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
    editable(&summary(&tx, &item.investigation_id)?)?;
    if item.status == "cancelled" { return Err(error("step_closed", "Cancelled steps cannot be edited.")); }
    if item.title == title && item.description == description { return Err(error("unchanged_step", "The plan step is unchanged.")); }
    let timestamp = now();
    tx.execute("UPDATE plan_steps SET title=?1,description=?2,updated_at=?3 WHERE id=?4",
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
    editable(&summary(&tx, &item.investigation_id)?)?;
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
    tx.execute("UPDATE plan_steps SET status=?1,updated_at=?2 WHERE id=?3", params![next.as_str(),timestamp,id])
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
        assert!(serde_json::from_str::<StepStatus>("\"running\"").is_err());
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
        conn.execute_batch("DROP TABLE investigation_interventions; DROP TABLE plan_step_revisions; DROP TABLE plan_steps;
            DROP TABLE investigation_objectives; DROP TABLE investigations; PRAGMA user_version = 7;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let conn = db(&project).unwrap();
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, 8);
        assert!(conn.prepare("SELECT id FROM executions").is_ok());
        drop(conn);
        assert!(create(&project, "After migration", "Can the record be saved?").is_ok());
        fs::remove_dir_all(root).unwrap();
    }
}
