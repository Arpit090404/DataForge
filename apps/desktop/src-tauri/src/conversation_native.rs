use super::*;
use crate::conversation_rpc::NativeActivity;
#[path = "conversation_activity.rs"]
mod activity;
use crate::conversation_rpc::{
    AppServer, NativePermission, NativeProviderFailure, PendingPermission, PendingTool, PermissionDecision,
    ProviderRestriction, RenderEvent, RpcError, TurnOutcome,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{mpsc, OnceLock},
};

// App Server 0.177.3 registers dynamic tools only at thread creation.
const PROFILE: &str = "native-workspace-write/on-request/6";
static IDLE: Mutex<VecDeque<Session>> = Mutex::new(VecDeque::new());
static APPROVAL: Mutex<Option<Pending>> = Mutex::new(None);

pub(super) fn selected() -> bool {
    static SELECTED: OnceLock<bool> = OnceLock::new();
    *SELECTED.get_or_init(|| {
        std::env::var_os("DATAFORGE_CODEX_CHAT_TRANSPORT").as_deref()
            != Some(std::ffi::OsStr::new("guarded-exec"))
    })
}

#[derive(Serialize)]
pub(crate) struct AgentStatus {
    enabled: bool,
    provider: &'static str,
    account: Option<&'static str>,
    permission_scope: &'static str,
    disclosure_key: Option<String>,
    blocker: Option<String>,
    models: Vec<codex::ModelChoice>,
}

pub(crate) struct AgentInput {
    pub(crate) text: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) token: String,
    pub(crate) plan_mode: bool,
    pub(crate) disclosure_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Decision {
    AllowOnce,
    Deny,
}

struct Pending {
    project: PathBuf,
    project_id: String,
    conversation: String,
    token: String,
    approval_id: String,
    allow_once: bool,
    sender: mpsc::SyncSender<PermissionDecision>,
}

struct Session {
    project: PathBuf,
    project_id: String,
    conversation: String,
    identity: ConversationIdentity,
    model: String,
    effort: String,
    thread_id: String,
    server: AppServer,
    overview_digest: Option<[u8; 32]>,
}

#[derive(Debug, PartialEq, Eq)]
struct Anchor {
    thread_id: String,
    turn_id: String,
    history_digest: [u8; 32],
}

pub(super) fn retire_all() -> Result<()> {
    let sessions = std::mem::take(&mut *IDLE.lock().map_err(|_| storage_error())?);
    drop(sessions);
    Ok(())
}

pub(super) fn retire(project: &Path, conversation: &str) -> Result<()> {
    drop(take_idle(project, conversation)?);
    Ok(())
}

fn take_idle(project: &Path, conversation: &str) -> Result<Option<Session>> {
    let mut idle = IDLE.lock().map_err(|_| storage_error())?;
    let index = idle
        .iter()
        .position(|item| item.project == project && item.conversation == conversation);
    Ok(index.and_then(|index| idle.remove(index)))
}

fn remember(session: Session) -> Result<()> {
    let mut idle = IDLE.lock().map_err(|_| storage_error())?;
    let evicted = (idle.len() == 4).then(|| idle.pop_front());
    idle.push_back(session);
    drop(idle);
    drop(evicted);
    Ok(())
}

fn disclosure(project: &str, identity: &ConversationIdentity) -> String {
    let mut key = Sha256::new();
    key.update(PROFILE);
    key.update(project);
    key.update(identity.account);
    key.update(identity.harness.as_bytes());
    format!("{:x}", key.finalize())
}

