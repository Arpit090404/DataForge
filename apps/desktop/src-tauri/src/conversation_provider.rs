use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

use rusqlite::Transaction;
use serde::Serialize;

use super::*;
use crate::{
    audit::advisory::{self, codex::{self, ConversationIdentity}},
    conversation_rpc::{AppServer, RpcError, TurnOutcome},
};

// ADR 0013 requires proof on the installed Windows harness before production sends.
const PRODUCTION_VERIFIED: bool = false;
const GRANT_TTL: Duration = Duration::from_secs(300);
const RECIPIENT: &str = "OpenAI ChatGPT through the installed Codex App Server";
const MAX_ANSWER_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    thread: String,
    identity: ConversationIdentity,
    model: String,
    digest: [u8; 32],
    reusable: bool,
}

struct Grant {
    token: Uuid,
    project: PathBuf,
    project_id: String,
    conversation_id: String,
    expires: Instant,
    text: String,
    model: String,
    identity: ConversationIdentity,
    previous: Option<Binding>,
    replace: bool,
}

#[derive(Serialize)]
pub(crate) struct Preview {
    token: Uuid,
    model: String,
    text: String,
    recipient: &'static str,
    resumes_thread: bool,
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Progress {
    Waiting,
    Progress { text: String },
}

struct Running {
    token: Uuid,
    project: PathBuf,
    project_id: String,
    conversation_id: String,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Control {
    grant: Option<Grant>,
    running: Option<Running>,
    closing: bool,
}

static CONTROL: Mutex<Control> = Mutex::new(Control { grant: None, running: None, closing: false });

struct Active<'a>(&'a Mutex<Control>);

impl Drop for Active<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.lock() {
            state.running = None;
        }
    }
}

fn production_gate() -> Result<()> {
    if !PRODUCTION_VERIFIED || !cfg!(windows) {
        return Err(error("conversation_provider_unverified", "Codex Chat is unavailable until App Server compatibility is verified. You can still save messages locally."));
    }
    Ok(())
}

fn consent_required() -> crate::AppError {
    error("conversation_consent_required", "Review and approve a fresh disclosure for this exact message.")
}

fn thread_changed() -> crate::AppError {
    error("conversation_thread_changed", "The previous Codex thread cannot be verified. Start a fresh provider thread to continue.")
}

fn provider_error() -> crate::AppError {
    error("conversation_provider_error", "The Codex App Server connection or protocol check failed.")
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_provider_threads (
            conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
            thread_id TEXT NOT NULL UNIQUE,
            harness TEXT NOT NULL,
            account_digest BLOB NOT NULL CHECK(length(account_digest)=32),
            model TEXT NOT NULL,
            history_digest BLOB NOT NULL CHECK(length(history_digest)=32),
            reusable INTEGER NOT NULL CHECK(reusable IN (0,1))
        );"
    ).map_err(|_| storage_error())
}

pub(crate) fn recover(conn: &Connection) -> Result<()> {
    // Bindings were already marked non-reusable in the dispatch transaction.
    conn.execute(
        "UPDATE conversation_turns
         SET status=CASE WHEN status='prepared' THEN 'interrupted' ELSE 'outcome_unknown' END,updated_at=?1
         WHERE status IN ('prepared','running','cancel_requested')",
        [now()],
    ).map_err(|_| storage_error())?;
    Ok(())
}

fn binding(conn: &Connection, id: &str) -> Result<Option<Binding>> {
    conn.query_row(
        "SELECT thread_id,harness,account_digest,model,history_digest,reusable
         FROM conversation_provider_threads WHERE conversation_id=?1",
        [id],
        |row| Ok(Binding {
            thread: row.get(0)?,
            identity: ConversationIdentity { harness: row.get(1)?, account: row.get(2)? },
            model: row.get(3)?,
            digest: row.get(4)?,
            reusable: row.get(5)?,
        }),
    ).optional().map_err(|_| storage_error())
}

