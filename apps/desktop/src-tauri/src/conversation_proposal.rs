use std::path::Path;

use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{analytics::{self, AnalyticsControl, AnalyticsRequest}, evidence, investigation, error, now, storage_error, Result};

use super::{connected, context, grants::ProjectSession, summary};

const MAX_RESPONSE_BYTES: usize = 16 * 1024;
const MAX_PER_TURN: i64 = 8;
const MAX_PREVIEW_BYTES: usize = 12 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposalResponse {
    schema_version: u32,
    dataset_id: String,
    request: AnalyticsRequest,
}

#[derive(Debug, Serialize)]
pub(crate) struct Proposal {
    pub(crate) id: String,
    conversation_id: String,
    turn_id: String,
    investigation_id: String,
    dataset_id: String,
    source_fingerprint: String,
    request: AnalyticsRequest,
    created_at: String,
    status: ProposalStatus,
    binding: String,
    decided_at: Option<String>,
    run_status: Option<ProposalRunStatus>,
    step_id: Option<String>,
    planned_step_id: Option<String>,
    plan_revision_id: Option<String>,
    plan_revision_digest: Option<String>,
    execution_id: Option<String>,
    evidence_id: Option<String>,
    result_id: Option<String>,
    run_error: Option<String>,
    result_row_count: Option<i64>,
    preview: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProposalRunStatus { Claimed, Running, CancelRequested, Succeeded, Failed, Cancelled, Interrupted }

impl ProposalRunStatus {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "claimed" => Ok(Self::Claimed), "running" => Ok(Self::Running),
            "cancel_requested" => Ok(Self::CancelRequested), "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed), "cancelled" => Ok(Self::Cancelled),
            "interrupted" => Ok(Self::Interrupted), _ => Err(storage_error()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProposalStatus { Pending, Approved, Rejected, Invalidated }

impl ProposalStatus {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "pending" => Ok(Self::Pending), "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected), "invalidated" => Ok(Self::Invalidated),
            _ => Err(storage_error()),
        }
    }
}

fn binding(id: &str, conversation_id: &str, turn_id: &str, investigation_id: &str,
    dataset_id: &str, fingerprint: &str, request_json: &str, plan: Option<(&str,&str,&str)>) -> String {
    let bytes = serde_json::to_vec(&(id, conversation_id, turn_id, investigation_id,
        dataset_id, fingerprint, request_json)).expect("tuple serialization");
    let mut hash = Sha256::new();
    hash.update(bytes);
    if let Some((revision,digest,step)) = plan {
        hash.update(serde_json::to_vec(&(revision,digest,step)).expect("tuple serialization"));
    }
    format!("{:x}", hash.finalize())
}

pub(crate) fn create_planned_columns(conn: &rusqlite::Connection) -> Result<()> {
    for (name, sql) in [
        ("planned_step_id", "ALTER TABLE conversation_proposals ADD COLUMN planned_step_id TEXT REFERENCES plan_steps(id)"),
        ("plan_revision_id", "ALTER TABLE conversation_proposals ADD COLUMN plan_revision_id TEXT REFERENCES investigation_plan_revisions(id)"),
        ("plan_revision_digest", "ALTER TABLE conversation_proposals ADD COLUMN plan_revision_digest TEXT"),
    ] {
        let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_proposals') WHERE name=?1)",
            [name], |r| r.get(0)).map_err(|_| storage_error())?;
        if !exists { conn.execute_batch(sql).map_err(|_| storage_error())?; }
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS conversation_proposals_planned_step ON conversation_proposals(planned_step_id,created_at)")
        .map_err(|_| storage_error())
}

pub(crate) fn create_tables(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_proposals (
            id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            investigation_id TEXT NOT NULL REFERENCES investigations(id),
            dataset_id TEXT NOT NULL,
            source_fingerprint TEXT NOT NULL,
            request_json TEXT NOT NULL,
            schema_version INTEGER NOT NULL CHECK(schema_version=1),
            created_at TEXT NOT NULL,
            FOREIGN KEY(conversation_id,turn_id)
                REFERENCES conversation_turns(conversation_id,id) ON DELETE CASCADE,
            UNIQUE(turn_id,dataset_id,request_json)
        );
        CREATE INDEX IF NOT EXISTS conversation_proposals_order
            ON conversation_proposals(conversation_id,created_at,id);",
    ).map_err(|_| storage_error())
}

pub(crate) fn create_decision_columns(conn: &rusqlite::Connection) -> Result<()> {
    for (name, sql) in [
        ("status", "ALTER TABLE conversation_proposals ADD COLUMN status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','rejected','invalidated'))"),
        ("decision_binding", "ALTER TABLE conversation_proposals ADD COLUMN decision_binding TEXT"),
        ("decided_at", "ALTER TABLE conversation_proposals ADD COLUMN decided_at TEXT"),
    ] {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_proposals') WHERE name=?1)",
            [name], |row| row.get(0),
        ).map_err(|_| storage_error())?;
        if !exists { conn.execute_batch(sql).map_err(|_| storage_error())?; }
    }
    Ok(())
}

pub(crate) fn create_execution_columns(conn: &rusqlite::Connection) -> Result<()> {
    for (name, sql) in [
        ("run_status", "ALTER TABLE conversation_proposals ADD COLUMN run_status TEXT CHECK(run_status IN ('claimed','running','cancel_requested','succeeded','failed','cancelled','interrupted'))"),
        ("step_id", "ALTER TABLE conversation_proposals ADD COLUMN step_id TEXT"),
        ("execution_id", "ALTER TABLE conversation_proposals ADD COLUMN execution_id TEXT"),
        ("evidence_id", "ALTER TABLE conversation_proposals ADD COLUMN evidence_id TEXT"),
        ("run_error", "ALTER TABLE conversation_proposals ADD COLUMN run_error TEXT"),
    ] {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_proposals') WHERE name=?1)",
            [name], |row| row.get(0),
        ).map_err(|_| storage_error())?;
        if !exists { conn.execute_batch(sql).map_err(|_| storage_error())?; }
    }
    conn.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS conversation_proposal_steps ON conversation_proposals(step_id) WHERE step_id IS NOT NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS conversation_proposal_executions ON conversation_proposals(execution_id) WHERE execution_id IS NOT NULL;")
        .map_err(|_| storage_error())
}

pub(crate) fn create_delivery_columns(conn: &rusqlite::Connection) -> Result<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_proposals') WHERE name='result_preview_json')",
        [], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if !exists {
        conn.execute_batch("ALTER TABLE conversation_proposals ADD COLUMN result_preview_json TEXT
            CHECK(result_preview_json IS NULL OR length(CAST(result_preview_json AS BLOB)) <= 12288)")
            .map_err(|_| storage_error())?;
    }
    Ok(())
}

pub(super) fn propose(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str, response: &str) -> Result<Proposal> {
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let proposal = propose_in_tx(&tx, project, project_id, conversation_id, turn_id, response)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(proposal)
}

pub(super) fn propose_in_tx(tx: &rusqlite::Transaction<'_>, project: &Path, project_id: &str,
    conversation_id: &str, turn_id: &str, response: &str) -> Result<Proposal> {
    propose_bound_in_tx(tx,project,project_id,conversation_id,turn_id,response,None)
}