fn replacement_thread_input(conn: &Connection, id: &str, identity: &ConversationIdentity, text: &str) -> Result<String> {
    // Only recover previously sent user text in the same conversation and account.
    // Stored assistant output and stale local paths are never sent as recovery context.
    let mut stmt = conn.prepare("SELECT m.body FROM conversation_messages m
        JOIN conversation_turns t ON t.id=m.turn_id AND t.conversation_id=m.conversation_id
        JOIN conversation_native_turns n ON n.turn_id=t.id
        WHERE m.conversation_id=?1 AND m.role='user' AND t.status='completed'
          AND n.native_turn_id IS NOT NULL AND n.account_digest=?2
          AND EXISTS(SELECT 1 FROM conversation_agent_threads a
                     WHERE a.conversation_id=?1 AND a.account_digest=?2)
        ORDER BY m.sequence DESC LIMIT 4").map_err(|_| storage_error())?;
    let messages = stmt.query_map(params![id, &identity.account[..]], |row| row.get::<_, String>(0))
        .map_err(|_| storage_error())?;
    let mut recent = Vec::new();
    let mut bytes = 0;
    for message in messages {
        let display = mentions::display_history(&message.map_err(|_| storage_error())?);
        let quoted = serde_json::to_string(&display).map_err(|_| storage_error())?;
        bytes += quoted.len() + 1;
        if bytes > 4096 { break; }
        recent.push(quoted);
    }
    if recent.is_empty() { return Ok(text.into()); }
    recent.reverse();
    Ok(format!("Earlier user messages for continuity (oldest first):\n[{}]\n\nCurrent request:\n{text}", recent.join(",")))
}

pub(super) fn status(session: &super::super::grants::ProjectSession) -> AgentStatus {
    let mut status = AgentStatus {
        enabled: selected(),
        provider: "OpenAI Codex",
        account: None,
        permission_scope: "Workspace writes, broader local reads, approvals on request. Codex receives a compact project overview and can inspect datasets, saved analyses and committed Notebook metadata. It can request profile statistics and relationship checks on registered sources.",
        disclosure_key: None,
        blocker: None,
        models: Vec::new(),
    };
    if status.enabled {
        let ready = (|| {
            drop(session.guard()?);
            codex::probe_agent_chat(session.path())
        })();
        match ready {
            Ok((identity, models)) => {
                status.account = Some("Signed in with ChatGPT");
                status.disclosure_key = Some(disclosure(session.project_id(), &identity));
                status.models = models;
            }
            Err(cause) => status.blocker = Some(cause.message),
        }
    }
    status
}

pub(crate) fn create_native_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_native_turns (
        turn_id TEXT PRIMARY KEY REFERENCES conversation_turns(id) ON DELETE CASCADE,
        thread_id TEXT NOT NULL,
        native_turn_id TEXT,
        harness TEXT NOT NULL,
        account_digest BLOB NOT NULL CHECK(length(account_digest)=32),
        wire_digest BLOB NOT NULL CHECK(length(wire_digest)=32),
        history_digest BLOB CHECK(history_digest IS NULL OR length(history_digest)=32),
        UNIQUE(thread_id,native_turn_id)
    );",
    )
    .map_err(|_| storage_error())
}

pub(crate) fn create_agent_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_agent_threads (
        conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
        thread_id TEXT NOT NULL UNIQUE,
        harness TEXT NOT NULL,
        account_digest BLOB NOT NULL CHECK(length(account_digest)=32),
        profile TEXT NOT NULL,
        ready INTEGER NOT NULL CHECK(ready IN (0,1)),
        native_turn_id TEXT,
        history_digest BLOB CHECK(history_digest IS NULL OR length(history_digest)=32)
    );",
    )
    .map_err(|_| storage_error())
}

fn anchor(conn: &Connection, id: &str, identity: &ConversationIdentity) -> Result<Option<Anchor>> {
    let row: Option<(String, String, Vec<u8>)> = conn
        .query_row(
            "SELECT thread_id,native_turn_id,history_digest FROM conversation_agent_threads
         WHERE conversation_id=?1 AND harness=?2 AND account_digest=?3 AND profile=?4 AND ready=1",
            params![id, identity.harness, &identity.account[..], PROFILE],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| storage_error())?;
    row.map(|(thread_id, turn_id, digest)| {
        Ok(Anchor {
            thread_id,
            turn_id,
            history_digest: digest.try_into().map_err(|_| storage_error())?,
        })
    })
    .transpose()
}

fn claim_agent(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    input: &AgentInput,
    session: &Session,
    wire_text: &str,
) -> Result<()> {
    let _scope = owner.guard()?;
    let mut conn = connected(owner.path(), owner.project_id())?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    summary(&tx, owner.project_id(), id)?;
    super::super::preferences::check(&tx, owner.project_id(), id, &input.model, &input.effort)?;
    ensure_capacity(&tx, id)?;
    tx.execute(
        "INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at,
          request_origin,purpose,request_text,payload_snapshot,provider_model,reasoning_effort)
        SELECT ?1,?2,COALESCE(MAX(sequence),0)+1,'running',?3,?3,'analyst','ask',?4,?4,?5,?6
        FROM conversation_turns WHERE conversation_id=?2",
        params![
            input.token,
            id,
            now(),
            input.text,
            input.model,
            input.effort
        ],
    )
    .map_err(|_| storage_error())?;
    insert_message(&tx, id, &input.token, "user", &input.text)?;
    tx.execute("INSERT INTO conversation_agent_threads
        (conversation_id,thread_id,harness,account_digest,profile,ready) VALUES (?1,?2,?3,?4,?5,0)
        ON CONFLICT(conversation_id) DO UPDATE SET thread_id=excluded.thread_id,harness=excluded.harness,
        account_digest=excluded.account_digest,profile=excluded.profile,ready=0,native_turn_id=NULL,history_digest=NULL",
        params![id,session.thread_id,session.identity.harness,&session.identity.account[..],PROFILE])
        .map_err(|_| storage_error())?;
    let digest = Sha256::digest(wire_text.as_bytes());
    tx.execute("INSERT INTO conversation_native_turns (turn_id,thread_id,harness,account_digest,wire_digest)
        VALUES (?1,?2,?3,?4,?5)",params![input.token,session.thread_id,session.identity.harness,
            &session.identity.account[..],&digest[..]]).map_err(|_| storage_error())?;
    tx.execute(
        "UPDATE conversations SET updated_at=?1 WHERE id=?2",
        params![now(), id],
    )
    .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())
}