fn ensure_capacity(conn: &Connection, id: &str) -> Result<()> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM conversation_messages WHERE conversation_id=?1",
        [id], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if count > MAX_MESSAGES - 2 {
        return Err(error("conversation_message_limit", "This conversation needs room for a question and answer. Start a new conversation."));
    }
    Ok(())
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(project: &Path) -> Result<Self> {
        let root = fs::canonicalize(std::env::temp_dir()).map_err(|_| storage_error())?;
        if root.starts_with(fs::canonicalize(project).map_err(|_| storage_error())?) {
            return Err(error("conversation_provider_scratch", "The Codex scratch directory must be outside the project."));
        }
        let path = root.join(format!("dataforge-chat-{}", Uuid::new_v4()));
        fs::create_dir(&path).map_err(|_| storage_error())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

struct Session {
    server: AppServer,
    harness: String,
    _scratch: Scratch,
}

impl Session {
    fn launch(project: &Path) -> Result<Self> {
        let scratch = Scratch::new(project)?;
        let (command, harness) = codex::conversation_command(&scratch.0)?;
        let server = AppServer::launch(command).map_err(|_| provider_error())?;
        Ok(Self { server, harness, _scratch: scratch })
    }

    fn admit(&mut self, model: &str, cancelled: impl Fn() -> bool) -> Result<ConversationIdentity> {
        codex::admit_conversation(&self.harness, model, |method, params| {
            if cancelled() { return Err(provider_error()); }
            self.server.request(method, params).map_err(|_| provider_error())
        })
    }
}

pub(crate) fn clear_grant() -> Result<()> {
    CONTROL.lock().map_err(|_| storage_error())?.grant = None;
    Ok(())
}

pub(crate) fn prepare(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str,
    text: String, model: String, replace: bool,
) -> Result<Preview> {
    production_gate()?;
    prepare_guarded(active_project, project_id, id, text, model, replace)
}

fn prepare_guarded(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str,
    text: String, model: String, replace: bool,
) -> Result<Preview> {
    let _slot = advisory::acquire_provider()?;
    let project = active_project()?;
    validate_message(&text)?;
    if model.is_empty() || model.len() > 80 || !model.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte)) {
        return Err(error("conversation_provider_model", "Select an available Codex model."));
    }
    let conn = connected(&project, project_id)?;
    summary(&conn, project_id, id)?;
    ensure_capacity(&conn, id)?;
    let previous = binding(&conn, id)?;
    let identity = Session::launch(&project)?.admit(&model, || false)?;
    if !replace && previous.as_ref().is_some_and(|value| {
        !value.reusable || value.identity != identity || value.model != model
    }) {
        return Err(thread_changed());
    }
    let token = Uuid::new_v4();
    let preview = Preview { token, model: model.clone(), text: text.clone(), recipient: RECIPIENT,
        resumes_thread: previous.is_some() && !replace };
    let mut state = CONTROL.lock().map_err(|_| storage_error())?;
    if state.closing { return Err(provider_error()); }
    state.grant = Some(Grant { token, project, project_id: project_id.into(), conversation_id: id.into(),
        expires: Instant::now() + GRANT_TTL, text, model, identity, previous, replace });
    Ok(preview)
}

fn consume<'a>(
    control: &'a Mutex<Control>, project: &Path, project_id: &str, id: &str,
    token: &str, consent: bool, reload_disabled: bool,
) -> Result<(Grant, Arc<AtomicBool>, Active<'a>)> {
    if !consent || !reload_disabled { return Err(consent_required()); }
    let token = Uuid::parse_str(token).map_err(|_| consent_required())?;
    let mut state = control.lock().map_err(|_| storage_error())?;
    if state.closing || state.running.is_some() { return Err(provider_error()); }
    if !state.grant.as_ref().is_some_and(|grant| {
        grant.token == token && grant.project == project && grant.project_id == project_id &&
        grant.conversation_id == id && Instant::now() < grant.expires
    }) { return Err(consent_required()); }
    let grant = state.grant.take().ok_or_else(consent_required)?;
    let cancel = Arc::new(AtomicBool::new(false));
    state.running = Some(Running { token, project: project.into(), project_id: project_id.into(),
        conversation_id: id.into(), cancel: cancel.clone() });
    Ok((grant, cancel, Active(control)))
}