pub(super) fn propose_bound_in_tx(tx: &rusqlite::Transaction<'_>, project: &Path, project_id: &str,
    conversation_id: &str, turn_id: &str, response: &str,
    plan: Option<&crate::investigation::plan::StepBinding>) -> Result<Proposal> {
    if response.is_empty() || response.len() > MAX_RESPONSE_BYTES {
        return Err(error("invalid_proposal", "The analytical proposal must be at most 16 KiB."));
    }
    let parsed: ProposalResponse = serde_json::from_str(response)
        .map_err(|_| error("invalid_proposal", "Use the versioned rows/group proposal format."))?;
    if parsed.schema_version != 1 || Uuid::parse_str(&parsed.dataset_id).ok()
        .filter(|id| id.get_version_num() == 4 && id.to_string() == parsed.dataset_id).is_none() {
        return Err(error("invalid_proposal", "Use version 1 and a registered dataset ID."));
    }
    let conversation = summary(tx, project_id, conversation_id)?;
    if let Some(binding) = plan {
        crate::investigation::plan::require_step_binding(tx,project_id,conversation_id,binding)?;
        crate::investigation::plan::require_new_artifact_turn(tx,project_id,conversation_id,turn_id,
            &binding.investigation_id,&binding.revision_id,&binding.revision_digest)?;
        crate::investigation::plan::require_available_proposal_slot(tx, binding)?;
    } else if crate::investigation::plan::is_managed(tx,&conversation.investigation_id)? {
        return Err(error("plan_authority_required","Ordinary Ask or Analyze cannot create a planned operation."));
    }
    let turn_status: Option<String> = tx.query_row(
        "SELECT status FROM conversation_turns WHERE id=?1 AND conversation_id=?2",
        params![turn_id, conversation_id], |row| row.get(0),
    ).optional().map_err(|_| storage_error())?;
    if !matches!(turn_status.as_deref(), Some("running" | "completed")) {
        return Err(error("proposal_turn_missing", "The originating provider turn is unavailable."));
    }
    let dataset = analytics::validate_proposed_request(project, &parsed.dataset_id, &parsed.request)?;
    let request_json = serde_json::to_string(&parsed.request).map_err(|_| storage_error())?;
    let current_status: Option<String> = tx.query_row(
        "SELECT status FROM conversation_turns WHERE id=?1 AND conversation_id=?2",
        params![turn_id, conversation_id], |row| row.get(0),
    ).optional().map_err(|_| storage_error())?;
    if !matches!(current_status.as_deref(), Some("running" | "completed")) {
        return Err(error("proposal_turn_missing", "The originating provider turn is unavailable."));
    }
    let disclosed = context::pinned_dataset_fingerprint(&tx, conversation_id, turn_id, &parsed.dataset_id)?;
    if disclosed.as_deref() != Some(&dataset.fingerprint) {
        return Err(error("proposal_evidence_missing", "This dataset and revision were not disclosed for the originating turn."));
    }
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM conversation_proposals WHERE turn_id=?1", [turn_id], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if count >= MAX_PER_TURN { return Err(error("proposal_limit", "This turn has reached its proposal limit.")); }
    let duplicate: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversation_proposals WHERE turn_id=?1 AND dataset_id=?2 AND request_json=?3)",
        params![turn_id, parsed.dataset_id, request_json], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if duplicate { return Err(error("proposal_duplicate", "This turn already proposed that operation.")); }
    let item = Proposal {
        id: Uuid::new_v4().to_string(), conversation_id: conversation_id.into(), turn_id: turn_id.into(),
        investigation_id: plan.map_or(conversation.investigation_id,|binding| binding.investigation_id.clone()),
        dataset_id: parsed.dataset_id,
        source_fingerprint: dataset.fingerprint, request: parsed.request, created_at: now(),
        status: ProposalStatus::Pending, binding: String::new(), decided_at: None,
        run_status: None, step_id: None,
        planned_step_id:plan.map(|p| p.step_id.clone()), plan_revision_id:plan.map(|p| p.revision_id.clone()),
        plan_revision_digest:plan.map(|p| p.revision_digest.clone()),
        execution_id: None, evidence_id: None, result_id: None,
        run_error: None, result_row_count: None, preview: None,
    };
    let item = Proposal { binding: binding(&item.id, &item.conversation_id, &item.turn_id,
        &item.investigation_id, &item.dataset_id, &item.source_fingerprint, &request_json,
        item.plan_revision_id.as_deref().zip(item.plan_revision_digest.as_deref()).zip(item.planned_step_id.as_deref())
            .map(|((r,d),s)| (r,d,s))), ..item };
    tx.execute(
        "INSERT INTO conversation_proposals(id,conversation_id,turn_id,investigation_id,dataset_id,
            source_fingerprint,request_json,schema_version,created_at,planned_step_id,plan_revision_id,plan_revision_digest)
            VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8,?9,?10,?11)",
        params![item.id,item.conversation_id,item.turn_id,item.investigation_id,item.dataset_id,
            item.source_fingerprint,request_json,item.created_at,item.planned_step_id,item.plan_revision_id,item.plan_revision_digest],
    ).map_err(|_| storage_error())?;
    Ok(item)
}

pub(crate) fn list(project: &Path, project_id: &str, conversation_id: &str) -> Result<Vec<Proposal>> {
    let conn = connected(project, project_id)?;
    summary(&conn, project_id, conversation_id)?;
    let mut stmt = conn.prepare(
        "SELECT p.id,p.conversation_id,p.turn_id,p.investigation_id,p.dataset_id,p.source_fingerprint,
            p.request_json,p.created_at,p.status,p.decision_binding,p.decided_at,p.run_status,
            p.step_id,p.execution_id,p.evidence_id,p.run_error,e.result_row_count,p.result_preview_json,v.result_id,
            p.planned_step_id,p.plan_revision_id,p.plan_revision_digest
         FROM conversation_proposals p LEFT JOIN executions e ON e.id=p.execution_id
         LEFT JOIN investigation_evidence v ON v.id=p.evidence_id
         WHERE p.conversation_id=?1 ORDER BY p.created_at,p.id",
    ).map_err(|_| storage_error())?;
    let rows = stmt.query_map([conversation_id], |row| Ok((
        row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
        row.get::<_, String>(3)?, row.get::<_, String>(4)?, row.get::<_, String>(5)?,
        row.get::<_, String>(6)?, row.get::<_, String>(7)?, row.get::<_, String>(8)?,
        row.get::<_, Option<String>>(9)?, row.get::<_, Option<String>>(10)?,
        row.get::<_, Option<String>>(11)?, row.get::<_, Option<String>>(12)?,
        row.get::<_, Option<String>>(13)?, row.get::<_, Option<String>>(14)?,
        row.get::<_, Option<String>>(15)?, row.get::<_, Option<i64>>(16)?, row.get::<_, Option<String>>(17)?,
        row.get::<_, Option<String>>(18)?, row.get::<_, Option<String>>(19)?,
        row.get::<_, Option<String>>(20)?, row.get::<_, Option<String>>(21)?,
    ))).map_err(|_| storage_error())?;
    let mut items: Vec<Proposal> = rows.map(|row| {
        let (id,conversation_id,turn_id,investigation_id,dataset_id,source_fingerprint,request_json,created_at,
            status,decision_binding,decided_at,run_status,step_id,execution_id,evidence_id,run_error,result_row_count,preview_json,result_id,
            planned_step_id,plan_revision_id,plan_revision_digest) =
            row.map_err(|_| storage_error())?;
        let plan = plan_revision_id.as_deref().zip(plan_revision_digest.as_deref()).zip(planned_step_id.as_deref())
            .map(|((r,d),s)| (r,d,s));
        if plan_revision_id.is_some() != plan_revision_digest.is_some() ||
            plan_revision_id.is_some() != planned_step_id.is_some() { return Err(storage_error()); }
        let binding = binding(&id,&conversation_id,&turn_id,&investigation_id,&dataset_id,&source_fingerprint,&request_json,plan);
        let mut status = ProposalStatus::parse(&status)?;
        if status == ProposalStatus::Approved && decision_binding.as_deref() != Some(&binding) {
            status = ProposalStatus::Invalidated;
        }
        Ok(Proposal { id, conversation_id, turn_id, investigation_id, dataset_id, source_fingerprint,
            request: serde_json::from_str(&request_json).map_err(|_| storage_error())?, created_at,
            status, binding, decided_at,
            run_status: run_status.as_deref().map(ProposalRunStatus::parse).transpose()?,
            step_id, planned_step_id, plan_revision_id, plan_revision_digest,
            execution_id, evidence_id, result_id, run_error, result_row_count,
            preview: preview_json.map(|value| serde_json::from_str(&value).map_err(|_| storage_error())).transpose()? })
    }).collect::<Result<Vec<_>>>()?;
    drop(stmt);
    for item in &mut items {
        if matches!(item.status, ProposalStatus::Pending | ProposalStatus::Approved) && item.run_status.is_none() {
            let current = analytics::preflight_typed_request(project, &item.dataset_id, &item.request)
                .is_ok_and(|dataset| dataset.fingerprint == item.source_fingerprint);
            if !current { item.status = ProposalStatus::Invalidated; }
            if let Some(step_id) = &item.planned_step_id {
                let valid = crate::investigation::plan::check_step_binding_for(&conn,project_id,conversation_id,&item.investigation_id,step_id)
                    .is_ok_and(|binding| item.plan_revision_id.as_deref() == Some(binding.revision_id.as_str())
                        && item.plan_revision_digest.as_deref() == Some(binding.revision_digest.as_str()));
                if !valid { item.status = ProposalStatus::Invalidated; }
            }
        }
        if item.status == ProposalStatus::Invalidated {
            conn.execute("UPDATE conversation_proposals SET status='invalidated' WHERE id=?1 AND status IN ('pending','approved')",
                [&item.id]).map_err(|_| storage_error())?;
        }
    }
    Ok(items)
}