pub(super) fn resolve(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    token: &str,
    approval_id: &str,
    decision: Decision,
) -> Result<()> {
    let _scope = owner.guard()?;
    let mut pending = APPROVAL.lock().map_err(|_| storage_error())?;
    if !pending.as_ref().is_some_and(|item| {
        item.project == owner.path()
            && item.project_id == owner.project_id()
            && item.conversation == id
            && item.token == token
            && item.approval_id == approval_id
            && (item.allow_once || matches!(decision, Decision::Deny))
    }) {
        return Err(error(
            "conversation_permission_inactive",
            "This permission request cannot be resolved.",
        ));
    }
    let item = pending.take().ok_or_else(storage_error)?;
    item.sender
        .try_send(match decision {
            Decision::AllowOnce => PermissionDecision::AllowOnce,
            Decision::Deny => PermissionDecision::Deny,
        })
        .map_err(|_| {
            error(
                "conversation_permission_inactive",
                "This permission request already ended.",
            )
        })
}

fn begin_permission(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    token: &str,
    permission: &NativePermission,
    cancel: &AtomicBool,
    emit: &mut impl FnMut(Progress),
) -> Option<PendingPermission> {
    let approval_id = Uuid::new_v4().to_string();
    let (sender, receiver) = mpsc::sync_channel(1);
    {
        let _scope = owner.guard().ok()?;
        let mut pending = APPROVAL.lock().ok()?;
        if pending.is_some() || cancel.load(Ordering::Acquire) {
            return None;
        }
        *pending = Some(Pending {
            project: owner.path().to_owned(),
            project_id: owner.project_id().into(),
            conversation: id.into(),
            token: token.into(),
            approval_id: approval_id.clone(),
            allow_once: permission.can_allow_once,
            sender,
        });
    }
    let summary = if permission.can_allow_once {
        permission.command.as_str()
    } else {
        permission.summary.as_str()
    };
    emit(Progress::NativePermission {
        approval_id: approval_id.clone(),
        summary: summary.into(),
        allow_once: permission.can_allow_once,
    });
    Some(PendingPermission { id: approval_id, receiver })
}

fn close_permission(approval_id: String, emit: &mut impl FnMut(Progress)) {
    if let Ok(mut pending) = APPROVAL.lock() {
        if pending
            .as_ref()
            .is_some_and(|item| item.approval_id == approval_id)
        {
            *pending = None;
        }
    }
    emit(Progress::NativePermissionResolved { approval_id });
}