fn insert_message(tx: &Transaction<'_>, conversation: &str, turn: &str, role: &str, body: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO conversation_messages(id,conversation_id,turn_id,sequence,role,status,body,created_at)
         SELECT ?1,?2,?3,COALESCE(MAX(sequence),0)+1,?4,'saved',?5,?6
         FROM conversation_messages WHERE conversation_id=?2",
        params![Uuid::new_v4().to_string(), conversation, turn, role, body, now()],
    ).map_err(|_| storage_error())?;
    Ok(())
}

fn claim(grant: &Grant, thread: &str, digest: [u8; 32]) -> Result<()> {
    let mut conn = connected(&grant.project, &grant.project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let id = &grant.conversation_id;
    summary(&tx, &grant.project_id, id)?;
    if binding(&tx, id)? != grant.previous { return Err(thread_changed()); }
    if Instant::now() >= grant.expires { return Err(consent_required()); }
    ensure_capacity(&tx, id)?;
    let turn = grant.token.to_string();
    tx.execute(
        "INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
         SELECT ?1,?2,COALESCE(MAX(sequence),0)+1,'running',?3,?3
         FROM conversation_turns WHERE conversation_id=?2",
        params![turn,id,now()],
    ).map_err(|_| storage_error())?;
    insert_message(&tx, id, &turn, "user", &grant.text)?;
    tx.execute(
        "INSERT INTO conversation_provider_threads(conversation_id,thread_id,harness,account_digest,model,history_digest,reusable)
         VALUES(?1,?2,?3,?4,?5,?6,0)
         ON CONFLICT(conversation_id) DO UPDATE SET thread_id=excluded.thread_id, harness=excluded.harness,
           account_digest=excluded.account_digest,model=excluded.model,history_digest=excluded.history_digest,reusable=0",
        params![id, thread, grant.identity.harness, grant.identity.account, grant.model, digest],
    ).map_err(|_| storage_error())?;
    tx.execute("UPDATE conversations SET updated_at=?1 WHERE id=?2", params![now(),id])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())
}

