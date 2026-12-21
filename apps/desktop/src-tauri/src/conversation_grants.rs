//! Host ledger and consent lifecycle for ADR 0015 conversation authorization.
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex}, time::{Duration as StdDuration, Instant}};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{context::{persistent, Selection}, summary};
use crate::{db, error, now, storage_error, Result};

const MAX_HOURS: i64 = 8;
const MAX_CLAIMS: i64 = 20;
const MAX_PAYLOAD: usize = 128 * 1024;
const REVIEW_TTL: StdDuration = StdDuration::from_secs(300);

struct Review {
    token: String,
    session: ProjectSession,
    conversation_id: String,
    scope: Scope,
    expires: Instant,
}
static REVIEW: Mutex<Option<Review>> = Mutex::new(None);

#[derive(Serialize)]
pub(crate) struct ScopePreview {
    token: String,
    model: String,
    effort: String,
    purposes: Vec<String>,
    investigation_id: Option<String>,
    history_policy: String,
    resources: Vec<ResourceScope>,
    hours: i64,
    request_limit: i64,
    expires_in_seconds: u64,
}

#[derive(Serialize)]
pub(crate) struct Status {
    id: String,
    model: String,
    effort: String,
    status: String,
    remaining: i64,
    claim_limit: i64,
    expires_at: String,
    purposes: Vec<String>,
    investigation_id: Option<String>,
    history_policy: String,
    resources: Vec<ResourceScope>,
}

#[derive(Clone)]
pub(crate) struct ProjectSession {
    path: PathBuf,
    project_id: String,
    id: String,
    live: Arc<Mutex<bool>>,
    files: Option<Arc<Result<crate::project_files::Workspace>>>,
}

impl ProjectSession {
    pub(crate) fn new(path: PathBuf, project_id: String) -> Self {
        Self { path, project_id, id: Uuid::new_v4().to_string(), live: Arc::new(Mutex::new(true)), files: None }
    }

    pub(crate) fn path(&self) -> &Path { &self.path }
    pub(crate) fn project_id(&self) -> &str { &self.project_id }

    pub(crate) fn with_files(mut self, files: Arc<Result<crate::project_files::Workspace>>) -> Self {
        self.files = Some(files);
        self
    }

    pub(crate) fn files(&self) -> Option<&Result<crate::project_files::Workspace>> {
        self.files.as_deref()
    }