pub(super) fn start(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    input: AgentInput,
    control: &crate::analytics::AnalyticsControl,
    mut emit: impl FnMut(Progress),
) -> Result<ConversationDetail> {
    production_gate()?;
    if !selected() {
        return Err(error(
            "conversation_native_disabled",
            "Native Codex Chat is disabled.",
        ));
    }
    let token = Uuid::parse_str(&input.token)
        .ok()
        .filter(|uuid| uuid.to_string() == input.token)
        .ok_or_else(|| {
            error(
                "conversation_turn_invalid",
                "The native turn identifier is invalid.",
            )
        })?;
    if input.text.trim().is_empty()
        || input.text.len() > MAX_MESSAGE_BYTES
        || input
            .text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
    {
        return Err(error(
            "conversation_message_invalid",
            "Enter a supported message before sending.",
        ));
    }
    let _slot = advisory::acquire_provider()?;
    drop(owner.guard()?);
    let conn = connected(owner.path(), owner.project_id())?;
    summary(&conn, owner.project_id(), id)?;
    super::super::preferences::check(&conn, owner.project_id(), id, &input.model, &input.effort)?;
    ensure_capacity(&conn, id)?;
    let mut wire_text = mentions::native_text(&conn, &input.text)?;
    if wire_text.len() > MAX_MESSAGE_BYTES {
        return Err(error(
            "conversation_message_invalid",
            "The message and its dataset paths are too long. Shorten the message or remove some mentions before sending.",
        ));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut state = CONTROL.lock().map_err(|_| storage_error())?;
        if state.closing || state.running.is_some() {
            return Err(error(
                "conversation_provider_busy",
                "A Codex request is already active.",
            ));
        }
        state.grant = None;
        state.running = Some(Running {
            token,
            project: owner.path().to_owned(),
            project_id: owner.project_id().into(),
            conversation_id: id.into(),
            cancel: cancel.clone(),
        });
    }
    let _active = Active(&CONTROL);
    emit(Progress::Waiting);
    let idle = take_idle(owner.path(), id)?.filter(|item| {
        item.project_id == owner.project_id()
            && item.model == input.model
            && item.effort == input.effort
    });
    let mut session = match idle {
        Some(mut item) => {
            codex::verify_agent_chat_app_server(
                &mut item.server,
                &input.model,
                &input.effort,
                owner.path(),
                &item.identity,
            )?;
            if disclosure(owner.project_id(), &item.identity) != input.disclosure_key {
                return Err(cloud_review_required());
            }
            if anchor(&conn, id, &item.identity)?
                .is_none_or(|binding| binding.thread_id != item.thread_id)
            {
                return Err(provider_error());
            }
            item
        }
        None => {
            let (mut server, identity) =
                codex::open_agent_chat_app_server(&input.model, &input.effort, owner.path())?;
            if disclosure(owner.project_id(), &identity) != input.disclosure_key {
                return Err(cloud_review_required());
            }
            let binding = anchor(&conn, id, &identity)?;
            if binding.is_none() {
                wire_text = replacement_thread_input(&conn, id, &identity, &wire_text)?;
            }
            let resume = binding.as_ref().map(|item| {
                (
                    item.thread_id.as_str(),
                    item.turn_id.as_str(),
                    item.history_digest,
                )
            });
            let thread = server
                .agent_thread(&input.model, &input.effort, resume)
                .map_err(|_| provider_error())?;
            activity::restore(&conn, id, &thread.id, &identity.harness, &identity.account[..], &thread.history_activity)?;
            Session {
                project: owner.path().to_owned(),
                project_id: owner.project_id().into(),
                conversation: id.into(),
                identity,
                model: input.model.clone(),
                effort: input.effort.clone(),
                thread_id: thread.id,
                server,
                overview_digest: None,
            }
        }
    };
    crate::project_context::attach_overview(&conn, &mut session.overview_digest, &mut wire_text);
    {
        let state = CONTROL.lock().map_err(|_| storage_error())?;
        if state.closing || cancel.load(Ordering::Acquire) {
            return open(owner.path(), owner.project_id(), id);
        }
        claim_agent(owner, id, &input, &session, &wire_text)?;
    }
    emit(Progress::Stage {
        stage: "context_saved",
    });
    let out = RefCell::new(&mut emit);
    let accepted_id = RefCell::new(None);
    let events = RefCell::new(vec![TraceActivity::NativeTurn]);
    let tools = RefCell::new(std::collections::HashMap::<String, activity::Tool>::new());
    let record = |operation: NativeActivity| {
        let mut events = events.borrow_mut();
        if activity::merge(&mut events, operation.clone()) {
            // Keep the final snapshot in memory even if SQLite is temporarily busy.
            let _ = activity::bound(&mut events).and_then(|_| trace::save_active(&conn, id, &input.token, &events));
            out.borrow_mut()(Progress::Activity { activity: TraceActivity::Operation { operation } });
        }
    };
    let outcome = session.server.agent_turn(
        &session.thread_id,
        &wire_text,
        &cancel,
        input.plan_mode,
        |event| {
            let mut emit = out.borrow_mut();
            match event {
                RenderEvent::Started { turn_id } => {
                    let _ = conn.execute(
                        "UPDATE conversation_native_turns SET native_turn_id=?1 WHERE turn_id=?2 AND native_turn_id IS NULL",
                        params![turn_id, input.token],
                    );
                    *accepted_id.borrow_mut() = Some(turn_id);
                    emit(Progress::Activity {
                        activity: TraceActivity::ProviderStarted,
                    });
                }
                RenderEvent::TextDelta { item_id, text } => {
                    emit(Progress::NativeDelta { item_id, text })
                }
                RenderEvent::TextSnapshot { item_id, text } => {
                    emit(Progress::NativeTextSnapshot { item_id, text })
                }
                RenderEvent::PlanSnapshot { explanation, steps } => {
                    emit(Progress::NativePlan { explanation, steps })
                }
                RenderEvent::PermissionClosed { id } => close_permission(id, &mut **emit),
                RenderEvent::Operation(op) => { drop(emit); record(op); }
                RenderEvent::ToolFinished { call_id, result } => {
                    drop(emit);
                    let tool = tools.borrow_mut().remove(&call_id)
                        .unwrap_or_else(|| activity::Tool::start(&call_id, "", &serde_json::Value::Null));
                    record(tool.finish(result));
                    out.borrow_mut()(Progress::NativeResultsChanged);
                }
            }
        },
        |permission| {
            let pending = begin_permission(
                owner,
                id,
                &input.token,
                permission,
                &cancel,
                &mut **out.borrow_mut(),
            )?;
            record(NativeActivity { item_id: permission.activity_id(&pending.id), kind: "permission".into(),
                title: permission.summary.clone(), status: "waiting".into(), detail: None, duration_ms: None });
            Some(pending)
        },
        |call| {
            let mut tool = activity::Tool::start(&call.call_id, &call.name, &call.arguments);
            if let Some(dataset) = call.arguments["dataset_id"].as_str() {
                if let Ok(name) = conn.query_row("SELECT name FROM datasets WHERE id=?1", [dataset], |r| r.get::<_,String>(0)) {
                    tool.target(&name);
                }
            }
            record(tool.0.clone());
            tools.borrow_mut().insert(call.call_id.clone(), tool);
            let owner = owner.clone();
            let conversation = id.to_owned();
            let turn = input.token.clone();
            let stop = cancel.clone();
            let control = control.clone();
            PendingTool::spawn(move |abort| {
                let cancelled = || stop.load(Ordering::Acquire) || abort.load(Ordering::Acquire);
                super::super::native_tools::call(&owner, &conversation, &turn, &call.name, call.arguments, &cancelled, &control)
                    .map_err(|failure| failure.message)
            })
        },
    );
    let remaining_approval = APPROVAL.lock().ok().and_then(|pending| {
        pending.as_ref().filter(|item| {
            item.project == owner.path() && item.project_id == owner.project_id()
                && item.conversation == id && item.token == input.token
        }).map(|item| item.approval_id.clone())
    });
    if let Some(approval_id) = remaining_approval {
        close_permission(approval_id, &mut **out.borrow_mut());
    }
    let state = CONTROL.lock().map_err(|_| storage_error())?;
    let cancelled = state.closing || cancel.load(Ordering::Acquire);
    let saved = finish_agent(
        owner,
        id,
        &input,
        &session.thread_id,
        accepted_id.into_inner(),
        events.into_inner(),
        outcome,
        cancelled,
    )?;
    if !state.closing
        && saved
            .turns
            .iter()
            .any(|turn| turn.id == input.token && matches!(turn.status, TurnStatus::Completed))
    {
        remember(session)?;
    }
    Ok(saved)
}