pub(crate) fn decide(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str, expected_binding: &str, approve: bool) -> Result<Proposal> {
    decide_inner(project, project_id, conversation_id, turn_id, proposal_id, expected_binding, approve, None)
}

fn decide_inner(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str, expected_binding: &str, approve: bool, combined: Option<&ProjectSession>) -> Result<Proposal> {
    let item = list(project, project_id, conversation_id)?.into_iter()
        .find(|item| item.id == proposal_id && item.turn_id == turn_id)
        .ok_or_else(|| error("proposal_missing", "This proposal is not in the selected conversation and turn."))?;
    if item.status != ProposalStatus::Pending {
        return Err(error("proposal_decided", "This proposal is no longer awaiting a decision."));
    }
    if item.binding != expected_binding {
        return Err(error("proposal_changed", "The proposal changed. Review it again before deciding."));
    }
    if let Some(step_id) = &item.planned_step_id {
        let conn = connected(project,project_id)?;
        crate::investigation::plan::require_artifact_turn(&conn,project_id,conversation_id,turn_id,
            &item.investigation_id,item.plan_revision_id.as_deref().ok_or_else(storage_error)?,
            item.plan_revision_digest.as_deref().ok_or_else(storage_error)?)?;
        let plan = crate::investigation::plan::check_step_binding_for(&conn,project_id,conversation_id,&item.investigation_id,step_id)?;
        if item.plan_revision_id.as_deref() != Some(plan.revision_id.as_str()) ||
            item.plan_revision_digest.as_deref() != Some(plan.revision_digest.as_str()) {
            return Err(error("plan_changed", "The accepted plan changed. Review a fresh proposal."));
        }
    }
    if approve {
        let dataset = analytics::validate_proposed_request(project, &item.dataset_id, &item.request)?;
        if dataset.fingerprint != item.source_fingerprint {
            return Err(error("proposal_changed", "The source revision changed. Review the proposal again."));
        }
    }
    let scope = combined.map(active_scope).transpose()?;
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let stored: Option<(String,String,String,String,String,String,String,Option<String>,Option<String>,Option<String>)> = tx.query_row(
        "SELECT id,conversation_id,turn_id,investigation_id,dataset_id,source_fingerprint,request_json,
         planned_step_id,plan_revision_id,plan_revision_digest
         FROM conversation_proposals WHERE id=?1 AND conversation_id=?2 AND turn_id=?3 AND status='pending'",
        params![proposal_id,conversation_id,turn_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((id,conversation,turn,investigation,dataset,fingerprint,request,planned_step,revision,digest)) = stored else {
        return Err(error("proposal_decided", "This proposal is no longer awaiting a decision."));
    };
    let plan = revision.as_deref().zip(digest.as_deref()).zip(planned_step.as_deref()).map(|((r,d),s)| (r,d,s));
    if binding(&id,&conversation,&turn,&investigation,&dataset,&fingerprint,&request,plan) != expected_binding ||
        planned_step != item.planned_step_id || revision != item.plan_revision_id || digest != item.plan_revision_digest {
        return Err(error("proposal_changed", "The proposal changed. Review it again before deciding."));
    }
    if combined.is_some() {
        require_ordinary(&tx, &investigation, planned_step.as_deref(), revision.as_deref(), digest.as_deref())?;
        if context::pinned_dataset_fingerprint(&tx, conversation_id, turn_id, &dataset)?.as_deref() != Some(&fingerprint) {
            return Err(error("proposal_changed", "The proposal is no longer bound to the reviewed source revision."));
        }
    }
    if let Some(step_id) = &planned_step {
        crate::investigation::plan::require_artifact_turn(&tx,project_id,conversation_id,turn_id,
            &investigation,revision.as_deref().ok_or_else(storage_error)?,
            digest.as_deref().ok_or_else(storage_error)?)?;
        let current = crate::investigation::plan::check_step_binding_for(&tx,project_id,conversation_id,&investigation,step_id)?;
        if revision.as_deref() != Some(current.revision_id.as_str()) || digest.as_deref() != Some(current.revision_digest.as_str()) {
            return Err(error("plan_changed", "The accepted plan changed. Review a fresh proposal."));
        }
    }
    if approve { crate::investigation::plan::require_recommendation_for_artifact(&tx,project_id,conversation_id,"proposal_id",proposal_id)?; }
    let timestamp = now();
    let changed = tx.execute("UPDATE conversation_proposals SET status=?1,decision_binding=?2,decided_at=?3
        WHERE id=?4 AND conversation_id=?5 AND turn_id=?6 AND status='pending'",
        params![if approve { "approved" } else { "rejected" }, item.binding, timestamp,
            proposal_id, conversation_id, turn_id]).map_err(|_| storage_error())?;
    if changed != 1 { return Err(error("proposal_decided", "This proposal is no longer awaiting a decision.")); }
    tx.commit().map_err(|_| storage_error())?;
    drop(scope);
    list(project, project_id, conversation_id)?.into_iter().find(|p| p.id == proposal_id)
        .ok_or_else(storage_error)
}

fn active_scope(session: &ProjectSession) -> Result<std::sync::MutexGuard<'_, bool>> {
    session.guard().map_err(|_| error("project_changed", "Open the selected project again."))
}

fn require_ordinary(conn: &rusqlite::Connection, investigation: &str, step: Option<&str>, revision: Option<&str>, digest: Option<&str>) -> Result<()> {
    if step.is_some() || revision.is_some() || digest.is_some() || investigation::plan::is_managed(conn, investigation)? {
        return Err(error("plan_authority_required", "Review and run planned operations through the Plan tool."));
    }
    Ok(())
}

pub(crate) fn approve_and_run(session: &ProjectSession, conversation_id: &str, turn_id: &str,
    proposal_id: &str, expected_binding: &str, control: &AnalyticsControl) -> Result<Proposal> {
    let project = session.path();
    let project_id = session.project_id();
    // Commit the analyst's decision before attempting the separately guarded execution claim.
    decide_inner(project, project_id, conversation_id, turn_id, proposal_id, expected_binding, true, Some(session))?;
    run_inner(project, project_id, conversation_id, turn_id, proposal_id, expected_binding, control, Some(session))
}

fn selected(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str) -> Result<Proposal> {
    list(project, project_id, conversation_id)?.into_iter()
        .find(|item| item.id == proposal_id && item.turn_id == turn_id)
        .ok_or_else(|| error("proposal_missing", "This proposal is not in the selected conversation and turn."))
}

fn bounded_preview(result: &analytics::AnalyticsResult) -> Option<String> {
    let mut columns = result.columns.iter().take(16).collect::<Vec<_>>();
    let mut rows = result.rows.iter().take(12).map(|row| row.iter().take(columns.len())
        .map(|value| value.as_ref().map(|text| text.chars().take(512).collect::<String>()))
        .collect::<Vec<_>>()).collect::<Vec<_>>();
    let mut truncated = result.columns.len() > columns.len() || result.rows.len() > rows.len()
        || result.rows.iter().take(12).flatten().any(|value| value.as_ref().is_some_and(|text| text.chars().count() > 512));
    loop {
        let preview = json!({"schema_version":1,"columns":columns,"rows":rows,
            "has_more":result.has_more,"preview_truncated":truncated});
        let serialized = serde_json::to_string(&preview).ok()?;
        if serialized.len() <= MAX_PREVIEW_BYTES { return Some(serialized); }
        truncated = true;
        if rows.pop().is_some() { continue; }
        if columns.pop().is_some() { continue; }
        return None;
    }
}

pub(crate) fn run(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str, expected_binding: &str, control: &AnalyticsControl) -> Result<Proposal> {
    run_inner(project, project_id, conversation_id, turn_id, proposal_id, expected_binding, control, None)
}

fn run_inner(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str, expected_binding: &str, control: &AnalyticsControl, combined: Option<&ProjectSession>) -> Result<Proposal> {
    let item = selected(project,project_id,conversation_id,turn_id,proposal_id)?;
    if item.status != ProposalStatus::Approved || item.run_status.is_some() {
        return Err(error("proposal_not_runnable", "This proposal is not approved and unused."));
    }
    if item.binding != expected_binding { return Err(error("proposal_changed", "Review the changed proposal before running it.")); }
    let dataset = analytics::validate_proposed_request(project,&item.dataset_id,&item.request)?;
    if dataset.fingerprint != item.source_fingerprint {
        return Err(error("proposal_changed", "The pinned source revision changed."));
    }
    let request_json = serde_json::to_string(&item.request).map_err(|_| storage_error())?;
    let scope = combined.map(active_scope).transpose()?;
    let mut conn = connected(project,project_id)?;
    let conversation = summary(&conn,project_id,conversation_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    crate::investigation::plan::require_recommendation_for_artifact(&tx,project_id,conversation_id,"proposal_id",proposal_id)?;
    let stored: Option<(String,String,String,String,String,Option<String>,Option<String>,Option<String>)> = tx.query_row(
        "SELECT investigation_id,dataset_id,source_fingerprint,request_json,decision_binding,
         planned_step_id,plan_revision_id,plan_revision_digest
         FROM conversation_proposals WHERE id=?1 AND conversation_id=?2 AND turn_id=?3
         AND status='approved' AND run_status IS NULL",
        params![proposal_id,conversation_id,turn_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((investigation,dataset_id,fingerprint,stored_request,approved_binding,planned_step,revision,digest)) = stored else {
        return Err(error("proposal_not_runnable", "This proposal was already claimed or is no longer approved."));
    };
    if combined.is_some() {
        require_ordinary(&tx, &investigation, planned_step.as_deref(), revision.as_deref(), digest.as_deref())?;
    }
    if (planned_step.is_none() && investigation != conversation.investigation_id) ||
        (planned_step.is_some() && investigation != item.investigation_id) || dataset_id != item.dataset_id ||
        fingerprint != item.source_fingerprint || stored_request != request_json ||
        approved_binding != expected_binding ||
        binding(proposal_id,conversation_id,turn_id,&investigation,&dataset_id,&fingerprint,&stored_request,
            revision.as_deref().zip(digest.as_deref()).zip(planned_step.as_deref()).map(|((r,d),s)| (r,d,s))) != expected_binding ||
        planned_step != item.planned_step_id || revision != item.plan_revision_id || digest != item.plan_revision_digest ||
        context::pinned_dataset_fingerprint(&tx,conversation_id,turn_id,&dataset_id)?.as_deref() != Some(&fingerprint) {
        return Err(error("proposal_changed", "The approved proposal or pinned source revision changed."));
    }
    let link = if let Some(step_id) = planned_step.as_deref() {
        crate::investigation::plan::require_artifact_turn(&tx,project_id,conversation_id,turn_id,
            &investigation,revision.as_deref().ok_or_else(storage_error)?,
            digest.as_deref().ok_or_else(storage_error)?)?;
        investigation::claim_planned_proposal_step(&tx,project_id,conversation_id,step_id,
            revision.as_deref().ok_or_else(storage_error)?,digest.as_deref().ok_or_else(storage_error)?,
            &investigation,&dataset_id,&fingerprint,&stored_request)?
    } else {
        if crate::investigation::plan::is_managed(&tx,&investigation)? {
            return Err(error("plan_authority_required","Ordinary analysis cannot run as a planned investigation step."));
        }
        investigation::claim_proposal_step(&tx,&investigation,&dataset_id,&fingerprint,&stored_request,
            "Conversation analytical operation")?
    };
    let execution_id = Uuid::new_v4().to_string();
    tx.execute("UPDATE conversation_proposals SET run_status='claimed',step_id=?1,execution_id=?2
        WHERE id=?3 AND run_status IS NULL", params![link.step_id,execution_id,proposal_id])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;

    let conn = connected(project,project_id)?;
    let started = conn.execute("UPDATE conversation_proposals SET run_status='running'
        WHERE id=?1 AND run_status='claimed'", [proposal_id]).map_err(|_| storage_error())?;
    if started == 0 {
        if planned_step.is_some() {
            conn.execute("UPDATE plan_steps SET run_status='cancelled',authorization_id=NULL,updated_at=?1
                WHERE id=?2 AND run_status='authorized'", params![now(),link.step_id]).map_err(|_| storage_error())?;
        } else { investigation::transition_step(project,&link.step_id,investigation::StepStatus::Cancelled)?; }
        conn.execute("UPDATE conversation_proposals SET run_status='cancelled' WHERE id=?1 AND run_status='cancel_requested'",
            [proposal_id]).map_err(|_| storage_error())?;
        return Err(error("cancelled", "The analytical operation was cancelled before it started."));
    }
    drop(conn);
    drop(scope);
    let result = investigation::run_step(project,&link.step_id,&execution_id,control);
    match &result {
        Ok(output) => {
            let evidence_id = match evidence_for_execution(project,&investigation,&execution_id) {
                Ok(id) => id,
                Err(failure) => {
                    let conn = connected(project,project_id)?;
                    conn.execute("UPDATE conversation_proposals SET run_status='failed',run_error=?1
                        WHERE id=?2 AND execution_id=?3 AND run_status IN ('running','cancel_requested')",
                        params!["Saved result exists, but evidence could not be recorded.",proposal_id,execution_id])
                        .map_err(|_| storage_error())?;
                    return Err(failure);
                }
            };
            let conn = connected(project,project_id)?;
            conn.execute("UPDATE conversation_proposals SET run_status='succeeded',evidence_id=?1,
                result_preview_json=?2,run_error=NULL
                WHERE id=?3 AND execution_id=?4 AND run_status IN ('running','cancel_requested')",
                params![evidence_id,bounded_preview(output),proposal_id,execution_id]).map_err(|_| storage_error())?;
            if planned_step.is_some() {
                crate::investigation::plan::update_ready_steps_for(&conn,project_id,conversation_id,&investigation)?;
            }
        }
        Err(ref failure) => {
            let conn = connected(project,project_id)?;
            let recorded: Option<String> = conn.query_row("SELECT status FROM executions WHERE id=?1",
                [&execution_id],|r|r.get(0)).optional().map_err(|_| storage_error())?;
            if recorded.is_none() {
                if planned_step.is_some() {
                    conn.execute("UPDATE plan_steps SET run_status='cancelled',authorization_id=NULL,updated_at=?1
                        WHERE id=?2 AND run_status='authorized'", params![now(),link.step_id]).map_err(|_| storage_error())?;
                } else { investigation::transition_step(project,&link.step_id,investigation::StepStatus::Cancelled)?; }
            }
            let status = match recorded.as_deref() {
                Some("cancelled") => "cancelled", Some("interrupted") => "interrupted",
                Some("failed") | None => if failure.code == "cancelled" { "cancelled" } else { "failed" },
                _ => "failed",
            };
            conn.execute("UPDATE conversation_proposals SET run_status=?1,run_error=?2
                WHERE id=?3 AND execution_id=?4 AND run_status IN ('running','cancel_requested')",
                params![status,failure.message,proposal_id,execution_id]).map_err(|_| storage_error())?;
        }
    }
    let updated = selected(project,project_id,conversation_id,turn_id,proposal_id)?;
    result.map(|_| updated)
}

fn evidence_for_execution(project: &Path, investigation_id: &str, execution_id: &str) -> Result<String> {
    let conn = crate::db(project)?;
    let existing: Option<String> = conn.query_row("SELECT id FROM investigation_evidence
        WHERE investigation_id=?1 AND execution_id=?2 AND result_id IS NULL",
        params![investigation_id,execution_id], |r|r.get(0)).optional().map_err(|_| storage_error())?;
    if let Some(id) = existing { return Ok(id); }
    drop(conn);
    evidence::record(project,investigation_id,execution_id,None)?;
    let conn = crate::db(project)?;
    conn.query_row("SELECT id FROM investigation_evidence WHERE investigation_id=?1 AND execution_id=?2 AND result_id IS NULL",
        params![investigation_id,execution_id], |r|r.get(0)).map_err(|_| storage_error())
}

pub(crate) fn pin_preview(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str, control: &AnalyticsControl) -> Result<Proposal> {
    let item = selected(project,project_id,conversation_id,turn_id,proposal_id)?;
    if item.run_status != Some(ProposalRunStatus::Succeeded) || item.evidence_id.is_none() {
        return Err(error("result_unavailable", "This proposal has no successful recorded result."));
    }
    if item.preview.is_some() { return Ok(item); }
    let execution_id = item.execution_id.as_deref().ok_or_else(storage_error)?;
    let replay = analytics::get_execution_result_inner(project,execution_id,None,control)?;
    let preview = bounded_preview(&replay).ok_or_else(||
        error("result_limit", "The historical result cannot fit a bounded preview."))?;
    let conn = connected(project,project_id)?;
    conn.execute("UPDATE conversation_proposals SET result_preview_json=?1 WHERE id=?2
        AND conversation_id=?3 AND turn_id=?4 AND execution_id=?5 AND run_status='succeeded'
        AND result_preview_json IS NULL",
        params![preview,proposal_id,conversation_id,turn_id,execution_id]).map_err(|_| storage_error())?;
    selected(project,project_id,conversation_id,turn_id,proposal_id)
}

pub(crate) fn cancel(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str,
    proposal_id: &str, control: &AnalyticsControl) -> Result<Proposal> {
    let item = selected(project,project_id,conversation_id,turn_id,proposal_id)?;
    let (Some(step_id),Some(execution_id)) = (&item.step_id,&item.execution_id) else {
        return Err(error("execution_missing", "This proposal has no running execution."));
    };
    match item.run_status {
        Some(ProposalRunStatus::Claimed) => {
            let conn = connected(project,project_id)?;
            let changed = conn.execute("UPDATE conversation_proposals SET run_status='cancel_requested'
                WHERE id=?1 AND run_status='claimed'", [proposal_id]).map_err(|_| storage_error())?;
            if changed == 0 {
                investigation::cancel_run(project,step_id,execution_id,control)?;
                conn.execute("UPDATE conversation_proposals SET run_status='cancel_requested'
                    WHERE id=?1 AND run_status='running'", [proposal_id]).map_err(|_| storage_error())?;
            }
        }
        Some(ProposalRunStatus::Running) => {
            investigation::cancel_run(project,step_id,execution_id,control)?;
            let conn = connected(project,project_id)?;
            conn.execute("UPDATE conversation_proposals SET run_status='cancel_requested'
                WHERE id=?1 AND run_status='running'", [proposal_id]).map_err(|_| storage_error())?;
        }
        _ => return Err(error("execution_missing", "This proposal has no running execution.")),
    }
    selected(project,project_id,conversation_id,turn_id,proposal_id)
}

pub(crate) fn recover(conn: &rusqlite::Connection, project: &Path) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id,investigation_id,step_id,execution_id,conversation_id,planned_step_id FROM conversation_proposals
        WHERE run_status IN ('claimed','running','cancel_requested')").map_err(|_| storage_error())?;
    let pending = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
        r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,Option<String>>(5)?)))
        .map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    drop(stmt);
    for (id,investigation,step_id,execution_id,conversation_id,planned_step_id) in pending {
        let outcome: Option<String> = conn.query_row("SELECT status FROM executions WHERE id=?1",
            [&execution_id], |r|r.get(0)).optional().map_err(|_| storage_error())?;
        let (status,evidence_id) = match outcome.as_deref() {
            Some("succeeded") => match evidence_for_execution(project,&investigation,&execution_id) {
                Ok(id) => ("succeeded",Some(id)), Err(_) => ("failed",None),
            },
            Some("failed") => ("failed",None), Some("cancelled") => ("cancelled",None),
            _ => ("interrupted",None),
        };
        if outcome.is_none() {
            conn.execute("UPDATE plan_steps SET run_status='interrupted',authorization_id=NULL
                WHERE id=?1 AND run_status='authorized'", [&step_id]).map_err(|_| storage_error())?;
        }
        conn.execute("UPDATE conversation_proposals SET run_status=?1,evidence_id=?2,
            run_error=CASE WHEN ?1='failed' AND ?2 IS NULL AND EXISTS(
                SELECT 1 FROM executions WHERE id=?3 AND status='succeeded')
                THEN 'Saved result exists, but evidence could not be recorded.' ELSE run_error END
            WHERE id=?4", params![status,evidence_id,execution_id,id]).map_err(|_| storage_error())?;
        if status == "succeeded" && planned_step_id.is_some() {
            let project_id: String = conn.query_row("SELECT project_id FROM investigations WHERE id=?1",
                [&investigation], |r| r.get(0)).map_err(|_| storage_error())?;
            crate::investigation::plan::update_ready_steps_for(conn,&project_id,&conversation_id,&investigation)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{conversation, db};
    use serde_json::{json, Value};
    use std::{fs, path::PathBuf};

    fn setup() -> (PathBuf, String, String, String, String, PathBuf) {
        let root = std::env::temp_dir().join(format!("dataforge-proposal-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Proposal fixture", root.to_str().unwrap()).unwrap();
        let project = PathBuf::from(&state.project.path);
        let source = root.join("synthetic.csv");
        fs::write(&source, "Category,Amount\nA,7\nA,11\nB,2\n").unwrap();
        let dataset = crate::register_csv_inner(&project, source.to_str().unwrap()).unwrap();
        let chat = conversation::create(&project, &state.project.id).unwrap();
        context::set(&project, &state.project.id, &chat.summary.id,
            vec![context::Selection::Dataset { id: dataset.id.clone() }]).unwrap();
        let conn = db(&project).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        let turn = Uuid::new_v4().to_string();
        let timestamp = now();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,1,'running',?3,?3)", params![turn,chat.summary.id,timestamp]).unwrap();
        let evidence = context::assemble(&conn, &state.project.id, &chat.summary.id, 24 * 1024).unwrap();
        context::pin(&conn, &turn, &evidence).unwrap();
        (project,state.project.id,chat.summary.id,turn,dataset.id,source)
    }

    fn response(dataset: &str, request: Value) -> String {
        json!({"schema_version":1,"dataset_id":dataset,"request":request}).to_string()
    }

    #[test]
    #[ignore = "creates a disposable ordinary proposal for packaged WebView2"]
    fn native_ordinary_approve_and_run_fixture() {
        let (project, project_id, conversation, turn, dataset, source) = setup();
        let proposal = propose(&project, &project_id, &conversation, &turn, &response(&dataset,
            json!({"kind":"group","group_by":["Category"],"limit":10,
                "aggregations":[{"op":"sum","column":"Amount","alias":"total"}]}))).unwrap();
        let stale = propose(&project, &project_id, &conversation, &turn,
            &response(&dataset, json!({"kind":"rows","limit":10}))).unwrap();
        let conn = db(&project).unwrap();
        let timestamp = now();
        for (sequence, role, body) in [(1, "user", "Sum Amount by Category."),
            (2, "assistant", "Review this local analytical operation.")] {
            conn.execute("INSERT INTO conversation_messages(id,conversation_id,turn_id,sequence,role,status,body,created_at)
                VALUES(?1,?2,?3,?4,?5,'saved',?6,?7)",
                params![Uuid::new_v4().to_string(), conversation, turn, sequence, role, body, timestamp]).unwrap();
        }
        conn.execute("UPDATE conversation_turns SET status='completed',purpose='analyze' WHERE id=?1", [&turn]).unwrap();
        println!("APPROVE_RUN_FIXTURE {}", json!({"root":source.parent().unwrap(),"path":project,"projectId":project_id,
            "conversationId":conversation,"turnId":turn,"proposalId":proposal.id,"binding":proposal.binding,
            "staleProposalId":stale.id,"staleBinding":stale.binding,"sourcePath":source}));
    }

    #[test]
    fn combined_approve_and_run_has_one_durable_decision_and_claim_under_concurrency() {
        let (project, project_id, conversation, turn, dataset, _) = setup();
        let proposal = propose(&project, &project_id, &conversation, &turn,
            &response(&dataset, json!({"kind":"rows","limit":10}))).unwrap();
        let session = ProjectSession::new(project.clone(), project_id.clone());
        let control = AnalyticsControl::default();
        let start = std::sync::Barrier::new(2);
        let attempt = || {
            start.wait();
            approve_and_run(&session, &conversation, &turn, &proposal.id, &proposal.binding, &control)
        };
        let (a, b) = std::thread::scope(|scope| {
            let other = scope.spawn(attempt);
            (attempt(), other.join().unwrap())
        });
        assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let finished = selected(&project, &project_id, &conversation, &turn, &proposal.id).unwrap();
        assert_eq!(finished.status, ProposalStatus::Approved);
        assert_eq!(finished.run_status, Some(ProposalRunStatus::Succeeded));
        assert!(finished.evidence_id.is_some());
        let conn = db(&project).unwrap();
        let counts: (i64, i64, i64) = conn.query_row("SELECT
            (SELECT COUNT(*) FROM conversation_proposals WHERE decision_binding=?1 AND decided_at IS NOT NULL),
            (SELECT COUNT(*) FROM executions), (SELECT COUNT(*) FROM plan_steps)",
            [&proposal.binding], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
        assert_eq!(counts, (1, 1, 1));
    }

    #[test]
    fn combined_approve_and_run_rejects_wrong_binding_closed_session_and_stale_source() {
        let (project, project_id, conversation, turn, dataset, source) = setup();
        let proposal = propose(&project, &project_id, &conversation, &turn,
            &response(&dataset, json!({"kind":"rows","limit":10}))).unwrap();
        let session = ProjectSession::new(project.clone(), project_id.clone());
        let control = AnalyticsControl::default();
        assert_eq!(approve_and_run(&session, &conversation, &turn, &proposal.id, "invalid", &control)
            .unwrap_err().code, "proposal_changed");
        session.close().unwrap();
        assert_eq!(approve_and_run(&session, &conversation, &turn, &proposal.id, &proposal.binding, &control)
            .unwrap_err().code, "project_changed");
        let current = ProjectSession::new(project.clone(), project_id.clone());
        fs::write(source, "Category,Amount\nA,17\nA,11\nB,2\n").unwrap();
        assert!(approve_and_run(&current, &conversation, &turn, &proposal.id, &proposal.binding, &control).is_err());
        assert_eq!(selected(&project, &project_id, &conversation, &turn, &proposal.id).unwrap().status, ProposalStatus::Invalidated);
        let conn = db(&project).unwrap();
        let claims: i64 = conn.query_row("SELECT COUNT(*) FROM executions", [], |row| row.get(0)).unwrap();
        assert_eq!(claims, 0);
    }

    #[test]
    fn closing_between_combined_decision_and_claim_leaves_explicit_run_available() {
        let (project, project_id, conversation, turn, dataset, _) = setup();
        let proposal = propose(&project, &project_id, &conversation, &turn,
            &response(&dataset, json!({"kind":"rows","limit":10}))).unwrap();
        let session = ProjectSession::new(project.clone(), project_id.clone());
        let control = AnalyticsControl::default();
        decide_inner(&project, &project_id, &conversation, &turn, &proposal.id, &proposal.binding, true, Some(&session)).unwrap();
        session.close().unwrap();
        assert_eq!(run_inner(&project, &project_id, &conversation, &turn, &proposal.id, &proposal.binding, &control, Some(&session))
            .unwrap_err().code, "project_changed");
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let saved = selected(&project, &project_id, &conversation, &turn, &proposal.id).unwrap();
        assert_eq!(saved.status, ProposalStatus::Approved);
        assert_eq!(saved.run_status, None);
        assert_eq!(saved.execution_id, None);
        let finished = run(&project, &project_id, &conversation, &turn, &proposal.id, &proposal.binding, &control).unwrap();
        assert_eq!(finished.run_status, Some(ProposalRunStatus::Succeeded));
    }

    #[test]
    fn combined_approval_cannot_replace_managed_investigation_authority() {
        let (project, project_id, conversation, turn, dataset, _) = setup();
        let proposal = propose(&project, &project_id, &conversation, &turn,
            &response(&dataset, json!({"kind":"rows","limit":10}))).unwrap();
        let conn = db(&project).unwrap();
        conn.execute("INSERT INTO investigation_plans(investigation_id,conversation_id,active,created_at)
            VALUES(?1,?2,1,?3)", params![proposal.investigation_id, conversation, now()]).unwrap();
        drop(conn);
        let session = ProjectSession::new(project.clone(), project_id.clone());
        assert_eq!(approve_and_run(&session, &conversation, &turn, &proposal.id, &proposal.binding, &AnalyticsControl::default())
            .unwrap_err().code, "plan_authority_required");
        let saved = selected(&project, &project_id, &conversation, &turn, &proposal.id).unwrap();
        assert_eq!(saved.status, ProposalStatus::Pending);
        assert_eq!(saved.run_status, None);
    }

    #[test]
    fn synthetic_rows_and_group_proposals_persist_without_execution_or_authorization() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let rows = response(&dataset, json!({"kind":"rows","filters":{"op":"gt","column":"Amount","value":"5"},
            "sort":[{"column":"Amount","direction":"desc","nulls":"last"}],"limit":10,"offset":0}));
        let first = propose(&project,&project_id,&conversation_id,&turn,&rows).unwrap();
        let grouped = response(&dataset, json!({"kind":"group","group_by":["Category"],
            "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],
            "sort":[{"column":"total","direction":"desc","nulls":"last"}],"limit":10}));
        let second = propose(&project,&project_id,&conversation_id,&turn,&grouped).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(first.conversation_id, conversation_id);
        assert_eq!(first.turn_id, turn);
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&rows).unwrap_err().code,"proposal_duplicate");
        let conn = db(&project).unwrap();
        let counts: (i64,i64,i64) = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM plan_steps), (SELECT COUNT(*) FROM executions),
                (SELECT COUNT(*) FROM representations)", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(counts, (0,0,0));
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let saved = list(&project,&project_id,&conversation_id).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].investigation_id, first.investigation_id);
        assert_eq!(saved[1].source_fingerprint, first.source_fingerprint);
    }

    #[test]
    fn rejects_untrusted_parameters_foreign_turns_and_changed_sources() {
        let (project,project_id,conversation_id,turn,dataset,source) = setup();
        let valid = response(&dataset, json!({"kind":"rows","limit":10}));
        let other = conversation::create(&project,&project_id).unwrap();
        assert_eq!(propose(&project,&project_id,&other.summary.id,&turn,&valid).unwrap_err().code,"proposal_turn_missing");
        assert!(propose(&project,"another-project",&conversation_id,&turn,&valid).is_err());
        for request in [
            json!({"kind":"rows","filters":{"op":"eq","column":"Unknown","value":"1"}}),
            json!({"kind":"rows","filters":{"op":"gt","column":"Category","value":"1"}}),
            json!({"kind":"rows","filters":{"op":"gt","column":"Amount","value":"not-a-number"}}),
            json!({"kind":"rows","sort":[{"column":"Unknown","direction":"asc","nulls":"last"}]}),
            json!({"kind":"rows","limit":201}),
            json!({"kind":"group","group_by":["Unknown"],"aggregations":[{"op":"count","column":null,"alias":"n"}]}),
            json!({"kind":"group","aggregations":[{"op":"sum","column":"Category","alias":"total"}]}),
            json!({"kind":"group","aggregations":[{"op":"median","column":"Amount","alias":"median"}]}),
            json!({"kind":"sql","sql":"SELECT * FROM datasets"}),
            json!({"kind":"rows","python":"print(1)"}),
        ] {
            assert!(propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,request)).is_err());
        }
        assert!(propose(&project,&project_id,&conversation_id,&turn,&response(&Uuid::new_v4().to_string(),json!({"kind":"rows"}))).is_err());
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&"x".repeat(MAX_RESPONSE_BYTES + 1)).unwrap_err().code,"invalid_proposal");
        let other_source = source.with_file_name("undisclosed.csv");
        fs::write(&other_source,"Category,Amount\nA,1\n").unwrap();
        let undisclosed = crate::register_csv_inner(&project,other_source.to_str().unwrap()).unwrap();
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&response(&undisclosed.id,json!({"kind":"rows"}))).unwrap_err().code,"proposal_evidence_missing");
        let mut unknown: Value = serde_json::from_str(&valid).unwrap();
        unknown["unexpected"] = json!(true);
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&unknown.to_string()).unwrap_err().code,"invalid_proposal");
        unknown = serde_json::from_str(&valid).unwrap();
        unknown["schema_version"] = json!(2);
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&unknown.to_string()).unwrap_err().code,"invalid_proposal");
        fs::write(&source,"Category,Amount\nA,70\nA,11\nB,2\n").unwrap();
        assert!(propose(&project,&project_id,&conversation_id,&turn,&valid).is_err());
        assert!(list(&project,&project_id,&conversation_id).unwrap().is_empty());
    }

    #[test]
    fn migrates_existing_conversation_project_and_rejects_unpinned_turns() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let conn = db(&project).unwrap();
        conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1", [&turn]).unwrap();
        conn.execute_batch("DROP TABLE conversation_proposals; PRAGMA user_version=18;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let valid = response(&dataset,json!({"kind":"rows"}));
        assert!(propose(&project,&project_id,&conversation_id,&turn,&valid).is_ok());
        let conn = db(&project).unwrap();
        let local_turn = Uuid::new_v4().to_string();
        let timestamp = now();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,2,'local_only',?3,?3)", params![local_turn,conversation_id,timestamp]).unwrap();
        assert_eq!(propose(&project,&project_id,&conversation_id,&local_turn,&valid).unwrap_err().code,"proposal_turn_missing");
        let unpinned_turn = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,3,'completed',?3,?3)", params![unpinned_turn,conversation_id,timestamp]).unwrap();
        assert_eq!(propose(&project,&project_id,&conversation_id,&unpinned_turn,&valid).unwrap_err().code,"proposal_evidence_missing");
        drop(conn);
        conversation::delete(&project,&project_id,&conversation_id).unwrap();
        let conn = db(&project).unwrap();
        let remaining: i64 = conn.query_row("SELECT COUNT(*) FROM conversation_proposals",[],|row|row.get(0)).unwrap();
        assert_eq!(remaining,0);
    }

    #[test]
    fn analyst_decisions_are_exact_durable_and_inert() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let first = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        let second = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"group","group_by":["Category"],
                "aggregations":[{"op":"sum","column":"Amount","alias":"total"}]}))).unwrap();
        let other = conversation::create(&project,&project_id).unwrap();
        assert_eq!(decide(&project,&project_id,&other.summary.id,&turn,&first.id,&first.binding,true)
            .unwrap_err().code,"proposal_missing");
        assert_eq!(decide(&project,&project_id,&conversation_id,&Uuid::new_v4().to_string(),&first.id,&first.binding,true)
            .unwrap_err().code,"proposal_missing");
        assert_eq!(decide(&project,&project_id,&conversation_id,&turn,&first.id,"wrong",true)
            .unwrap_err().code,"proposal_changed");
        assert_eq!(decide(&project,&project_id,&conversation_id,&turn,&first.id,&first.binding,true)
            .unwrap().status,ProposalStatus::Approved);
        assert_eq!(decide(&project,&project_id,&conversation_id,&turn,&first.id,&first.binding,true)
            .unwrap_err().code,"proposal_decided");
        assert_eq!(decide(&project,&project_id,&conversation_id,&turn,&second.id,&second.binding,false)
            .unwrap().status,ProposalStatus::Rejected);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let saved = list(&project,&project_id,&conversation_id).unwrap();
        assert_eq!(saved[0].status,ProposalStatus::Approved);
        assert_eq!(saved[1].status,ProposalStatus::Rejected);
        let conn = db(&project).unwrap();
        let counts: (i64,i64,i64) = conn.query_row("SELECT (SELECT COUNT(*) FROM plan_steps),
            (SELECT COUNT(*) FROM executions),(SELECT COUNT(*) FROM representations)", [],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(counts,(0,0,0));
    }

    #[test]
    fn source_and_proposal_changes_invalidate_approval() {
        let (project,project_id,conversation_id,turn,dataset,source) = setup();
        let first = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&first.id,&first.binding,true).unwrap();
        let second = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"rows","limit":11}))).unwrap();
        let conn = db(&project).unwrap();
        conn.execute("UPDATE conversation_proposals SET request_json=?1 WHERE id=?2",
            params![serde_json::to_string(&json!({"kind":"rows","limit":12})).unwrap(),first.id]).unwrap();
        drop(conn);
        assert_eq!(list(&project,&project_id,&conversation_id).unwrap()[0].status,ProposalStatus::Invalidated);
        fs::write(&source,"Category,Amount\nA,70\nA,11\nB,2\n").unwrap();
        assert_eq!(list(&project,&project_id,&conversation_id).unwrap()[1].status,ProposalStatus::Invalidated);
        assert_eq!(decide(&project,&project_id,&conversation_id,&turn,&second.id,&second.binding,true)
            .unwrap_err().code,"proposal_decided");
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert!(list(&project,&project_id,&conversation_id).unwrap().iter()
            .all(|item| item.status == ProposalStatus::Invalidated));
    }

    #[test]
    fn schema_nineteen_proposals_survive_decision_migration() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE conversation_proposals").unwrap();
        create_tables(&conn).unwrap();
        let proposal_id = Uuid::new_v4().to_string();
        let investigation_id: String = conn.query_row("SELECT investigation_id FROM conversations WHERE id=?1",
            [&conversation_id], |row| row.get(0)).unwrap();
        let fingerprint: String = conn.query_row("SELECT fingerprint FROM datasets WHERE id=?1",
            [&dataset], |row| row.get(0)).unwrap();
        conn.execute("INSERT INTO conversation_proposals(id,conversation_id,turn_id,investigation_id,
            dataset_id,source_fingerprint,request_json,schema_version,created_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8)",
            params![proposal_id,conversation_id,turn,investigation_id,dataset,fingerprint,
                serde_json::to_string(&json!({"kind":"rows","limit":10})).unwrap(),now()]).unwrap();
        conn.pragma_update(None,"user_version",19).unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let saved = list(&project,&project_id,&conversation_id).unwrap();
        assert_eq!(saved.len(),1);
        assert_eq!(saved[0].status,ProposalStatus::Pending);
        assert_eq!(decide(&project,&project_id,&conversation_id,&turn,&proposal_id,&saved[0].binding,true)
            .unwrap().status,ProposalStatus::Approved);
    }

    #[test]
    fn approved_rows_and_group_execute_once_with_evidence_and_replay() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let control = AnalyticsControl::default();
        for request in [
            json!({"kind":"rows","filters":{"op":"gt","column":"Amount","value":"5"},
                "sort":[{"column":"Amount","direction":"desc","nulls":"last"}],"limit":10}),
            json!({"kind":"group","group_by":["Category"],
                "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10}),
        ] {
            let proposal = propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,request)).unwrap();
            decide(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,true).unwrap();
            let finished = run(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,&control).unwrap();
            assert_eq!(finished.run_status,Some(ProposalRunStatus::Succeeded));
            assert_eq!(finished.result_row_count,Some(2));
            assert!(finished.evidence_id.is_some());
            assert_eq!(run(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,&control)
                .unwrap_err().code,"proposal_not_runnable");
            let saved = analytics::get_execution_result_inner(&project,finished.execution_id.as_deref().unwrap(),None,&control).unwrap();
            assert_eq!(saved.rows.len(),2);
            let conn = db(&project).unwrap();
            let (step,execution,evidence): (String,String,String) = conn.query_row(
                "SELECT s.id,e.id,v.id FROM conversation_proposals p
                 JOIN plan_steps s ON s.id=p.step_id AND s.investigation_id=p.investigation_id
                 JOIN executions e ON e.id=p.execution_id AND e.plan_step_id=s.id AND e.status='succeeded'
                 JOIN investigation_evidence v ON v.id=p.evidence_id AND v.execution_id=e.id
                 WHERE p.id=?1", [&proposal.id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
            assert_eq!(Some(step),finished.step_id);
            assert_eq!(Some(execution),finished.execution_id);
            assert_eq!(Some(evidence),finished.evidence_id);
        }
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert!(list(&project,&project_id,&conversation_id).unwrap().iter()
            .all(|p| p.run_status == Some(ProposalRunStatus::Succeeded) && p.evidence_id.is_some()));
    }

    #[test]
    fn result_preview_survives_reopen_and_pins_only_to_selected_conversation() {
        let (project,project_id,conversation_id,turn,dataset,source) = setup();
        let control = AnalyticsControl::default();
        let proposal = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"group","group_by":["Category"],
                "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,true).unwrap();
        let result = run(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,&control).unwrap();
        let preview = result.preview.as_ref().unwrap();
        assert_eq!(preview["rows"].as_array().unwrap().len(),2);
        assert!(preview["rows"].to_string().contains("18"));
        let execution_id = result.execution_id.unwrap();
        context::set(&project,&project_id,&conversation_id,vec![context::Selection::AnalyticalResult { id:execution_id.clone() }]).unwrap();
        let other = conversation::create(&project,&project_id).unwrap();
        let conn = db(&project).unwrap();
        assert!(context::assemble(&conn,&project_id,&other.summary.id,24*1024).unwrap().pins.is_empty());
        let disclosed = context::assemble(&conn,&project_id,&conversation_id,24*1024).unwrap();
        assert!(disclosed.markdown.contains("18"));
        assert_eq!(serde_json::to_value(&disclosed.pins[0]).unwrap()["snapshot"]["table"]["rows"].as_array().unwrap().len(),2);
        drop(conn);
        fs::write(&source,"Category,Amount\nA,70\nA,11\nB,2\n").unwrap();
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let conn = db(&project).unwrap();
        let historical = context::assemble(&conn,&project_id,&conversation_id,24*1024).unwrap();
        assert_eq!(serde_json::to_value(&historical.pins[0]).unwrap()["snapshot"]["status"],"stale");
        assert!(historical.markdown.contains("18"));
        assert_eq!(list(&project,&project_id,&conversation_id).unwrap()[0].preview.as_ref().unwrap(),preview);
    }

    #[test]
    fn schema_twenty_one_adds_bounded_result_preview_storage() {
        let (project,_,_,_,_,_) = setup();
        let conn = db(&project).unwrap();
        conn.execute_batch("ALTER TABLE conversation_proposals DROP COLUMN result_preview_json;
            PRAGMA user_version=21;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let conn = db(&project).unwrap();
        let present: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_proposals')
            WHERE name='result_preview_json')",[],|r|r.get(0)).unwrap();
        assert!(present);
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(),crate::SCHEMA_VERSION as i64);
    }

    #[test]
    fn historical_preview_is_recovered_explicitly_with_conversation_scope() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let control = AnalyticsControl::default();
        let proposal = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,true).unwrap();
        run(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,&control).unwrap();
        let conn = db(&project).unwrap();
        conn.execute("UPDATE conversation_proposals SET result_preview_json=NULL WHERE id=?1",[&proposal.id]).unwrap();
        drop(conn);
        let foreign = conversation::create(&project,&project_id).unwrap();
        assert_eq!(pin_preview(&project,&project_id,&foreign.summary.id,&turn,&proposal.id,&control)
            .unwrap_err().code,"proposal_missing");
        let restored = pin_preview(&project,&project_id,&conversation_id,&turn,&proposal.id,&control).unwrap();
        assert_eq!(restored.preview.as_ref().unwrap()["rows"].as_array().unwrap().len(),3);
        assert_eq!(pin_preview(&project,&project_id,&conversation_id,&turn,&proposal.id,&control)
            .unwrap().preview,restored.preview);
    }

    #[test]
    fn complete_result_enters_session_registry_and_notebook_but_partial_does_not() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let control = AnalyticsControl::default();
        let complete = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"group","group_by":["Category"],
                "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&complete.id,&complete.binding,true).unwrap();
        let finished = run(&project,&project_id,&conversation_id,&turn,&complete.id,&complete.binding,&control).unwrap();
        let evidence_id = finished.evidence_id.unwrap();
        let published = evidence::publish_result(&project,&evidence_id,"Analysis_test",&control).unwrap();
        let published = serde_json::to_value(published).unwrap();
        let result_id = published["result_id"].as_str().unwrap();
        assert_eq!(list(&project,&project_id,&conversation_id).unwrap()[0].result_id.as_deref(),Some(result_id));
        let attached = evidence::attach(&project,&evidence_id,None,Some("Conversation analysis")).unwrap();
        assert_eq!(serde_json::to_value(attached).unwrap()["notebooks"].as_array().unwrap().len(),1);
        let conn = db(&project).unwrap();
        let registered: i64 = conn.query_row("SELECT COUNT(*) FROM named_results WHERE id=?1",[result_id],|r|r.get(0)).unwrap();
        assert_eq!(registered,1);
        drop(conn);

        let partial = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"rows","sort":[{"column":"Amount","direction":"desc","nulls":"last"}],"limit":1}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&partial.id,&partial.binding,true).unwrap();
        let partial = run(&project,&project_id,&conversation_id,&turn,&partial.id,&partial.binding,&control).unwrap();
        assert_eq!(partial.preview.as_ref().unwrap()["has_more"],true);
        assert_eq!(evidence::publish_result(&project,partial.evidence_id.as_deref().unwrap(),"Analysis_partial",&control)
            .unwrap_err().code,"result_incomplete");
    }

    #[test]
    fn run_denies_rejection_stale_revision_and_foreign_conversation() {
        let (project,project_id,conversation_id,turn,dataset,source) = setup();
        let control = AnalyticsControl::default();
        let rejected = propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&rejected.id,&rejected.binding,false).unwrap();
        assert_eq!(run(&project,&project_id,&conversation_id,&turn,&rejected.id,&rejected.binding,&control)
            .unwrap_err().code,"proposal_not_runnable");
        let approved = propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,json!({"kind":"rows","limit":11}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&approved.id,&approved.binding,true).unwrap();
        let other = conversation::create(&project,&project_id).unwrap();
        assert_eq!(run(&project,&project_id,&other.summary.id,&turn,&approved.id,&approved.binding,&control)
            .unwrap_err().code,"proposal_missing");
        assert_eq!(run(&project,&project_id,&conversation_id,&Uuid::new_v4().to_string(),&approved.id,&approved.binding,&control)
            .unwrap_err().code,"proposal_missing");
        fs::write(&source,"Category,Amount\nA,70\nA,11\nB,2\n").unwrap();
        assert!(run(&project,&project_id,&conversation_id,&turn,&approved.id,&approved.binding,&control).is_err());
        let conn = db(&project).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM plan_steps",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }

    #[test]
    fn cancellation_stops_the_recorded_run_without_retry() {
        use std::sync::{Arc, Barrier};
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let proposal = propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,true).unwrap();
        let control = AnalyticsControl::default();
        let ready = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        control.pause_after_record(ready.clone(),release.clone());
        let (thread_project,thread_project_id,thread_conversation,thread_turn,thread_id,thread_binding,thread_control) =
            (project.clone(),project_id.clone(),conversation_id.clone(),turn.clone(),proposal.id.clone(),proposal.binding.clone(),control.clone());
        let worker = std::thread::spawn(move || run(&thread_project,&thread_project_id,&thread_conversation,
            &thread_turn,&thread_id,&thread_binding,&thread_control));
        ready.wait();
        assert_eq!(cancel(&project,&project_id,&conversation_id,&turn,&proposal.id,&control).unwrap().run_status,
            Some(ProposalRunStatus::CancelRequested));
        release.wait();
        assert_eq!(worker.join().unwrap().unwrap_err().code,"cancelled");
        assert_eq!(selected(&project,&project_id,&conversation_id,&turn,&proposal.id).unwrap().run_status,
            Some(ProposalRunStatus::Cancelled));
        assert_eq!(run(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,&control)
            .unwrap_err().code,"proposal_not_runnable");
    }

    #[test]
    fn reopening_recovers_claimed_step_without_dispatching_execution() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let proposal = propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,true).unwrap();
        let mut conn = connected(&project,&project_id).unwrap();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        let request = serde_json::to_string(&proposal.request).unwrap();
        let step = investigation::claim_proposal_step(&tx,&proposal.investigation_id,&dataset,
            &proposal.source_fingerprint,&request,"Synthetic claim").unwrap();
        tx.execute("UPDATE conversation_proposals SET run_status='claimed',step_id=?1,execution_id=?2 WHERE id=?3",
            params![step.step_id,Uuid::new_v4().to_string(),proposal.id]).unwrap();
        tx.commit().unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        assert_eq!(selected(&project,&project_id,&conversation_id,&turn,&proposal.id).unwrap().run_status,
            Some(ProposalRunStatus::Interrupted));
        let conn = db(&project).unwrap();
        let status: String = conn.query_row("SELECT run_status FROM plan_steps WHERE id=?1",[step.step_id],|r|r.get(0)).unwrap();
        assert_eq!(status,"interrupted");
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM executions",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }

    #[test]
    fn busy_engine_fails_claim_and_revokes_unused_step() {
        use std::sync::{Arc, Barrier};
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let proposal = propose(&project,&project_id,&conversation_id,&turn,
            &response(&dataset,json!({"kind":"rows","limit":10}))).unwrap();
        decide(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,true).unwrap();
        let control = AnalyticsControl::default();
        let ready = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        control.pause_after_record(ready.clone(),release.clone());
        let (worker_project,worker_dataset,worker_control) = (project.clone(),dataset.clone(),control.clone());
        let worker = std::thread::spawn(move || analytics::run_analytics_with_id(&worker_project,
            &worker_dataset,serde_json::from_value(json!({"kind":"rows","limit":10})).unwrap(),
            &worker_control,Uuid::new_v4().to_string()));
        ready.wait();
        assert_eq!(run(&project,&project_id,&conversation_id,&turn,&proposal.id,&proposal.binding,&control)
            .unwrap_err().code,"analytics_busy");
        release.wait();
        worker.join().unwrap().unwrap();
        let saved = selected(&project,&project_id,&conversation_id,&turn,&proposal.id).unwrap();
        assert_eq!(saved.run_status,Some(ProposalRunStatus::Failed));
        assert!(saved.run_error.is_some());
        let conn = db(&project).unwrap();
        let status: String = conn.query_row("SELECT status FROM plan_steps WHERE id=?1",
            [saved.step_id.unwrap()],|r|r.get(0)).unwrap();
        assert_eq!(status,"cancelled");
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM executions",[],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }
}