fn finish(grant: &Grant, thread: &str, outcome: std::result::Result<TurnOutcome, RpcError>) -> Result<ConversationDetail> {
    let mut conn = connected(&grant.project, &grant.project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let id = &grant.conversation_id;
    let turn = grant.token.to_string();
    let old: String = tx.query_row(
        "SELECT status FROM conversation_turns WHERE conversation_id=?1 AND id=?2",
        params![id, turn], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if !matches!(old.as_str(), "running" | "cancel_requested") {
        return Err(error("conversation_turn_ended", "This conversation turn has already ended."));
    }
    let status = match outcome {
        Ok(TurnOutcome::Completed { text, history_digest, .. }) if old == "running" &&
            !text.trim().is_empty() && text.len() <= MAX_ANSWER_BYTES => {
            let updated = tx.execute(
                "UPDATE conversation_provider_threads SET reusable=1,history_digest=?1
                 WHERE conversation_id=?2 AND thread_id=?3 AND reusable=0",
                params![history_digest, id, thread],
            ).map_err(|_| storage_error())?;
            if updated != 1 { return Err(thread_changed()); }
            insert_message(&tx, id, &turn, "assistant", &text)?;
            "completed"
        }
        Ok(TurnOutcome::Completed { .. }) if old == "cancel_requested" => "interrupted",
        Ok(TurnOutcome::Cancelled) => "cancelled",
        Ok(TurnOutcome::Failed) | Err(RpcError::Rejected) => "failed",
        _ => "outcome_unknown",
    };
    let timestamp = now();
    tx.execute("UPDATE conversation_turns SET status=?1,updated_at=?2 WHERE id=?3", params![status,timestamp,turn])
        .map_err(|_| storage_error())?;
    tx.execute("UPDATE conversations SET updated_at=?1 WHERE id=?2", params![timestamp,id])
        .map_err(|_| storage_error())?;
    let result = detail(&tx, summary(&tx, &grant.project_id, id)?)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(result)
}

pub(crate) fn start(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str, token: &str,
    consent: bool, reload_disabled: bool, emit: impl FnMut(Progress),
) -> Result<ConversationDetail> {
    production_gate()?;
    start_guarded(active_project, project_id, id, token, consent, reload_disabled, emit, #[cfg(test)] false)
}

fn start_guarded(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str, token: &str,
    consent: bool, reload_disabled: bool, mut emit: impl FnMut(Progress),
    #[cfg(test)] live_diagnostics: bool,
) -> Result<ConversationDetail> {
    let _slot = advisory::acquire_provider()?;
    let project = active_project()?;
    let (grant, cancel, _active) = consume(&CONTROL, &project, project_id, id, token, consent, reload_disabled)?;
    emit(Progress::Waiting);
    let cancelled = || cancel.load(Ordering::Acquire);
    let preflight = (|| {
        let mut session = Session::launch(&project)?;
        if session.admit(&grant.model, cancelled)? != grant.identity {
            return Err(error("conversation_provider_identity", "The Codex harness or ChatGPT account changed. Review a fresh disclosure."));
        }
        if cancelled() { return Err(provider_error()); }
        let resume = grant.previous.as_ref().filter(|_| !grant.replace);
        let thread = session.server.thread(resume.map(|value| value.thread.as_str()), &grant.model)
            .map_err(|_| if resume.is_some() { thread_changed() } else { provider_error() })?;
        if resume.is_some_and(|value| value.thread != thread.id || value.digest != thread.history_digest) {
            return Err(thread_changed());
        }
        #[cfg(test)]
        if live_diagnostics {
            session.server.disabled_mcp_runtime(&thread.id).map_err(|_| provider_error())?;
            println!("provider thread and history verified (resumed={})", resume.is_some());
        }
        if session.admit(&grant.model, cancelled)? != grant.identity { return Err(consent_required()); }
        Ok((session, thread))
    })();
    let (mut session, thread) = match preflight {
        Err(_) if cancelled() => return open(&project, project_id, id),
        other => other?,
    };
    {
        let state = CONTROL.lock().map_err(|_| storage_error())?;
        if state.closing || cancel.load(Ordering::Acquire) {
            return open(&project, project_id, id);
        }
        claim(&grant, &thread.id, thread.history_digest)?;
    }
    let mut streamed = false;
    #[cfg(test)]
    let turn_started = Instant::now();
    let outcome = session.server.turn(&thread.id, &grant.text, &cancel, || {
        #[cfg(test)]
        if live_diagnostics && !streamed {
            println!("first answer delta: {} ms", turn_started.elapsed().as_millis());
        }
        streamed = true;
    });
    #[cfg(test)]
    if live_diagnostics {
        println!("turn RPC duration: {} ms; outcome: {}", turn_started.elapsed().as_millis(), match &outcome {
            Ok(TurnOutcome::Completed { .. }) => "completed",
            Ok(TurnOutcome::Cancelled) => "cancelled",
            Ok(TurnOutcome::Failed) => "failed",
            Err(RpcError::Rejected) => "rejected",
            Err(_) => "unverified",
        });
    }
    session.server.shutdown();
    let state = CONTROL.lock().map_err(|_| storage_error())?;
    if state.closing { mark_stop(&project, project_id, id, token)?; }
    let detail = finish(&grant, &thread.id, outcome)?;
    drop(state);
    // The display channel must never carry an answer that can still be moderated.
    if streamed {
        let turn = grant.token.to_string();
        if let Some(message) = detail.messages.last().filter(|message| {
            message.turn_id == turn && matches!(message.role, MessageRole::Assistant)
        }) {
            emit(Progress::Progress { text: message.text.clone() });
        }
    }
    Ok(detail)
}

fn mark_stop(project: &Path, project_id: &str, id: &str, token: &str) -> Result<()> {
    let conn = connected(project, project_id)?;
    conn.execute(
        "UPDATE conversation_turns SET status='cancel_requested',updated_at=?1
         WHERE conversation_id=?2 AND id=?3 AND status='running'",
        params![now(),id,token],
    ).map_err(|_| storage_error())?;
    Ok(())
}

pub(crate) fn stop(project: &Path, project_id: &str, id: &str, token: &str) -> Result<()> {
    let state = CONTROL.lock().map_err(|_| storage_error())?;
    let Some(run) = state.running.as_ref().filter(|run| {
        run.project == project && run.project_id == project_id && run.conversation_id == id &&
        Uuid::parse_str(token).ok() == Some(run.token)
    }) else { return Err(error("conversation_turn_inactive", "This Codex turn is no longer active.")); };
    mark_stop(project, project_id, id, &run.token.to_string())?;
    run.cancel.store(true, Ordering::Release);
    Ok(())
}

pub(crate) fn request_shutdown() -> bool {
    let Ok(mut state) = CONTROL.lock() else { return false };
    state.grant = None;
    state.closing = true;
    if let Some(run) = &state.running {
        run.cancel.store(true, Ordering::Release);
        true
    } else {
        false
    }
}

pub(crate) fn is_running() -> bool {
    CONTROL.lock().is_ok_and(|state| state.running.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicit authorization for each synthetic live Chat turn"]
    fn installed_app_server_synthetic_turn() {
        let Ok(number) = std::env::var("DATAFORGE_CHAT_LIVE_TURN") else { return };
        assert_eq!(std::env::var("DATAFORGE_CHAT_RELOAD_DISABLED").as_deref(), Ok("confirmed"));
        let run = Uuid::parse_str(&std::env::var("DATAFORGE_CHAT_FIXTURE").unwrap()).unwrap();
        let root = std::env::temp_dir().join(format!("dataforge-chat-live-{run}"));
        let project = root.join("Chat protocol");
        let model = "gpt-6.2-sol";
        let (project_id, id, text, expected, index) = match number.as_str() {
            "1" => {
                fs::create_dir(&root).unwrap();
                let state = crate::create_project_inner("Chat protocol", root.to_str().unwrap()).unwrap();
                let chat = create(&project, &state.project.id).unwrap();
                (state.project.id, chat.summary.id,
                    "In this synthetic test, the label is QUILL-17 and the values are 7 and 11. Reply with only their sum.",
                    "18", 0)
            }
            "2" => {
                let state = crate::open_project_inner(project.to_str().unwrap()).unwrap();
                assert!(state.datasets.is_empty());
                let mut chats = list(&project, &state.project.id).unwrap();
                assert_eq!(chats.len(), 1);
                let id = chats.pop().unwrap().id;
                let chat = open(&project, &state.project.id, &id).unwrap();
                assert_eq!(chat.turns.len(), 1);
                assert!(matches!(chat.turns[0].status, TurnStatus::Completed));
                assert_eq!(chat.messages.len(), 2);
                assert_eq!(chat.messages[1].text.trim(), "18");
                (state.project.id, id,
                    "Using the label and sum from my previous message, reply with the label, a colon, and twice the sum.",
                    "QUILL-17:36", 1)
            }
            _ => panic!("select one authorized fixture turn"),
        };
        fs::OpenOptions::new().write(true).create_new(true)
            .open(root.join(format!("turn-{number}-attempted"))).unwrap();
        let started = Instant::now();
        let preview = prepare_guarded(|| Ok(project.clone()), &project_id, &id, text.into(), model.into(), false)
            .unwrap_or_else(|cause| panic!("disclosure preflight blocked: {}", cause.code));
        assert_eq!(preview.text, text);
        assert_eq!(preview.model, model);
        assert_eq!(preview.recipient, RECIPIENT);
        assert_eq!(preview.resumes_thread, index == 1);
        let mut streamed = false;
        let result = start_guarded(|| Ok(project.clone()), &project_id, &id, &preview.token.to_string(),
            true, true, |event| {
                if matches!(event, Progress::Progress { .. }) { streamed = true; }
            }, true);
        println!("end-to-end elapsed: {} ms", started.elapsed().as_millis());
        match advisory::probe().and_then(|diagnostic| serde_json::to_value(diagnostic).map_err(|_| provider_error())) {
            Ok(diagnostic) => println!("post-turn allowance: {}", diagnostic["usage_windows"]),
            Err(_) => println!("post-turn allowance unavailable"),
        }
        let result = result.unwrap_or_else(|cause| panic!("send preflight blocked: {}", cause.code));
        assert!(matches!(result.turns[index].status, TurnStatus::Completed), "{:?}", result.turns[index].status);
        assert!(streamed);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let reopened = open(&project, &project_id, &id).unwrap();
        assert_eq!(reopened.messages.len(), (index + 1) * 2);
        assert_eq!(reopened.messages[index * 2].text, text);
        assert_eq!(reopened.messages[index * 2 + 1].text.trim(), expected);
        assert!(matches!(reopened.turns[index].status, TurnStatus::Completed));
        println!("streamed, completed, and persisted expected synthetic answer: {expected}");
    }

    #[test]
    #[ignore = "read-only installed Codex compatibility check; never starts a turn"]
    fn installed_app_server_without_inference() {
        use serde_json::{json, Value};
        let (root, grant) = setup();
        let model = "gpt-6.2-sol";
        let diagnostic = serde_json::to_value(advisory::probe().unwrap()).unwrap();
        println!("advisory diagnostic: {}", json!({
            "installed":diagnostic["installed"], "version":diagnostic["version"],
            "authentication":diagnostic["authentication"], "route":diagnostic["route"],
            "globalInstructionsPresent":diagnostic["global_instructions_present"],
            "modelInCatalog":diagnostic["models"].as_array().is_some_and(|models| models.iter().any(|entry| entry["model"] == model)),
            "usageWindows": diagnostic["usage_windows"],
            "blockers":diagnostic["blocking_reasons"],
        }));
        let started = Instant::now();
        let result = (|| -> Result<()> {
            let mut session = Session::launch(&grant.project)?;
            println!("initialized in {} ms", started.elapsed().as_millis());
            let identity = codex::admit_conversation(&session.harness, model, |method, params| {
                let result = session.server.request(method, params).map_err(|_| provider_error())?;
                if method == "config/read" {
                    let effective = &result["config"];
                    let mcp = effective["mcp_servers"].as_object();
                    println!("config checks: {}", json!({
                        "readOnly":effective["sandbox_mode"] == "read-only",
                        "neverApprove":effective["approval_policy"] == "never",
                        "webDisabled":effective["web_search"] == "disabled",
                        "lowEffort":effective["model_reasoning_effort"] == "low",
                        "standardTier":effective["service_tier"] == "default",
                        "layers":result["layers"].as_array().map(Vec::len),
                        "mcpConfigured":mcp.map_or(0, serde_json::Map::len),
                        "mcpDisabled":mcp.into_iter().flat_map(|table| table.values())
                            .filter(|entry| entry["enabled"] == false).count(),
                        "mcpActiveOrUnverified":mcp.into_iter().flat_map(|table| table.values())
                            .filter(|entry| entry["enabled"] != false).count(),
                        "instructionOverrides":result["layers"].as_array().map(|layers| layers.iter().any(|layer| {
                            ["model_instructions_file","developer_instructions","experimental_instructions_file"].iter()
                                .any(|key| !layer["config"][*key].is_null())
                        })),
                        "missingLayers": result["layers"] == Value::Null
                    }));
                }
                println!("{method}: response received");
                Ok(result)
            })?;
            println!("same-process admission passed in {} ms", started.elapsed().as_millis());
            let thread = session.server.thread(None, model).map_err(|cause| {
                println!("empty thread failed: {cause:?}");
                provider_error()
            })?;
            println!("empty thread and queue verified in {} ms", started.elapsed().as_millis());
            session.server.disabled_mcp_runtime(&thread.id).map_err(|_| provider_error())?;
            assert_eq!(session.admit(model, || false)?, identity);
            session.server.shutdown();
            let mut fresh = Session::launch(&grant.project)?;
            assert_eq!(fresh.admit(model, || false)?, identity);
            match fresh.server.thread(Some(&thread.id), model) {
                Ok(resumed) if resumed.id == thread.id && resumed.history_digest == thread.history_digest =>
                    println!("empty thread resumed with matching history in {} ms", started.elapsed().as_millis()),
                Ok(_) => return Err(thread_changed()),
                Err(cause) => println!("empty thread resume unavailable: {cause:?}"),
            }
            fresh.server.shutdown();
            Ok(())
        })();
        let _ = fs::remove_dir_all(root);
        result.unwrap_or_else(|cause| panic!("Compatibility blocker {} after {} ms", cause.code, started.elapsed().as_millis()));
    }

    fn setup() -> (PathBuf, Grant) {
        let root = std::env::temp_dir().join(format!("dataforge-chat-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Chat protocol", root.to_str().unwrap()).unwrap();
        let project = PathBuf::from(state.project.path);
        let chat = create(&project, &state.project.id).unwrap();
        (root, Grant {
            token: Uuid::new_v4(), project, project_id: state.project.id,
            conversation_id: chat.summary.id, expires: Instant::now() + GRANT_TTL,
            text: "Exact question\nincluding whitespace.".into(), model: "synthetic".into(),
            identity: ConversationIdentity { harness: "fixture".into(), account: [1; 32] },
            previous: None, replace: false,
        })
    }

    #[test]
    fn consent_is_single_use_expires_and_is_bound_to_project_and_conversation() {
        let (_root, grant) = setup();
        let (project, project_id, id, token) = (grant.project.clone(), grant.project_id.clone(),
            grant.conversation_id.clone(), grant.token.to_string());
        let control = Mutex::new(Control { grant: Some(grant), ..Control::default() });
        for (path, owner, chat, value, approval, reload) in [
            (Path::new("other"), project_id.as_str(), id.as_str(), token.as_str(), true, true),
            (&project, "other", id.as_str(), token.as_str(), true, true),
            (&project, project_id.as_str(), "other", token.as_str(), true, true),
            (&project, project_id.as_str(), id.as_str(), "forged", true, true),
            (&project, project_id.as_str(), id.as_str(), token.as_str(), false, true),
            (&project, project_id.as_str(), id.as_str(), token.as_str(), true, false),
        ] {
            assert!(consume(&control, path, owner, chat, value, approval, reload).is_err());
        }
        let mut grant = {
            let (grant, _, _active) = consume(&control, &project, &project_id, &id, &token, true, true).unwrap();
            assert_eq!(grant.text, "Exact question\nincluding whitespace.");
            grant
        };
        assert!(consume(&control, &project, &project_id, &id, &token, true, true).is_err());
        grant.expires = Instant::now();
        control.lock().unwrap().grant = Some(grant);
        assert!(consume(&control, &project, &project_id, &id, &token, true, true).is_err());
    }

    #[test]
    fn completed_answer_and_binding_commit_together_and_are_scoped() {
        let (_root, mut grant) = setup();
        claim(&grant, "thread-1", [0; 32]).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        assert!(!binding(&conn, &grant.conversation_id).unwrap().unwrap().reusable);
        assert!(delete(&grant.project, &grant.project_id, &grant.conversation_id).is_err());
        assert_eq!(save_message(&grant.project, &grant.project_id, &grant.conversation_id,
            &Uuid::new_v4().to_string(), "Concurrent offline save").unwrap_err().code, "conversation_busy");
        let result = finish(&grant, "thread-1", Ok(TurnOutcome::Completed {
            turn_id: "provider-turn".into(), text: "The final answer.".into(), history_digest: [2; 32],
        })).unwrap();
        assert_eq!(result.messages.len(), 2);
        assert_eq!(result.messages[0].text, grant.text);
        assert_eq!(result.messages[1].text, "The final answer.");
        grant.previous = binding(&conn, &grant.conversation_id).unwrap();
        assert!(grant.previous.as_ref().unwrap().reusable);
        assert_eq!(grant.previous.as_ref().unwrap().digest, [2; 32]);
        assert!(matches!(result.turns[0].status, TurnStatus::Completed));
        assert!(finish(&grant, "thread-1", Ok(TurnOutcome::Failed)).is_err());
        let other = create(&grant.project, &grant.project_id).unwrap().summary.id;
        grant.conversation_id = other.clone();
        grant.token = Uuid::new_v4();
        assert!(claim(&grant, "thread-1", [2; 32]).is_err());
        grant.previous = None;
        assert!(claim(&grant, "thread-1", [2; 32]).is_err());
        assert!(open(&grant.project, &grant.project_id, &other).unwrap().messages.is_empty());
    }

    #[test]
    fn assistant_insert_failure_rolls_back_binding_and_completion() {
        let (_root, grant) = setup();
        claim(&grant, "thread-1", [0; 32]).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fixture_reject_assistant BEFORE INSERT ON conversation_messages
             WHEN NEW.role='assistant' BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;"
        ).unwrap();
        assert!(finish(&grant, "thread-1", Ok(TurnOutcome::Completed {
            turn_id: "provider-turn".into(), text: "The final answer.".into(), history_digest: [2; 32],
        })).is_err());
        let stored = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(stored.messages.len(), 1);
        assert!(matches!(stored.turns[0].status, TurnStatus::Running));
        let stored_binding = binding(&conn, &grant.conversation_id).unwrap().unwrap();
        assert!(!stored_binding.reusable);
        assert_eq!(stored_binding.digest, [0; 32]);
        drop(conn);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let recovered = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(recovered.messages.len(), 1);
        assert!(matches!(recovered.turns[0].status, TurnStatus::OutcomeUnknown));
    }

    #[test]
    fn schema_sixteen_upgrade_preserves_offline_messages() {
        let (_root, grant) = setup();
        let id = &grant.conversation_id;
        save_message(&grant.project, &grant.project_id, id, &Uuid::new_v4().to_string(), "Offline note").unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.execute_batch("DROP TABLE conversation_provider_threads; PRAGMA user_version=16;").unwrap();
        drop(conn);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        assert!(binding(&conn, id).unwrap().is_none());
        let stored = open(&grant.project, &grant.project_id, id).unwrap();
        assert_eq!(stored.messages[0].text, "Offline note");
        assert!(matches!(stored.turns[0].status, TurnStatus::LocalOnly));
    }

    #[test]
    fn reopen_quarantines_unfinished_binding_and_rejects_late_publication() {
        let (_root, grant) = setup();
        claim(&grant, "uncertain", [0; 32]).unwrap();
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let reopened = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(reopened.messages.len(), 1);
        assert!(matches!(reopened.turns[0].status, TurnStatus::OutcomeUnknown));
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        assert!(!binding(&conn, &grant.conversation_id).unwrap().unwrap().reusable);
        assert!(finish(&grant, "uncertain", Ok(TurnOutcome::Completed {
            turn_id: "late".into(), text: "Late response".into(), history_digest: [3; 32],
        })).is_err());
    }

    #[test]
    fn stop_before_terminal_prevents_late_answer_and_preserves_user_message() {
        let (_root, grant) = setup();
        claim(&grant, "stopped", [0; 32]).unwrap();
        mark_stop(&grant.project, &grant.project_id, &grant.conversation_id, &grant.token.to_string()).unwrap();
        let detail = finish(&grant, "stopped", Ok(TurnOutcome::Completed {
            turn_id: "late".into(), text: "Late response".into(), history_digest: [3; 32],
        })).unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert!(matches!(detail.turns[0].status, TurnStatus::Interrupted));
    }

    #[test]
    fn release_gate_prevents_production_transport_even_for_forged_approvals() {
        let result = start(|| panic!("Production release gate must run before launch"),
            "fixture", "fixture", "fixture", true, true, |_| {});
        assert_eq!(result.unwrap_err().code, "conversation_provider_unverified");
    }
}