fn cloud_review_required() -> crate::AppError {
    error(
        "conversation_native_disclosure_required",
        "Review the current cloud-inference disclosure before sending.",
    )
}

fn finish_agent(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    input: &AgentInput,
    thread: &str,
    mut native_turn: Option<String>,
    mut activity: Vec<TraceActivity>,
    outcome: std::result::Result<TurnOutcome, RpcError>,
    cancelled: bool,
) -> Result<ConversationDetail> {
    let mut conn = connected(owner.path(), owner.project_id())?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    let mut history = None;
    for event in &mut activity {
        if let TraceActivity::Operation { operation } = event {
            if matches!(operation.status.as_str(), "running" | "waiting") {
                operation.status = "interrupted".into();
            }
        }
    }
    activity::bound(&mut activity)?;
    let (status, issue) = match outcome {
        Ok(TurnOutcome::Completed {
            turn_id,
            text,
            history_digest,
        }) if !cancelled
            && text.len() <= MAX_ANSWER_BYTES
            && text
                .chars()
                .all(|ch| !ch.is_control() || matches!(ch, '\r' | '\n' | '\t')) =>
        {
            native_turn = Some(turn_id);
            history = Some(history_digest);
            if !text.trim().is_empty() {
                insert_message(&tx, id, &input.token, "assistant", &text)?;
                title::assign_native(&tx, id, &input.text)?;
            }
            ("completed", None)
        }
        Ok(TurnOutcome::Cancelled) if cancelled => ("cancelled", None),
        Ok(TurnOutcome::Cancelled) => ("interrupted", Some("conversation_native_provider_interrupted")),
        Ok(TurnOutcome::Completed { .. }) if cancelled => ("interrupted", None),
        Err(RpcError::ProviderRestriction(restriction)) => {
            let code = match restriction {
                ProviderRestriction::UsageOrBilling => "conversation_native_provider_allowance",
                ProviderRestriction::AccountOrEntitlement => "conversation_native_provider_access",
            };
            ("failed", Some(code))
        }
        Err(RpcError::NativeProviderFailure(failure)) => {
            let code = match failure {
                NativeProviderFailure::Sandbox => "conversation_native_provider_sandbox",
                NativeProviderFailure::Context => "conversation_native_provider_context",
                NativeProviderFailure::Busy => "conversation_native_provider_busy",
                NativeProviderFailure::Other => "conversation_native_provider_failed",
            };
            ("failed", Some(code))
        }
        Err(RpcError::Rejected) => ("failed", Some("conversation_native_provider_rejected")),
        Err(RpcError::Unavailable) => ("outcome_unknown", Some("conversation_native_provider_disconnected")),
        Ok(TurnOutcome::Completed { .. }) | Err(RpcError::Protocol) =>
            ("outcome_unknown", Some("conversation_native_provider_event")),
        Err(RpcError::OutcomeUnknown) => ("outcome_unknown", Some("conversation_native_outcome_unknown")),
    };
    if let Some(code) = issue {
        activity.push(trace::issue(code));
    }
    tx.execute(
        "UPDATE conversation_native_turns SET native_turn_id=?1,history_digest=?2 WHERE turn_id=?3",
        params![
            native_turn,
            history.as_ref().map(|digest| &digest[..]),
            input.token
        ],
    )
    .map_err(|_| storage_error())?;
    if let Some(history) = history {
        tx.execute(
            "UPDATE conversation_agent_threads SET ready=1,native_turn_id=?1,history_digest=?2
            WHERE conversation_id=?3 AND thread_id=?4 AND ready=0",
            params![native_turn, &history[..], id, thread],
        )
        .map_err(|_| storage_error())?;
    }
    tx.execute("UPDATE conversation_turns SET status=?1,updated_at=?2,trace_json=?3 WHERE id=?4 AND conversation_id=?5",
        params![status,now(),trace::encode(&activity)?,input.token,id]).map_err(|_| storage_error())?;
    tx.execute(
        "UPDATE conversations SET updated_at=?1 WHERE id=?2",
        params![now(), id],
    )
    .map_err(|_| storage_error())?;
    let value = detail(&tx, summary(&tx, owner.project_id(), id)?)?;
    tx.commit().map_err(|_| storage_error())?;
    match issue {
        Some(code) => Err(error(code, trace::issue_message(code))),
        None => Ok(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_agent_permission_is_nonblocking_and_stays_bound_to_the_turn() {
        let owner = super::super::super::grants::ProjectSession::new(
            PathBuf::from("fixture-project"), "project".into(),
        );
        let request = NativePermission {
            item_id: "fixture".into(), summary: "Fixture action".into(),
            request_id: serde_json::json!(42), command: "fixture".into(), can_allow_once: false,
        };
        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        let pending = begin_permission(&owner, "conversation", "token", &request, &cancel, &mut emit).unwrap();
        assert!(matches!(pending.receiver.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(resolve(&owner, "conversation", "other-token", &pending.id, Decision::Deny).is_err());
        assert!(resolve(&owner, "conversation", "token", &pending.id, Decision::AllowOnce).is_err());
        assert!(begin_permission(&owner, "conversation", "token", &request, &cancel, &mut emit).is_none());
        resolve(&owner, "conversation", "token", &pending.id, Decision::Deny).unwrap();
        assert_eq!(pending.receiver.try_recv().unwrap(), PermissionDecision::Deny);
        close_permission(pending.id.clone(), &mut emit);

        let abandoned = begin_permission(&owner, "conversation", "token", &request, &cancel, &mut emit).unwrap();
        close_permission(abandoned.id.clone(), &mut emit);
        assert!(matches!(abandoned.receiver.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
        assert!(resolve(&owner, "conversation", "token", &abandoned.id, Decision::Deny).is_err());
        assert!(matches!(&events[0], Progress::NativePermission { approval_id, .. } if approval_id == &pending.id));
        assert!(matches!(&events[1], Progress::NativePermissionResolved { approval_id } if approval_id == &pending.id));
        assert!(matches!(&events[3], Progress::NativePermissionResolved { approval_id } if approval_id == &abandoned.id));

        let eligible = NativePermission { can_allow_once: true, ..request };
        let approved = begin_permission(&owner, "conversation", "token", &eligible, &cancel, &mut |_| {}).unwrap();
        resolve(&owner, "conversation", "token", &approved.id, Decision::AllowOnce).unwrap();
        assert_eq!(approved.receiver.try_recv().unwrap(), PermissionDecision::AllowOnce);
        assert!(resolve(&owner, "conversation", "token", &approved.id, Decision::AllowOnce).is_err());
        let later = begin_permission(&owner, "conversation", "token", &eligible, &cancel, &mut |_| {}).unwrap();
        assert!(resolve(&owner, "conversation", "token", &approved.id, Decision::AllowOnce).is_err());
        assert!(matches!(later.receiver.try_recv(), Err(mpsc::TryRecvError::Empty)));
        resolve(&owner, "conversation", "token", &later.id, Decision::Deny).unwrap();
        assert_eq!(later.receiver.try_recv().unwrap(), PermissionDecision::Deny);
    }

    #[test]
    fn conversation_agent_persists_native_outcomes_and_checkpoints_only_completed_turns() {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let fixture = temp.join(format!("dataforge-native-outcomes-{}", Uuid::new_v4()));
        fs::create_dir(&fixture).unwrap();
        let project = crate::create_project_inner("Native fixture", fixture.to_str().unwrap())
            .unwrap()
            .project;
        let path = PathBuf::from(project.path);
        let owner = super::super::super::grants::ProjectSession::new(path.clone(), project.id.clone());
        let conn = connected(&path, &project.id).unwrap();
        let identity = ConversationIdentity { harness: "fixture".into(), account: [1; 32] };
        for (outcome, status, expected_issue) in [
            (Err(RpcError::NativeProviderFailure(NativeProviderFailure::Sandbox)),
                "failed", Some("conversation_native_provider_sandbox")),
            (Err(RpcError::Unavailable), "outcome_unknown", Some("conversation_native_provider_disconnected")),
            (Ok(TurnOutcome::Cancelled), "interrupted", Some("conversation_native_provider_interrupted")),
            (Ok(TurnOutcome::Completed { turn_id: "native-turn".into(), text: String::new(), history_digest: [3; 32] }),
                "completed", None),
        ] {
            let chat = super::super::super::create(&path, &project.id).unwrap().summary.id;
            let input = AgentInput {
                text: "Inspect fixture".into(), model: "fixture".into(), effort: "low".into(),
                token: Uuid::new_v4().to_string(), plan_mode: false, disclosure_key: String::new(),
            };
            let thread = Uuid::new_v4().to_string();
            conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
                VALUES (?1,?2,1,'running',?3,?3)", params![input.token, chat, now()]).unwrap();
            conn.execute("INSERT INTO conversation_agent_threads(conversation_id,thread_id,harness,account_digest,profile,ready)
                VALUES (?1,?2,?3,?4,?5,0)", params![chat, thread, identity.harness, &identity.account[..], PROFILE]).unwrap();
            conn.execute("INSERT INTO conversation_native_turns(turn_id,thread_id,harness,account_digest,wire_digest)
                VALUES (?1,?2,?3,?4,?4)", params![input.token, thread, identity.harness, &identity.account[..]]).unwrap();
            let tx = conn.unchecked_transaction().unwrap();
            insert_message(&tx, &chat, &input.token, "user", &input.text).unwrap();
            tx.commit().unwrap();

            let result = finish_agent(&owner, &chat, &input, &thread, Some("native-turn".into()), vec![TraceActivity::NativeTurn], outcome, false);
            let (saved_status, trace_json): (String, String) = conn.query_row(
                "SELECT status,trace_json FROM conversation_turns WHERE id=?1", [&input.token],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            assert_eq!(saved_status, status);
            let saved_trace = trace::decode(&trace_json).unwrap();
            let checkpoint = anchor(&conn, &chat, &identity).unwrap();
            if let Some(code) = expected_issue {
                let failure = result.unwrap_err();
                assert_eq!(failure.code, code);
                assert_eq!(failure.message, trace::issue_message(code));
                assert!(saved_trace.contains(&trace::issue(code)));
                assert!(checkpoint.is_none());
            } else {
                let saved = result.unwrap();
                assert_eq!(saved.messages.len(), 1);
                assert_eq!(checkpoint.unwrap().history_digest, [3; 32]);
            }
        }
        drop(conn);
        assert_eq!(fixture.canonicalize().unwrap().parent(), Some(temp.as_path()));
        fs::remove_dir_all(&fixture).unwrap();
    }

    #[test]
    fn conversation_agent_replacement_keeps_recent_user_intent_only_for_the_same_account() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE conversations(id TEXT PRIMARY KEY);
            INSERT INTO conversations VALUES ('chat'),('other');
            CREATE TABLE conversation_turns(id TEXT PRIMARY KEY,conversation_id TEXT,status TEXT);
            CREATE TABLE conversation_messages(conversation_id TEXT,turn_id TEXT,role TEXT,sequence INTEGER,body TEXT);
            INSERT INTO conversation_turns VALUES
                ('city','chat','completed'),('bar','chat','completed'),('uncertain','chat','outcome_unknown'),
                ('foreign','chat','completed'),('sibling','other','completed');
            INSERT INTO conversation_messages VALUES
                ('chat','city','user',1,'What are the trends based on city tier as per revenue?'),
                ('chat','city','assistant',2,'Assistant result'),
                ('chat','bar','user',3,'Plot a bar chart for this'),
                ('chat','uncertain','user',4,'Uncertain request'),
                ('chat','foreign','user',5,'Foreign account request'),
                ('other','sibling','user',6,'Other conversation');").unwrap();
        create_native_tables(&conn).unwrap();
        create_agent_tables(&conn).unwrap();
        let identity = ConversationIdentity { harness: "fixture".into(), account: [1; 32] };
        conn.execute("INSERT INTO conversation_agent_threads VALUES ('chat','old','fixture',?1,
            'native-workspace-write/on-request/3',1,'bar',zeroblob(32))", [&identity.account[..]]).unwrap();
        for (id, account) in [("city", [1_u8; 32]), ("bar", [1; 32]), ("uncertain", [1; 32]),
            ("foreign", [2; 32]), ("sibling", [1; 32])] {
            conn.execute("INSERT INTO conversation_native_turns(turn_id,thread_id,native_turn_id,harness,account_digest,wire_digest)
                VALUES (?1,'old',?1,'fixture',?2,zeroblob(32))", params![id, &account[..]]).unwrap();
        }
        assert!(anchor(&conn, "chat", &identity).unwrap().is_none());
        let wire = replacement_thread_input(&conn, "chat", &identity, "Plot the graph").unwrap();
        assert_eq!(wire, "Earlier user messages for continuity (oldest first):\n[\"What are the trends based on city tier as per revenue?\",\"Plot a bar chart for this\"]\n\nCurrent request:\nPlot the graph");
        let other_account = ConversationIdentity { harness: "fixture".into(), account: [2; 32] };
        assert_eq!(replacement_thread_input(&conn, "chat", &other_account, "Plot the graph").unwrap(), "Plot the graph");
    }

    #[test]
    fn conversation_agent_resume_anchor_is_account_bound_and_requires_completion() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE conversations(id TEXT PRIMARY KEY);
            INSERT INTO conversations VALUES ('chat');",
        )
        .unwrap();
        create_agent_tables(&conn).unwrap();
        let account = ConversationIdentity {
            harness: "fixture".into(),
            account: [1; 32],
        };
        let foreign = ConversationIdentity {
            harness: "fixture".into(),
            account: [2; 32],
        };
        conn.execute(
            "INSERT INTO conversation_agent_threads VALUES ('chat','thread',?1,?2,?3,0,NULL,NULL)",
            params![account.harness, &account.account[..], PROFILE],
        )
        .unwrap();
        assert_eq!(anchor(&conn, "chat", &account).unwrap(), None);
        conn.execute(
            "UPDATE conversation_agent_threads SET ready=1,native_turn_id='turn',history_digest=?1",
            params![&[3_u8; 32][..]],
        )
        .unwrap();
        assert_eq!(anchor(&conn, "chat", &foreign).unwrap(), None);
        assert_eq!(anchor(&conn, "other", &account).unwrap(), None);
        assert_eq!(
            anchor(&conn, "chat", &account).unwrap(),
            Some(Anchor {
                thread_id: "thread".into(),
                turn_id: "turn".into(),
                history_digest: [3; 32],
            })
        );
    }
}