    /// Invalidate memory before attempting the durable revocation write. A failed
    /// write cannot make this session usable again.
    pub(crate) fn close(&self) -> Result<()> {
        let mut live = self.live.lock().map_err(|_| storage_error())?;
        *live = false;
        let conn = db(&self.path)?;
        conn.execute("UPDATE conversation_scoped_grants SET status='revoked',revoked_at=?1,revocation_reason='project_closed'
            WHERE project_id=?2 AND session_id=?3 AND status IN ('active','exhausted')", params![now(), self.project_id, self.id])
            .map_err(|_| storage_error())?;
        Ok(())
    }

    pub(crate) fn guard(&self) -> Result<std::sync::MutexGuard<'_, bool>> {
        let guard = self.live.lock().map_err(|_| storage_error())?;
        if !*guard { return Err(denied()); }
        Ok(guard)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProviderBinding {
    harness: String,
    account_digest: String,
    route: String,
    configuration_digest: String,
    model: String,
    effort: String,
    service_tier: String,
}

impl ProviderBinding {
    /// Only a freshly admitted native diagnostic can create a production binding.
    /// The harness identity includes the Codex binary, version and credential store;
    /// the configuration digest identifies the enforced read-only launch profile.
    pub(crate) fn verified(diagnostic: &crate::audit::advisory::codex::Diagnostic,
        model: &str, effort: &str, service_tier: &str) -> Result<Self> {
        let identity = crate::audit::advisory::codex::chat_admission(diagnostic, model, effort)?;
        if !crate::audit::advisory::codex::valid_chat_effort(effort) || service_tier != "auto" { return Err(denied()); }
        let profile: &[u8] = if super::provider::native_transport_selected() {
            b"codex-app-server/0.177.3/read-only/no-tools/project-home/native-chatgpt/v1"
        } else {
            b"codex-exec/strict/read-only/no-mcp/no-global-instructions/native-chatgpt/v1"
        };
        Ok(Self { harness: identity.harness, account_digest: digest(&identity.account),
            route: "native_chatgpt".into(),
            configuration_digest: digest(profile),
            model: model.into(), effort: effort.into(), service_tier: service_tier.into() })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResourceScope {
    pub(crate) selection: Selection,
    pub(crate) source_revision: String,
    pub(crate) projection: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scope {
    pub(super) provider: ProviderBinding,
    pub(super) purposes: Vec<String>,
    pub(super) investigation_id: Option<String>,
    pub(super) history_policy: String,
    pub(super) context_revision: i64,
    pub(super) resources: Vec<ResourceScope>,
}

#[derive(Debug)]
pub(super) struct Grant {
    pub(super) id: String,
    pub(super) scope: Scope,
    pub(super) claims: i64,
}

pub(super) fn check_prepared(grant: &Grant, provider: &ProviderBinding, purpose: &str,
    investigation: Option<&str>, history_policy: &str, resources: &[ResourceScope]) -> Result<()> {
    if &grant.scope.provider != provider || !grant.scope.purposes.iter().any(|p| p == purpose)
        || (investigation.is_some() && grant.scope.investigation_id.as_deref()!=investigation)
        || (investigation.is_none() && !matches!(purpose,"ask"|"analyze"))
        || !(grant.scope.history_policy==history_policy ||
            grant.scope.history_policy=="bounded_conversation" && history_policy=="none")
        || resources.len() > grant.scope.resources.len()
        || resources.iter().any(|resource| !grant.scope.resources.contains(resource)) { return Err(denied()); }
    Ok(())
}

fn denied() -> crate::AppError { error("conversation_grant_consent_required", "Review conversation authorization for this exact request.") }
fn unavailable(status: &str) -> crate::AppError {
    match status {
        "expired" => error("conversation_grant_expired", "Conversation authorization expired. Review and renew it."),
        "revoked" => error("conversation_grant_revoked", "Conversation authorization was revoked. Review it again."),
        "exhausted" => error("conversation_grant_insufficient", "Conversation authorization has no requests left. Review a renewal."),
        _ => denied(),
    }
}
fn expire(conn: &Connection) -> Result<()> {
    conn.execute("UPDATE conversation_scoped_grants SET status='expired',revoked_at=?1,revocation_reason='expired'
        WHERE status='active' AND expires_at<=?1", [now()]).map_err(|_| storage_error())?;
    Ok(())
}
fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }
fn valid_digest(value: &str) -> bool { value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) }

fn validate_scope(scope: &Scope) -> Result<()> {
    let p = &scope.provider;
    if p.harness.is_empty() || !valid_digest(&p.account_digest) || p.route != "native_chatgpt"
        || !valid_digest(&p.configuration_digest) || p.model.is_empty()
        || !crate::audit::advisory::codex::valid_chat_effort(&p.effort)
        || p.service_tier.is_empty() || scope.context_revision < 0
        || !matches!(scope.history_policy.as_str(), "none" | "bounded_conversation")
        || scope.purposes.is_empty() || scope.purposes.len() > 6
        || scope.purposes.iter().any(|purpose| !matches!(purpose.as_str(), "ask" | "analyze" | "plan" | "step_proposal" | "progress" | "synthesis"))
        || scope.resources.len() > 8 || scope.resources.iter().any(|item|
            !valid_digest(&item.source_revision) || !matches!(item.projection.as_str(), "metadata" | "bounded_preview" | "bounded_result")) {
        return Err(denied());
    }
    let mut purposes = scope.purposes.clone();
    purposes.sort(); purposes.dedup();
    if purposes.len() != scope.purposes.len() { return Err(denied()); }
    let mut selections = std::collections::HashSet::new();
    if scope.resources.iter().any(|r| !selections.insert(&r.selection)) { return Err(denied()); }
    Ok(())
}

fn current_resources(conn: &Connection, project_id: &str, conversation_id: &str, scope: &Scope) -> Result<()> {
    let (revision, selected) = persistent::grant_scope(conn, project_id, conversation_id)?;
    if revision != scope.context_revision || selected.len() != scope.resources.len() { return Err(denied()); }
    for (selection, source_revision) in selected {
        if !scope.resources.iter().any(|r| r.selection == selection && r.source_revision == source_revision) { return Err(denied()); }
    }
    Ok(())
}

fn projection(selection: &Selection) -> &'static str {
    match selection {
        Selection::Dataset { .. } | Selection::NotebookCell { .. } => "bounded_preview",
        Selection::RetainedOutput { .. } | Selection::AnalyticalResult { .. } => "bounded_result",
    }
}

pub(crate) fn prepare_review(session: ProjectSession, conversation_id: &str, model: &str, effort: &str,
    investigation_id: Option<String>) -> Result<ScopePreview> {
    let _live = session.guard()?;
    let diagnostic = crate::audit::advisory::probe()?;
    let provider = ProviderBinding::verified(&diagnostic,model,effort,"auto")?;
    let conn = super::connected(session.path(),session.project_id())?;
    summary(&conn,session.project_id(),conversation_id)?;
    if let Some(investigation) = &investigation_id {
        crate::investigation::plan::request_binding_for(&conn,session.project_id(),conversation_id,investigation)?;
    }
    let (context_revision,selected)=persistent::grant_scope(&conn,session.project_id(),conversation_id)?;
    let resources=selected.into_iter().map(|(selection,source_revision)| ResourceScope {
        projection:projection(&selection).into(),selection,source_revision
    }).collect::<Vec<_>>();
    let scope=Scope { provider,purposes:["ask","analyze","plan","step_proposal","progress","synthesis"]
        .iter().map(|s|(*s).into()).collect(),investigation_id:investigation_id.clone(),
        history_policy:"bounded_conversation".into(),context_revision,resources:resources.clone() };
    validate_scope(&scope)?;
    let token=Uuid::new_v4().to_string();
    *REVIEW.lock().map_err(|_| storage_error())?=Some(Review { token:token.clone(),session:session.clone(),
        conversation_id:conversation_id.into(),scope,expires:Instant::now()+REVIEW_TTL });
    Ok(ScopePreview { token,model:model.into(),effort:effort.into(),purposes:["ask","analyze","plan","step_proposal","progress","synthesis"]
        .iter().map(|s|(*s).into()).collect(),investigation_id,history_policy:"bounded_conversation".into(),
        resources,hours:MAX_HOURS,request_limit:MAX_CLAIMS,expires_in_seconds:REVIEW_TTL.as_secs() })
}

pub(crate) fn authorize_review(session: &ProjectSession, conversation_id: &str, token: &str,
    accepted: bool, reload_disabled: bool) -> Result<Status> {
    if !accepted || !reload_disabled { return Err(denied()); }
    let review={
        let mut slot=REVIEW.lock().map_err(|_| storage_error())?;
        let candidate=slot.as_ref().ok_or_else(denied)?;
        if candidate.token!=token || candidate.conversation_id!=conversation_id || candidate.session.id!=session.id
            || Instant::now()>=candidate.expires { return Err(denied()); }
        slot.take().ok_or_else(denied)?
    };
    let diagnostic=crate::audit::advisory::probe()?;
    let current=ProviderBinding::verified(&diagnostic,&review.scope.provider.model,&review.scope.provider.effort,"auto")?;
    if current!=review.scope.provider { return Err(denied()); }
    let grant=issue(session,conversation_id,&review.scope,MAX_HOURS,MAX_CLAIMS,true)?;
    status(session,conversation_id)?.filter(|s|s.id==grant.id).ok_or_else(storage_error)
}

pub(crate) fn status(session: &ProjectSession, conversation_id: &str) -> Result<Option<Status>> {
    let _live=session.guard()?;
    let conn=super::connected(session.path(),session.project_id())?;
    summary(&conn,session.project_id(),conversation_id)?;
    expire(&conn)?;
    let row:Option<(String,String,String,i64,i64,String,String)>=conn.query_row(
        "SELECT id,scope_json,status,claim_count,claim_limit,expires_at,scope_digest
        FROM conversation_scoped_grants WHERE project_id=?1 AND conversation_id=?2 AND session_id=?3
        ORDER BY rowid DESC LIMIT 1",
        params![session.project_id,conversation_id,session.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)))
        .optional().map_err(|_| storage_error())?;
    let Some((id,json,mut state,claims,limit,expires_at,scope_digest))=row else { return Ok(None); };
    if digest(json.as_bytes())!=scope_digest { return Err(denied()); }
    let scope:Scope=serde_json::from_str(&json).map_err(|_| denied())?;
    validate_scope(&scope)?;
    if state=="active" && current_resources(&conn,session.project_id(),conversation_id,&scope).is_err() {
        state="scope_changed".into();
    }
    Ok(Some(Status { id,model:scope.provider.model.clone(),effort:scope.provider.effort.clone(),status:state,
        remaining:(limit-claims).max(0),claim_limit:limit,expires_at,purposes:scope.purposes,
        investigation_id:scope.investigation_id,history_policy:scope.history_policy,resources:scope.resources }))
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS conversation_scoped_grants (
        id TEXT PRIMARY KEY, schema_version INTEGER NOT NULL CHECK(schema_version=1),
        project_id TEXT NOT NULL, conversation_id TEXT NOT NULL REFERENCES conversations(id),
        session_id TEXT NOT NULL, scope_json TEXT NOT NULL CHECK(length(CAST(scope_json AS BLOB))<=8192),
        scope_digest TEXT NOT NULL, created_at TEXT NOT NULL, expires_at TEXT NOT NULL,
        claim_limit INTEGER NOT NULL CHECK(claim_limit BETWEEN 1 AND 20),
        claim_count INTEGER NOT NULL DEFAULT 0 CHECK(claim_count BETWEEN 0 AND claim_limit),
        spending_attested_at TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN ('active','revoked','expired','exhausted')),
        revoked_at TEXT, revocation_reason TEXT);
        CREATE INDEX IF NOT EXISTS scoped_grants_owner ON conversation_scoped_grants(project_id,conversation_id,session_id);
        CREATE TABLE IF NOT EXISTS conversation_scoped_grant_claims (
        request_id TEXT PRIMARY KEY, grant_id TEXT NOT NULL REFERENCES conversation_scoped_grants(id),
        project_id TEXT NOT NULL, conversation_id TEXT NOT NULL, claimed_at TEXT NOT NULL,
        purpose TEXT NOT NULL, investigation_id TEXT, disclosure_manifest TEXT NOT NULL
            CHECK(length(CAST(disclosure_manifest AS BLOB))<=8192), payload_snapshot TEXT NOT NULL
            CHECK(length(CAST(payload_snapshot AS BLOB))<=131072),
        payload_digest TEXT NOT NULL, evidence_digest TEXT NOT NULL, scope_digest TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS scoped_grant_claim_owner ON conversation_scoped_grant_claims(grant_id);")
        .map_err(|_| storage_error())
}

pub(crate) fn recover(conn: &Connection) -> Result<()> {
    conn.execute("UPDATE conversation_scoped_grants SET status='revoked',revoked_at=?1,revocation_reason='app_restart'
        WHERE status IN ('active','exhausted')", [now()]).map_err(|_| storage_error())?;
    Ok(())
}

/// Called only after explicit review and a recorded spending attestation.
pub(super) fn issue(session: &ProjectSession, conversation_id: &str, scope: &Scope,
    hours: i64, claim_limit: i64, spending_attested: bool) -> Result<Grant> {
    let _live = session.guard()?;
    if !spending_attested || !(1..=MAX_HOURS).contains(&hours) || !(1..=MAX_CLAIMS).contains(&claim_limit) { return Err(denied()); }
    validate_scope(scope)?;
    let mut conn = super::connected(&session.path, &session.project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    summary(&tx, &session.project_id, conversation_id)?;
    current_resources(&tx, &session.project_id, conversation_id, scope)?;
    let created = Utc::now();
    let expires = created + Duration::hours(hours);
    let id = Uuid::new_v4().to_string();
    let scope_json = serde_json::to_string(scope).map_err(|_| storage_error())?;
    let scope_digest = digest(scope_json.as_bytes());
    if scope_json.len() > 8192 { return Err(denied()); }
    tx.execute("UPDATE conversation_scoped_grants SET status='revoked',revoked_at=?1,revocation_reason='superseded'
        WHERE project_id=?2 AND conversation_id=?3 AND session_id=?4 AND status IN ('active','exhausted')",
        params![created.to_rfc3339(), session.project_id, conversation_id, session.id]).map_err(|_| storage_error())?;
    tx.execute("INSERT INTO conversation_scoped_grants VALUES (?1,1,?2,?3,?4,?5,?6,?7,?8,?9,0,?10,'active',NULL,NULL)",
        params![id, session.project_id, conversation_id, session.id, scope_json, scope_digest,
            created.to_rfc3339(), expires.to_rfc3339(), claim_limit, created.to_rfc3339()])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(Grant { id, scope: scope.clone(), claims: 0 })
}

fn load(tx: &Connection, session: &ProjectSession, conversation_id: &str, id: &str) -> Result<(Grant, String)> {
    let row: Option<(i64,String,String,String,i64,i64,String,String,String,String)> = tx.query_row(
        "SELECT schema_version,scope_json,scope_digest,status,claim_count,claim_limit,expires_at,spending_attested_at,project_id,session_id
         FROM conversation_scoped_grants WHERE id=?1 AND conversation_id=?2", params![id,conversation_id], |r|
            Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?)))
        .optional().map_err(|_| storage_error())?;
    let Some((version,json,scope_hash,status,claims,limit,expires,attested,project,session_id)) = row else { return Err(denied()); };
    if version != 1 || project != session.project_id || session_id != session.id
        || limit > MAX_CLAIMS || digest(json.as_bytes()) != scope_hash { return Err(denied()); }
    if status != "active" { return Err(unavailable(&status)); }
    if claims >= limit { return Err(unavailable("exhausted")); }
    let scope: Scope = serde_json::from_str(&json).map_err(|_| denied())?;
    validate_scope(&scope)?;
    let expiry = DateTime::parse_from_rfc3339(&expires).map_err(|_| denied())?;
    let attestation = DateTime::parse_from_rfc3339(&attested).map_err(|_| denied())?;
    let created: String = tx.query_row("SELECT created_at FROM conversation_scoped_grants WHERE id=?1",[id],|r|r.get(0)).map_err(|_| storage_error())?;
    let creation = DateTime::parse_from_rfc3339(&created).map_err(|_| denied())?;
    if expiry <= Utc::now() { return Err(unavailable("expired")); }
    if expiry > creation + Duration::hours(MAX_HOURS)
        || attestation < creation || attestation > Utc::now() + Duration::minutes(1) { return Err(denied()); }
    current_resources(tx, &session.project_id, conversation_id, &scope)?;
    Ok((Grant { id: id.to_owned(), scope, claims }, scope_hash))
}

pub(super) fn validate(session: &ProjectSession, conversation_id: &str, id: &str, current_provider: &ProviderBinding) -> Result<Grant> {
    let _live = session.guard()?;
    let conn = super::connected(&session.path, &session.project_id)?;
    expire(&conn)?;
    summary(&conn, &session.project_id, conversation_id)?;
    let (grant, _) = load(&conn, session, conversation_id, id)?;
    if &grant.scope.provider != current_provider {
        conn.execute("UPDATE conversation_scoped_grants SET status='revoked',revoked_at=?1,revocation_reason='provider_changed' WHERE id=?2 AND status='active'",
            params![now(),id]).map_err(|_| storage_error())?;
        return Err(denied());
    }
    Ok(grant)
}

// Preparation binds the already reviewed scope. Dispatch still proves current
// account, binary, model and subscription before this grant can be claimed.
pub(super) fn prepare_bound(session: &ProjectSession, conversation_id: &str, id: &str, model: &str, effort: &str) -> Result<Grant> {
    let _live = session.guard()?;
    let conn = super::connected(&session.path, &session.project_id)?;
    let (grant, _) = load(&conn, session, conversation_id, id)?;
    if grant.scope.provider.model != model || grant.scope.provider.effort != effort { return Err(denied()); }
    Ok(grant)
}

pub(super) struct Claim<'a> {
    pub(super) request_id: &'a str,
    pub(super) purpose: &'a str,
    pub(super) investigation_id: Option<&'a str>,
    pub(super) revision_id: Option<&'a str>,
    pub(super) revision_digest: Option<&'a str>,
    pub(super) history_policy: &'a str,
    pub(super) resources: &'a [ResourceScope],
    pub(super) payload: &'a str,
    pub(super) evidence_digest: &'a str,
}

#[cfg(test)]
pub(super) fn claim(session: &ProjectSession, conversation_id: &str, grant_id: &str,
    current_provider: &ProviderBinding, request: Claim<'_>) -> Result<Grant> {
    let _live = session.guard()?;
    if Uuid::parse_str(request.request_id).is_err() || request.payload.is_empty()
        || request.payload.len() > MAX_PAYLOAD || !valid_digest(request.evidence_digest) { return Err(denied()); }
    // Standalone claims are test-only. Planned claims require the existing turn
    // and plan-budget records in the provider's shared transaction.
    if request.investigation_id.is_some() { return Err(denied()); }
    let mut conn = super::connected(&session.path, &session.project_id)?;
    expire(&conn)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    tx.execute("INSERT OR IGNORE INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
        SELECT ?1,?2,COALESCE(MAX(sequence),0)+1,'running',?3,?3 FROM conversation_turns WHERE conversation_id=?2",
        params![request.request_id,conversation_id,now()]).map_err(|_| storage_error())?;
    let grant = claim_in_tx(&tx,session,conversation_id,grant_id,current_provider,request)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(grant)
}

pub(super) fn claim_in_tx(tx: &Connection, session: &ProjectSession, conversation_id: &str,
    grant_id: &str, current_provider: &ProviderBinding, request: Claim<'_>) -> Result<Grant> {
    if Uuid::parse_str(request.request_id).is_err() || request.payload.is_empty()
        || request.payload.len() > MAX_PAYLOAD || !valid_digest(request.evidence_digest) { return Err(denied()); }
    summary(tx, &session.project_id, conversation_id)?;
    let active: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM conversation_turns
        WHERE id=?1 AND conversation_id=?2 AND status='running')",
        params![request.request_id,conversation_id],|r|r.get(0)).map_err(|_| storage_error())?;
    if !active { return Err(denied()); }
    let (grant, scope_digest) = load(tx, session, conversation_id, grant_id)?;
    if &grant.scope.provider != current_provider {
        tx.execute("UPDATE conversation_scoped_grants SET status='revoked',revoked_at=?1,revocation_reason='provider_changed' WHERE id=?2 AND status='active'",
            params![now(),grant_id]).map_err(|_| storage_error())?;
        return Err(denied());
    }
    if !grant.scope.purposes.iter().any(|p| p == request.purpose)
        || (request.investigation_id.is_some() && grant.scope.investigation_id.as_deref()!=request.investigation_id)
        || (request.investigation_id.is_none() && !matches!(request.purpose,"ask"|"analyze")) { return Err(denied()); }
    if !(grant.scope.history_policy==request.history_policy ||
        grant.scope.history_policy=="bounded_conversation" && request.history_policy=="none")
        || request.resources.len() > grant.scope.resources.len()
        || request.resources.iter().any(|resource| !grant.scope.resources.contains(resource)) { return Err(denied()); }
    if let Some(investigation) = request.investigation_id {
        crate::investigation::plan::require_bound_request(tx,&session.project_id,conversation_id,
            request.request_id,investigation,request.purpose,request.revision_id,request.revision_digest)?;
        let payload_hash: String = tx.query_row("SELECT payload_hash FROM investigation_plan_requests WHERE turn_id=?1",
            [request.request_id],|r|r.get(0)).map_err(|_| storage_error())?;
        if payload_hash != digest(request.payload.as_bytes()) { return Err(denied()); }
    } else if request.revision_id.is_some() || request.revision_digest.is_some() { return Err(denied()); }
    let manifest = serde_json::to_string(request.resources).map_err(|_| denied())?;
    if manifest.len() > 8192 { return Err(denied()); }
    tx.execute("INSERT INTO conversation_scoped_grant_claims VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![request.request_id,grant_id,session.project_id,conversation_id,now(),request.purpose,
            request.investigation_id,manifest,request.payload,digest(request.payload.as_bytes()),request.evidence_digest,scope_digest])
        .map_err(|_| denied())?;
    tx.execute("UPDATE conversation_scoped_grants SET claim_count=claim_count+1,
        status=CASE WHEN claim_count+1>=claim_limit THEN 'exhausted' ELSE status END WHERE id=?1 AND status='active' AND claim_count<claim_limit",[grant_id])
        .map_err(|_| storage_error())?;
    Ok(Grant { claims: grant.claims+1, ..grant })
}

