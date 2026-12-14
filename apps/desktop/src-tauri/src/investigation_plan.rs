use std::{collections::{HashMap, HashSet}, path::Path};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{db, error, now, storage_error, Result};

use super::{insert, record_step_revision, text, touch, InvestigationStatus};

const MAX_PLAN_STEPS: usize = 12;
const MAX_PLAN_REVISIONS: i64 = 16;
const MAX_MODEL_REQUESTS: i64 = 8;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftStep {
    key: String,
    step_id: Option<String>,
    title: String,
    #[serde(rename = "intended_outcome")]
    description: String,
    depends_on: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftInput {
    schema_version: u32,
    expected_plan_digest: Option<String>,
    reason: String,
    steps: Vec<DraftStep>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AcceptedStep {
    step_id: String,
    title: String,
    #[serde(rename = "intended_outcome")]
    description: String,
    depends_on_step_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    schema_version: u32,
    investigation_id: String,
    objective_revision_id: String,
    steps: Vec<AcceptedStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DraftStatus { Proposed, Accepted, Rejected, Cancelled, Superseded }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RevisionStatus { Accepted, Superseded }

fn draft_status(value: &str) -> rusqlite::Result<DraftStatus> {
    serde_json::from_str(&format!("\"{value}\"")).map_err(|_| rusqlite::Error::InvalidQuery)
}

#[derive(Debug, Serialize)]
pub(super) struct PlanDraft {
    id: String,
    source: String,
    origin_turn_id: Option<String>,
    status: DraftStatus,
    objective_revision_id: String,
    input: DraftInput,
    created_at: String,
    decided_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct PlanRevision {
    id: String,
    version: i64,
    digest: String,
    objective_revision_id: String,
    status: RevisionStatus,
    steps: Vec<AcceptedStep>,
    created_at: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct PlanState {
    schema_version: u32,
    pub(crate) conversation_id: String,
    investigation_id: String,
    investigation_status: InvestigationStatus,
    objective: String,
    objective_revision_id: String,
    objective_stale: bool,
    model_requests_used: i64,
    model_requests_limit: i64,
    steps_used: i64,
    steps_limit: usize,
    revisions_limit: i64,
    drafts: Vec<PlanDraft>,
    revisions: Vec<PlanRevision>,
    recommendations: Vec<Recommendation>,
    syntheses: Vec<Synthesis>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PlanHeader {
    schema_version: u32,
    investigation_id: String,
    title: String,
    objective: String,
    status: InvestigationStatus,
    active: bool,
    created_at: String,
    ended_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RequestBinding {
    pub investigation_id: String,
    pub objective: String,
    pub objective_revision_id: String,
    pub plan_revision_id: Option<String>,
    pub plan_digest: Option<String>,
    pub accepted_steps_json: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ProgressBinding {
    pub investigation_id: String,
    pub objective: String,
    pub objective_revision_id: String,
    pub revision_id: String,
    pub revision_digest: String,
    pub steps_json: String,
    pub completed: Vec<(String, String, String, Option<String>)>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RecommendationKind { Continue, Revise, Conclude }

#[derive(Debug, Serialize)]
pub(crate) struct Recommendation {
    id: String,
    turn_id: String,
    revision_id: String,
    kind: RecommendationKind,
    rationale: String,
    evidence_ids: Vec<String>,
    target_step_id: Option<String>,
    proposal_id: Option<String>,
    draft_id: Option<String>,
    status: String,
    created_at: String,
}

#[derive(Debug, Serialize)]
struct Synthesis {
    id: String,
    turn_id: String,
    revision_id: String,
    status: String,
    complete: bool,
    sufficient: bool,
    evidence_ids: Vec<String>,
    created_at: String,
}

pub(crate) fn migrate_v29_to_v30(conn: &Connection) -> Result<()> {
    // SQLite cannot widen an existing CHECK. Keep the original values until the
    // replacement column has validated every claimed request in this transaction.
    conn.execute_batch("ALTER TABLE investigation_plan_requests RENAME COLUMN purpose TO old_purpose;")
        .map_err(|_| storage_error())?;
    create_request_binding_columns(conn)?;
    conn.execute_batch("UPDATE investigation_plan_requests SET purpose=old_purpose;
        ALTER TABLE investigation_plan_requests DROP COLUMN old_purpose;")
        .map_err(|_| storage_error())
}

pub(crate) fn create_syntheses(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS investigation_syntheses (
        id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
        conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        turn_id TEXT NOT NULL UNIQUE REFERENCES conversation_turns(id),
        revision_id TEXT NOT NULL REFERENCES investigation_plan_revisions(id),
        binding_json TEXT NOT NULL, content_json TEXT NOT NULL, evidence_ids_json TEXT NOT NULL,
        complete INTEGER NOT NULL CHECK(complete IN (0,1)),
        sufficient INTEGER NOT NULL CHECK(sufficient IN (0,1)),
        created_at TEXT NOT NULL, accepted_at TEXT);
        CREATE INDEX IF NOT EXISTS investigation_syntheses_owner
            ON investigation_syntheses(investigation_id,conversation_id,created_at);")
        .map_err(|_| storage_error())
}

pub(crate) fn save_synthesis(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, expected: &ProgressBinding, content: &serde_json::Value,
    evidence_ids: &[String], sufficient: bool) -> Result<()> {
    require_bound_request(conn,project_id,conversation_id,turn_id,&expected.investigation_id,
        "synthesis",Some(&expected.revision_id),Some(&expected.revision_digest))?;
    if check_progress_binding_for(conn,project_id,conversation_id,&expected.investigation_id)? != *expected {
        return Err(error("plan_changed", "The accepted plan or completed evidence changed. Review a fresh disclosure."));
    }
    if (sufficient || !evidence_ids.is_empty()) &&
        !crate::conversation::context::current_result_citations(conn,project_id,conversation_id,turn_id,evidence_ids)? {
        return Err(error("synthesis_evidence", "A cited result changed or is unavailable."));
    }
    let steps: Vec<AcceptedStep> = serde_json::from_str(&expected.steps_json).map_err(|_| storage_error())?;
    let complete = expected.completed.len() == steps.len();
    conn.execute("INSERT INTO investigation_syntheses(id,investigation_id,conversation_id,turn_id,
        revision_id,binding_json,content_json,evidence_ids_json,complete,sufficient,created_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![Uuid::new_v4().to_string(),expected.investigation_id,conversation_id,turn_id,
            expected.revision_id,serde_json::to_string(expected).map_err(|_| storage_error())?,
            content.to_string(),serde_json::to_string(evidence_ids).map_err(|_| storage_error())?,
            complete,sufficient,now()]).map_err(|_| storage_error())?;
    Ok(())
}

fn list_syntheses(conn: &Connection, conversation_id: &str, investigation_id: &str) -> Result<Vec<Synthesis>> {
    let mut stmt = conn.prepare("SELECT id,turn_id,revision_id,
        CASE WHEN accepted_at IS NOT NULL THEN 'accepted'
             WHEN EXISTS(SELECT 1 FROM investigation_syntheses WHERE conversation_id=?1
                 AND investigation_id=?2 AND accepted_at IS NOT NULL) THEN 'superseded'
             ELSE 'draft' END,
        complete,sufficient,evidence_ids_json,created_at FROM investigation_syntheses
        WHERE conversation_id=?1 AND investigation_id=?2 ORDER BY created_at,id").map_err(|_| storage_error())?;
    let rows = stmt.query_map(params![conversation_id,investigation_id], |r| {
        let evidence: String = r.get(6)?;
        Ok(Synthesis { id:r.get(0)?,turn_id:r.get(1)?,revision_id:r.get(2)?,status:r.get(3)?,
            complete:r.get(4)?,sufficient:r.get(5)?,
            evidence_ids:serde_json::from_str(&evidence).map_err(|_| rusqlite::Error::InvalidQuery)?,
            created_at:r.get(7)? })
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    Ok(rows)
}

pub(crate) fn complete_synthesis_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str, synthesis_id: &str) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    require_active_owner(&tx,project_id,conversation_id,investigation_id)?;
    ensure_editable(&tx,investigation_id)?;
    let (turn,revision,snapshot,evidence,complete,sufficient): (String,String,String,String,bool,bool) =
        tx.query_row("SELECT s.turn_id,s.revision_id,s.binding_json,s.evidence_ids_json,s.complete,s.sufficient
            FROM investigation_syntheses s JOIN conversation_turns t ON t.id=s.turn_id AND t.conversation_id=s.conversation_id
            WHERE s.id=?1 AND s.conversation_id=?2 AND s.investigation_id=?3 AND s.accepted_at IS NULL AND t.status='completed'",
            params![synthesis_id,conversation_id,investigation_id],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))
            .optional().map_err(|_| storage_error())?
            .ok_or_else(|| error("synthesis_missing","This synthesis is unavailable for the selected investigation."))?;
    if !complete || !sufficient {
        return Err(error("synthesis_incomplete","Complete the remaining steps and review a synthesis with sufficient evidence."));
    }
    let expected: ProgressBinding = serde_json::from_str(&snapshot).map_err(|_| storage_error())?;
    require_bound_request(&tx,project_id,conversation_id,&turn,investigation_id,"synthesis",
        Some(&revision),Some(&expected.revision_digest))?;
    let current = check_progress_binding_for(&tx,project_id,conversation_id,investigation_id)?;
    let steps: Vec<AcceptedStep> = serde_json::from_str(&current.steps_json).map_err(|_| storage_error())?;
    if current != expected || current.completed.len() != steps.len() {
        return Err(error("plan_changed","The accepted plan or completed evidence changed. Request a new synthesis."));
    }
    let ids: Vec<String> = serde_json::from_str(&evidence).map_err(|_| storage_error())?;
    if !crate::conversation::context::current_result_citations(&tx,project_id,conversation_id,&turn,&ids)? {
        return Err(error("synthesis_evidence","A cited result changed or is unavailable. Request a new synthesis."));
    }
    let timestamp = now();
    tx.execute("UPDATE investigation_syntheses SET accepted_at=?1 WHERE id=?2",
        params![timestamp,synthesis_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigation_plan_drafts SET status='cancelled',decided_at=?1
        WHERE investigation_id=?2 AND status='proposed'",params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigation_recommendations SET status='invalidated',decided_at=?1
        WHERE investigation_id=?2 AND status='pending'",params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE conversation_proposals SET status='invalidated'
        WHERE investigation_id=?1 AND plan_revision_id IS NOT NULL AND status IN ('pending','approved')
        AND run_status IS NULL",[investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigations SET status='completed',updated_at=?1 WHERE id=?2",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigation_plans SET active=0,ended_at=?1 WHERE investigation_id=?2",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    get_for(project,project_id,conversation_id,investigation_id)
}

pub(crate) fn create_recommendations(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS investigation_recommendations (
        id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigations(id),
        conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        turn_id TEXT NOT NULL UNIQUE REFERENCES conversation_turns(id),
        revision_id TEXT NOT NULL REFERENCES investigation_plan_revisions(id),
        revision_digest TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('continue','revise','conclude')),
        rationale TEXT NOT NULL, evidence_ids_json TEXT NOT NULL,
        target_step_id TEXT REFERENCES plan_steps(id), proposal_id TEXT REFERENCES conversation_proposals(id),
        draft_id TEXT REFERENCES investigation_plan_drafts(id),
        status TEXT NOT NULL CHECK(status IN ('pending','accepted','rejected','invalidated')),
        created_at TEXT NOT NULL, decided_at TEXT);
        CREATE INDEX IF NOT EXISTS investigation_recommendations_conversation ON investigation_recommendations(conversation_id,created_at,id);
        CREATE TRIGGER IF NOT EXISTS investigation_recommendations_owner_insert BEFORE INSERT ON investigation_recommendations
        WHEN NOT EXISTS(SELECT 1 FROM investigation_plans p WHERE p.investigation_id=NEW.investigation_id AND p.conversation_id=NEW.conversation_id)
        BEGIN SELECT RAISE(ABORT, 'planned recommendation owner mismatch'); END;")
        .map_err(|_| storage_error())
}

pub(crate) fn progress_binding(conn: &Connection, project_id: &str, conversation_id: &str) -> Result<ProgressBinding> {
    let investigation_id = owner(conn,project_id,conversation_id)?;
    progress_binding_for(conn,project_id,conversation_id,&investigation_id)
}

pub(crate) fn progress_binding_for(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<ProgressBinding> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    ensure_editable(conn,&investigation_id)?;
    let used: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1",
        [&investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if used >= MAX_MODEL_REQUESTS { return Err(error("plan_request_limit", "This investigation reached its eight-request model limit.")); }
    check_progress_binding_for(conn,project_id,conversation_id,investigation_id)
}

pub(crate) fn check_progress_binding_for(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<ProgressBinding> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    let status: String = conn.query_row("SELECT status FROM investigations WHERE id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if !matches!(status.as_str(), "draft" | "active" | "awaiting_review") {
        return Err(error("investigation_inactive", "This investigation cannot request progression."));
    }
    let (objective,objective_revision_id) = objective(conn,&investigation_id)?;
    let (revision_id,_,revision_digest,snapshot) = current_for_investigation(conn,investigation_id)?
        .ok_or_else(|| error("plan_missing", "Accept a plan before evaluating progress."))?;
    if snapshot.objective_revision_id != objective_revision_id {
        return Err(error("objective_changed", "Accept a plan for the current objective first."));
    }
    let mut completed = Vec::new();
    for step in &snapshot.steps {
        let result: Option<(String,String,Option<String>)> = conn.query_row("SELECT p.execution_id,p.evidence_id,e.result_id
            FROM conversation_proposals p JOIN investigation_evidence e ON e.id=p.evidence_id AND e.investigation_id=?1
            JOIN plan_steps s ON s.id=p.planned_step_id AND s.investigation_id=?1
            WHERE p.conversation_id=?2 AND p.planned_step_id=?3 AND p.run_status='succeeded' AND s.run_status='succeeded'
            ORDER BY p.created_at DESC LIMIT 1", params![investigation_id,conversation_id,step.step_id],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_| storage_error())?;
        if let Some((execution,evidence,result_id)) = result { completed.push((step.step_id.clone(),execution,evidence,result_id)); }
    }
    if completed.is_empty() { return Err(error("plan_progress_empty", "Complete an analytical step before evaluating progress.")); }
    Ok(ProgressBinding { investigation_id:investigation_id.into(),objective,objective_revision_id,revision_id,revision_digest,
        steps_json:serde_json::to_string(&snapshot.steps).map_err(|_| storage_error())?,completed })
}

pub(crate) fn save_recommendation(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, expected: &ProgressBinding, kind: RecommendationKind, rationale: &str,
    evidence_ids: &[String], target_step_id: Option<&str>, proposal_id: Option<&str>, draft_id: Option<&str>) -> Result<()> {
    require_bound_request(conn,project_id,conversation_id,turn_id,&expected.investigation_id,"progress",
        Some(&expected.revision_id),Some(&expected.revision_digest))?;
    if check_progress_binding_for(conn,project_id,conversation_id,&expected.investigation_id)? != *expected {
        return Err(error("plan_changed", "The accepted plan or completed evidence changed. Review a fresh disclosure."));
    }
    if !matches!(kind, RecommendationKind::Continue) && (target_step_id.is_some() || proposal_id.is_some()) ||
        kind != RecommendationKind::Revise && draft_id.is_some() {
        return Err(error("plan_recommendation_invalid", "The recommendation contains incompatible actions."));
    }
    if kind == RecommendationKind::Continue {
        let step = target_step_id.ok_or_else(|| error("plan_recommendation_invalid", "Choose an eligible next step."))?;
        check_step_binding_for(conn,project_id,conversation_id,&expected.investigation_id,step)?;
    }
    if kind == RecommendationKind::Revise {
        let (_,version,_,_) = current_for_investigation(conn,&expected.investigation_id)?.ok_or_else(storage_error)?;
        if version >= MAX_PLAN_REVISIONS {
            return Err(error("plan_revision_limit", "This plan reached its 16-revision limit."));
        }
    }
    if kind == RecommendationKind::Conclude && expected.completed.len() !=
        serde_json::from_str::<Vec<AcceptedStep>>(&expected.steps_json).map_err(|_| storage_error())?.len() {
        return Err(error("plan_incomplete", "Complete or revise the remaining plan steps before recommending conclusion."));
    }
    conn.execute("INSERT INTO investigation_recommendations(id,investigation_id,conversation_id,turn_id,revision_id,
        revision_digest,kind,rationale,evidence_ids_json,target_step_id,proposal_id,draft_id,status,created_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,'pending',?13)",
        params![Uuid::new_v4().to_string(),expected.investigation_id,conversation_id,turn_id,
            expected.revision_id,expected.revision_digest,serde_json::to_string(&kind).map_err(|_| storage_error())?.trim_matches('"'),
            rationale,serde_json::to_string(evidence_ids).map_err(|_| storage_error())?,target_step_id,proposal_id,draft_id,now()])
        .map_err(|_| storage_error())?;
    Ok(())
}

fn list_recommendations(conn: &Connection, conversation_id: &str, investigation_id: &str) -> Result<Vec<Recommendation>> {
    let mut stmt = conn.prepare("SELECT id,turn_id,revision_id,kind,rationale,evidence_ids_json,
        target_step_id,proposal_id,draft_id,status,created_at FROM investigation_recommendations
        WHERE conversation_id=?1 AND investigation_id=?2 ORDER BY created_at,id").map_err(|_| storage_error())?;
    let rows = stmt.query_map(params![conversation_id,investigation_id], |r| {
        let kind: String = r.get(3)?;
        let evidence: String = r.get(5)?;
        Ok(Recommendation { id:r.get(0)?,turn_id:r.get(1)?,revision_id:r.get(2)?,
            kind:serde_json::from_str(&format!("\"{kind}\"")).map_err(|_| rusqlite::Error::InvalidQuery)?,
            rationale:r.get(4)?, evidence_ids:serde_json::from_str(&evidence).map_err(|_| rusqlite::Error::InvalidQuery)?,
            target_step_id:r.get(6)?,proposal_id:r.get(7)?,draft_id:r.get(8)?,status:r.get(9)?,created_at:r.get(10)? })
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<_>>().map_err(|_| storage_error())?;
    Ok(rows)
}

pub(crate) fn decide_recommendation(project: &Path, project_id: &str, conversation_id: &str,
    recommendation_id: &str, accept: bool) -> Result<PlanState> {
    let conn = db(project)?;
    let investigation_id = owner(&conn,project_id,conversation_id)?;
    drop(conn);
    decide_recommendation_for(project,project_id,conversation_id,&investigation_id,recommendation_id,accept)
}

pub(crate) fn decide_recommendation_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str, recommendation_id: &str, accept: bool) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let expected: Option<(String,String,String,String,Option<String>,Option<String>,String,String,Option<String>)> = tx.query_row(
        "SELECT investigation_id,revision_id,revision_digest,kind,proposal_id,draft_id,turn_id,evidence_ids_json,target_step_id FROM investigation_recommendations
         WHERE id=?1 AND conversation_id=?2 AND investigation_id=?3 AND status='pending'",
         params![recommendation_id,conversation_id,investigation_id],
         |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?))).optional().map_err(|_| storage_error())?;
    let Some((investigation_id,revision,digest,_kind,proposal_id,draft_id,turn_id,evidence_json,target_step)) = expected else {
        return Err(error("plan_recommendation_decided", "This recommendation is no longer pending in this conversation."));
    };
    require_artifact_turn(&tx,project_id,conversation_id,&turn_id,&investigation_id,&revision,&digest)?;
    if accept {
        let current = check_progress_binding_for(&tx,project_id,conversation_id,&investigation_id)?;
        if revision != current.revision_id || digest != current.revision_digest {
            return Err(error("plan_changed", "The accepted plan changed. Review a new recommendation."));
        }
        let evidence_ids: Vec<String> = serde_json::from_str(&evidence_json).map_err(|_| storage_error())?;
        if !crate::conversation::context::current_result_citations(&tx,project_id,conversation_id,&turn_id,&evidence_ids)? {
            return Err(error("plan_progress_evidence", "A cited result changed or is unavailable. Request a fresh recommendation."));
        }
        if let Some(step) = &target_step { check_step_binding_for(&tx,project_id,conversation_id,&investigation_id,step)?; }
        if let Some(id) = &proposal_id {
            let status: String = tx.query_row("SELECT status FROM conversation_proposals WHERE id=?1 AND investigation_id=?2",
                params![id,investigation_id],|r|r.get(0)).map_err(|_| storage_error())?;
            if status != "pending" { return Err(error("plan_recommendation_invalid","The suggested operation changed or was already decided.")); }
        }
        if let Some(id) = &draft_id {
            let status: String = tx.query_row("SELECT status FROM investigation_plan_drafts WHERE id=?1 AND investigation_id=?2",
                params![id,investigation_id],|r|r.get(0)).map_err(|_| storage_error())?;
            if status != "proposed" { return Err(error("plan_recommendation_invalid","The proposed revision changed or was already decided.")); }
        }
    }
    if !accept {
        if let Some(id) = proposal_id { tx.execute("UPDATE conversation_proposals SET status='invalidated' WHERE id=?1 AND investigation_id=?2 AND status='pending'",
            params![id,investigation_id])
            .map_err(|_| storage_error())?; }
        if let Some(id) = draft_id { tx.execute("UPDATE investigation_plan_drafts SET status='rejected',decided_at=?1 WHERE id=?2 AND investigation_id=?3 AND status='proposed'",
            params![now(),id,investigation_id]).map_err(|_| storage_error())?; }
    }
    tx.execute("UPDATE investigation_recommendations SET status=?1,decided_at=?2 WHERE id=?3 AND status='pending'",
        params![if accept {"accepted"} else {"rejected"},now(),recommendation_id]).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    get_for(project,project_id,conversation_id,&investigation_id)
}

pub(crate) fn require_recommendation_for_artifact(conn: &Connection, project_id: &str,
    conversation_id: &str, artifact_column: &str, artifact_id: &str) -> Result<()> {
    let column = match artifact_column { "proposal_id" => "proposal_id", "draft_id" => "draft_id", _ => return Err(storage_error()) };
    let sql = format!("SELECT status,turn_id,evidence_ids_json,revision_id,revision_digest,investigation_id FROM investigation_recommendations
        WHERE {column}=?1 AND conversation_id=?2");
    let item: Option<(String,String,String,String,String,String)> = conn.query_row(&sql,params![artifact_id,conversation_id],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional().map_err(|_| storage_error())?;
    let Some((status,turn,evidence_json,revision,digest,investigation_id)) = item else { return Ok(()) };
    if status != "accepted" { return Err(error("plan_recommendation_pending", "Review the progress recommendation before accepting its action.")); }
    require_artifact_turn(conn,project_id,conversation_id,&turn,&investigation_id,&revision,&digest)?;
    let current = check_progress_binding_for(conn,project_id,conversation_id,&investigation_id)?;
    if revision != current.revision_id || digest != current.revision_digest {
        return Err(error("plan_changed", "The accepted plan changed. Review a new recommendation."));
    }
    let evidence_ids: Vec<String> = serde_json::from_str(&evidence_json).map_err(|_| storage_error())?;
    if !crate::conversation::context::current_result_citations(conn,project_id,conversation_id,&turn,&evidence_ids)? {
        return Err(error("plan_progress_evidence", "A cited result changed or is unavailable. Request a fresh recommendation."));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StepBinding {
    pub step_id: String,
    pub title: String,
    pub outcome: String,
    pub investigation_id: String,
    pub objective: String,
    pub objective_revision_id: String,
    pub revision_id: String,
    pub revision_digest: String,
    pub dependencies: Vec<(String, String)>,
}

pub(crate) fn step_binding(conn: &Connection, project_id: &str, conversation_id: &str, step_id: &str) -> Result<StepBinding> {
    let investigation_id = owner(conn, project_id, conversation_id)?;
    step_binding_for(conn,project_id,conversation_id,&investigation_id,step_id)
}

pub(crate) fn step_binding_for(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str, step_id: &str) -> Result<StepBinding> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    ensure_editable(conn, &investigation_id)?;
    let used: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if used >= MAX_MODEL_REQUESTS { return Err(error("plan_request_limit", "This investigation reached its 8-request model limit.")); }
    let binding = check_step_binding_for(conn, project_id, conversation_id, investigation_id, step_id)?;
    require_available_proposal_slot(conn, &binding)?;
    Ok(binding)
}

pub(crate) fn require_available_proposal_slot(conn: &Connection, binding: &StepBinding) -> Result<()> {
    let occupied: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversation_proposals
         WHERE investigation_id=?1 AND planned_step_id=?2 AND (
            (plan_revision_id=?3 AND plan_revision_digest=?4 AND status IN ('pending','approved') AND run_status IS NULL)
            OR run_status IN ('claimed','running','cancel_requested','succeeded')
         ))",
        params![binding.investigation_id, binding.step_id, binding.revision_id, binding.revision_digest],
        |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if occupied {
        return Err(error("plan_step_proposal_exists", "Review or run the existing operation proposal for this step."));
    }
    Ok(())
}

pub(crate) fn check_step_binding(conn: &Connection, project_id: &str, conversation_id: &str, step_id: &str) -> Result<StepBinding> {
    let investigation_id = owner(conn, project_id, conversation_id)?;
    check_step_binding_for(conn,project_id,conversation_id,&investigation_id,step_id)
}

pub(crate) fn check_step_binding_for(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str, step_id: &str) -> Result<StepBinding> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    let status: String = conn.query_row("SELECT status FROM investigations WHERE id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if !matches!(status.as_str(), "draft" | "active" | "awaiting_review") {
        return Err(error("investigation_inactive", "This investigation cannot propose another operation."));
    }
    let (objective, objective_revision_id) = objective(conn, &investigation_id)?;
    let (revision_id, _, revision_digest, snapshot) = current_for_investigation(conn, investigation_id)?
        .ok_or_else(|| error("plan_missing", "Accept an investigation plan before requesting an operation."))?;
    if snapshot.objective_revision_id != objective_revision_id {
        return Err(error("objective_changed", "The objective changed. Accept a revised plan first."));
    }
    let selected = snapshot.steps.iter().find(|step| step.step_id == step_id)
        .ok_or_else(|| error("plan_step_missing", "This step is not in the accepted plan."))?;
    let step_status: (String, Option<String>) = conn.query_row("SELECT status,run_status FROM plan_steps WHERE id=?1 AND investigation_id=?2",
        params![step_id,investigation_id], |r| Ok((r.get(0)?,r.get(1)?))).map_err(|_| storage_error())?;
    if step_status.0 == "cancelled" || matches!(step_status.1.as_deref(), Some("authorized" | "running" | "cancel_requested" | "succeeded")) {
        return Err(error("plan_step_busy", "This plan step is already running, complete, or retired."));
    }
    let mut dependencies = Vec::new();
    for prior in &selected.depends_on_step_ids {
        let evidence: Option<String> = conn.query_row("SELECT p.evidence_id FROM conversation_proposals p
            JOIN investigation_evidence e ON e.id=p.evidence_id AND e.investigation_id=?1
            JOIN plan_steps s ON s.id=p.planned_step_id AND s.investigation_id=?1
            WHERE p.conversation_id=?2 AND p.planned_step_id=?3 AND p.run_status='succeeded' AND s.run_status='succeeded'
            ORDER BY p.created_at DESC LIMIT 1", params![investigation_id,conversation_id,prior], |r| r.get(0))
            .optional().map_err(|_| storage_error())?;
        let Some(evidence_id) = evidence else { return Err(error("plan_dependency_unmet", "Complete and retain evidence for earlier steps first.")); };
        dependencies.push((prior.clone(),evidence_id));
    }
    Ok(StepBinding { step_id:step_id.into(), title:selected.title.clone(), outcome:selected.description.clone(),
        investigation_id:investigation_id.into(), objective, objective_revision_id, revision_id, revision_digest, dependencies })
}

pub(crate) fn require_step_binding(conn: &Connection, project_id: &str, conversation_id: &str,
    expected: &StepBinding) -> Result<()> {
    if check_step_binding_for(conn, project_id, conversation_id, &expected.investigation_id, &expected.step_id)? != *expected {
        return Err(error("plan_changed", "The accepted plan or dependency evidence changed. Review a fresh proposal."));
    }
    Ok(())
}

pub(crate) fn update_ready_steps_for(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<()> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    let Some((_,_,_,snapshot)) = current_for_investigation(conn,investigation_id)? else { return Ok(()) };
    for step in snapshot.steps {
        let mut ready = true;
        for id in &step.depends_on_step_ids {
            let satisfied: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM conversation_proposals p JOIN investigation_evidence e
                ON e.id=p.evidence_id AND e.investigation_id=?1 JOIN plan_steps s ON s.id=p.planned_step_id
                WHERE p.conversation_id=?2 AND p.planned_step_id=?3 AND p.run_status='succeeded' AND s.run_status='succeeded')",
                params![investigation_id,conversation_id,id], |r| r.get(0)).map_err(|_| storage_error())?;
            if !satisfied { ready = false; break }
        }
        if ready {
            conn.execute("UPDATE plan_steps SET status='awaiting_review',updated_at=?1 WHERE id=?2 AND investigation_id=?3
                AND status='proposed' AND run_status IS NULL", params![now(),step.step_id,investigation_id])
                .map_err(|_| storage_error())?;
        }
    }
    Ok(())
}

pub(crate) fn request_binding(conn: &Connection, project_id: &str, conversation_id: &str) -> Result<RequestBinding> {
    let investigation_id = owner(conn, project_id, conversation_id)?;
    request_binding_for(conn,project_id,conversation_id,&investigation_id)
}

pub(crate) fn request_binding_for(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<RequestBinding> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    ensure_editable(conn, &investigation_id)?;
    let (objective, objective_revision_id) = objective(conn, &investigation_id)?;
    let current = current_for_investigation(conn, investigation_id)?;
    let revisions = current.as_ref().map_or(0, |item| item.1);
    if revisions >= MAX_PLAN_REVISIONS { return Err(error("plan_revision_limit", "This plan reached its 16-revision limit.")); }
    let used: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if used >= MAX_MODEL_REQUESTS { return Err(error("plan_request_limit", "This investigation reached its 8-request model limit.")); }
    let (plan_revision_id,plan_digest,accepted_steps_json) = if let Some((id,_,digest,snapshot)) = current {
        (Some(id),Some(digest),Some(serde_json::to_string(&snapshot.steps).map_err(|_| storage_error())?))
    } else { (None,None,None) };
    Ok(RequestBinding { investigation_id:investigation_id.into(), objective, objective_revision_id, plan_revision_id, plan_digest, accepted_steps_json })
}

pub(crate) fn create_request_binding_columns(conn: &Connection) -> Result<()> {
    let columns = [("purpose","TEXT CHECK(purpose IN ('plan','step_proposal','progress','synthesis'))"),
        ("revision_id","TEXT"),("revision_digest","TEXT"),("payload_hash","TEXT")];
    let existing: Vec<String> = conn.prepare("PRAGMA table_info(investigation_plan_requests)")
        .map_err(|_| storage_error())?.query_map([],|r|r.get(1)).map_err(|_| storage_error())?
        .collect::<std::result::Result<_,_>>().map_err(|_| storage_error())?;
    for (name,definition) in columns {
        if !existing.iter().any(|column| column==name) {
            conn.execute_batch(&format!("ALTER TABLE investigation_plan_requests ADD COLUMN {name} {definition}"))
                .map_err(|_| storage_error())?;
        }
    }
    Ok(())
}

pub(crate) fn require_active_owner(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<()> {
    let valid: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plans p
        JOIN conversations c ON c.id=p.conversation_id AND c.project_id=?1
        JOIN investigations i ON i.id=p.investigation_id AND i.project_id=c.project_id
        WHERE p.conversation_id=?2 AND p.investigation_id=?3 AND p.active=1
          AND i.status IN ('draft','active','awaiting_review'))",
        params![project_id,conversation_id,investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if !valid { return Err(error("plan_inactive", "This planned investigation is no longer active in the conversation.")); }
    Ok(())
}

fn require_plan_owner(conn: &Connection, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<()> {
    let owned: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plans p
        JOIN conversations c ON c.id=p.conversation_id AND c.project_id=?1
        JOIN investigations i ON i.id=p.investigation_id AND i.project_id=c.project_id
        WHERE p.conversation_id=?2 AND p.investigation_id=?3)",
        params![project_id,conversation_id,investigation_id],|r|r.get(0)).map_err(|_| storage_error())?;
    if !owned { return Err(error("plan_missing","This investigation is not in the selected conversation and project.")); }
    Ok(())
}

pub(crate) fn claim_bound_request(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, investigation_id: &str, purpose: &str, revision_id: Option<&str>,
    revision_digest: Option<&str>, payload_hash: &str) -> Result<()> {
    if !matches!(purpose,"plan"|"step_proposal"|"progress"|"synthesis") || payload_hash.len()!=64 ||
        !payload_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error("plan_binding_invalid", "The planned request binding is invalid."));
    }
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    let matching_turn: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM conversation_turns
        WHERE id=?1 AND conversation_id=?2 AND status='running')",
        params![turn_id,conversation_id],|r|r.get(0)).map_err(|_| storage_error())?;
    if !matching_turn { return Err(error("plan_turn_missing", "The planned turn is not active in this conversation.")); }
    let claimed: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plan_requests WHERE turn_id=?1)",
        [turn_id],|r|r.get(0)).map_err(|_| storage_error())?;
    if claimed { return Err(error("plan_turn_claimed", "This planned turn already used its request grant.")); }
    let current = current_for_investigation(conn,investigation_id)?;
    if current.as_ref().is_some_and(|(_,_,_,snapshot)| snapshot.investigation_id!=investigation_id) ||
        current.as_ref().map(|(id,_,_,_)| id.as_str())!=revision_id ||
        current.as_ref().map(|(_,_,digest,_)| digest.as_str())!=revision_digest {
        return Err(error("plan_changed", "The accepted plan changed. Review a fresh disclosure."));
    }
    if purpose!="plan" && current.is_none() { return Err(error("plan_missing", "Accept a plan first.")); }
    let used: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1",
        [investigation_id],|r|r.get(0)).map_err(|_| storage_error())?;
    if used>=MAX_MODEL_REQUESTS { return Err(error("plan_request_limit", "This investigation reached its eight-request model limit.")); }
    conn.execute("INSERT INTO investigation_plan_requests
        (turn_id,investigation_id,conversation_id,created_at,purpose,revision_id,revision_digest,payload_hash)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![turn_id,investigation_id,conversation_id,now(),purpose,revision_id,revision_digest,payload_hash])
        .map_err(|_| storage_error())?;
    Ok(())
}

pub(crate) fn require_bound_request(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, investigation_id: &str, purpose: &str, revision_id: Option<&str>,
    revision_digest: Option<&str>) -> Result<()> {
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    let matches: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plan_requests r
        JOIN conversation_turns t ON t.id=r.turn_id AND t.conversation_id=r.conversation_id
        WHERE r.turn_id=?1 AND r.conversation_id=?2 AND r.investigation_id=?3
          AND r.purpose=?4 AND r.revision_id IS ?5 AND r.revision_digest IS ?6
          AND r.payload_hash IS NOT NULL AND t.status IN ('running','completed'))",
        params![turn_id,conversation_id,investigation_id,purpose,revision_id,revision_digest],
        |r|r.get(0)).map_err(|_| storage_error())?;
    if !matches { return Err(error("plan_turn_unbound", "This turn does not authorize the selected investigation.")); }
    let current = current_for_investigation(conn,investigation_id)?;
    if current.as_ref().map(|(id,_,_,_)| id.as_str())!=revision_id ||
        current.as_ref().map(|(_,_,digest,_)| digest.as_str())!=revision_digest {
        return Err(error("plan_changed", "The accepted plan changed."));
    }
    Ok(())
}

pub(crate) fn require_artifact_turn(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, investigation_id: &str, revision_id: &str, revision_digest: &str) -> Result<()> {
    let purpose: Option<Option<String>> = conn.query_row("SELECT purpose FROM investigation_plan_requests
        WHERE turn_id=?1 AND conversation_id=?2 AND investigation_id=?3",
        params![turn_id,conversation_id,investigation_id],|r|r.get(0)).optional().map_err(|_| storage_error())?;
    match purpose {
        Some(Some(purpose)) if matches!(purpose.as_str(),"step_proposal"|"progress") =>
            require_bound_request(conn,project_id,conversation_id,turn_id,investigation_id,&purpose,
                Some(revision_id),Some(revision_digest)),
        Some(None) => {
            require_active_owner(conn,project_id,conversation_id,investigation_id)?;
            if owner(conn,project_id,conversation_id)?!=investigation_id {
                return Err(error("plan_turn_unbound","The legacy turn has a different investigation owner."));
            }
            let existing: bool = conn.query_row("SELECT EXISTS(
                SELECT 1 FROM conversation_proposals WHERE conversation_id=?1 AND turn_id=?2
                  AND investigation_id=?3 AND plan_revision_id=?4 AND plan_revision_digest=?5
                  AND planned_step_id IS NOT NULL
                UNION ALL
                SELECT 1 FROM investigation_recommendations WHERE conversation_id=?1 AND turn_id=?2
                  AND investigation_id=?3 AND revision_id=?4 AND revision_digest=?5)",
                params![conversation_id,turn_id,investigation_id,revision_id,revision_digest],
                |r|r.get(0)).map_err(|_| storage_error())?;
            if !existing { return Err(error("plan_turn_unbound","The legacy turn has no matching planned artifact.")); }
            Ok(())
        }
        _ => Err(error("plan_turn_unbound","This turn does not authorize this planned operation.")),
    }
}

pub(crate) fn require_new_artifact_turn(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, investigation_id: &str, revision_id: &str, revision_digest: &str) -> Result<()> {
    let purpose: Option<String> = conn.query_row("SELECT purpose FROM investigation_plan_requests
        WHERE turn_id=?1 AND conversation_id=?2 AND investigation_id=?3",
        params![turn_id,conversation_id,investigation_id],|r|r.get(0))
        .optional().map_err(|_| storage_error())?.flatten();
    if !matches!(purpose.as_deref(),Some("step_proposal" | "progress")) {
        return Err(error("plan_turn_unbound","A new planned artifact needs a purpose-bound turn."));
    }
    require_bound_request(conn,project_id,conversation_id,turn_id,investigation_id,
        purpose.as_deref().ok_or_else(storage_error)?,Some(revision_id),Some(revision_digest))
}

pub(crate) fn migrate_v24_to_v25(conn: &Connection) -> Result<()> {
    conn.execute_batch("ALTER TABLE investigation_plan_drafts ADD COLUMN source TEXT NOT NULL DEFAULT 'analyst';
        ALTER TABLE investigation_plan_drafts ADD COLUMN origin_turn_id TEXT REFERENCES conversation_turns(id);")
        .map_err(|_| storage_error())
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS investigation_plans (
            investigation_id TEXT PRIMARY KEY REFERENCES investigations(id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            active INTEGER NOT NULL CHECK(active IN (0,1)),
            created_at TEXT NOT NULL, ended_at TEXT);
        CREATE UNIQUE INDEX IF NOT EXISTS investigation_plans_one_active
            ON investigation_plans(conversation_id) WHERE active=1;
        CREATE INDEX IF NOT EXISTS investigation_plans_conversation
            ON investigation_plans(conversation_id,created_at,investigation_id);
        CREATE TABLE IF NOT EXISTS investigation_plan_drafts (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigation_plans(investigation_id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            objective_revision_id TEXT NOT NULL REFERENCES investigation_objectives(id),
            base_digest TEXT, content_json TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('proposed','accepted','rejected','cancelled','superseded')),
            created_at TEXT NOT NULL, decided_at TEXT, accepted_revision_id TEXT,
            source TEXT NOT NULL DEFAULT 'analyst', origin_turn_id TEXT REFERENCES conversation_turns(id));
        CREATE INDEX IF NOT EXISTS investigation_plan_drafts_order ON investigation_plan_drafts(investigation_id,created_at,id);
        CREATE TABLE IF NOT EXISTS investigation_plan_revisions (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigation_plans(investigation_id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            version INTEGER NOT NULL CHECK(version > 0), digest TEXT NOT NULL,
            objective_revision_id TEXT NOT NULL REFERENCES investigation_objectives(id),
            content_json TEXT NOT NULL, created_at TEXT NOT NULL,
            UNIQUE(investigation_id,version));
        CREATE TABLE IF NOT EXISTS investigation_plan_requests (
            turn_id TEXT PRIMARY KEY REFERENCES conversation_turns(id) ON DELETE CASCADE,
            investigation_id TEXT NOT NULL REFERENCES investigations(id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            created_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS investigation_plan_requests_count ON investigation_plan_requests(investigation_id);")
        .map_err(|_| storage_error())?;
    create_owner_guards(conn)
}

fn create_owner_guards(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TRIGGER IF NOT EXISTS investigation_plans_owner_insert
        BEFORE INSERT ON investigation_plans
        WHEN (SELECT project_id FROM conversations WHERE id=NEW.conversation_id)
             IS NOT (SELECT project_id FROM investigations WHERE id=NEW.investigation_id)
        BEGIN SELECT RAISE(ABORT, 'planned owner mismatch'); END;
        CREATE TRIGGER IF NOT EXISTS investigation_plans_owner_update
        BEFORE UPDATE OF conversation_id,investigation_id ON investigation_plans
        WHEN (SELECT project_id FROM conversations WHERE id=NEW.conversation_id)
             IS NOT (SELECT project_id FROM investigations WHERE id=NEW.investigation_id)
        BEGIN SELECT RAISE(ABORT, 'planned owner mismatch'); END;
        CREATE TRIGGER IF NOT EXISTS investigation_plan_drafts_owner_insert BEFORE INSERT ON investigation_plan_drafts
        WHEN NOT EXISTS(SELECT 1 FROM investigation_plans p WHERE p.investigation_id=NEW.investigation_id AND p.conversation_id=NEW.conversation_id)
        BEGIN SELECT RAISE(ABORT, 'planned draft owner mismatch'); END;
        CREATE TRIGGER IF NOT EXISTS investigation_plan_drafts_owner_update BEFORE UPDATE OF investigation_id,conversation_id ON investigation_plan_drafts
        WHEN NOT EXISTS(SELECT 1 FROM investigation_plans p WHERE p.investigation_id=NEW.investigation_id AND p.conversation_id=NEW.conversation_id)
        BEGIN SELECT RAISE(ABORT, 'planned draft owner mismatch'); END;
        CREATE TRIGGER IF NOT EXISTS investigation_plan_revisions_owner_insert BEFORE INSERT ON investigation_plan_revisions
        WHEN NOT EXISTS(SELECT 1 FROM investigation_plans p WHERE p.investigation_id=NEW.investigation_id AND p.conversation_id=NEW.conversation_id)
        BEGIN SELECT RAISE(ABORT, 'planned revision owner mismatch'); END;
        CREATE TRIGGER IF NOT EXISTS investigation_plan_revisions_owner_update BEFORE UPDATE OF investigation_id,conversation_id ON investigation_plan_revisions
        WHEN NOT EXISTS(SELECT 1 FROM investigation_plans p WHERE p.investigation_id=NEW.investigation_id AND p.conversation_id=NEW.conversation_id)
        BEGIN SELECT RAISE(ABORT, 'planned revision owner mismatch'); END;
        CREATE TRIGGER IF NOT EXISTS investigation_plan_requests_owner_insert BEFORE INSERT ON investigation_plan_requests
        WHEN NOT EXISTS(SELECT 1 FROM investigation_plans p WHERE p.investigation_id=NEW.investigation_id AND p.conversation_id=NEW.conversation_id)
        BEGIN SELECT RAISE(ABORT, 'planned request owner mismatch'); END;")
        .map_err(|_| storage_error())
}

#[cfg(test)]
pub(crate) fn remove_owner_guards_for_legacy_fixture(conn: &Connection) {
    conn.execute_batch("DROP TRIGGER IF EXISTS investigation_plans_owner_insert;
        DROP TRIGGER IF EXISTS investigation_plans_owner_update;
        DROP TRIGGER IF EXISTS investigation_plan_drafts_owner_insert;
        DROP TRIGGER IF EXISTS investigation_plan_drafts_owner_update;
        DROP TRIGGER IF EXISTS investigation_plan_revisions_owner_insert;
        DROP TRIGGER IF EXISTS investigation_plan_revisions_owner_update;
        DROP TRIGGER IF EXISTS investigation_plan_requests_owner_insert;
        DROP TRIGGER IF EXISTS investigation_recommendations_owner_insert;").unwrap();
}

// Runs inside the caller's BEGIN IMMEDIATE transaction. Keep old IDs and payloads byte-for-byte.
pub(crate) fn migrate_v27_to_v28(conn: &Connection) -> Result<()> {
    let already_new: bool = conn.prepare("PRAGMA table_info(investigation_plans)")
        .map_err(|_| storage_error())?.query_map([], |r| r.get::<_, String>(1))
        .map_err(|_| storage_error())?.flatten().any(|name| name == "active");
    if already_new { return Ok(()); }
    let inconsistent: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plans p
        LEFT JOIN conversations c ON c.id=p.conversation_id
        LEFT JOIN investigations i ON i.id=p.investigation_id
        WHERE c.id IS NULL OR i.id IS NULL OR c.project_id<>i.project_id OR c.investigation_id<>i.id
           OR i.status NOT IN ('draft','active','awaiting_review','completed','archived')", [], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if inconsistent != 0 { return Err(error("invalid_project", "Planned investigation ownership is inconsistent.")); }
    for table in ["investigation_plan_drafts", "investigation_plan_revisions", "investigation_plan_requests", "investigation_recommendations"] {
        let sql = format!("SELECT COUNT(*) FROM {table} child LEFT JOIN investigation_plans p ON p.conversation_id=child.conversation_id WHERE p.investigation_id IS NULL");
        let orphan: i64 = conn.query_row(&sql, [], |r| r.get(0)).map_err(|_| storage_error())?;
        if orphan != 0 { return Err(error("invalid_project", "A planned investigation record has no owner.")); }
    }
    let mismatched: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests r
        JOIN investigation_plans p ON p.conversation_id=r.conversation_id
        WHERE r.investigation_id<>p.investigation_id", [], |r| r.get(0)).map_err(|_| storage_error())?;
    let mismatched_recommendations: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_recommendations r
        JOIN investigation_plans p ON p.conversation_id=r.conversation_id
        WHERE r.investigation_id<>p.investigation_id", [], |r| r.get(0)).map_err(|_| storage_error())?;
    let mismatched_objectives: i64 = conn.query_row("SELECT
        (SELECT COUNT(*) FROM investigation_plan_drafts d JOIN investigation_plans p ON p.conversation_id=d.conversation_id
            LEFT JOIN investigation_objectives o ON o.id=d.objective_revision_id AND o.investigation_id=p.investigation_id WHERE o.id IS NULL)
        + (SELECT COUNT(*) FROM investigation_plan_revisions r JOIN investigation_plans p ON p.conversation_id=r.conversation_id
            LEFT JOIN investigation_objectives o ON o.id=r.objective_revision_id AND o.investigation_id=p.investigation_id WHERE o.id IS NULL)",
        [], |r| r.get(0)).map_err(|_| storage_error())?;
    let mismatched_turns: i64 = conn.query_row("SELECT
        (SELECT COUNT(*) FROM investigation_plan_drafts d JOIN conversation_turns t ON t.id=d.origin_turn_id
            WHERE t.conversation_id<>d.conversation_id)
        + (SELECT COUNT(*) FROM investigation_plan_requests r JOIN conversation_turns t ON t.id=r.turn_id
            WHERE t.conversation_id<>r.conversation_id)
        + (SELECT COUNT(*) FROM investigation_recommendations r JOIN conversation_turns t ON t.id=r.turn_id
            WHERE t.conversation_id<>r.conversation_id)", [], |r| r.get(0)).map_err(|_| storage_error())?;
    if mismatched + mismatched_recommendations + mismatched_objectives + mismatched_turns != 0 {
        return Err(error("invalid_project", "A planned investigation artifact has a different owner."));
    }
    conn.execute_batch("CREATE TABLE investigation_plans_new (
            investigation_id TEXT PRIMARY KEY REFERENCES investigations(id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            active INTEGER NOT NULL CHECK(active IN (0,1)), created_at TEXT NOT NULL, ended_at TEXT);
        INSERT INTO investigation_plans_new(investigation_id,conversation_id,active,created_at,ended_at)
            SELECT p.investigation_id,p.conversation_id,
                CASE WHEN i.status IN ('draft','active','awaiting_review') THEN 1 ELSE 0 END,
                p.created_at,CASE WHEN i.status IN ('completed','archived') THEN i.updated_at ELSE NULL END
            FROM investigation_plans p JOIN investigations i ON i.id=p.investigation_id;
        CREATE TABLE investigation_plan_drafts_new (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigation_plans(investigation_id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            objective_revision_id TEXT NOT NULL REFERENCES investigation_objectives(id),
            base_digest TEXT, content_json TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('proposed','accepted','rejected','cancelled','superseded')),
            created_at TEXT NOT NULL, decided_at TEXT, accepted_revision_id TEXT,
            source TEXT NOT NULL DEFAULT 'analyst', origin_turn_id TEXT REFERENCES conversation_turns(id));
        INSERT INTO investigation_plan_drafts_new
            SELECT d.id,p.investigation_id,d.conversation_id,d.objective_revision_id,d.base_digest,d.content_json,
                d.status,d.created_at,d.decided_at,d.accepted_revision_id,d.source,d.origin_turn_id
            FROM investigation_plan_drafts d JOIN investigation_plans p ON p.conversation_id=d.conversation_id;
        CREATE TABLE investigation_plan_revisions_new (
            id TEXT PRIMARY KEY, investigation_id TEXT NOT NULL REFERENCES investigation_plans(investigation_id),
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            version INTEGER NOT NULL CHECK(version > 0), digest TEXT NOT NULL,
            objective_revision_id TEXT NOT NULL REFERENCES investigation_objectives(id),
            content_json TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(investigation_id,version));
        INSERT INTO investigation_plan_revisions_new
            SELECT r.id,p.investigation_id,r.conversation_id,r.version,r.digest,r.objective_revision_id,r.content_json,r.created_at
            FROM investigation_plan_revisions r JOIN investigation_plans p ON p.conversation_id=r.conversation_id;
        DROP TABLE investigation_plan_drafts;
        DROP TABLE investigation_plan_revisions;
        DROP TABLE investigation_plans;
        ALTER TABLE investigation_plans_new RENAME TO investigation_plans;
        ALTER TABLE investigation_plan_drafts_new RENAME TO investigation_plan_drafts;
        ALTER TABLE investigation_plan_revisions_new RENAME TO investigation_plan_revisions;
        CREATE UNIQUE INDEX investigation_plans_one_active ON investigation_plans(conversation_id) WHERE active=1;
        CREATE INDEX investigation_plans_conversation ON investigation_plans(conversation_id,created_at,investigation_id);
        CREATE INDEX investigation_plan_drafts_order ON investigation_plan_drafts(investigation_id,created_at,id);")
        .map_err(|_| storage_error())?;
    create_owner_guards(conn)?;
    create_recommendations(conn)
}

fn owner(conn: &Connection, project_id: &str, conversation_id: &str) -> Result<String> {
    conn.query_row("SELECT p.investigation_id FROM investigation_plans p
        JOIN conversations c ON c.id=p.conversation_id AND c.investigation_id=p.investigation_id
        JOIN investigations i ON i.id=p.investigation_id AND i.project_id=c.project_id
        JOIN project pr ON pr.id=c.project_id
        WHERE p.conversation_id=?1 AND pr.id=?2
          AND (SELECT COUNT(*) FROM investigation_plans WHERE conversation_id=?1)=1",
        params![conversation_id,project_id], |r| r.get(0))
        .optional().map_err(|_| storage_error())?
        .ok_or_else(|| error("plan_missing", "This plan is not in the selected conversation and project."))
}

fn objective(conn: &Connection, investigation_id: &str) -> Result<(String, String)> {
    conn.query_row("SELECT i.objective,o.id FROM investigations i JOIN investigation_objectives o
        ON o.investigation_id=i.id WHERE i.id=?1 ORDER BY o.version DESC LIMIT 1",
        [investigation_id], |r| Ok((r.get(0)?,r.get(1)?))).map_err(|_| storage_error())
}

pub(super) fn ensure_editable(conn: &Connection, investigation_id: &str) -> Result<()> {
    let status: String = conn.query_row("SELECT status FROM investigations WHERE id=?1", [investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if !matches!(status.as_str(), "draft" | "active" | "awaiting_review") {
        return Err(error("investigation_inactive", "A completed or archived investigation cannot revise its plan."));
    }
    let active: bool = conn.query_row("SELECT active FROM investigation_plans WHERE investigation_id=?1",
        [investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if !active { return Err(error("investigation_inactive", "This planned investigation is historical.")); }
        let active_turns: i64 = conn.query_row("SELECT COUNT(*) FROM conversation_turns t JOIN conversations c ON c.id=t.conversation_id
        LEFT JOIN investigation_plan_requests r ON r.turn_id=t.id
        WHERE (r.investigation_id=?1 OR (c.investigation_id=?1 AND r.turn_id IS NULL))
          AND t.status IN ('prepared','running','cancel_requested')", [investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if active_turns > 0 { return Err(error("turn_busy", "Finish or cancel the active model turn before editing the plan.")); }
    let active_steps: i64 = conn.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1
        AND run_status IN ('authorized','running','cancel_requested')", [investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if active_steps > 0 { return Err(error("step_busy", "Finish or cancel active analysis before editing the plan.")); }
    Ok(())
}

fn current_for_investigation(conn: &Connection, investigation_id: &str) -> Result<Option<(String,i64,String,Snapshot)>> {
    conn.query_row("SELECT id,version,digest,content_json FROM investigation_plan_revisions
        WHERE investigation_id=?1 ORDER BY version DESC LIMIT 1",[investigation_id],|r| {
        let body: String = r.get(3)?;
        let snapshot = serde_json::from_str(&body).map_err(|_| rusqlite::Error::InvalidQuery)?;
        Ok((r.get(0)?,r.get(1)?,r.get(2)?,snapshot))
    }).optional().map_err(|_| storage_error())
}

fn digest(snapshot: &Snapshot) -> Result<String> {
    let body = serde_json::to_vec(snapshot).map_err(|_| storage_error())?;
    Ok(format!("{:x}", Sha256::digest(body)))
}

fn key_valid(key: &str) -> bool {
    !key.is_empty() && key.len() <= 40 && key.bytes().all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
}

fn validate_input(input: &DraftInput, previous: Option<&Snapshot>) -> Result<()> {
    if input.schema_version != 1 || input.steps.is_empty() || input.steps.len() > MAX_PLAN_STEPS {
        return Err(error("invalid_plan", "Use a version 1 plan with 1–12 ordered steps."));
    }
    text(&input.reason, 4000, "invalid_plan")?;
    let existing: HashMap<&str, &AcceptedStep> = previous.into_iter().flat_map(|p| p.steps.iter())
        .map(|step| (step.step_id.as_str(),step)).collect();
    let mut seen = HashSet::new();
    let mut reused = HashSet::new();
    for step in &input.steps {
        if !key_valid(&step.key) || !seen.insert(step.key.as_str()) {
            return Err(error("invalid_plan", "Plan step keys must be unique short identifiers."));
        }
        text(&step.title, 120, "invalid_plan")?;
        text(&step.description, 4000, "invalid_plan")?;
        if let Some(id) = &step.step_id {
            if !existing.contains_key(id.as_str()) || !reused.insert(id.as_str()) {
                return Err(error("invalid_plan", "A reused step must occur once in the current plan."));
            }
        }
        let mut dependencies = HashSet::new();
        for dependency in &step.depends_on {
            if dependency == &step.key || !seen.contains(dependency.as_str()) || !dependencies.insert(dependency) {
                return Err(error("invalid_dependency", "Dependencies must be unique earlier steps in this plan."));
            }
        }
    }
    Ok(())
}

pub(crate) fn create(project: &Path, project_id: &str, title: &str, objective_text: &str) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let actual: String = tx.query_row("SELECT id FROM project LIMIT 1", [], |r| r.get(0)).map_err(|_| storage_error())?;
    if actual != project_id { return Err(error("project_changed", "The active project changed.")); }
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM conversations WHERE project_id=?1", [project_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if count >= crate::conversation::MAX_CONVERSATIONS {
        return Err(error("conversation_limit", "This project has reached its conversation limit."));
    }
    let investigation_id = insert(&tx, title, objective_text)?;
    let conversation_id = Uuid::new_v4().to_string();
    let timestamp = now();
    tx.execute("INSERT INTO conversations(id,project_id,investigation_id,title,created_at,updated_at)
        VALUES(?1,?2,?3,?4,?5,?5)", params![conversation_id,project_id,investigation_id,title,timestamp])
        .map_err(|_| storage_error())?;
    tx.execute("INSERT INTO investigation_plans(conversation_id,investigation_id,active,created_at) VALUES(?1,?2,1,?3)",
        params![conversation_id,investigation_id,timestamp]).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    get(project, project_id, &conversation_id)
}

pub(crate) fn create_in_conversation(project: &Path, project_id: &str, conversation_id: &str,
    title: &str, objective_text: &str) -> Result<String> {
    create_in_conversation_with_message(project,project_id,conversation_id,title,objective_text,None)
}

pub(crate) fn create_in_conversation_with_message(project: &Path, project_id: &str, conversation_id: &str,
    title: &str, objective_text: &str, message_id: Option<&str>) -> Result<String> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let belongs: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND project_id=?2)",
        params![conversation_id,project_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if !belongs { return Err(error("conversation_missing", "This conversation is not in the active project.")); }
    if let Some(message_id) = message_id {
        let existing: Option<(String,String,String)> = tx.query_row("SELECT p.investigation_id,m.conversation_id,m.body
            FROM investigation_plans p JOIN conversation_messages m ON m.id=p.origin_turn_id
            WHERE p.origin_turn_id=?1",[message_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
            .optional().map_err(|_| storage_error())?;
        if let Some((investigation,owner,body)) = existing {
            if owner != conversation_id || body != objective_text {
                return Err(error("conversation_message_conflict", "That message ID is already in use."));
            }
            return Ok(investigation);
        }
    }
    let occupied: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plans WHERE conversation_id=?1 AND active=1)",
        [conversation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if occupied { return Err(error("investigation_active", "Finish the current planned investigation first.")); }
    let investigation_id = insert(&tx,title,objective_text)?;
    if let Some(message_id) = message_id {
        crate::conversation::record_investigation_objective(&tx,project_id,conversation_id,message_id,objective_text)?;
    }
    tx.execute("INSERT INTO investigation_plans(investigation_id,conversation_id,active,created_at,origin_turn_id)
        VALUES(?1,?2,1,?3,?4)", params![investigation_id,conversation_id,now(),message_id])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(investigation_id)
}

// Host-only; the conversation-scoped command is intentionally not redirected here.
#[allow(dead_code)]
pub(crate) fn archive_in_conversation(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<()> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let owned: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plans p
        JOIN conversations c ON c.id=p.conversation_id AND c.project_id=?1
        JOIN investigations i ON i.id=p.investigation_id AND i.project_id=c.project_id
        WHERE p.conversation_id=?2 AND p.investigation_id=?3 AND p.active=1)",
        params![project_id,conversation_id,investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if !owned { return Err(error("plan_missing", "This is not the active planned investigation.")); }
    ensure_editable(&tx,investigation_id)?;
    let timestamp = now();
    tx.execute("UPDATE investigations SET status='archived',updated_at=?1 WHERE id=?2",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigation_plans SET active=0,ended_at=?1 WHERE investigation_id=?2 AND active=1",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())
}

pub(crate) fn get(project: &Path, project_id: &str, conversation_id: &str) -> Result<PlanState> {
    let conn = db(project)?;
    let investigation_id = owner(&conn,project_id,conversation_id)?;
    drop(conn);
    get_for(project,project_id,conversation_id,&investigation_id)
}

pub(crate) fn list_for_conversation(project: &Path, project_id: &str,
    conversation_id: &str) -> Result<Vec<PlanHeader>> {
    let conn = db(project)?;
    let belongs: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM conversations
        WHERE id=?1 AND project_id=?2)",params![conversation_id,project_id],|r|r.get(0))
        .map_err(|_| storage_error())?;
    if !belongs { return Err(error("conversation_missing","This conversation is not in the active project.")); }
    let mut stmt = conn.prepare("SELECT p.investigation_id,i.title,i.objective,i.status,
        p.active,p.created_at,p.ended_at FROM investigation_plans p
        JOIN investigations i ON i.id=p.investigation_id AND i.project_id=?2
        WHERE p.conversation_id=?1 ORDER BY p.created_at,p.investigation_id")
        .map_err(|_| storage_error())?;
    let plans = stmt.query_map(params![conversation_id,project_id],|r| {
        let status: String = r.get(3)?;
        Ok(PlanHeader { schema_version:1, investigation_id:r.get(0)?,title:r.get(1)?,
            objective:r.get(2)?,status:serde_json::from_str(&format!("\"{status}\""))
                .map_err(|_| rusqlite::Error::InvalidQuery)?,active:r.get(4)?,
            created_at:r.get(5)?,ended_at:r.get(6)? })
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<_>>().map_err(|_| storage_error())?;
    Ok(plans)
}

pub(crate) fn get_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<PlanState> {
    let conn = db(project)?;
    require_plan_owner(&conn,project_id,conversation_id,investigation_id)?;
    let investigation_status: String = conn.query_row("SELECT status FROM investigations WHERE id=?1",
        [&investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    let investigation_status: InvestigationStatus = serde_json::from_str(&format!("\"{investigation_status}\""))
        .map_err(|_| storage_error())?;
    let (objective,objective_revision_id) = objective(&conn,&investigation_id)?;
    let mut drafts = conn.prepare("SELECT id,status,objective_revision_id,content_json,created_at,decided_at,source,origin_turn_id
        FROM investigation_plan_drafts WHERE conversation_id=?1 AND investigation_id=?2 ORDER BY created_at,id")
        .map_err(|_| storage_error())?;
    let drafts = drafts.query_map(params![conversation_id,investigation_id], |r| {
        let body: String = r.get(3)?;
        let status: String = r.get(1)?;
        Ok(PlanDraft { id:r.get(0)?, source:r.get(6)?, origin_turn_id:r.get(7)?, status:draft_status(&status)?, objective_revision_id:r.get(2)?,
            input:serde_json::from_str(&body).map_err(|_| rusqlite::Error::InvalidQuery)?,
            created_at:r.get(4)?, decided_at:r.get(5)? })
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    let mut revisions = conn.prepare("SELECT id,version,digest,objective_revision_id,content_json,created_at
        FROM investigation_plan_revisions WHERE conversation_id=?1 AND investigation_id=?2 ORDER BY version")
        .map_err(|_| storage_error())?;
    let mut revisions = revisions.query_map(params![conversation_id,investigation_id], |r| {
        let body: String = r.get(4)?;
        let snapshot: Snapshot = serde_json::from_str(&body).map_err(|_| rusqlite::Error::InvalidQuery)?;
        Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,snapshot.steps,r.get(5)?))
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    let last = revisions.len().saturating_sub(1);
    let revisions: Vec<PlanRevision> = revisions.drain(..).enumerate().map(|(index,(id,version,digest,objective_revision_id,steps,created_at))|
        PlanRevision { id,version,digest,objective_revision_id,steps,created_at,
            status:if index == last { RevisionStatus::Accepted } else { RevisionStatus::Superseded } }).collect();
    let objective_stale = revisions.last().is_some_and(|r| r.objective_revision_id != objective_revision_id);
    let steps_used = conn.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    let model_requests_used = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1",
        [&investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    let recommendations = list_recommendations(&conn,conversation_id,investigation_id)?;
    let syntheses = list_syntheses(&conn,conversation_id,investigation_id)?;
    Ok(PlanState { schema_version:1, conversation_id:conversation_id.to_owned(), investigation_id:investigation_id.into(), investigation_status, objective, objective_revision_id,
        objective_stale, model_requests_used, model_requests_limit:MAX_MODEL_REQUESTS, steps_used,
        steps_limit:MAX_PLAN_STEPS, revisions_limit:MAX_PLAN_REVISIONS, drafts, revisions, recommendations, syntheses })
}

pub(crate) fn propose(project: &Path, project_id: &str, conversation_id: &str, input: DraftInput) -> Result<PlanState> {
    let conn = db(project)?;
    let investigation_id = owner(&conn,project_id,conversation_id)?;
    drop(conn);
    propose_for(project,project_id,conversation_id,&investigation_id,input)
}

pub(crate) fn propose_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str, input: DraftInput) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    require_plan_owner(&tx,project_id,conversation_id,investigation_id)?;
    ensure_editable(&tx,&investigation_id)?;
    require_active_owner(&tx,project_id,conversation_id,investigation_id)?;
    let (_,objective_revision_id) = objective(&tx,&investigation_id)?;
    let current = current_for_investigation(&tx,investigation_id)?;
    if input.expected_plan_digest.as_deref() != current.as_ref().map(|c| c.2.as_str()) {
        return Err(error("plan_changed", "The accepted plan changed. Review it again."));
    }
    validate_input(&input,current.as_ref().map(|c| &c.3))?;
    let timestamp = now();
    tx.execute("UPDATE investigation_plan_drafts SET status='superseded',decided_at=?1
        WHERE investigation_id=?2 AND status='proposed'", params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    let body = serde_json::to_string(&input).map_err(|_| storage_error())?;
    tx.execute("INSERT INTO investigation_plan_drafts(id,investigation_id,conversation_id,objective_revision_id,base_digest,content_json,status,created_at)
        VALUES(?1,?2,?3,?4,?5,?6,'proposed',?7)",
        params![Uuid::new_v4().to_string(),investigation_id,conversation_id,objective_revision_id,input.expected_plan_digest,body,timestamp])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    get_for(project,project_id,conversation_id,investigation_id)
}

pub(crate) fn propose_model_in_tx(conn: &Connection, project_id: &str, conversation_id: &str,
    turn_id: &str, binding: &RequestBinding, input: DraftInput) -> Result<String> {
    let investigation_id = &binding.investigation_id;
    require_active_owner(conn,project_id,conversation_id,investigation_id)?;
    let purpose: String = conn.query_row("SELECT purpose FROM investigation_plan_requests WHERE turn_id=?1
        AND conversation_id=?2 AND investigation_id=?3",params![turn_id,conversation_id,investigation_id],
        |r|r.get(0)).map_err(|_| error("plan_turn_unbound","The draft has no planned request grant."))?;
    if !matches!(purpose.as_str(),"plan"|"progress") {
        return Err(error("plan_turn_unbound","This turn cannot propose a plan."));
    }
    require_bound_request(conn,project_id,conversation_id,turn_id,investigation_id,&purpose,
        binding.plan_revision_id.as_deref(),binding.plan_digest.as_deref())?;
    let (objective_text, objective_revision_id) = objective(conn, &investigation_id)?;
    let current = current_for_investigation(conn, investigation_id)?;
    if current.as_ref().is_some_and(|item| item.1 >= MAX_PLAN_REVISIONS) {
        return Err(error("plan_revision_limit", "This plan reached its 16-revision limit."));
    }
    if objective_text != binding.objective || objective_revision_id != binding.objective_revision_id ||
        current.as_ref().map(|item| item.0.as_str()) != binding.plan_revision_id.as_deref() ||
        current.as_ref().map(|item| item.2.as_str()) != binding.plan_digest.as_deref() ||
        input.expected_plan_digest.as_deref() != binding.plan_digest.as_deref() {
        return Err(error("plan_changed", "The objective or accepted plan changed. Review a fresh disclosure."));
    }
    let status: String = conn.query_row("SELECT status FROM investigations WHERE id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if !matches!(status.as_str(), "draft" | "active" | "awaiting_review") {
        return Err(error("investigation_inactive", "This investigation can no longer receive plan drafts."));
    }
    let active_steps: i64 = conn.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1 AND run_status IN ('authorized','running','cancel_requested')",
        [&investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if active_steps > 0 { return Err(error("step_busy", "Finish active analysis before proposing a new plan.")); }
    validate_input(&input, current.as_ref().map(|item| &item.3))?;
    let used: i64 = conn.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1", [&investigation_id], |r| r.get(0))
        .map_err(|_| storage_error())?;
    if used + input.steps.iter().filter(|step| step.step_id.is_none()).count() as i64 > MAX_PLAN_STEPS as i64 {
        return Err(error("plan_step_limit", "This investigation reached its 12-step lifetime limit."));
    }
    let timestamp = now();
    conn.execute("UPDATE investigation_plan_drafts SET status='superseded',decided_at=?1 WHERE investigation_id=?2 AND status='proposed'",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    let body = serde_json::to_string(&input).map_err(|_| storage_error())?;
    let draft_id = Uuid::new_v4().to_string();
    conn.execute("INSERT INTO investigation_plan_drafts(id,investigation_id,conversation_id,objective_revision_id,base_digest,content_json,status,created_at,source,origin_turn_id)
        VALUES(?1,?2,?3,?4,?5,?6,'proposed',?7,'model',?8)",
        params![draft_id,investigation_id,conversation_id,objective_revision_id,input.expected_plan_digest,body,timestamp,turn_id])
        .map_err(|_| storage_error())?;
    Ok(draft_id)
}

pub(crate) fn decide(project: &Path, project_id: &str, conversation_id: &str, draft_id: &str, accept: bool) -> Result<PlanState> {
    let conn = db(project)?;
    let investigation_id = owner(&conn,project_id,conversation_id)?;
    drop(conn);
    decide_for(project,project_id,conversation_id,&investigation_id,draft_id,accept)
}

pub(crate) fn decide_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str, draft_id: &str, accept: bool) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    require_active_owner(&tx,project_id,conversation_id,investigation_id)?;
    ensure_editable(&tx,&investigation_id)?;
    let (body,base_digest,draft_objective,status): (String,Option<String>,String,String) = tx.query_row(
        "SELECT content_json,base_digest,objective_revision_id,status FROM investigation_plan_drafts
         WHERE id=?1 AND conversation_id=?2 AND investigation_id=?3", params![draft_id,conversation_id,investigation_id],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))
        .optional().map_err(|_| storage_error())?
        .ok_or_else(|| error("plan_draft_missing", "This draft is not in the selected conversation."))?;
    if status != "proposed" { return Err(error("plan_draft_decided", "This draft was already decided or superseded.")); }
    if accept { require_recommendation_for_artifact(&tx,project_id,conversation_id,"draft_id",draft_id)?; }
    let current = current_for_investigation(&tx,investigation_id)?;
    if base_digest.as_deref() != current.as_ref().map(|c| c.2.as_str()) {
        return Err(error("plan_changed", "The accepted plan changed. Review this draft again."));
    }
    let (_,objective_revision_id) = objective(&tx,&investigation_id)?;
    if draft_objective != objective_revision_id {
        return Err(error("objective_changed", "The objective changed. Prepare a new plan draft."));
    }
    let timestamp = now();
    if !accept {
        tx.execute("UPDATE investigation_plan_drafts SET status='rejected',decided_at=?1 WHERE id=?2",
            params![timestamp,draft_id]).map_err(|_| storage_error())?;
    } else {
        let input: DraftInput = serde_json::from_str(&body).map_err(|_| storage_error())?;
        validate_input(&input,current.as_ref().map(|c| &c.3))?;
        let version = current.as_ref().map_or(1,|c| c.1+1);
        if version > MAX_PLAN_REVISIONS { return Err(error("plan_revision_limit", "This plan reached its 16-revision limit.")); }
        let existing_count: i64 = tx.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1", [&investigation_id], |r| r.get(0))
            .map_err(|_| storage_error())?;
        let new_count = input.steps.iter().filter(|step| step.step_id.is_none()).count() as i64;
        if existing_count + new_count > MAX_PLAN_STEPS as i64 {
            return Err(error("plan_step_limit", "This investigation reached its 12-step lifetime limit."));
        }
        let mut keys = HashMap::new();
        for step in &input.steps {
            keys.insert(step.key.clone(),step.step_id.clone().unwrap_or_else(|| Uuid::new_v4().to_string()));
        }
        let steps: Vec<AcceptedStep> = input.steps.iter().map(|step| AcceptedStep {
            step_id:keys[&step.key].clone(), title:step.title.trim().to_owned(),
            description:step.description.trim().to_owned(),
            depends_on_step_ids:step.depends_on.iter().map(|key| keys[key].clone()).collect(),
        }).collect();
        let snapshot = Snapshot { schema_version:1, investigation_id:investigation_id.to_string(),
            objective_revision_id:objective_revision_id.clone(), steps };
        // A completed step is immutable and cannot disappear from an accepted plan.
        if let Some((_,_,_,previous)) = &current {
            for old in &previous.steps {
                let status: String = tx.query_row("SELECT COALESCE(run_status,status) FROM plan_steps WHERE id=?1", [&old.step_id], |r| r.get(0))
                    .map_err(|_| storage_error())?;
                if status == "succeeded" && !snapshot.steps.iter().any(|step| step.step_id == old.step_id &&
                    step.title == old.title && step.description == old.description && step.depends_on_step_ids == old.depends_on_step_ids) {
                    return Err(error("completed_step", "Completed steps and their dependencies remain historical."));
                }
            }
        }
        let digest = digest(&snapshot)?;
        let revision_id = Uuid::new_v4().to_string();
        let snapshot_json = serde_json::to_string(&snapshot).map_err(|_| storage_error())?;
        // Reassign every existing position before projecting the new order. Retired rows remain inspectable.
        tx.execute("UPDATE plan_steps SET position=position+10000 WHERE investigation_id=?1", [&investigation_id])
            .map_err(|_| storage_error())?;
        let mut retained = HashSet::new();
        for (position,step) in snapshot.steps.iter().enumerate() {
            retained.insert(step.step_id.as_str());
            if input.steps[position].step_id.is_some() {
                tx.execute("UPDATE plan_steps SET position=?1,title=?2,description=?3,updated_at=?4 WHERE id=?5 AND investigation_id=?6",
                    params![position as i64,step.title,step.description,timestamp,step.step_id,investigation_id])
                    .map_err(|_| storage_error())?;
            } else {
                tx.execute("INSERT INTO plan_steps(id,investigation_id,position,title,description,status,created_at,updated_at)
                    VALUES(?1,?2,?3,?4,?5,'proposed',?6,?6)",
                    params![step.step_id,investigation_id,position as i64,step.title,step.description,timestamp])
                    .map_err(|_| storage_error())?;
            }
            record_step_revision(&tx,&step.step_id,&timestamp)?;
        }
        let mut old = tx.prepare("SELECT id FROM plan_steps WHERE investigation_id=?1 AND position>=10000 ORDER BY position")
            .map_err(|_| storage_error())?;
        let retired: Vec<String> = old.query_map([&investigation_id], |r| r.get(0)).map_err(|_| storage_error())?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
        drop(old);
        for (index,id) in retired.iter().enumerate() {
            if retained.contains(id.as_str()) { continue; }
            tx.execute("UPDATE plan_steps SET position=?1,status='cancelled',run_status=NULL,authorization_id=NULL,
                authorized_dataset_id=NULL,authorized_fingerprint=NULL,authorized_request_json=NULL,updated_at=?2 WHERE id=?3",
                params![(snapshot.steps.len()+index) as i64,timestamp,id]).map_err(|_| storage_error())?;
        }
        tx.execute("INSERT INTO investigation_plan_revisions(id,investigation_id,conversation_id,version,digest,objective_revision_id,content_json,created_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![revision_id,investigation_id,conversation_id,version,digest,objective_revision_id,snapshot_json,timestamp])
            .map_err(|_| storage_error())?;
        tx.execute("UPDATE investigation_plan_drafts SET status='accepted',decided_at=?1,accepted_revision_id=?2 WHERE id=?3",
            params![timestamp,revision_id,draft_id]).map_err(|_| storage_error())?;
        tx.execute("UPDATE investigation_recommendations SET status='invalidated',decided_at=?1
            WHERE investigation_id=?2 AND status='pending' AND revision_id<>?3",
            params![timestamp,investigation_id,revision_id]).map_err(|_| storage_error())?;
        update_ready_steps_for(&tx,project_id,conversation_id,investigation_id)?;
        touch(&tx,&investigation_id,&timestamp)?;
    }
    tx.commit().map_err(|_| storage_error())?;
    get_for(project,project_id,conversation_id,investigation_id)
}

pub(crate) fn cancel_draft(project: &Path, project_id: &str, conversation_id: &str, draft_id: &str) -> Result<PlanState> {
    let conn = db(project)?;
    let investigation_id = owner(&conn,project_id,conversation_id)?;
    drop(conn);
    cancel_draft_for(project,project_id,conversation_id,&investigation_id,draft_id)
}

pub(crate) fn cancel_draft_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str, draft_id: &str) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    require_active_owner(&tx,project_id,conversation_id,investigation_id)?;
    let changed = tx.execute("UPDATE investigation_plan_drafts SET status='cancelled',decided_at=?1
        WHERE id=?2 AND conversation_id=?3 AND investigation_id=?4 AND status='proposed'",
        params![now(),draft_id,conversation_id,investigation_id])
        .map_err(|_| storage_error())?;
    if changed != 1 { return Err(error("plan_draft_decided", "This draft is no longer cancellable.")); }
    tx.commit().map_err(|_| storage_error())?;
    get_for(project,project_id,conversation_id,investigation_id)
}

pub(crate) fn cancel(project: &Path, project_id: &str, conversation_id: &str) -> Result<PlanState> {
    let conn = db(project)?;
    let investigation_id = owner(&conn,project_id,conversation_id)?;
    drop(conn);
    cancel_for(project,project_id,conversation_id,&investigation_id)
}

pub(crate) fn cancel_for(project: &Path, project_id: &str, conversation_id: &str,
    investigation_id: &str) -> Result<PlanState> {
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    require_active_owner(&tx,project_id,conversation_id,investigation_id)?;
    ensure_editable(&tx,&investigation_id)?;
    let timestamp = now();
    tx.execute("UPDATE investigation_plan_drafts SET status='cancelled',decided_at=?1
        WHERE investigation_id=?2 AND status='proposed'", params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigations SET status='archived',updated_at=?1 WHERE id=?2",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.execute("UPDATE investigation_plans SET active=0,ended_at=?1 WHERE investigation_id=?2 AND active=1",
        params![timestamp,investigation_id]).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    get_for(project,project_id,conversation_id,investigation_id)
}

pub(crate) fn is_managed(conn: &Connection, investigation_id: &str) -> Result<bool> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plans WHERE investigation_id=?1)",
        [investigation_id], |r| r.get(0)).map_err(|_| storage_error())
}

pub(super) fn require_unmanaged(conn: &Connection, investigation_id: &str) -> Result<()> {
    if is_managed(conn,investigation_id)? {
        return Err(error("plan_managed", "Change this step through a reviewed plan revision."));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn claim_request(tx: &Connection, conversation_id: &str, turn_id: &str) -> Result<()> {
    let plan_count: i64 = tx.query_row("SELECT COUNT(*) FROM investigation_plans WHERE conversation_id=?1",
        [conversation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if plan_count > 1 { return Err(error("plan_ambiguous", "This conversation needs explicit investigation authorization.")); }
    let investigation_id: Option<String> = tx.query_row("SELECT p.investigation_id FROM conversations c
        JOIN investigation_plans p ON p.investigation_id=c.investigation_id WHERE c.id=?1",
        [conversation_id], |r| r.get(0)).optional().map_err(|_| storage_error())?;
    let Some(investigation_id) = investigation_id else { return Ok(()); };
    let used: i64 = tx.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1",
        [&investigation_id], |r| r.get(0)).map_err(|_| storage_error())?;
    if used >= MAX_MODEL_REQUESTS { return Err(error("plan_request_limit", "This investigation reached its eight-request model limit.")); }
    tx.execute("INSERT INTO investigation_plan_requests(turn_id,investigation_id,conversation_id,created_at)
        VALUES(?1,?2,?3,?4)", params![turn_id,investigation_id,conversation_id,now()])
        .map_err(|_| storage_error())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn fixture() -> (PathBuf, PathBuf, String) {
        let root = std::env::temp_dir().join(format!("dataforge-plan-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Plan test", root.to_str().unwrap()).unwrap();
        (root, PathBuf::from(&state.project.path), state.project.id)
    }

    fn input(digest: Option<String>, steps: Vec<DraftStep>) -> DraftInput {
        DraftInput { schema_version:1, expected_plan_digest:digest, reason:"Analyst revision".into(), steps }
    }

    fn step(key: &str, id: Option<String>, deps: &[&str]) -> DraftStep {
        DraftStep { key:key.into(), step_id:id, title:format!("Study {key}"),
            description:format!("Measure {key}"), depends_on:deps.iter().map(|s| (*s).into()).collect() }
    }

    fn restore_v27_layout(conn: &Connection) {
        conn.pragma_update(None,"foreign_keys",false).unwrap();
        remove_owner_guards_for_legacy_fixture(conn);
        conn.execute_batch("CREATE TABLE old_plans (
                conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
                investigation_id TEXT NOT NULL UNIQUE REFERENCES investigations(id), created_at TEXT NOT NULL);
            INSERT INTO old_plans SELECT conversation_id,investigation_id,created_at FROM investigation_plans;
            CREATE TABLE old_drafts (
                id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES investigation_plans(conversation_id) ON DELETE CASCADE,
                objective_revision_id TEXT NOT NULL REFERENCES investigation_objectives(id),
                base_digest TEXT, content_json TEXT NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('proposed','accepted','rejected','cancelled','superseded')),
                created_at TEXT NOT NULL, decided_at TEXT, accepted_revision_id TEXT,
                source TEXT NOT NULL DEFAULT 'analyst', origin_turn_id TEXT REFERENCES conversation_turns(id));
            INSERT INTO old_drafts SELECT id,conversation_id,objective_revision_id,base_digest,content_json,
                status,created_at,decided_at,accepted_revision_id,source,origin_turn_id FROM investigation_plan_drafts;
            CREATE TABLE old_revisions (
                id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES investigation_plans(conversation_id) ON DELETE CASCADE,
                version INTEGER NOT NULL CHECK(version > 0), digest TEXT NOT NULL,
                objective_revision_id TEXT NOT NULL REFERENCES investigation_objectives(id),
                content_json TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(conversation_id,version));
            INSERT INTO old_revisions SELECT id,conversation_id,version,digest,objective_revision_id,content_json,created_at
                FROM investigation_plan_revisions;
            DROP TABLE investigation_plan_drafts; DROP TABLE investigation_plan_revisions; DROP TABLE investigation_plans;
            ALTER TABLE old_plans RENAME TO investigation_plans;
            ALTER TABLE old_drafts RENAME TO investigation_plan_drafts;
            ALTER TABLE old_revisions RENAME TO investigation_plan_revisions;
            PRAGMA user_version=27;").unwrap();
        conn.pragma_update(None,"foreign_keys",true).unwrap();
    }

    #[test]
    fn schema_27_migrates_existing_plan_history_and_request_budget() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Legacy","Measure totals").unwrap();
        let proposed = propose(&project,&pid,&plan.conversation_id,input(None,vec![step("a",None,&[])])).unwrap();
        let accepted = decide(&project,&pid,&plan.conversation_id,&proposed.drafts[0].id,true).unwrap();
        let old_revision = accepted.revisions[0].id.clone();
        let old_digest = accepted.revisions[0].digest.clone();
        let conn = db(&project).unwrap();
        let turn_id = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,1,'failed',?3,?3)",params![turn_id,plan.conversation_id,now()]).unwrap();
        claim_request(&conn,&plan.conversation_id,&turn_id).unwrap();
        let execution_id = Uuid::new_v4().to_string();
        let evidence_id = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES(?1,?2,'','hash','rows','{}',?3,'succeeded',1)",params![execution_id,pid,now()]).unwrap();
        conn.execute("INSERT INTO investigation_evidence(id,investigation_id,execution_id,created_at)
            VALUES(?1,?2,?3,?4)",params![evidence_id,plan.investigation_id,execution_id,now()]).unwrap();
        restore_v27_layout(&conn);
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let reopened = get(&project,&pid,&plan.conversation_id).unwrap();
        assert_eq!(reopened.investigation_id,plan.investigation_id);
        assert_eq!(reopened.revisions[0].id,old_revision);
        assert_eq!(reopened.revisions[0].digest,old_digest);
        assert_eq!(reopened.model_requests_used,1);
        let conn = db(&project).unwrap();
        let preserved: (String,String) = conn.query_row("SELECT investigation_id,execution_id FROM investigation_evidence WHERE id=?1",
            [&evidence_id],|r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(preserved,(plan.investigation_id.clone(),execution_id));
        let owner: (String,i64) = conn.query_row("SELECT investigation_id,active FROM investigation_plans WHERE conversation_id=?1",
            [&plan.conversation_id], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(owner,(plan.investigation_id,1));
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(),crate::SCHEMA_VERSION);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_29_preserves_claims_and_permits_synthesis_without_operation_authority() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Legacy","Study regional sales").unwrap();
        let chat = &plan.conversation_id;
        let owner = &plan.investigation_id;
        let draft = propose(&project,&pid,chat,input(None,vec![step("a",None,&[])])).unwrap();
        let accepted = decide(&project,&pid,chat,&draft.drafts[0].id,true).unwrap();
        let revision = &accepted.revisions[0];
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE investigation_syntheses;
            ALTER TABLE investigation_plan_requests DROP COLUMN purpose;
            ALTER TABLE investigation_plan_requests ADD COLUMN purpose TEXT CHECK(purpose IN ('plan','step_proposal','progress'));
            PRAGMA user_version=29;").unwrap();
        let progress = Uuid::new_v4().to_string();
        let synthesis = Uuid::new_v4().to_string();
        for (sequence,turn) in [(1,&progress),(2,&synthesis)] {
            conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
                VALUES(?1,?2,?3,'running',?4,?4)",params![turn,chat,sequence,now()]).unwrap();
            if sequence == 1 {
                claim_bound_request(&conn,&pid,chat,turn,owner,"progress",
                    Some(&revision.id),Some(&revision.digest),&"a".repeat(64)).unwrap();
                conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1",[turn]).unwrap();
            }
        }
        drop(conn);
        let conn = db(&project).unwrap();
        require_bound_request(&conn,&pid,chat,&progress,owner,"progress",Some(&revision.id),Some(&revision.digest)).unwrap();
        let hash: String = conn.query_row("SELECT payload_hash FROM investigation_plan_requests WHERE turn_id=?1",
            [&progress],|r| r.get(0)).unwrap();
        assert_eq!(hash,"a".repeat(64));
        claim_bound_request(&conn,&pid,chat,&synthesis,owner,"synthesis",
            Some(&revision.id),Some(&revision.digest),&"b".repeat(64)).unwrap();
        assert!(require_new_artifact_turn(&conn,&pid,chat,&synthesis,owner,&revision.id,&revision.digest).is_err());
        let reopened = get_for(&project,&pid,chat,owner).unwrap();
        assert_eq!(reopened.model_requests_used,2);
        assert!(reopened.syntheses.is_empty());
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_28_adds_request_bindings_without_resetting_history() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Legacy","A").unwrap();
        let conn = db(&project).unwrap();
        let turn = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,1,'failed',?3,?3)",params![turn,plan.conversation_id,now()]).unwrap();
        claim_request(&conn,&plan.conversation_id,&turn).unwrap();
        conn.execute_batch("ALTER TABLE investigation_plan_requests DROP COLUMN purpose;
            ALTER TABLE investigation_plan_requests DROP COLUMN revision_id;
            ALTER TABLE investigation_plan_requests DROP COLUMN revision_digest;
            ALTER TABLE investigation_plan_requests DROP COLUMN payload_hash;
            PRAGMA user_version=28;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let conn = db(&project).unwrap();
        let preserved: (String,Option<String>) = conn.query_row("SELECT investigation_id,purpose
            FROM investigation_plan_requests WHERE turn_id=?1",[&turn],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(preserved,(plan.investigation_id,None));
        assert_eq!(require_artifact_turn(&conn,&pid,&plan.conversation_id,&turn,&preserved.0,
            "revision","digest").unwrap_err().code,"plan_turn_unbound");
        assert_eq!(require_new_artifact_turn(&conn,&pid,&plan.conversation_id,&turn,&preserved.0,
            "revision","digest").unwrap_err().code,"plan_turn_unbound");
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(),crate::SCHEMA_VERSION);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_rejects_ambiguous_ownership_without_advancing_version() {
        let (root,project,pid) = fixture();
        let first = create(&project,&pid,"First","A").unwrap();
        let other = crate::investigation::create(&project,"Other","B").unwrap();
        let conn = db(&project).unwrap();
        restore_v27_layout(&conn);
        conn.execute("UPDATE investigation_plans SET investigation_id=?1 WHERE conversation_id=?2",
            params![other.summary.id,first.conversation_id]).unwrap();
        drop(conn);
        assert_eq!(crate::open_project_inner(project.to_str().unwrap()).unwrap_err().code,"invalid_project");
        let conn = Connection::open(crate::db_path(&project)).unwrap();
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(),27);
        assert!(conn.prepare("SELECT active FROM investigation_plans").is_err());
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_rejects_a_request_bound_to_another_conversation() {
        let (root,project,pid) = fixture();
        let first = create(&project,&pid,"First","A").unwrap();
        let second = create(&project,&pid,"Second","B").unwrap();
        let conn = db(&project).unwrap();
        let turn_id = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,1,'failed',?3,?3)",params![turn_id,second.conversation_id,now()]).unwrap();
        conn.execute("INSERT INTO investigation_plan_requests(turn_id,investigation_id,conversation_id,created_at)
            VALUES(?1,?2,?3,?4)",params![turn_id,first.investigation_id,first.conversation_id,now()]).unwrap();
        restore_v27_layout(&conn);
        drop(conn);
        assert_eq!(crate::open_project_inner(project.to_str().unwrap()).unwrap_err().code,"invalid_project");
        let conn = Connection::open(crate::db_path(&project)).unwrap();
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(),27);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn one_active_plan_and_multiple_histories_survive_reopen_without_legacy_authority() {
        let (root,project,pid) = fixture();
        let conversation = serde_json::to_value(crate::conversation::create(&project,&pid).unwrap()).unwrap()
            ["id"].as_str().unwrap().to_owned();
        let first = create_in_conversation(&project,&pid,&conversation,"First","A").unwrap();
        assert_eq!(create_in_conversation(&project,&pid,&conversation,"Duplicate","B").unwrap_err().code,
            "investigation_active");
        assert_eq!(archive_in_conversation(&project,"wrong-project",&conversation,&first).unwrap_err().code,
            "plan_missing");
        archive_in_conversation(&project,&pid,&conversation,&first).unwrap();
        let second = create_in_conversation(&project,&pid,&conversation,"Second","B").unwrap();
        archive_in_conversation(&project,&pid,&conversation,&second).unwrap();
        let third = create_in_conversation(&project,&pid,&conversation,"Third","C").unwrap();
        let conn = db(&project).unwrap();
        for investigation_id in [&first,&second] {
            let objective_revision_id: String = conn.query_row("SELECT id FROM investigation_objectives
                WHERE investigation_id=?1 ORDER BY version DESC LIMIT 1",[investigation_id],|r|r.get(0)).unwrap();
            let snapshot = Snapshot { schema_version:1, investigation_id:investigation_id.to_string(),
                objective_revision_id:objective_revision_id.clone(), steps:vec![AcceptedStep {
                    step_id:Uuid::new_v4().to_string(), title:"Historical step".into(),
                    description:"Retained result".into(), depends_on_step_ids:vec![] }] };
            conn.execute("INSERT INTO investigation_plan_revisions
                (id,investigation_id,conversation_id,version,digest,objective_revision_id,content_json,created_at)
                VALUES(?1,?2,?3,1,?4,?5,?6,?7)",params![Uuid::new_v4().to_string(),investigation_id,
                    conversation,digest(&snapshot).unwrap(),objective_revision_id,
                    serde_json::to_string(&snapshot).unwrap(),now()]).unwrap();
        }
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plans WHERE conversation_id=?1",
            [&conversation], |r| r.get(0)).unwrap();
        assert_eq!(count,3);
        let active: String = conn.query_row("SELECT investigation_id FROM investigation_plans
            WHERE conversation_id=?1 AND active=1", [&conversation], |r| r.get(0)).unwrap();
        assert_eq!(active,third);
        let other = crate::investigation::create(&project,"Conflict","D").unwrap();
        assert!(conn.execute("INSERT INTO investigation_plans(investigation_id,conversation_id,active,created_at)
            VALUES(?1,?2,1,?3)",params![other.summary.id,conversation,now()]).is_err());
        let foreign_conversation = serde_json::to_value(crate::conversation::create(&project,&pid).unwrap()).unwrap()
            ["id"].as_str().unwrap().to_owned();
        let foreign_plan = create_in_conversation(&project,&pid,&foreign_conversation,"Foreign","D").unwrap();
        let foreign_objective: String = conn.query_row("SELECT id FROM investigation_objectives
            WHERE investigation_id=?1", [&foreign_plan], |r| r.get(0)).unwrap();
        assert!(conn.execute("INSERT INTO investigation_plan_revisions
            (id,investigation_id,conversation_id,version,digest,objective_revision_id,content_json,created_at)
            VALUES(?1,?2,?3,1,'wrong',?4,'{}',?5)",
            params![Uuid::new_v4().to_string(),foreign_plan,conversation,foreign_objective,now()]).is_err());
        assert_eq!(get(&project,&pid,&conversation).unwrap_err().code,"plan_missing");
        assert_eq!(claim_request(&conn,&conversation,"unclaimed").unwrap_err().code,"plan_ambiguous");
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let conn = db(&project).unwrap();
        let history: Vec<(String,i64)> = conn.prepare("SELECT investigation_id,active FROM investigation_plans
            WHERE conversation_id=?1 ORDER BY created_at,investigation_id").unwrap()
            .query_map([&conversation],|r| Ok((r.get(0)?,r.get(1)?))).unwrap()
            .map(|row| row.unwrap()).collect();
        assert_eq!(history.len(),3);
        assert_eq!(history.iter().filter(|(_,active)| *active==1).count(),1);
        assert!(history.iter().any(|(id,active)| id==&first && *active==0));
        assert!(history.iter().any(|(id,active)| id==&second && *active==0));
        let revisions: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_revisions
            WHERE conversation_id=?1 AND version=1",[&conversation],|r|r.get(0)).unwrap();
        assert_eq!(revisions,2);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scoped_plan_decisions_keep_two_histories_and_ordinary_owner_separate() {
        let (root,project,pid) = fixture();
        let chat = serde_json::to_value(crate::conversation::create(&project,&pid).unwrap()).unwrap();
        let conversation = chat["id"].as_str().unwrap();
        let ordinary_owner = chat["investigation_id"].as_str().unwrap();
        let first = create_in_conversation(&project,&pid,conversation,"First","Measure A").unwrap();
        assert_ne!(first,ordinary_owner);
        let draft = propose_for(&project,&pid,conversation,&first,input(None,vec![step("a",None,&[])])).unwrap();
        let draft_id = draft.drafts[0].id.clone();
        assert_eq!(decide_for(&project,&pid,conversation,ordinary_owner,&draft_id,true).unwrap_err().code,
            "plan_inactive");
        let accepted = decide_for(&project,&pid,conversation,&first,&draft_id,true).unwrap();
        assert_eq!(accepted.revisions.len(),1);
        archive_in_conversation(&project,&pid,conversation,&first).unwrap();
        let second = create_in_conversation(&project,&pid,conversation,"Second","Measure B").unwrap();
        assert_eq!(propose_for(&project,&pid,conversation,&first,input(None,vec![step("x",None,&[])]))
            .unwrap_err().code,"investigation_inactive");
        let draft = propose_for(&project,&pid,conversation,&second,input(None,vec![step("b",None,&[])])).unwrap();
        assert_eq!(decide_for(&project,&pid,conversation,&first,&draft.drafts[0].id,true).unwrap_err().code,
            "plan_inactive");
        decide_for(&project,&pid,conversation,&second,&draft.drafts[0].id,true).unwrap();
        let historical = get_for(&project,&pid,conversation,&first).unwrap();
        let current = get_for(&project,&pid,conversation,&second).unwrap();
        assert_eq!(historical.revisions.len(),1);
        assert_eq!(current.revisions.len(),1);
        assert_ne!(historical.revisions[0].id,current.revisions[0].id);
        assert_eq!(get(&project,&pid,conversation).unwrap_err().code,"plan_missing");
        let conn = db(&project).unwrap();
        let stored_owner: String = conn.query_row("SELECT investigation_id FROM conversations WHERE id=?1",
            [conversation],|r|r.get(0)).unwrap();
        assert_eq!(stored_owner,ordinary_owner);
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(get_for(&project,&pid,conversation,&first).unwrap().revisions.len(),1);
        assert_eq!(get_for(&project,&pid,conversation,&second).unwrap().revisions.len(),1);
        let history = list_for_conversation(&project,&pid,conversation).unwrap();
        assert_eq!(history.len(),2);
        assert!(history.iter().any(|item| item.investigation_id==first && !item.active));
        assert!(history.iter().any(|item| item.investigation_id==second && item.active));
        assert_eq!(list_for_conversation(&project,"wrong-project",conversation).unwrap_err().code,
            "conversation_missing");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn planned_completion_requires_synthesis_and_archive_releases_active_slot() {
        let (root,project,pid) = fixture();
        let chat = serde_json::to_value(crate::conversation::create(&project,&pid).unwrap()).unwrap();
        let conversation = chat["id"].as_str().unwrap();
        let first = create_in_conversation(&project,&pid,conversation,"First","Measure A").unwrap();
        let draft = propose_for(&project,&pid,conversation,&first,input(None,vec![step("a",None,&[])])).unwrap();
        decide_for(&project,&pid,conversation,&first,&draft.drafts[0].id,true).unwrap();
        let step_id = get_for(&project,&pid,conversation,&first).unwrap().revisions[0].steps[0].step_id.clone();
        let conn = db(&project).unwrap();
        conn.execute("UPDATE plan_steps SET run_status='succeeded' WHERE id=?1",[&step_id]).unwrap();
        drop(conn);
        let stale = get_for(&project,&pid,conversation,&first).unwrap().revisions[0].digest.clone();
        propose_for(&project,&pid,conversation,&first,input(Some(stale),vec![
            step("a",Some(step_id),&[]),step("b",None,&[])
        ])).unwrap();
        super::super::transition(&project,&first,InvestigationStatus::Active).unwrap();
        assert_eq!(super::super::transition(&project,&first,InvestigationStatus::Completed).unwrap_err().code,"synthesis_required");
        super::super::transition(&project,&first,InvestigationStatus::Archived).unwrap();
        let finished = get_for(&project,&pid,conversation,&first).unwrap();
        assert_eq!(finished.investigation_status,InvestigationStatus::Archived);
        assert_eq!(finished.drafts.last().unwrap().status,DraftStatus::Cancelled);
        let second = create_in_conversation(&project,&pid,conversation,"Second","Measure B").unwrap();
        assert_ne!(first,second);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bound_requests_isolate_investigations_revisions_and_ordinary_turns() {
        let (root,project,pid) = fixture();
        let conversation = serde_json::to_value(crate::conversation::create(&project,&pid).unwrap()).unwrap()
            ["id"].as_str().unwrap().to_owned();
        let other = serde_json::to_value(crate::conversation::create(&project,&pid).unwrap()).unwrap()
            ["id"].as_str().unwrap().to_owned();
        let first = create_in_conversation(&project,&pid,&conversation,"First","A").unwrap();
        let conn = db(&project).unwrap();
        let insert_turn = |cid: &str, sequence: i64| {
            let id = Uuid::new_v4().to_string();
            conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
                VALUES(?1,?2,?3,'running',?4,?4)",params![id,cid,sequence,now()]).unwrap();
            id
        };
        let hash = "a".repeat(64);
        let first_turn = insert_turn(&conversation,1);
        claim_bound_request(&conn,&pid,&conversation,&first_turn,&first,"plan",None,None,&hash).unwrap();
        assert_eq!(claim_bound_request(&conn,&pid,&conversation,&first_turn,&first,"plan",None,None,&hash)
            .unwrap_err().code,"plan_turn_claimed");
        assert_eq!(require_bound_request(&conn,&pid,&other,&first_turn,&first,"plan",None,None)
            .unwrap_err().code,"plan_inactive");
        let ordinary_turn = insert_turn(&conversation,2);
        assert_eq!(require_bound_request(&conn,&pid,&conversation,&ordinary_turn,&first,"plan",None,None)
            .unwrap_err().code,"plan_turn_unbound");
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1",
            [&first],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
        conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1",[&first_turn]).unwrap();
        archive_in_conversation(&project,&pid,&conversation,&first).unwrap();
        assert_eq!(require_bound_request(&conn,&pid,&conversation,&first_turn,&first,"plan",None,None)
            .unwrap_err().code,"plan_inactive");
        let second = create_in_conversation(&project,&pid,&conversation,"Second","B").unwrap();
        let objective_revision: String = conn.query_row("SELECT id FROM investigation_objectives
            WHERE investigation_id=?1 ORDER BY version DESC LIMIT 1",[&second],|r|r.get(0)).unwrap();
        let snapshot = Snapshot { schema_version:1, investigation_id:second.clone(),
            objective_revision_id:objective_revision.clone(),steps:vec![] };
        let revision = Uuid::new_v4().to_string();
        let revision_digest = digest(&snapshot).unwrap();
        conn.execute("INSERT INTO investigation_plan_revisions
            (id,investigation_id,conversation_id,version,digest,objective_revision_id,content_json,created_at)
            VALUES(?1,?2,?3,1,?4,?5,?6,?7)",params![revision,second,conversation,revision_digest,
                objective_revision,serde_json::to_string(&snapshot).unwrap(),now()]).unwrap();
        let second_turn = insert_turn(&conversation,3);
        assert_eq!(claim_bound_request(&conn,&pid,&conversation,&second_turn,&first,"plan",None,None,&hash)
            .unwrap_err().code,"plan_inactive");
        assert_eq!(claim_bound_request(&conn,&pid,&other,&second_turn,&second,"plan",Some(&revision),
            Some(&revision_digest),&hash).unwrap_err().code,"plan_inactive");
        assert_eq!(claim_bound_request(&conn,&pid,&conversation,&second_turn,&second,"plan",None,None,&hash)
            .unwrap_err().code,"plan_changed");
        claim_bound_request(&conn,&pid,&conversation,&second_turn,&second,"plan",Some(&revision),
            Some(&revision_digest),&hash).unwrap();
        require_bound_request(&conn,&pid,&conversation,&second_turn,&second,"plan",Some(&revision),
            Some(&revision_digest)).unwrap();
        conn.execute("UPDATE investigation_plan_revisions SET digest='changed' WHERE id=?1",[&revision]).unwrap();
        assert_eq!(require_bound_request(&conn,&pid,&conversation,&second_turn,&second,"plan",Some(&revision),
            Some(&revision_digest)).unwrap_err().code,"plan_changed");
        conn.execute("UPDATE investigation_plan_revisions SET digest=?1 WHERE id=?2",
            params![revision_digest,revision]).unwrap();
        conn.execute("UPDATE investigations SET status='completed' WHERE id=?1",[&second]).unwrap();
        assert_eq!(require_bound_request(&conn,&pid,&conversation,&second_turn,&second,"plan",Some(&revision),
            Some(&revision_digest)).unwrap_err().code,"plan_inactive");
        conn.execute("UPDATE investigations SET status='draft' WHERE id=?1",[&second]).unwrap();
        conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1",[&second_turn]).unwrap();
        archive_in_conversation(&project,&pid,&conversation,&second).unwrap();
        assert_eq!(require_bound_request(&conn,&pid,&conversation,&second_turn,&second,"plan",Some(&revision),
            Some(&revision_digest)).unwrap_err().code,"plan_inactive");
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_26_adds_durable_recommendations() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Progress","Find totals").unwrap();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE investigation_recommendations; PRAGMA user_version=26;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let state = get(&project,&pid,&plan.conversation_id).unwrap();
        assert!(state.recommendations.is_empty());
        let conn = db(&project).unwrap();
        assert!(conn.prepare("SELECT id FROM investigation_recommendations").is_ok());
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_24_drafts_migrate_with_analyst_provenance() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Study","Find totals").unwrap();
        propose(&project,&pid,&plan.conversation_id,input(None,vec![step("a",None,&[])])).unwrap();
        let conn = db(&project).unwrap();
        conn.execute_batch("ALTER TABLE investigation_plan_drafts DROP COLUMN origin_turn_id;
            ALTER TABLE investigation_plan_drafts DROP COLUMN source;
            PRAGMA user_version=24;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let state = get(&project,&pid,&plan.conversation_id).unwrap();
        assert_eq!(state.drafts[0].source,"analyst");
        assert!(state.drafts[0].origin_turn_id.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plan_acceptance_is_durable_inert_and_conversation_scoped() {
        let (root,project,pid) = fixture();
        let first = create(&project,&pid,"Study","Find totals").unwrap();
        let second = create(&project,&pid,"Other","Compare values").unwrap();
        assert_ne!(first.investigation_id,second.investigation_id);
        let ordinary = crate::conversation::create(&project,&pid).unwrap();
        let ordinary = serde_json::to_value(ordinary).unwrap();
        assert_ne!(ordinary["investigation_id"].as_str().unwrap(),first.investigation_id);
        assert_eq!(get(&project,&pid,&second.conversation_id).unwrap().revisions.len(),0);
        assert_eq!(get(&project,"wrong-project",&first.conversation_id).unwrap_err().code,"plan_missing");
        let draft = propose(&project,&pid,&first.conversation_id,input(None,vec![
            step("a",None,&[]),step("b",None,&["a"])
        ])).unwrap();
        let draft_id = draft.drafts.last().unwrap().id.clone();
        assert_eq!(decide(&project,&pid,&second.conversation_id,&draft_id,true).unwrap_err().code,"plan_draft_missing");
        let accepted = decide(&project,&pid,&first.conversation_id,&draft_id,true).unwrap();
        assert_eq!(accepted.revisions.len(),1);
        assert_eq!(accepted.revisions[0].steps[1].depends_on_step_ids,
            vec![accepted.revisions[0].steps[0].step_id.clone()]);
        assert_eq!(accepted.steps_used,2);
        assert_eq!(decide(&project,&pid,&first.conversation_id,&draft_id,true).unwrap_err().code,"plan_draft_decided");
        let conn = db(&project).unwrap();
        let authorized: i64 = conn.query_row("SELECT COUNT(*) FROM plan_steps WHERE investigation_id=?1 AND
            (run_status IS NOT NULL OR authorization_id IS NOT NULL OR active_execution_id IS NOT NULL)",
            [&first.investigation_id],|r|r.get(0)).unwrap();
        assert_eq!(authorized,0);
        assert_eq!(crate::conversation::delete(&project,&pid,&first.conversation_id).unwrap_err().code,"plan_managed");
        drop(conn);
        let reopened = crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(reopened.project.id,pid);
        assert_eq!(get(&project,&pid,&first.conversation_id).unwrap().revisions.len(),1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn revisions_rejections_dependencies_and_limits() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Study","Find totals").unwrap();
        let cid = &plan.conversation_id;
        for bad in [vec![step("a",None,&["a"])],vec![step("a",None,&["b"]),step("b",None,&[])]] {
            assert_eq!(propose(&project,&pid,cid,input(None,bad)).unwrap_err().code,"invalid_dependency");
        }
        let too_many = (0..13).map(|n|step(&format!("s{n}"),None,&[])).collect();
        assert_eq!(propose(&project,&pid,cid,input(None,too_many)).unwrap_err().code,"invalid_plan");
        let rejected = propose(&project,&pid,cid,input(None,vec![step("a",None,&[])])).unwrap();
        let rid = rejected.drafts.last().unwrap().id.clone();
        assert_eq!(decide(&project,&pid,cid,&rid,false).unwrap().revisions.len(),0);
        let first = propose(&project,&pid,cid,input(None,vec![step("a",None,&[])])).unwrap();
        let first = decide(&project,&pid,cid,&first.drafts.last().unwrap().id,true).unwrap();
        let digest = first.revisions.last().unwrap().digest.clone();
        let step_id = first.revisions.last().unwrap().steps[0].step_id.clone();
        assert_eq!(propose(&project,&pid,cid,input(None,vec![step("a",Some(step_id.clone()),&[])])).unwrap_err().code,"plan_changed");
        let revision = propose(&project,&pid,cid,input(Some(digest),vec![
            step("a",Some(step_id),&[]),step("b",None,&["a"])
        ])).unwrap();
        let revision = decide(&project,&pid,cid,&revision.drafts.last().unwrap().id,true).unwrap();
        assert_eq!(revision.revisions[0].status,RevisionStatus::Superseded);
        assert_eq!(revision.revisions[1].status,RevisionStatus::Accepted);
        let cancelled = propose(&project,&pid,cid,input(Some(revision.revisions[1].digest.clone()),vec![
            step("a",Some(revision.revisions[1].steps[0].step_id.clone()),&[])
        ])).unwrap();
        let cancelled = cancel_draft(&project,&pid,cid,&cancelled.drafts.last().unwrap().id).unwrap();
        assert_eq!(cancelled.drafts.last().unwrap().status,DraftStatus::Cancelled);
        assert_eq!(cancelled.revisions.len(),2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn claimed_model_requests_are_counted_once_and_fail_closed() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Study","Find totals").unwrap();
        let ordinary = crate::conversation::create(&project,&pid).unwrap();
        let ordinary = serde_json::to_value(ordinary).unwrap();
        let conn = db(&project).unwrap();
        for n in 0..9 {
            let turn = Uuid::new_v4().to_string();
            conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
                VALUES(?1,?2,?3,'failed',?4,?4)", params![turn,plan.conversation_id,n+1,now()]).unwrap();
            let result = claim_request(&conn,&plan.conversation_id,&turn);
            if n < 8 { result.unwrap(); } else { assert_eq!(result.unwrap_err().code,"plan_request_limit"); }
        }
        let ordinary_turn = Uuid::new_v4().to_string();
        claim_request(&conn,ordinary["id"].as_str().unwrap(),&ordinary_turn).unwrap();
        assert_eq!(get(&project,&pid,&plan.conversation_id).unwrap().model_requests_used,8);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lifetime_step_revision_and_objective_budgets_survive_reopen() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Study","Find totals").unwrap();
        let cid = &plan.conversation_id;
        let draft = propose(&project,&pid,cid,input(None,vec![step("s0",None,&[])])).unwrap();
        let mut state = decide(&project,&pid,cid,&draft.drafts.last().unwrap().id,true).unwrap();
        for n in 1..12 {
            let old = state.revisions.last().unwrap();
            let mut steps: Vec<DraftStep> = old.steps.iter().enumerate().map(|(index,s)|
                step(&format!("s{index}"),Some(s.step_id.clone()),&[])).collect();
            steps.push(step(&format!("s{n}"),None,&[]));
            let draft = propose(&project,&pid,cid,input(Some(old.digest.clone()),steps)).unwrap();
            state = decide(&project,&pid,cid,&draft.drafts.last().unwrap().id,true).unwrap();
        }
        assert_eq!(state.steps_used,12);
        let old = state.revisions.last().unwrap();
        let over = propose(&project,&pid,cid,input(Some(old.digest.clone()),vec![step("new",None,&[])])).unwrap();
        assert_eq!(decide(&project,&pid,cid,&over.drafts.last().unwrap().id,true).unwrap_err().code,"plan_step_limit");
        for _ in 12..16 {
            let old = state.revisions.last().unwrap();
            let steps = old.steps.iter().enumerate().map(|(index,s)|
                step(&format!("s{index}"),Some(s.step_id.clone()),&[])).collect();
            let draft = propose(&project,&pid,cid,input(Some(old.digest.clone()),steps)).unwrap();
            state = decide(&project,&pid,cid,&draft.drafts.last().unwrap().id,true).unwrap();
        }
        assert_eq!(state.revisions.len(),16);
        let old = state.revisions.last().unwrap();
        let steps = old.steps.iter().enumerate().map(|(index,s)|
            step(&format!("s{index}"),Some(s.step_id.clone()),&[])).collect();
        let draft = propose(&project,&pid,cid,input(Some(old.digest.clone()),steps)).unwrap();
        assert_eq!(decide(&project,&pid,cid,&draft.drafts.last().unwrap().id,true).unwrap_err().code,"plan_revision_limit");
        super::super::revise_objective(&project,&plan.investigation_id,"Find revised totals").unwrap();
        let reopened = get(&project,&pid,cid).unwrap();
        assert!(reopened.objective_stale);
        assert_eq!(reopened.revisions.len(),16);
        assert_eq!(reopened.steps_used,12);
        assert_eq!(decide(&project,&pid,cid,&draft.drafts.last().unwrap().id,true).unwrap_err().code,"objective_changed");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_23_migrates_to_durable_plan_tables() {
        let (root,project,_pid) = fixture();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE investigation_recommendations; DROP TABLE investigation_plan_requests;
            DROP TABLE investigation_plan_revisions;
            DROP TABLE investigation_plan_drafts;
            DROP TABLE investigation_plans;
            PRAGMA user_version=23;").unwrap();
        drop(conn);
        let conn = db(&project).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plans",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
        let version: i64 = conn.pragma_query_value(None,"user_version",|r|r.get(0)).unwrap();
        assert_eq!(version,crate::SCHEMA_VERSION);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_steps_remain_immutable_and_cancel_keeps_history() {
        let (root,project,pid) = fixture();
        let plan = create(&project,&pid,"Study","Find totals").unwrap();
        let cid = &plan.conversation_id;
        let draft = propose(&project,&pid,cid,input(None,vec![step("a",None,&[])])).unwrap();
        let accepted = decide(&project,&pid,cid,&draft.drafts.last().unwrap().id,true).unwrap();
        let old = accepted.revisions.last().unwrap();
        let completed_id = old.steps[0].step_id.clone();
        let conn = db(&project).unwrap();
        conn.execute("UPDATE plan_steps SET run_status='succeeded' WHERE id=?1",[&completed_id]).unwrap();
        drop(conn);
        let revision = propose(&project,&pid,cid,input(Some(old.digest.clone()),vec![step("b",None,&[])])).unwrap();
        assert_eq!(decide(&project,&pid,cid,&revision.drafts.last().unwrap().id,true).unwrap_err().code,"completed_step");
        let cancelled = cancel(&project,&pid,cid).unwrap();
        assert_eq!(cancelled.investigation_status,InvestigationStatus::Archived);
        assert_eq!(cancelled.revisions.len(),1);
        assert_eq!(cancelled.revisions[0].steps[0].step_id,completed_id);
        assert_eq!(cancelled.drafts.last().unwrap().status,DraftStatus::Cancelled);
        assert_eq!(propose(&project,&pid,cid,input(Some(old.digest.clone()),vec![step("a",Some(completed_id),&[])])).unwrap_err().code,"investigation_inactive");
        fs::remove_dir_all(root).unwrap();
    }
}
