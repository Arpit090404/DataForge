use super::*;
use crate::conversation_rpc::{
    AppServer, NativePermission, PermissionDecision, RenderEvent, TurnOutcome,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{mpsc, OnceLock},
};

const PROFILE: &str = "native-readonly/no-tools/1";
static IDLE: Mutex<VecDeque<Session>> = Mutex::new(VecDeque::new());
static APPROVAL: Mutex<Option<Pending>> = Mutex::new(None);

pub(super) fn selected() -> bool {
    static SELECTED: OnceLock<bool> = OnceLock::new();
    *SELECTED.get_or_init(|| {
        std::env::var("DATAFORGE_CODEX_CHAT_TRANSPORT").is_ok_and(|value| value == "app-server")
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

fn home(project: &Path) -> Result<PathBuf> {
    let home = fs::canonicalize(project)
        .map_err(|_| storage_error())?
        .join(".dataforge-codex");
    if fs::canonicalize(&home).ok().as_ref() != Some(&home) || !home.is_dir() {
        return Err(error(
            "conversation_native_home",
            "This project needs an authenticated Codex home in .dataforge-codex.",
        ));
    }
    Ok(home)
}

fn workspace(home: &Path) -> Result<PathBuf> {
    let path = home.join("dataforge-workspace");
    match fs::create_dir(&path) {
        Ok(()) => (),
        Err(cause) if cause.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(storage_error()),
    }
    if fs::canonicalize(&path).ok().as_ref() != Some(&path)
        || !path.is_dir()
        || fs::read_dir(&path)
            .map_err(|_| storage_error())?
            .next()
            .is_some()
    {
        return Err(error(
            "conversation_native_workspace",
            "The private Codex workspace is unavailable or contains unexpected files.",
        ));
    }
    Ok(path)
}

fn disclosure(project: &str, identity: &ConversationIdentity) -> String {
    let mut key = Sha256::new();
    key.update(PROFILE);
    key.update(project);
    key.update(identity.account);
    key.update(identity.harness.as_bytes());
    format!("{:x}", key.finalize())
}

pub(super) fn status(session: &super::super::grants::ProjectSession) -> AgentStatus {
    let mut status = AgentStatus {
        enabled: selected(),
        provider: "OpenAI Codex",
        account: None,
        permission_scope: "Private session. Project files and commands unavailable.",
        disclosure_key: None,
        blocker: None,
        models: Vec::new(),
    };
    if status.enabled {
        let ready = (|| {
            drop(session.guard()?);
            let home = home(session.path())?;
            let scratch = Scratch::new(session.path())?;
            codex::probe_agent_chat(&scratch.0, &home)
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
) -> Result<()> {
    let _scope = owner.guard()?;
    let mut conn = connected(owner.path(), owner.project_id())?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    summary(&tx, owner.project_id(), id)?;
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
    let digest = Sha256::digest(input.text.as_bytes());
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

fn prompt(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    token: &str,
    permission: &NativePermission,
    deadline: Instant,
    cancel: &AtomicBool,
    emit: &mut impl FnMut(Progress),
) -> PermissionDecision {
    let approval_id = Uuid::new_v4().to_string();
    let (sender, receiver) = mpsc::sync_channel(1);
    {
        let Ok(mut pending) = APPROVAL.lock() else {
            return PermissionDecision::Deny;
        };
        if pending.is_some() || cancel.load(Ordering::Acquire) {
            return PermissionDecision::Deny;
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
        "Codex requested access outside the current permission profile."
    };
    emit(Progress::NativePermission {
        approval_id: approval_id.clone(),
        summary: summary.into(),
        allow_once: permission.can_allow_once,
    });
    let decision = loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            break PermissionDecision::Deny;
        }
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(decision) => break decision,
            Err(mpsc::RecvTimeoutError::Disconnected) => break PermissionDecision::Deny,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    if let Ok(mut pending) = APPROVAL.lock() {
        if pending
            .as_ref()
            .is_some_and(|item| item.approval_id == approval_id)
        {
            *pending = None;
        }
    }
    emit(Progress::NativePermissionResolved { approval_id });
    decision
}

pub(super) fn start(
    owner: &super::super::grants::ProjectSession,
    id: &str,
    input: AgentInput,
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
    ensure_capacity(&conn, id)?;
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
    let home = home(owner.path())?;
    let workspace = workspace(&home)?;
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
                &home,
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
                codex::open_agent_chat_app_server(&input.model, &input.effort, &workspace, &home)?;
            if disclosure(owner.project_id(), &identity) != input.disclosure_key {
                return Err(cloud_review_required());
            }
            let binding = anchor(&conn, id, &identity)?;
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
            Session {
                project: owner.path().to_owned(),
                project_id: owner.project_id().into(),
                conversation: id.into(),
                identity,
                model: input.model.clone(),
                effort: input.effort.clone(),
                thread_id: thread.id,
                server,
            }
        }
    };
    {
        let state = CONTROL.lock().map_err(|_| storage_error())?;
        if state.closing || cancel.load(Ordering::Acquire) {
            return open(owner.path(), owner.project_id(), id);
        }
        claim_agent(owner, id, &input, &session)?;
    }
    emit(Progress::Stage {
        stage: "context_saved",
    });
    let out = RefCell::new(&mut emit);
    let accepted_id = RefCell::new(None);
    let outcome = session.server.agent_turn(
        &session.thread_id,
        &input.text,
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
                RenderEvent::PlanSnapshot { explanation, steps } => {
                    emit(Progress::NativePlan { explanation, steps })
                }
            }
        },
        |permission, deadline, cancel| {
            prompt(
                owner,
                id,
                &input.token,
                permission,
                deadline,
                cancel,
                &mut **out.borrow_mut(),
            )
        },
    );
    let state = CONTROL.lock().map_err(|_| storage_error())?;
    let cancelled = state.closing || cancel.load(Ordering::Acquire);
    let saved = finish_agent(
        owner,
        id,
        &input,
        &session.thread_id,
        accepted_id.into_inner(),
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
    outcome: std::result::Result<TurnOutcome, crate::conversation_rpc::RpcError>,
    cancelled: bool,
) -> Result<ConversationDetail> {
    let mut conn = connected(owner.path(), owner.project_id())?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    let mut history = None;
    let mut activity = Vec::new();
    let provider_allowance = matches!(
        &outcome,
        Err(crate::conversation_rpc::RpcError::ProviderAllowance)
    );
    if native_turn.is_some() {
        activity.push(TraceActivity::ProviderStarted);
    }
    let status = match outcome {
        Ok(TurnOutcome::Completed {
            turn_id,
            text,
            history_digest,
        }) if !cancelled
            && !text.trim().is_empty()
            && text.len() <= MAX_ANSWER_BYTES
            && text
                .chars()
                .all(|ch| !ch.is_control() || matches!(ch, '\r' | '\n' | '\t')) =>
        {
            native_turn = Some(turn_id);
            history = Some(history_digest);
            insert_message(&tx, id, &input.token, "assistant", &text)?;
            if title::pending(&tx, id)? {
                title::assign_after_reply(&tx, id, &input.token, None, &input.text)?;
            }
            activity.push(TraceActivity::ResponseReceived);
            "completed"
        }
        Ok(TurnOutcome::Cancelled) if cancelled => "cancelled",
        Ok(TurnOutcome::Completed { .. }) if cancelled => "interrupted",
        Ok(TurnOutcome::Failed) => "failed",
        Err(crate::conversation_rpc::RpcError::ProviderAllowance) => {
            activity.push(trace::issue("conversation_native_provider_allowance"));
            "failed"
        }
        _ => {
            activity.push(trace::issue("conversation_native_outcome_unknown"));
            "outcome_unknown"
        }
    };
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
    if provider_allowance {
        return Err(error(
            "conversation_native_provider_allowance",
            "Codex reported a usage or billing limit. Check your provider account.",
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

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