pub(super) fn prelaunch_check(session: &ProjectSession, conversation_id: &str,
    grant_id: &str, request_id: &str, expected_payload: &str) -> Result<()> {
    let _live = session.guard()?;
    let conn = super::connected(&session.path,&session.project_id)?;
    summary(&conn,&session.project_id,conversation_id)?;
    let row: Option<(String,String,String)> = conn.query_row(
        "SELECT status,scope_json,scope_digest FROM conversation_scoped_grants
         WHERE id=?1 AND project_id=?2 AND conversation_id=?3 AND session_id=?4",
        params![grant_id,session.project_id,conversation_id,session.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .optional().map_err(|_| storage_error())?;
    let Some((status,json,scope_digest))=row else { return Err(denied()); };
    if !matches!(status.as_str(),"active"|"exhausted") || digest(json.as_bytes())!=scope_digest { return Err(unavailable(&status)); }
    let scope: Scope=serde_json::from_str(&json).map_err(|_| denied())?;
    validate_scope(&scope)?;
    current_resources(&conn,&session.project_id,conversation_id,&scope)?;
    let evidence_digest: Option<String>=conn.query_row("SELECT evidence_digest FROM conversation_scoped_grant_claims
        WHERE request_id=?1 AND grant_id=?2 AND project_id=?3 AND conversation_id=?4 AND payload_digest=?5",
        params![request_id,grant_id,session.project_id,conversation_id,digest(expected_payload.as_bytes())],|r|r.get(0))
        .optional().map_err(|_| storage_error())?;
    let pins: Option<String>=conn.query_row("SELECT payload FROM conversation_evidence_pins WHERE turn_id=?1",
        [request_id],|r|r.get(0)).optional().map_err(|_| storage_error())?;
    let expected_evidence=digest(pins.as_deref().unwrap_or("[]").as_bytes());
    if evidence_digest.as_deref()!=Some(expected_evidence.as_str()) { return Err(denied()); }
    Ok(())
}

pub(crate) fn revoke(session: &ProjectSession, conversation_id: &str, id: &str, reason: &str) -> Result<()> {
    let _live = session.guard()?;
    if !matches!(reason, "explicit" | "provider_changed" | "superseded") { return Err(denied()); }
    let conn = super::connected(&session.path, &session.project_id)?;
    summary(&conn, &session.project_id, conversation_id)?;
    let changed=conn.execute("UPDATE conversation_scoped_grants SET status='revoked',revoked_at=?1,revocation_reason=?2
        WHERE id=?3 AND project_id=?4 AND conversation_id=?5 AND session_id=?6 AND status IN ('active','exhausted')",
        params![now(),reason,id,session.project_id,conversation_id,session.id]).map_err(|_| storage_error())?;
    if changed==0 { return Err(denied()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread};

    struct Fixture { root: PathBuf, session: ProjectSession, conversation: String }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("scoped-grant-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let project = crate::create_project_inner("Grant", root.to_str().unwrap()).unwrap().project;
            let session = ProjectSession::new(PathBuf::from(project.path), project.id);
            let conversation = super::super::create(session.path(), &session.project_id).unwrap().summary.id;
            Self { root, session, conversation }
        }
        fn scope(&self) -> Scope {
            Scope { provider: ProviderBinding { harness: "verified-binary-hash".into(),
                account_digest: "a".repeat(64), route: "native_chatgpt".into(),
                configuration_digest: "b".repeat(64), model: "synthetic-model".into(),
                effort: "low".into(), service_tier: "auto".into() },
                purposes: vec!["ask".into()], investigation_id: None,
                history_policy: "none".into(), context_revision: 0, resources: vec![] }
        }
        fn issue(&self, limit: i64) -> Grant { issue(&self.session, &self.conversation, &self.scope(), 8, limit, true).unwrap() }
    }
    impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.root); } }

    fn request<'a>(id: &'a str) -> Claim<'a> {
        Claim { request_id: id, purpose: "ask", investigation_id: None, revision_id:None, revision_digest:None,
            history_policy: "none", resources: &[],
            payload: "bounded exact request", evidence_digest: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc" }
    }

    #[test]
    fn migration_from_schema_31_creates_empty_ledger_without_minting_grants() {
        let f = Fixture::new();
        let conn = db(f.session.path()).unwrap();
        conn.execute_batch("DROP TABLE conversation_scoped_grant_claims; DROP TABLE conversation_scoped_grants; PRAGMA user_version=31;").unwrap();
        drop(conn);
        let conn = db(f.session.path()).unwrap();
        let version: i64 = conn.pragma_query_value(None,"user_version",|r|r.get(0)).unwrap();
        let count: i64 = conn.query_row("SELECT count(*) FROM conversation_scoped_grants",[],|r|r.get(0)).unwrap();
        assert_eq!((version,count),(crate::SCHEMA_VERSION,0));
    }

    #[test]
    fn status_reports_remaining_scope_and_revocation_without_cross_conversation_reuse() {
        let f = Fixture::new();
        let mut scope = f.scope();
        scope.purposes = vec!["ask".into(), "analyze".into(), "plan".into()];
        scope.investigation_id = Some("bound-investigation".into());
        scope.history_policy = "bounded_conversation".into();
        let grant = issue(&f.session, &f.conversation, &scope, 8, 20, true).unwrap();
        assert!(check_prepared(&grant, &scope.provider, "ask", None, "none", &[]).is_ok());
        assert!(check_prepared(&grant, &scope.provider, "plan", Some("bound-investigation"), "bounded_conversation", &[]).is_ok());
        assert!(check_prepared(&grant, &scope.provider, "plan", Some("other"), "none", &[]).is_err());
        let info = status(&f.session, &f.conversation).unwrap().unwrap();
        assert_eq!((info.status.as_str(), info.remaining, info.claim_limit), ("active", 20, 20));
        let other = super::super::create(f.session.path(), f.session.project_id()).unwrap().summary.id;
        assert!(status(&f.session, &other).unwrap().is_none());
        revoke(&f.session, &f.conversation, &grant.id, "explicit").unwrap();
        assert_eq!(status(&f.session, &f.conversation).unwrap().unwrap().status, "revoked");
    }

    #[test]
    fn claims_are_atomic_single_use_and_capped() {
        let f = Fixture::new();
        let grant = f.issue(2);
        let id = Uuid::new_v4().to_string();
        let session = f.session.clone(); let conversation = f.conversation.clone();
        let grant_id = grant.id.clone(); let provider = grant.scope.provider.clone();
        let a = thread::spawn(move || claim(&session,&conversation,&grant_id,&provider,request(&id)).is_ok());
        let id = Uuid::new_v4().to_string();
        let session = f.session.clone(); let conversation = f.conversation.clone();
        let grant_id = grant.id.clone(); let provider = grant.scope.provider.clone();
        let b = thread::spawn(move || claim(&session,&conversation,&grant_id,&provider,request(&id)).is_ok());
        assert!(a.join().unwrap()); assert!(b.join().unwrap());
        assert_eq!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).unwrap_err().code,
            "conversation_grant_insufficient");
        assert!(claim(&f.session,&f.conversation,&grant.id,&grant.scope.provider,request(&Uuid::new_v4().to_string())).is_err());
        let conn = db(f.session.path()).unwrap();
        let count: i64 = conn.query_row("SELECT count(*) FROM conversation_scoped_grant_claims",[],|r|r.get(0)).unwrap();
        assert_eq!(count,2);
    }

    #[test]
    fn session_owner_provider_and_expiry_fail_closed() {
        let f = Fixture::new();
        let grant = f.issue(20);
        let other = super::super::create(f.session.path(), &f.session.project_id).unwrap().summary.id;
        assert!(validate(&f.session,&other,&grant.id,&grant.scope.provider).is_err());
        let mut changed = grant.scope.provider.clone(); changed.model = "another-model".into();
        assert!(validate(&f.session,&f.conversation,&grant.id,&changed).is_err());
        assert_eq!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).unwrap_err().code,
            "conversation_grant_revoked");
        let grant = f.issue(20);
        let conn = db(f.session.path()).unwrap();
        conn.execute("UPDATE conversation_scoped_grants SET expires_at='2000-01-01T00:00:00Z' WHERE id=?1",[&grant.id]).unwrap();
        assert_eq!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).unwrap_err().code,
            "conversation_grant_expired");
        f.session.close().unwrap();
        assert!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).is_err());
    }

    #[test]
    fn changed_effort_requires_a_fresh_review_without_spending_a_claim() {
        let f = Fixture::new();
        let grant = f.issue(20);
        let mut other = grant.scope.provider.clone();
        other.effort = "high".into();
        let current = status(&f.session, &f.conversation).unwrap().unwrap();
        assert_eq!(current.effort, "low");
        assert_eq!(current.remaining, 20);
        assert!(validate(&f.session, &f.conversation, &grant.id, &other).is_err());
        let mut reviewed = f.scope();
        reviewed.provider = other.clone();
        let next = issue(&f.session, &f.conversation, &reviewed, 8, 20, true).unwrap();
        assert_ne!(next.id, grant.id);
        assert_eq!(validate(&f.session, &f.conversation, &next.id, &other).unwrap().claims, 0);
    }

    #[test]
    fn context_revision_change_revocation_and_restart_preserve_claim_history() {
        let f = Fixture::new();
        let grant = f.issue(20);
        let id = Uuid::new_v4().to_string();
        claim(&f.session,&f.conversation,&grant.id,&grant.scope.provider,request(&id)).unwrap();
        revoke(&f.session,&f.conversation,&grant.id,"explicit").unwrap();
        assert!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).is_err());
        let next = f.issue(20);
        let conn = db(f.session.path()).unwrap();
        conn.execute("INSERT INTO conversation_persistent_context VALUES (?1,1,1,'[]')",[&f.conversation]).unwrap();
        assert!(validate(&f.session,&f.conversation,&next.id,&next.scope.provider).is_err());
        drop(conn);
        recover(&db(f.session.path()).unwrap()).unwrap();
        let conn = db(f.session.path()).unwrap();
        let count: i64 = conn.query_row("SELECT count(*) FROM conversation_scoped_grant_claims WHERE grant_id=?1",[&grant.id],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }

    #[test]
    fn limits_duplicate_claims_and_unknown_scope_versions_fail_closed() {
        let f = Fixture::new();
        assert!(issue(&f.session,&f.conversation,&f.scope(),9,20,true).is_err());
        assert!(issue(&f.session,&f.conversation,&f.scope(),8,21,true).is_err());
        assert!(issue(&f.session,&f.conversation,&f.scope(),8,20,false).is_err());
        let grant = f.issue(3);
        let id = Uuid::new_v4().to_string();
        claim(&f.session,&f.conversation,&grant.id,&grant.scope.provider,request(&id)).unwrap();
        assert!(claim(&f.session,&f.conversation,&grant.id,&grant.scope.provider,request(&id)).is_err());
        let conn = db(f.session.path()).unwrap();
        let count: i64 = conn.query_row("SELECT claim_count FROM conversation_scoped_grants WHERE id=?1",[&grant.id],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
        conn.execute("UPDATE conversation_scoped_grants SET schema_version=2 WHERE id=?1",[&grant.id]).unwrap_err();
        conn.execute("UPDATE conversation_scoped_grants SET scope_digest='bad' WHERE id=?1",[&grant.id]).unwrap();
        assert!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).is_err());
    }

    #[test]
    fn changed_source_revision_and_projection_expansion_need_new_consent() {
        let f = Fixture::new();
        let csv = f.root.join("sales.csv");
        fs::write(&csv,"category,amount\nA,18\n").unwrap();
        let dataset = crate::register_csv_inner(f.session.path(),csv.to_str().unwrap()).unwrap();
        let selection = Selection::Dataset { id: dataset.id };
        persistent::add(f.session.path(),&f.session.project_id,&f.conversation,selection,0).unwrap();
        let conn = db(f.session.path()).unwrap();
        let (revision, selected) = persistent::grant_scope(&conn,&f.session.project_id,&f.conversation).unwrap();
        let mut scope = f.scope(); scope.context_revision=revision;
        scope.resources.push(ResourceScope { selection:selected[0].0.clone(),source_revision:selected[0].1.clone(),projection:"metadata".into() });
        let grant = issue(&f.session,&f.conversation,&scope,8,20,true).unwrap();
        let mut wider = scope.clone(); wider.resources[0].projection="bounded_preview".into();
        let id=Uuid::new_v4().to_string();
        let mut expanded=request(&id); expanded.resources=&wider.resources;
        assert!(claim(&f.session,&f.conversation,&grant.id,&scope.provider,expanded).is_err());
        fs::write(&csv,"category,amount\nA,19\n").unwrap();
        assert!(validate(&f.session,&f.conversation,&grant.id,&scope.provider).is_err());
        assert!(issue(&f.session,&f.conversation,&scope,8,20,true).is_err());
    }

    #[test]
    fn close_and_claim_serialize_and_closed_session_never_claims_again() {
        let f = Fixture::new(); let grant=f.issue(20);
        let session=f.session.clone(); let conversation=f.conversation.clone();
        let grant_id=grant.id.clone(); let provider=grant.scope.provider.clone();
        let worker=thread::spawn(move || {
            let id=Uuid::new_v4().to_string();
            claim(&session,&conversation,&grant_id,&provider,request(&id)).is_ok()
        });
        f.session.close().unwrap();
        let succeeded=worker.join().unwrap();
        let conn=db(f.session.path()).unwrap();
        let count:i64=conn.query_row("SELECT count(*) FROM conversation_scoped_grant_claims WHERE grant_id=?1",[&grant.id],|r|r.get(0)).unwrap();
        assert_eq!(count,if succeeded {1} else {0});
        assert!(claim(&f.session,&f.conversation,&grant.id,&grant.scope.provider,request(&Uuid::new_v4().to_string())).is_err());
    }

    #[test]
    fn explicit_revocation_and_claim_serialize_without_replay() {
        let f=Fixture::new(); let grant=f.issue(2);
        let session=f.session.clone(); let conversation=f.conversation.clone();
        let grant_id=grant.id.clone(); let provider=grant.scope.provider.clone();
        let worker=thread::spawn(move || {
            let id=Uuid::new_v4().to_string();
            claim(&session,&conversation,&grant_id,&provider,request(&id)).is_ok()
        });
        revoke(&f.session,&f.conversation,&grant.id,"explicit").unwrap();
        let succeeded=worker.join().unwrap();
        let conn=db(f.session.path()).unwrap();
        let count:i64=conn.query_row("SELECT claim_count FROM conversation_scoped_grants WHERE id=?1",
            [&grant.id],|r|r.get(0)).unwrap();
        assert_eq!(count,if succeeded {1} else {0});
        assert_eq!(validate(&f.session,&f.conversation,&grant.id,&grant.scope.provider).unwrap_err().code,
            "conversation_grant_revoked");
    }
}
