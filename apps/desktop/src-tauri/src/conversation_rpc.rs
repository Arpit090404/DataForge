//! One bounded stdio session with Codex App Server v0.172.0.
use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::audit::advisory::process::Process;

#[path = "conversation_rpc_notifications.rs"]
mod notifications;
use notifications::{global_information, inbound, thread_information, Inbound};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(8);
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_SESSION_BYTES: usize = 8 * 1024 * 1024;
const MAX_ANSWER_BYTES: usize = 16 * 1024;
const MAX_INPUT_BYTES: usize = 48 * 1024;
const MAX_TURN_EVENTS: usize = 16_384;
const MAX_EARLY_EVENTS: usize = 16;
const MAX_EARLY_BYTES: usize = 64 * 1024;
const MAX_HISTORY_TURNS: usize = 100;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum RpcError {
    Rejected,
    Protocol,
    Unavailable,
    OutcomeUnknown,
    ProviderAllowance,
}

type Result<T> = std::result::Result<T, RpcError>;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TurnOutcome {
    Completed { turn_id: String, text: String, history_digest: [u8; 32] },
    Cancelled,
    Failed,
}

pub(crate) struct Thread {
    pub(crate) id: String,
    pub(crate) history_digest: [u8; 32],
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct NativePermission {
    pub(crate) request_id: Value,
    pub(crate) thread_id: String,
    pub(crate) turn_id: String,
    pub(crate) item_id: String,
    pub(crate) reason: Option<String>,
    pub(crate) command: String,
    pub(crate) can_allow_once: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PermissionDecision { AllowOnce, Deny }

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PlanStatus { Pending, InProgress, Completed }

#[derive(Clone, Debug, Serialize)]
pub(crate) struct PlanStep {
    pub(crate) step: String,
    pub(crate) status: PlanStatus,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RenderEvent {
    Started { turn_id: String },
    TextDelta { item_id: String, text: String },
    PlanSnapshot { explanation: Option<String>, steps: Vec<PlanStep> },
}

type ApprovalResponder<'a> = dyn FnMut(&NativePermission, Instant, &AtomicBool) -> PermissionDecision + 'a;

struct AgentEvents<'a> {
    plan_mode: bool,
    emit: &'a mut dyn FnMut(RenderEvent),
    respond: &'a mut ApprovalResponder<'a>,
}

struct WriteFrame {
    bytes: Vec<u8>,
    ack: SyncSender<bool>,
}

pub(crate) struct AppServer {
    process: Process,
    input: Option<SyncSender<WriteFrame>>,
    output: Option<Receiver<Result<Value>>>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    cwd: PathBuf,
    request_id: u64,
    announced_thread: Option<String>,
    thread_id: Option<String>,
    last_turn_id: Option<String>,
    model: Option<String>,
    effort: String,
    history_digest: [u8; 32],
    completed_turn_ids: Vec<String>,
    retained_answer_only: bool,
}

fn read_frames(output: impl Read, enqueue: SyncSender<Result<Value>>) {
    let mut reader = BufReader::new(output);
    let mut total = 0usize;
    loop {
        let mut frame = Vec::new();
        let limit = MAX_FRAME_BYTES.min(MAX_SESSION_BYTES.saturating_sub(total));
        let parsed = match (&mut reader).take(limit as u64 + 1).read_until(b'\n', &mut frame) {
            Ok(0) => return,
            Ok(size) if size <= limit && frame.last() == Some(&b'\n') => {
                total += size;
                serde_json::from_slice::<Value>(&frame)
                    .ok().filter(Value::is_object).ok_or(RpcError::Protocol)
            }
            _ => Err(RpcError::Protocol),
        };
        let err = parsed.is_err();
        if enqueue.send(parsed).is_err() || err {
            return;
        }
    }
}

fn valid_id(value: &Value) -> Result<&str> {
    value.as_str().filter(|id| !id.is_empty() && id.len() <= 256 &&
        id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
        .ok_or(RpcError::Protocol)
}

fn text_value(value: &Value, max: usize) -> Result<&str> {
    value.as_str().filter(|value| value.len() <= max &&
        value.chars().all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r')))
        .ok_or(RpcError::Protocol)
}

fn rpc_result(message: Value, expected: u64) -> Result<Value> {
    if message.get("method").is_some() || message["id"].as_u64() != Some(expected) {
        return Err(RpcError::Protocol);
    }
    match (message.get("result"), message.get("error")) {
        (Some(result), None) if result.is_object() => Ok(result.clone()),
        (None, Some(error)) if error["code"].is_i64() && error["message"].is_string() =>
            Err(RpcError::Rejected),
        _ => Err(RpcError::Protocol),
    }
}

fn disabled_remote_control(params: &Value) -> bool {
    params["status"] == "disabled" && params["environmentId"].is_null()
}

fn subscription_routing_ready(params: &Value) -> bool {
    params["authMode"] == "chatgpt" && params["reason"] == "workspaceRoutingReady"
}

fn host_skill_discovery_warning(params: &Value, thread: Option<&str>) -> bool {
    const PREFIX: &str = concat!(
        "Under-development features enabled: skip_host_skill_discovery. ",
        "Under-development features are incomplete and may behave unpredictably. ",
        "To suppress this warning, set `suppress_unstable_features_warning = true` in "
    );
    thread.is_some_and(|thread| params["threadId"] == thread)
        && params["message"].as_str().and_then(|message| message.strip_prefix(PREFIX))
            .is_some_and(|path| path.ends_with("config.toml."))
}

fn report_rejected_frame(stage: &str, frame: &Value) {
    eprintln!("Codex App Server rejected {stage} frame: {}", notifications::describe(frame));
}

fn base_history_digest() -> [u8; 32] {
    Sha256::digest(b"DataForge Codex opaque thread text history v1").into()
}

fn append_history(
    previous: [u8; 32], turn_id: &str, input: &str, commentary: &[String], answer: &str,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(previous);
    hasher.update((commentary.len() as u64).to_le_bytes());
    for field in [turn_id, input].into_iter()
        .chain(commentary.iter().map(String::as_str)).chain([answer])
    {
        hasher.update((field.len() as u64).to_le_bytes());
        hasher.update(field.as_bytes());
    }
    hasher.finalize().into()
}

fn user_text(item: &Value) -> Result<&str> {
    let list = item["content"].as_array().ok_or(RpcError::Protocol)?;
    let [single] = list.as_slice() else { return Err(RpcError::Protocol); };
    if single["type"] != "text" ||
        ["text_elements", "textElements"].into_iter().any(|key| {
            single.get(key).is_some_and(|spans| !spans.as_array().is_some_and(Vec::is_empty))
        })
    {
        return Err(RpcError::Protocol);
    }
    text_value(&single["text"], MAX_INPUT_BYTES)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Phase { Commentary, Answer }

fn phase(item: &Value) -> Result<Phase> {
    let moderation = &item["moderation"];
    if !moderation.is_null() && !moderation.as_object().is_some_and(|fields| {
        moderation["moderated"] == false && moderation["display"].is_null()
            && fields.keys().all(|key| matches!(key.as_str(), "moderated" | "display"))
    }) {
        return Err(RpcError::Protocol);
    }
    if ["memoryCitation", "questions"].into_iter().any(|key| {
        !item[key].is_null() && !item[key].as_array().is_some_and(Vec::is_empty)
    }) {
        return Err(RpcError::Protocol);
    }
    match item["phase"].as_str() {
        Some("commentary") => Ok(Phase::Commentary),
        Some("final_answer") => Ok(Phase::Answer),
        None if item["phase"].is_null() => Ok(Phase::Answer),
        _ => Err(RpcError::Protocol),
    }
}

fn history(turns: &Value) -> Result<[u8; 32]> {
    let turns = turns.as_array().filter(|turns| turns.len() <= MAX_HISTORY_TURNS)
        .ok_or(RpcError::Protocol)?;
    let mut digest = base_history_digest();
    let mut seen = std::collections::HashSet::new();
    for turn in turns {
        let id = valid_id(&turn["id"])?;
        if turn["status"] != "completed" || !turn["error"].is_null() || !seen.insert(id)
            || turn.get("itemsView").is_some_and(|view| view != "full")
        {
            return Err(RpcError::Protocol);
        }
        let (input, commentary, answer) = turn_text(turn)?;
        digest = append_history(digest, id, input, &commentary, answer["text"].as_str().ok_or(RpcError::Protocol)?);
    }
    Ok(digest)
}

fn history_ids(turns: &Value) -> Result<Vec<String>> {
    let turns = turns.as_array().filter(|turns| turns.len() <= MAX_HISTORY_TURNS)
        .ok_or(RpcError::Protocol)?;
    turns.iter().map(|turn| valid_id(&turn["id"]).map(str::to_owned)).collect()
}

fn turn_text(turn: &Value) -> Result<(&str, Vec<String>, &Value)> {
    let items = turn["items"].as_array().ok_or(RpcError::Protocol)?;
    let mut input = None;
    let mut commentary = Vec::new();
    let mut answer = None;
    let mut plan = None;
    for item in items {
        match item["type"].as_str() {
            Some("userMessage") if input.is_none() && answer.is_none() =>
                input = Some(user_text(item)?),
            Some("reasoning") => (),
            Some("contextCompaction") => (),
            Some("plan") if input.is_some() && plan.is_none() => {
                let text = text_value(&item["text"], MAX_ANSWER_BYTES)?;
                if text.trim().is_empty() { return Err(RpcError::Protocol); }
                plan = Some(item);
            }
            Some("agentMessage") if input.is_some() && answer.is_none() => {
                let text = text_value(&item["text"], MAX_ANSWER_BYTES)?;
                match phase(item)? {
                    Phase::Commentary => commentary.push(text.to_owned()),
                    Phase::Answer if !text.trim().is_empty() => answer = Some(item),
                    _ => return Err(RpcError::Protocol),
                }
            }
            _ => return Err(RpcError::Protocol),
        }
    }

    if let (Some(plan), Some(_)) = (plan, answer) {
        commentary.push(text_value(&plan["text"], MAX_ANSWER_BYTES)?.to_owned());
    }
    Ok((input.ok_or(RpcError::Protocol)?, commentary, answer.or(plan).ok_or(RpcError::Protocol)?))
}

impl AppServer {
    pub(crate) fn launch(mut command: Command) -> Result<Self> {
        let cwd = command.get_current_dir().ok_or(RpcError::Protocol)?;
        let cwd = fs::canonicalize(cwd).map_err(|_| RpcError::Unavailable)?;
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut process = Process::spawn(&mut command).map_err(|_| RpcError::Unavailable)?;
        let stdout = process.child.stdout.take().ok_or(RpcError::Unavailable)?;
        let mut stdin = process.child.stdin.take().ok_or(RpcError::Unavailable)?;
        let (enqueue, output) = mpsc::sync_channel(2);
        let (input, writes) = mpsc::sync_channel::<WriteFrame>(1);
        let reader = thread::Builder::new().spawn(move || read_frames(stdout, enqueue))
            .map_err(|_| RpcError::Unavailable)?;
        let writer = thread::Builder::new().spawn(move || {
            while let Ok(frame) = writes.recv() {
                let written = stdin.write_all(&frame.bytes).and_then(|_| stdin.flush()).is_ok();
                let _ = frame.ack.send(written);
                if !written { break; }
            }
        }).map_err(|_| RpcError::Unavailable)?;
        let mut session = Self {
            process, input: Some(input), output: Some(output), reader: Some(reader),
            writer: Some(writer), cwd, request_id: 0, announced_thread: None,
            thread_id: None, last_turn_id: None, model: None, effort: "low".into(),
            history_digest: base_history_digest(), completed_turn_ids: Vec::new(),
            retained_answer_only: false,
        };
        session.request("initialize", json!({
            "clientInfo":{"name":"dataforge","title":"DataForge","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true,"optOutNotificationMethods":notifications::PRESENTATION}
        }))?;
        session.send(json!({"method":"initialized"}), Instant::now() + REQUEST_TIMEOUT)?;
        Ok(session)
    }

    fn send(&self, message: Value, deadline: Instant) -> Result<()> {
        let mut bytes = serde_json::to_vec(&message).map_err(|_| RpcError::Protocol)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_FRAME_BYTES { return Err(RpcError::Protocol); }
        let (ack, received) = mpsc::sync_channel(1);
        self.input.as_ref().ok_or(RpcError::Unavailable)?
            .try_send(WriteFrame { bytes, ack }).map_err(|_| RpcError::Unavailable)?;
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(true) => Ok(()),
            _ => Err(RpcError::Unavailable),
        }
    }

    fn receive(&self, until: Instant) -> Result<Option<Value>> {
        match self.output.as_ref().ok_or(RpcError::Unavailable)?
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            Ok(result) => result.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(RpcError::Unavailable),
        }
    }

    fn begin(&mut self, method: &str, params: Value, deadline: Instant) -> Result<u64> {
        self.request_id += 1;
        self.send(json!({"id":self.request_id,"method":method,"params":params}), deadline)?;
        Ok(self.request_id)
    }

    pub(crate) fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let resuming_thread = if method == "thread/resume" {
            Some(valid_id(&params["threadId"])?.to_owned())
        } else {
            None
        };
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let id = self.begin(method, params, deadline)?;
        while Instant::now() < deadline {
            let frame = self.receive(deadline)?.ok_or(RpcError::Unavailable)?;
            #[cfg(test)]
            if std::env::var_os("DATAFORGE_CHAT_COMPAT_DIAGNOSTICS").is_some() {
                let tag = match frame["method"].as_str() {
                    Some(tag @ ("skills/changed" | "account/updated" | "account/rateLimits/updated"
                        | "app/list/updated" | "configWarning" | "deprecationNotice" | "warning"
                        | "thread/started" | "thread/status/changed" | "thread/settings/updated"
                        | "thread/queue/changed" | "mcpServer/startupStatus/updated"
                        | "remoteControl/status/changed" | "windows/worldWritableWarning")) => tag,
                    Some(_) => "other notification",
                    None => "response",
                };
                println!("{method}: {tag}, request_id_matches={}, error_code={:?}{}",
                    frame["id"].as_u64() == Some(id), frame["error"]["code"].as_i64(),
                    if tag == "remoteControl/status/changed" && disabled_remote_control(&frame["params"]) {
                        ", remote_control_disabled=true"
                    } else if tag == "account/updated" && subscription_routing_ready(&frame["params"]) {
                        ", subscription_routing_ready=true"
                    } else { "" });
            }
            let notice = match inbound(&frame) {
                Inbound::Reply => return rpc_result(frame, id),
                Inbound::Notification(notice) => notice,
                Inbound::ServerRequest | Inbound::Invalid => {
                    report_rejected_frame("request", &frame);
                    return Err(RpcError::Protocol);
                }
            };
            let params = &frame["params"];
            let expected_thread = self.thread_id.as_deref().or(resuming_thread.as_deref())
                .or(self.announced_thread.as_deref());
            match notice {
                _ if global_information(notice, params) => (),
                "remoteControl/status/changed" if disabled_remote_control(params) => (),
                // Codex emits this when routing discovery completes for the same owner.
                // Account identity still comes from explicit admission reads.
                "account/updated" if self.thread_id.is_none()
                    && matches!(method, "model/list" | "account/read")
                    && subscription_routing_ready(params) => (),
                "warning" if host_skill_discovery_warning(params, expected_thread) => (),
                "thread/started" if matches!(method, "thread/start" | "thread/resume") => {
                    let thread = valid_id(&params["thread"]["id"])?;
                    if expected_thread.is_some_and(|id| id != thread) {
                        return Err(RpcError::Protocol);
                    }
                    self.announced_thread = Some(thread.to_owned());
                }
                "thread/started" if self.thread_id.as_deref().is_some_and(|id|
                    params["thread"]["id"] == id && params["thread"]["status"]["type"] == "idle"
                ) => (),
                "thread/status/changed" if params["status"]["type"] == "idle"
                    && expected_thread.is_some_and(|id| params["threadId"] == id) => (),
                _ if expected_thread.is_some_and(|thread| thread_information(notice, params, thread))
                    || self.historical_usage(notice, params) => (),
                _ => {
                    report_rejected_frame("request", &frame);
                    return Err(RpcError::Protocol);
                }
            }
        }
        Err(RpcError::Unavailable)
    }

    pub(crate) fn thread(&mut self, resume: Option<&str>, model: &str) -> Result<Thread> {
        self.attach_thread(resume, model, "low", None)
    }

    fn attach_thread(
        &mut self, resume: Option<&str>, model: &str, effort: &str,
        observed: Option<([u8; 32], Vec<String>)>,
    ) -> Result<Thread> {
        if self.thread_id.is_some() || self.input.is_none() { return Err(RpcError::Protocol); }
        let cwd = crate::shown(&self.cwd);
        let mut params = json!({
            "cwd":cwd,"model":model,"modelProvider":"openai","serviceTier":"default",
            "approvalPolicy":"never","sandbox":"read-only",
        });
        let method = if let Some(id) = resume {
            params["threadId"] = json!(id);
            if observed.is_some() { params["excludeTurns"] = json!(true); }
            "thread/resume"
        } else {
            params["ephemeral"] = json!(false);
            params["environments"] = json!([]);
            params["dynamicTools"] = json!([]);
            params["allowProviderModelFallback"] = json!(false);
            "thread/start"
        };
        if effort != "low" { params["config"] = json!({"model_reasoning_effort":effort}); }
        let result = self.request(method, params)?;
        let thread = &result["thread"];
        let id = valid_id(&thread["id"])?;
        if resume.is_some_and(|existing| existing != id)
            || self.announced_thread.as_deref().is_some_and(|announced| announced != id)
            || result["model"] != model || result["modelProvider"] != "openai"
            || thread["modelProvider"] != "openai" || thread["ephemeral"] != false
            || thread["status"]["type"] != "idle" || result["approvalPolicy"] != "never"
            || result["sandbox"]["type"] != "readOnly" || result["sandbox"]["networkAccess"] != false
            || result["serviceTier"] != "default" || result["reasoningEffort"] != effort
            || !result["instructionSources"].as_array().is_some_and(Vec::is_empty)
            || !self.same_cwd(&result["cwd"]) || !self.same_cwd(&thread["cwd"])
            || !result["runtimeWorkspaceRoots"].as_array().is_some_and(|roots|
                roots.iter().all(|root| self.same_cwd(root)))
        {
            return Err(RpcError::Protocol);
        }
        if resume.is_none() && !thread["turns"].as_array().is_some_and(Vec::is_empty) {
            return Err(RpcError::Protocol);
        }
        let (digest, completed_turn_ids) = match observed {
            Some(value) if thread["turns"].as_array().is_some_and(Vec::is_empty) => value,
            Some(_) => return Err(RpcError::Protocol),
            None => {
                let digest = history(&thread["turns"])?;
                (digest, history_ids(&thread["turns"])?)
            }
        };
        self.thread_id = Some(id.to_owned());
        self.last_turn_id = completed_turn_ids.last().cloned();
        let queued = self.request("thread/queue/list", json!({"threadId":id,"limit":1}))?;
        if !queued["data"].as_array().is_some_and(Vec::is_empty) || !queued["nextCursor"].is_null() {
            return Err(RpcError::Protocol);
        }
        self.history_digest = digest;
        self.completed_turn_ids = completed_turn_ids;
        self.model = Some(model.to_owned());
        self.effort = effort.to_owned();
        Ok(Thread { id: id.to_owned(), history_digest: digest })
    }

    pub(crate) fn agent_thread(
        &mut self, model: &str, effort: &str, resume: Option<(&str, &str, [u8; 32])>,
    ) -> Result<Thread> {
        if self.thread_id.is_some() { return Err(RpcError::Protocol); }
        let config = self.request("config/read", json!({"includeLayers":false}))?;
        if config["config"]["features"]["goals"] != false {
            return Err(RpcError::Protocol);
        }
        let Some((id, last_turn, expected_history)) = resume else {
            return self.attach_thread(None, model, effort, None);
        };
        valid_id(&json!(id))?;
        valid_id(&json!(last_turn))?;
        let stored = self.request("thread/read", json!({"threadId":id,"includeTurns":true}))?;
        let stored = &stored["thread"];
        if stored["id"] != id || stored["ephemeral"] != false || stored["modelProvider"] != "openai"
            || !matches!(stored["status"]["type"].as_str(), Some("notLoaded" | "idle"))
            || !self.same_cwd(&stored["cwd"])
        {
            return Err(RpcError::Protocol);
        }
        let readback;
        let turns = if stored["turns"].as_array().is_some_and(|items| !items.is_empty()) {
            &stored["turns"]
        } else {
            readback = self.request("thread/turns/list", json!({
                "threadId":id,"limit":MAX_HISTORY_TURNS,"sortDirection":"asc","itemsView":"full"
            }))?;
            if !readback["nextCursor"].is_null() { return Err(RpcError::Protocol); }
            &readback["data"]
        };
        let stored_history = history(turns)?;
        let ids = history_ids(turns)?;
        if stored_history != expected_history || ids.last().map(String::as_str) != Some(last_turn) {
            return Err(RpcError::Protocol);
        }
        match self.attach_thread(Some(id), model, effort, Some((stored_history, ids))) {
            Ok(thread) => Ok(thread),
            Err(error) => { self.close(); Err(error) }
        }
    }

    fn same_cwd(&self, value: &Value) -> bool {
        value.as_str().is_some_and(|path| {
            let path = Path::new(path);
            path.is_absolute() && crate::shown(path) == crate::shown(&self.cwd)
        })
    }

    fn historical_usage(&self, method: &str, params: &Value) -> bool {
        method == "thread/tokenUsage/updated" && params["tokenUsage"].is_object()
            && self.thread_id.as_deref().zip(self.last_turn_id.as_deref())
                .is_some_and(|(thread, turn)| params["threadId"] == thread && params["turnId"] == turn)
    }

    #[cfg(test)]
    pub(crate) fn disabled_mcp_runtime(&mut self, thread_id: &str) -> Result<usize> {
        let status = self.request("mcpServerStatus/list", json!({
            "threadId":thread_id, "limit":100, "detail":"toolsAndAuthOnly"
        }))?;
        let entries = status["data"].as_array().ok_or(RpcError::Protocol)?;
        let disabled = entries.iter().filter(|entry| {
            entry["runtimeStatus"] == "disabled" && entry["serverCapabilities"].is_null()
                && entry["tools"].as_object().is_some_and(|tools| tools.is_empty())
        }).count();
        println!("MCP runtime: {} entries, {disabled} disabled", entries.len());
        if !status["nextCursor"].is_null() || disabled != entries.len() {
            return Err(RpcError::Protocol);
        }
        Ok(disabled)
    }

    pub(crate) fn shutdown(mut self) {
        self.close();
    }

    fn close(&mut self) {
        if self.input.take().is_none() { return; }
        self.output.take();
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        while Instant::now() < deadline && matches!(self.process.child.try_wait(), Ok(None)) {
            thread::sleep(POLL_INTERVAL);
        }
        self.process.terminate();
        if let Some(worker) = self.writer.take() { let _ = worker.join(); }
        if let Some(worker) = self.reader.take() { let _ = worker.join(); }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    // The fixture is a local subprocess with no network code. Its frames follow the
    // pinned App Server stdio schema rather than DataForge's event types.
    const FIXTURE: &str = r#"
        const assert = require('node:assert/strict');
        const readline = require('node:readline');
        const mode = process.argv[1];
        const threadId = 'fixture-thread';
        const turnId = 'fixture-turn';
        const input = 'Synthetic question';
        const explanation = {id:'context', type:'agentMessage', text:'Checking.', phase:'commentary'};
        const answer = {id:'answer', type:'agentMessage', text:'Synthetic answer.', phase:'final_answer'};
        const user = {id:'user', type:'userMessage', content:[{type:'text', text:input}]};
        const turn = (status, items=[], id=turnId) => ({
            id, status, items, itemsView:items.length ? 'full' : 'notLoaded', error:null
        });
        const send = (obj) => process.stdout.write(JSON.stringify(obj)+'\n');
        const notify = (method, params) => send({method, params});
        const begin = () => notify('turn/started', {threadId, turn:turn('inProgress', [], current)});
        const item = (state, value) => notify('item/'+state, {threadId, turnId:current, item:value});
        const skillWarning = (target, message) => notify('warning', {threadId:target, message:message ??
            ('Under-development features enabled: skip_host_skill_discovery. Under-development features are incomplete and may behave unpredictably. To suppress this warning, set ' +
            '`suppress_unstable_features_warning = true` in synthetic/config.toml.')});
        let phase = 'init';
        let current;
        let restoring = false;
        let receivedTurns = 0;
        readline.createInterface({input:process.stdin}).on('line', line => {
            const {id, method, params, result} = JSON.parse(line);
            if (id === 'native-approval' && method === undefined) {
                assert.deepEqual(result, {decision:'decline'});
                notify('serverRequest/resolved', {threadId,requestId:id});
                item('completed', answer);
                notify('turn/completed', {threadId,turn:turn('completed',[user,answer],current)});
                phase = 'ready';
                return;
            }
            const respond = result => send({id, result});
            switch (method) {
            case 'initialize':
                assert.equal(phase, 'init');
                assert.equal(params.clientInfo.name, 'dataforge');
                assert.equal(params.capabilities.experimentalApi, true);
                assert.deepEqual(params.capabilities.optOutNotificationMethods,
                    ['thread/readState/changed','thread/name/updated','thread/section/changed']);
                respond({userAgent:'fixture', platformFamily:'windows', platformOs:'windows'});
                phase = 'ack';
                break;
            case 'initialized':
                assert.equal(phase, 'ack');
                assert.equal(id, undefined);
                notify('remoteControl/status/changed', {status:'disabled', environmentId:null});
                phase = 'thread';
                break;
            case 'account/read':
                if (mode === 'routing-same-owner')
                    notify('account/updated', {authMode:'chatgpt', reason:'workspaceRoutingReady'});
                if (mode === 'routing-unknown-owner')
                    notify('account/updated', {authMode:'chatgpt', reason:'unknown'});
                if (mode === 'routing-api-key')
                    notify('account/updated', {authMode:'apikey', reason:'workspaceRoutingReady'});
                respond({account:{type:'chatgpt'}});
                break;
            case 'config/read':
                respond({config:{features:{goals:mode === 'native-goals'}}});
                break;
            case 'thread/read':
                assert.equal(params.threadId, threadId);
                respond({thread:{id:threadId,modelProvider:'openai',ephemeral:false,cwd:process.cwd(),
                    status:{type:'notLoaded'},turns:[turn('completed',[user,answer])]}});
                break;
            case 'thread/start':
            case 'thread/resume': {
                assert.equal(phase, 'thread');
                assert.equal(params.approvalPolicy, 'never');
                assert.equal(params.sandbox, 'read-only');
                assert.equal(params.modelProvider, 'openai');
                assert.equal(params.serviceTier, 'default');
                assert.equal(params.cwd, process.cwd());
                const resumed = method === 'thread/resume';
                restoring = resumed;
                if (resumed) {
                    assert.equal(params.threadId, threadId);
                    assert.equal(params.history, undefined);
                    assert.equal(params.path, undefined);
                } else {
                    assert.equal(params.ephemeral, false);
                    assert.deepEqual(params.environments, []);
                }
                current = resumed ? 'fixture-next-turn' : turnId;
                const oldTurns = resumed ? [turn('completed', [user, explanation, answer])] : [];
                if (mode === 'changed-history') oldTurns[0].items[2] = {...answer, text:'Changed answer'};
                if (mode === 'unfinished-history') oldTurns[0] = turn('inProgress');
                const thread = {id:threadId, modelProvider:'openai', ephemeral:false, cwd:params.cwd,
                    status:{type:'idle'}, turns:params.excludeTurns ? [] : oldTurns};
                if (resumed) {
                    skillWarning(mode === 'resume-foreign-warning' ? 'foreign-thread' : threadId);
                    notify('thread/status/changed', {threadId,status:{type:'idle'}});
                } else {
                    notify('thread/started', {thread:{...thread, turns:[]}});
                }
                respond({thread, model:params.model, modelProvider:'openai', serviceTier:'default',
                    cwd:params.cwd, runtimeWorkspaceRoots:[params.cwd], instructionSources:[],
                    reasoningEffort:'low', approvalPolicy:'never',
                    sandbox:{type:'readOnly',networkAccess:mode === 'network'}});
                phase = 'queue';
                break;
            }
            case 'thread/queue/list':
                assert.equal(phase, 'queue');
                assert.equal(params.threadId, threadId);
                if (restoring) {
                    notify('thread/tokenUsage/updated', {
                        threadId, turnId:mode === 'resume-foreign-usage' ? 'foreign-turn' : turnId,
                        tokenUsage:{last:{totalTokens:12}}
                    });
                } else {
                    skillWarning(threadId, mode === 'unknown-warning' ? 'Unknown warning' : undefined);
                }
                respond({data:mode === 'queued' ? [{id:'foreign',input:[]}] : [],nextCursor:null});
                phase = 'ready';
                break;
            case 'turn/start': {
                assert.equal(phase, 'ready');
                assert.equal(params.threadId, threadId);
                assert.equal(params.approvalPolicy, 'never');
                assert.equal(params.effort, 'low');
                assert.equal(params.serviceTierForTurn, 'default');
                assert.deepEqual(params.environments, []);
                assert.deepEqual(params.sandboxPolicy, {type:'readOnly',networkAccess:false});
                assert.deepEqual(params.input, [{type:'text',text:input}]);
                assert.equal(params.toolOutput, undefined);
                if (mode === 'no-send') process.exit(9);
                if (mode === 'rejection') { send({id,error:{code:-32602,message:'fixture rejected'}}); break; }
                phase = 'running';
                if (++receivedTurns > 1) {
                    notify('thread/tokenUsage/updated', {threadId,turnId:current,tokenUsage:{last:{totalTokens:12}}});
                    if (mode !== 'warm-duplicate') current = 'fixture-warm-turn-' + receivedTurns;
                }
                // Events can race ahead of the turn/start response.
                if (mode !== 'terminal-only') begin();
                respond({turn:turn('inProgress', [], current)});
                const scoped = {threadId, turnId:current};
                if (mode === 'terminal-only') {
                    notify('item/agentMessage/delta', {...scoped,itemId:answer.id,delta:'provisional'});
                    notify('turn/completed', {threadId,turn:{...turn('completed',[answer],current),itemsView:'summary'}});
                    break;
                }
                if (mode === 'disconnect') { process.stdout.write('{"method":', () => process.exit(0)); break; }
                if (mode === 'approval') {
                    send({id:'server-approval',method:'item/commandExecution/requestApproval',params:scoped});
                    break;
                }
                if (mode === 'native-events') {
                    assert.ok(['default','plan'].includes(params.collaborationMode.mode));
                    notify('turn/plan/updated',{...scoped,explanation:'Check inputs',plan:[{step:'Inspect',status:'inProgress'}]});
                    notify('item/agentMessage/delta',{...scoped,itemId:answer.id,delta:answer.text});
                    send({id:'native-approval',method:'item/commandExecution/requestApproval',
                        params:{...scoped,itemId:'command'}});
                    break;
                }
                if (mode === 'unknown-notification') {
                    notify('thread/futureCapability/changed', scoped);
                    break;
                }
                if (mode === 'internal-notification') {
                    notify('rawResponse/completed', {...scoped,responseId:'fixture-response'});
                    break;
                }
                if (mode === 'notification-shaped-request') {
                    send({id:'server-request',method:'thread/readState/changed',
                        params:{threadId,readState:{revision:'r1'}}});
                    break;
                }
                if (mode === 'remote-control') {
                    notify('remoteControl/status/changed', {status:'connected', environmentId:'unexpected'});
                    break;
                }
                if (mode === 'tool') {
                    item('completed', {id:'tool',type:'dynamicToolCall'});
                    break;
                }
                if (mode === 'early-terminal') {
                    notify('turn/completed', {threadId,turn:turn('completed')});
                    break;
                }
                if (mode === 'foreign') {
                    notify('item/agentMessage/delta', {...scoped,threadId:'foreign-thread',itemId:'answer',delta:'foreign'});
                    break;
                }
                item('completed', user);
                const answerOnly = ['warm-answer-only', 'warm-hidden-reasoning'].includes(mode);
                if (!answerOnly) {
                    item('started', {...explanation,text:''});
                    notify('item/agentMessage/delta', {...scoped,itemId:'context',delta:'Checking.'});
                    item('completed', explanation);
                }
                if (mode === 'warm-hidden-reasoning') {
                    notify('item/reasoning/textDelta', {...scoped,itemId:'reasoning',delta:'opaque'});
                }
                item('started', {...answer,text:''});
                notify('item/agentMessage/delta', {...scoped,itemId:'answer',delta:'Synthetic '});
                if (mode === 'cancel' || mode === 'cancel-loss') break;
                notify('item/agentMessage/delta', {...scoped,itemId:'answer',delta:'answer.'});
                const block = {moderated:true,display:{version:1,mode:'block',reason:{kind:'protection',protectionType:'fixture'}}};
                const completed = mode === 'changed-delta' ? {...answer,text:'Unexpected'} : answer;
                item('completed', mode === 'moderation-item' ? {...completed,moderation:block} : completed);
                if (mode.startsWith('moderation-') && !['moderation-item','moderation-terminal'].includes(mode)) {
                    const metadata = {presentation:'inline'};
                    if (mode === 'moderation-unknown') metadata.newBehavior = true;
                    if (['moderation-clear','moderation-wrong-target'].includes(mode))
                        metadata.final_answer_moderation = {
                            item_id:mode === 'moderation-clear' ? answer.id : 'elsewhere', moderated:false};
                    if (mode === 'moderation-blocked')
                        metadata.final_answer_moderation = {item_id:answer.id,...block};
                    if (mode === 'moderation-replace')
                        metadata.final_answer_moderation = {
                            item_id:answer.id, moderated:false, display:{version:1,mode:'replace'}};
                    notify('turn/moderationMetadata', {...scoped,
                        turnId:mode === 'moderation-foreign' ? 'foreign-turn' : current, metadata});
                }
                if (mode.startsWith('read-state')) {
                    notify('thread/tokenUsage/updated', {...scoped,tokenUsage:{last:{totalTokens:12}}});
                    notify('account/rateLimits/updated', {rateLimits:{}});
                    notify('thread/readState/changed', {
                        threadId:mode === 'read-state-foreign' ? 'foreign-thread' : threadId,
                        readState:{revision:mode === 'read-state-malformed' ? null : 'fixture-revision',
                            additionalDisplayField:true,
                            firstUnread:{type:'turn',turnId:current}}
                    });
                    notify('thread/status/changed', {threadId,status:{type:'idle'}});
                }
                let terminal = turn('completed', [], mode === 'read-state-invalid-terminal' ? 'foreign-turn' : current);
                if (!['terminal-not-loaded','terminal-foreign-retrieval'].includes(mode)) {
                    const terminalAnswer = mode === 'moderation-terminal' ? {...answer,moderation:block} :
                        mode === 'terminal-foreign-item' ? {...answer,id:'foreign-item'} : answer;
                    const full = answerOnly || ['terminal-full','terminal-full-foreign-item'].includes(mode);
                    terminal = {...terminal, itemsView:full ? 'full' : 'summary',
                        items:answerOnly ? [user, answer] : full ? [user, explanation, mode === 'terminal-full-foreign-item'
                            ? {...answer,id:'foreign-item'} : answer] : [terminalAnswer]};
                    if (mode === 'terminal-unknown-view') terminal.itemsView = 'future-view';
                }
                notify('turn/completed', {threadId,turn:terminal});
                if (mode.startsWith('warm-')) phase = 'ready';
                break;
            }
            case 'thread/turns/list':
                assert.deepEqual(params,{threadId,limit:1,sortDirection:'desc',itemsView:'full'});
                if (mode === 'early-terminal') { process.exit(9); break; }
                respond({data:[turn('completed',[user,explanation,answer],
                    mode === 'terminal-foreign-retrieval' ? 'foreign-turn' : current)],nextCursor:null});
                break;
            case 'turn/interrupt':
                assert.equal(phase, 'running');
                assert.deepEqual(params, {threadId,turnId:current});
                respond({});
                if (mode === 'cancel-loss') process.stdout.write('', () => process.exit(0));
                else setTimeout(() => notify('turn/completed', {threadId,turn:turn('interrupted')}), 30);
                phase = 'finished';
                break;
            default:
                process.exit(8);
            }
        });
    "#;

    const MODEL: &str = "fixture-model";
    const INPUT: &str = "Synthetic question";
    const ANSWER: &str = "Synthetic answer.";

    #[test]
    fn codex_rpc_checks_the_pinned_terminal_item_views() {
        for mode in ["ok", "terminal-not-loaded", "terminal-full", "terminal-only", "changed-delta"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert!(matches!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
                Ok(TurnOutcome::Completed { text, .. }) if text == ANSWER), "{mode}");
        }
        for mode in ["terminal-foreign-item", "terminal-full-foreign-item", "terminal-foreign-retrieval", "terminal-unknown-view"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
                Err(RpcError::OutcomeUnknown), "{mode}");
        }
    }

    #[test]
    fn codex_rpc_replays_inline_moderation_between_answer_and_terminal() {
        for mode in ["moderation-inline", "moderation-clear"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert!(matches!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
                Ok(TurnOutcome::Completed { text, .. }) if text == ANSWER));
        }
    }

    #[test]
    fn codex_rpc_never_completes_a_restricted_or_unverified_answer() {
        for mode in ["moderation-blocked", "moderation-replace", "moderation-unknown",
            "moderation-item", "moderation-terminal", "moderation-foreign", "moderation-wrong-target"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            let mut answer_deltas = 0;
            assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || answer_deltas += 1),
                Err(RpcError::OutcomeUnknown), "{mode}");
            assert!(answer_deltas > 0, "{mode}");
        }
    }

    #[test]
    fn codex_rpc_replays_read_state_between_answer_and_terminal() {
        for mode in ["read-state", "read-state-malformed"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            let result = server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ());
            assert!(matches!(result, Ok(TurnOutcome::Completed { text, .. }) if text == ANSWER));
        }
    }

    #[test]
    fn codex_rpc_rejects_invalid_read_state_and_still_requires_a_matching_terminal() {
        for mode in ["read-state-foreign", "read-state-invalid-terminal"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
                Err(RpcError::OutcomeUnknown), "{mode}");
        }
    }

    #[test]
    fn codex_rpc_accepts_only_same_owner_chatgpt_routing_discovery() {
        let mut ready = fixture("routing-same-owner");
        assert!(ready.request("account/read", json!({"refreshToken":false})).is_ok());
        for mode in ["routing-unknown-owner", "routing-api-key"] {
            let mut server = fixture(mode);
            assert_eq!(server.request("account/read", json!({"refreshToken":false})), Err(RpcError::Protocol));
        }
    }

    fn fixture(mode: &str) -> AppServer {
        let mut command = Command::new("node.exe");
        command.args(["-e", FIXTURE, mode]).current_dir(std::env::temp_dir());
        AppServer::launch(command).unwrap()
    }

    #[test]
    fn agent_native_events_and_restart_keep_owned_history() {
        use std::cell::Cell;
        let mut server = fixture("native-events");
        let first = server.agent_thread(MODEL, "low", None).unwrap();
        let stopped = AtomicBool::new(false);
        let saw_permission = Cell::new(false);
        let mut events = Vec::new();
        let outcome = server.agent_turn(&first.id, INPUT, &stopped, true, |event| events.push(event), |request,_,_| {
            assert!(!request.can_allow_once);
            saw_permission.set(true);
            // The restrictive profile must decline even if the client asks for more.
            PermissionDecision::AllowOnce
        }).unwrap();
        assert!(saw_permission.get());
        assert!(events.iter().any(|event| matches!(event, RenderEvent::Started { .. })));
        assert!(events.iter().any(|event| matches!(event, RenderEvent::TextDelta { .. })));
        assert!(events.iter().any(|event| matches!(event, RenderEvent::PlanSnapshot { .. })));
        let TurnOutcome::Completed { turn_id, history_digest, .. } = outcome else { panic!("{outcome:?}") };
        server.shutdown();
        assert!(fixture("native-goals").agent_thread(MODEL,"low",Some((&first.id,&turn_id,history_digest))).is_err());
        assert!(fixture("native-events").agent_thread(MODEL,"low",Some((&first.id,&turn_id,[0;32]))).is_err());
        let mut resumed = fixture("native-events");
        let thread = resumed.agent_thread(MODEL,"low",Some((&first.id,&turn_id,history_digest))).unwrap();
        assert_eq!(thread.id, first.id);
        let outcome = resumed.agent_turn(&thread.id,INPUT,&stopped,false, |_| {},
            |_,_,_| PermissionDecision::Deny).unwrap();
        assert!(matches!(outcome, TurnOutcome::Completed { turn_id, .. } if turn_id == "fixture-next-turn"));
    }

    #[test]
    fn agent_stop_waits_for_the_native_terminal() {
        let mut server = fixture("cancel");
        let thread = server.agent_thread(MODEL,"low",None).unwrap();
        let cancel = AtomicBool::new(false);
        let result = server.agent_turn(&thread.id,INPUT,&cancel,false, |event| {
            if matches!(event, RenderEvent::TextDelta { .. }) { cancel.store(true,Ordering::Release); }
        }, |_,_,_| PermissionDecision::Deny);
        assert_eq!(result,Ok(TurnOutcome::Cancelled));
        assert!(server.input.is_none());
    }

    #[test]
    fn codex_rpc_initializes_streams_and_checks_resume_history() {
        let mut server = fixture("ok");
        assert_eq!(server.request("account/read", json!({"refreshToken":false})).unwrap()["account"]["type"], "chatgpt");
        let first = server.thread(None, MODEL).unwrap();
        assert_eq!(first.history_digest, base_history_digest());
        let mut deltas = 0;
        let result = server.turn(&first.id, INPUT, &AtomicBool::new(false), || deltas += 1).unwrap();
        let TurnOutcome::Completed { turn_id, text, history_digest } = result else { panic!("{result:?}"); };
        assert_eq!(turn_id, "fixture-turn");
        assert_eq!(text, ANSWER);
        assert!(deltas > 0);
        server.shutdown();

        let mut resumed = fixture("ok");
        let thread = resumed.thread(Some(&first.id), MODEL).unwrap();
        assert_eq!(thread.id, first.id);
        assert_eq!(thread.history_digest, history_digest);
        let next = resumed.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()).unwrap();
        assert_eq!(next, TurnOutcome::Completed {
            turn_id: "fixture-next-turn".into(), text: ANSWER.into(),
            history_digest: append_history(history_digest, "fixture-next-turn", INPUT, &["Checking.".into()], ANSWER),
        });
        let mut edited = fixture("changed-history");
        assert_ne!(edited.thread(Some(&first.id), MODEL).unwrap().history_digest, history_digest);
        let mut unfinished = fixture("unfinished-history");
        assert!(matches!(unfinished.thread(Some(&first.id), MODEL), Err(RpcError::Protocol)));
        for mode in ["resume-foreign-warning", "resume-foreign-usage"] {
            let mut server = fixture(mode);
            assert!(matches!(server.thread(Some(&first.id), MODEL), Err(RpcError::Protocol)), "{mode}");
        }
    }

    #[test]
    fn codex_rpc_interrupt_requires_a_matching_terminal_confirmation() {
        for (mode, expected) in [("cancel", Ok(TurnOutcome::Cancelled)),
            ("cancel-loss", Err(RpcError::OutcomeUnknown))] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            let cancel = AtomicBool::new(false);
            assert_eq!(server.turn(&thread.id, INPUT, &cancel, || cancel.store(true, Ordering::Release)), expected);
            assert!(server.input.is_none(), "a dispatched stop retires the child");
        }
        let mut server = fixture("no-send");
        let thread = server.thread(None, MODEL).unwrap();
        assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(true), || unreachable!()),
            Ok(TurnOutcome::Cancelled));
        assert!(server.request("account/read", json!({})).is_ok());
    }

    #[test]
    fn codex_rpc_keeps_one_child_for_verified_turns_and_retires_on_reused_turn_id() {
        for mode in ["warm-ok", "warm-duplicate"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            let pid = server.process.child.id();
            let cancel = AtomicBool::new(false);
            let mut starts = 0;
            let first = server.turn_with_progress(&thread.id, INPUT, &cancel, || starts += 1).unwrap();
            let TurnOutcome::Completed { history_digest, .. } = first else { panic!("{first:?}"); };
            assert_eq!(server.last_turn_id.as_deref(), Some("fixture-turn"));
            assert_eq!(server.history_digest, history_digest);
            let next = server.turn_with_progress(&thread.id, INPUT, &cancel, || starts += 1);
            assert_eq!(server.process.child.id(), pid);
            if mode == "warm-duplicate" {
                assert_eq!(next, Err(RpcError::OutcomeUnknown));
                assert_eq!(starts, 1);
                assert!(server.input.is_none());
                assert_eq!(server.history_digest, history_digest);
            } else {
                assert_eq!(next, Ok(TurnOutcome::Completed {
                    turn_id: "fixture-warm-turn-2".into(), text: ANSWER.into(),
                    history_digest: append_history(history_digest, "fixture-warm-turn-2",
                        INPUT, &["Checking.".into()], ANSWER),
                }));
                assert_eq!(starts, 2);
                assert_eq!(server.last_turn_id.as_deref(), Some("fixture-warm-turn-2"));
            }
        }
    }

    #[test]
    fn codex_rpc_only_marks_full_answer_only_turns_for_retention() {
        for (mode, retainable) in [("warm-answer-only", true), ("warm-hidden-reasoning", false),
            ("terminal-full", false), ("ok", false)] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert!(!server.can_retain_answer_only());
            let turn = server.turn_with_progress(&thread.id, INPUT, &AtomicBool::new(false), || ()).unwrap();
            assert!(matches!(turn, TurnOutcome::Completed { .. }));
            assert_eq!(server.can_retain_answer_only(), retainable, "{mode}");
        }
    }

    #[test]
    fn codex_rpc_fails_closed_on_unexpected_effects_and_lost_turns() {
        let mut warning = fixture("unknown-warning");
        assert!(matches!(warning.thread(None, MODEL), Err(RpcError::Protocol)));
        for mode in ["approval", "tool", "remote-control", "foreign", "early-terminal",
            "disconnect", "unknown-notification", "internal-notification", "notification-shaped-request"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
                Err(RpcError::OutcomeUnknown), "{mode}");
        }
        let mut server = fixture("rejection");
        let thread = server.thread(None, MODEL).unwrap();
        assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
            Err(RpcError::Rejected));
        for mode in ["network", "queued"] {
            assert!(matches!(fixture(mode).thread(None, MODEL), Err(RpcError::Protocol)), "{mode}");
        }
    }

    #[test]
    fn codex_rpc_bounds_and_rejects_incomplete_frames() {
        let (send, receive) = mpsc::sync_channel(1);
        read_frames(&b"{\"id\":5,\"result\":{}"[..], send);
        assert_eq!(receive.recv().unwrap(), Err(RpcError::Protocol));
        let oversized = vec![b' '; MAX_FRAME_BYTES + 1];
        let (send, receive) = mpsc::sync_channel(1);
        read_frames(oversized.as_slice(), send);
        assert_eq!(receive.recv().unwrap(), Err(RpcError::Protocol));
    }
}

impl Drop for AppServer {
    fn drop(&mut self) { self.close(); }
}

#[derive(Default)]
struct Stream {
    saw_error: bool,
    saw_reasoning: bool,
    commentary: Vec<String>,
    final_item_id: Option<String>,
    moderation_target: Option<String>,
}

impl Stream {
    fn event(
        &mut self, method: &str, params: &Value, thread_id: &str, turn_id: &str, input: &str,
        on_delta: &mut impl FnMut(),
    ) -> Result<()> {
        let active_scope = params["threadId"] == thread_id && params["turnId"] == turn_id;
        match method {
            _ if global_information(method, params) || thread_information(method, params, thread_id) => (),
            "remoteControl/status/changed" if disabled_remote_control(params) => (),
            "thread/status/changed" if params["threadId"] == thread_id
                && (params["status"]["type"] == "idle" || (params["status"]["type"] == "active"
                    && params["status"]["activeFlags"].as_array().is_some_and(Vec::is_empty))) => (),
            "thread/started" if params["thread"]["id"] == thread_id
                && params["thread"]["status"]["type"] == "idle" => (),
            "turn/started" if params["threadId"] == thread_id && params["turn"]["id"] == turn_id
                && params["turn"]["status"] == "inProgress" => (),
            "error" if active_scope && params["willRetry"] == false => self.saw_error = true,
            "thread/tokenUsage/updated" if active_scope => (),
            "item/reasoning/summaryTextDelta" | "item/reasoning/summaryPartAdded"
                | "item/reasoning/textDelta" if active_scope => self.saw_reasoning = true,
            "turn/moderationMetadata" => {
                use notifications::ModerationRejection;
                let target = if params["threadId"] != thread_id {
                    Err(ModerationRejection::ThreadScope)
                } else if params["turnId"] != turn_id {
                    Err(ModerationRejection::TurnScope)
                } else {
                    notifications::moderation_target(params.get("metadata")).and_then(|target| {
                        if target.zip(self.moderation_target.as_deref()).is_some_and(|(item, prior)| item != prior) {
                            Err(ModerationRejection::ConflictingTarget)
                        } else {
                            Ok(target)
                        }
                    })
                };
                match target {
                    Ok(Some(item)) => self.moderation_target = Some(item.to_owned()),
                    Ok(None) => (),
                    Err(reason) => {
                        eprintln!("Codex moderation rejected: {reason:?}; {}", notifications::moderation_shape(params));
                        return Err(RpcError::Protocol);
                    }
                }
            }
            "item/started" | "item/completed" if active_scope => {
                let item = &params["item"];
                let id = valid_id(&item["id"])?;
                match item["type"].as_str() {
                    Some("userMessage") if user_text(item)? == input => (),
                    Some("reasoning") => self.saw_reasoning = true,
                    Some("agentMessage") => {
                        let kind = phase(item)?;
                        if method == "item/completed" {
                            match kind {
                                Phase::Commentary => self.commentary.push(
                                    text_value(&item["text"], MAX_ANSWER_BYTES)?.to_owned()),
                                Phase::Answer => self.final_item_id = Some(id.to_owned()),
                            }
                        }
                    }
                    _ => return Err(RpcError::Protocol),
                }
            }
            "item/agentMessage/delta" if active_scope => {
                valid_id(&params["itemId"])?;
                if !text_value(&params["delta"], MAX_ANSWER_BYTES)?.is_empty() { on_delta(); }
            }
            _ => return Err(RpcError::Protocol),
        }
        Ok(())
    }
}

impl AppServer {
    fn complete_turn(&mut self, thread_id: &str, turn_id: &str, input: &str,
        terminal: &Value, stream: &Stream) -> Result<TurnOutcome> {
        match terminal["status"].as_str() {
            Some("failed") if provider_allowance(&terminal["error"]["codexErrorInfo"]) =>
                return Err(RpcError::ProviderAllowance),
            Some("failed") => return Ok(TurnOutcome::Failed),
            Some("interrupted") if terminal["error"].is_null() => return Ok(TurnOutcome::Cancelled),
            Some("completed") if terminal["error"].is_null() && !stream.saw_error => (),
            _ => return Err(RpcError::Protocol),
        }
        let retrieved;
        let terminal_items = terminal["items"].as_array().ok_or(RpcError::Protocol)?;
        let turn = if terminal["itemsView"] == "notLoaded" && terminal_items.is_empty() {
            // One read of the newest turn. A foreign turn is never a substitute.
            retrieved = self.request("thread/turns/list", json!({
                "threadId":thread_id, "limit":1, "sortDirection":"desc", "itemsView":"full"
            }))?;
            match retrieved["data"].as_array().map(Vec::as_slice) {
                Some([turn]) if turn["id"] == turn_id && turn["status"] == "completed"
                    && turn["error"].is_null() && turn.get("itemsView").is_none_or(|view| view == "full") => turn,
                _ => return Err(RpcError::Protocol),
            }
        } else {
            terminal
        };
        let canonical_commentary;
        let (item, commentary) = match turn.get("itemsView").map_or(Some("full"), Value::as_str) {
            Some("summary") if terminal_items.len() == 1 => (&terminal_items[0], stream.commentary.as_slice()),
            Some("full") => {
                let (submitted, commentary, answer) = turn_text(turn)?;
                if submitted != input { return Err(RpcError::Protocol); }
                canonical_commentary = commentary;
                (answer, canonical_commentary.as_slice())
            }
            _ => return Err(RpcError::Protocol),
        };
        let id = valid_id(&item["id"])?;
        let text = text_value(&item["text"], MAX_ANSWER_BYTES)?;
        if !(item["type"] == "plan" || item["type"] == "agentMessage" && phase(item)? == Phase::Answer) || text.trim().is_empty()
            || [stream.final_item_id.as_deref(), stream.moderation_target.as_deref()]
                .into_iter().flatten().any(|expected| expected != id)
        {
            return Err(RpcError::Protocol);
        }
        self.retained_answer_only = turn.get("itemsView").is_none_or(|view| view == "full")
            && turn["items"].as_array().is_some_and(|items| items.len() == 2)
            && commentary.is_empty() && !stream.saw_reasoning;
        Ok(TurnOutcome::Completed {
            turn_id: turn_id.to_owned(),
            history_digest: append_history(self.history_digest, turn_id, input, commentary, text),
            text: text.to_owned(),
        })
    }

    #[cfg(test)]
    pub(crate) fn turn(
        &mut self, thread_id: &str, text: &str, cancel: &AtomicBool,
        on_answer_delta: impl FnMut(),
    ) -> Result<TurnOutcome> {
        self.run_turn(thread_id, text, cancel, || (), on_answer_delta, None)
    }

    #[cfg(test)]
    pub(crate) fn turn_with_progress(
        &mut self, thread_id: &str, text: &str, cancel: &AtomicBool,
        on_started: impl FnMut(),
    ) -> Result<TurnOutcome> {
        self.run_turn(thread_id, text, cancel, on_started, || (), None)
    }

    pub(crate) fn agent_turn(
        &mut self, thread_id: &str, text: &str, cancel: &AtomicBool, plan_mode: bool,
        mut emit: impl FnMut(RenderEvent), mut respond: impl FnMut(&NativePermission, Instant, &AtomicBool) -> PermissionDecision,
    ) -> Result<TurnOutcome> {
        let agent = AgentEvents { plan_mode, emit: &mut emit, respond: &mut respond };
        self.run_turn(thread_id, text, cancel, || (), || (), Some(agent))
    }

    #[cfg(test)]
    pub(crate) fn can_retain_answer_only(&self) -> bool {
        self.input.is_some() && self.retained_answer_only
    }

    fn run_turn(
        &mut self, thread_id: &str, text: &str, cancel: &AtomicBool,
        on_started: impl FnMut(), on_answer_delta: impl FnMut(), agent: Option<AgentEvents<'_>>,
    ) -> Result<TurnOutcome> {
        if self.thread_id.as_deref() != Some(thread_id) || self.input.is_none()
            || self.completed_turn_ids.len() >= MAX_HISTORY_TURNS
            || text.is_empty() || text.len() > MAX_INPUT_BYTES
        {
            return Err(RpcError::Protocol);
        }
        if cancel.load(Ordering::Acquire) { return Ok(TurnOutcome::Cancelled); }
        self.retained_answer_only = false;
        let result = self.read_turn(thread_id, text, cancel, on_started, on_answer_delta, agent);
        match &result {
            Ok(TurnOutcome::Completed { turn_id, history_digest, .. }) if !cancel.load(Ordering::Acquire) => {
                self.history_digest = *history_digest;
                self.completed_turn_ids.push(turn_id.clone());
                self.last_turn_id = Some(turn_id.clone());
            }
            Ok(TurnOutcome::Completed { .. }) => {
                self.close();
                return Ok(TurnOutcome::Cancelled);
            }
            _ => self.close(),
        }
        result
    }

    fn read_turn(
        &mut self, thread_id: &str, text: &str, cancel: &AtomicBool,
        mut on_started: impl FnMut(), mut on_answer_delta: impl FnMut(), mut agent: Option<AgentEvents<'_>>,
    ) -> Result<TurnOutcome> {
        let model = self.model.as_deref().ok_or(RpcError::Protocol)?;
        let mut deadline = Instant::now() + REQUEST_TIMEOUT;
        let mut params = json!({
            "threadId":thread_id,"input":[{"type":"text","text":text}],
            "environments":[],"cwd":crate::shown(&self.cwd),"model":model,"effort":self.effort,
            "serviceTierForTurn":"default","approvalPolicy":"never",
            "sandboxPolicy":{"type":"readOnly","networkAccess":false},
        });
        if let Some(agent) = agent.as_ref() {
            params["collaborationMode"] = json!({
                "mode":if agent.plan_mode {"plan"} else {"default"},
                "settings":{"model":model,"reasoning_effort":self.effort,"developer_instructions":null}
            });
        }
        // A lost write acknowledgement does not prove that turn/start never reached Codex.
        let start_id = self.begin("turn/start", params, deadline).map_err(|_| RpcError::OutcomeUnknown)?;
        let post_wire = |_| RpcError::OutcomeUnknown;
        let mut early = VecDeque::new();
        let mut early_bytes = 0;
        #[cfg(test)]
        let trace_live = std::env::var_os("DATAFORGE_CHAT_LIVE_TURN").is_some();
        let turn_id = loop {
            if Instant::now() >= deadline { return Err(RpcError::OutcomeUnknown); }
            let until = if cancel.load(Ordering::Acquire) {
                deadline.min(Instant::now() + POLL_INTERVAL)
            } else {
                deadline
            };
            let Some(frame) = self.receive(until).map_err(post_wire)? else { continue; };
            match inbound(&frame) {
                Inbound::Reply => {
                    let response = match rpc_result(frame, start_id) {
                        Err(RpcError::Rejected) if early.iter().all(|event| {
                            matches!(inbound(event), Inbound::Notification(method)
                                if global_information(method, &event["params"]))
                        }) => return Err(RpcError::Rejected),
                        other => other.map_err(post_wire)?,
                    };
                    let turn = &response["turn"];
                    if turn["status"] != "inProgress" || !turn["error"].is_null() {
                        return Err(RpcError::OutcomeUnknown);
                    }
                    let turn_id = valid_id(&turn["id"]).map_err(post_wire)?;
                    if self.completed_turn_ids.iter().any(|previous| previous == turn_id) {
                        return Err(RpcError::OutcomeUnknown);
                    }
                    break turn_id.to_owned();
                }
                Inbound::Notification(_) => (),
                Inbound::ServerRequest if agent.is_some() => (),
                Inbound::ServerRequest | Inbound::Invalid => {
                    report_rejected_frame("turn/start", &frame);
                    return Err(RpcError::OutcomeUnknown);
                }
            }
            early_bytes += frame.to_string().len();
            if early.len() >= MAX_EARLY_EVENTS || early_bytes > MAX_EARLY_BYTES {
                return Err(RpcError::OutcomeUnknown);
            }
            early.push_back(frame);
        };
        deadline = Instant::now() + TURN_TIMEOUT;
        let mut interrupt = None;
        let mut stream = Stream::default();
        let mut announced = false;
        let mut permission_ids = Vec::new();
        let mut streamed = 0usize;
        let mut events = 0;
        while Instant::now() < deadline && events < MAX_TURN_EVENTS {
            if cancel.load(Ordering::Acquire) && interrupt.is_none() {
                deadline = deadline.min(Instant::now() + INTERRUPT_TIMEOUT);
                let id = self.begin("turn/interrupt", json!({
                    "threadId":thread_id,"turnId":turn_id,
                }), deadline).map_err(post_wire)?;
                interrupt = Some((id, false));
            }
            let frame = match early.pop_front() {
                Some(frame) => frame,
                None => match self.receive(deadline.min(Instant::now() + POLL_INTERVAL)).map_err(post_wire)? {
                    Some(frame) => frame,
                    None => continue,
                },
            };
            events += 1;
            let method = match inbound(&frame) {
                Inbound::Notification(method) => method,
                Inbound::ServerRequest if agent.is_some() => {
                    let native = agent.as_mut().ok_or(RpcError::OutcomeUnknown)?;
                    let (request, denied) = denied_permission(&frame, thread_id, &turn_id).map_err(post_wire)?;
                    if permission_ids.len() >= 16 || permission_ids.contains(&request.request_id) {
                        return Err(RpcError::OutcomeUnknown);
                    }
                    permission_ids.push(request.request_id.clone());
                    if !cancel.load(Ordering::Acquire) {
                        let _ = (native.respond)(&request, deadline.min(Instant::now() + Duration::from_secs(30)), cancel);
                    }
                    self.send(json!({"id":request.request_id,"result":denied}), deadline).map_err(post_wire)?;
                    continue;
                }
                Inbound::ServerRequest | Inbound::Invalid => {
                    report_rejected_frame("turn", &frame);
                    return Err(RpcError::OutcomeUnknown);
                }
                Inbound::Reply => {
                    match interrupt.as_mut() {
                        Some((id, acknowledged)) if !*acknowledged => {
                            if frame["id"] != *id {
                                return Err(RpcError::OutcomeUnknown);
                            }
                            match rpc_result(frame, *id) {
                                Ok(result) if result.as_object().is_some_and(serde_json::Map::is_empty) =>
                                    *acknowledged = true,
                                // A race with the terminal event can reject the stop request.
                                Err(RpcError::Rejected) => *acknowledged = true,
                                _ => return Err(RpcError::OutcomeUnknown),
                            }
                        }
                        _ => return Err(RpcError::OutcomeUnknown),
                    }
                    continue;
                }
            };
            if self.historical_usage(method, &frame["params"]) { continue; }
            if let Some(native) = agent.as_mut() {
                let params = &frame["params"];
                let active = params["threadId"] == thread_id && params["turnId"] == turn_id;
                match method {
                    "serverRequest/resolved" if params["threadId"] == thread_id
                        && permission_ids.contains(&params["requestId"]) => continue,
                    "turn/plan/updated" if active => {
                        let event = plan_snapshot(params).map_err(post_wire)?;
                        if !cancel.load(Ordering::Acquire) { (native.emit)(event); }
                        continue;
                    }
                    "item/plan/delta" if active => {
                        valid_id(&params["itemId"]).map_err(post_wire)?;
                        continue;
                    }
                    "item/started" | "item/completed" if active && matches!(
                        params["item"]["type"].as_str(), Some("plan" | "contextCompaction")
                    ) => {
                        valid_id(&params["item"]["id"]).map_err(post_wire)?;
                        continue;
                    }
                    "thread/compacted" if params["threadId"] == thread_id && params["turnId"] == turn_id => continue,
                    "error" if active && params["willRetry"] == false
                        && provider_allowance(&params["error"]["codexErrorInfo"]) => return Err(RpcError::ProviderAllowance),
                    "item/agentMessage/delta" if active => {
                        let text = text_value(&params["delta"], MAX_ANSWER_BYTES).map_err(post_wire)?;
                        let item_id = valid_id(&params["itemId"]).map_err(post_wire)?;
                        streamed = streamed.saturating_add(text.len());
                        if streamed > MAX_ANSWER_BYTES { return Err(RpcError::OutcomeUnknown); }
                        if !cancel.load(Ordering::Acquire) { (native.emit)(RenderEvent::TextDelta {
                            item_id:item_id.to_owned(),text:text.to_owned(),
                        }); }
                    }
                    _ => {}
                }
            }
            if method == "turn/completed" {
                let params = &frame["params"];
                let terminal = &params["turn"];
                let outcome = if params["threadId"] == thread_id && terminal["id"] == turn_id {
                    self.complete_turn(thread_id, &turn_id, text, terminal, &stream)
                } else { Err(RpcError::Protocol) };
                if outcome.is_err() { report_rejected_frame("turn", &frame); }
                return outcome.map_err(|cause| if cause == RpcError::ProviderAllowance { cause } else { RpcError::OutcomeUnknown });
            }
            let outcome = stream.event(method, &frame["params"], thread_id, &turn_id, text,
                &mut || if !cancel.load(Ordering::Acquire) { on_answer_delta(); });
            if outcome.is_err() { report_rejected_frame("turn", &frame); }
            #[cfg(test)]
            if trace_live && outcome.is_ok() && frame["method"] == "thread/tokenUsage/updated" {
                let last = &frame["params"]["tokenUsage"]["last"];
                println!("turn token usage: {}", json!({
                    "inputTokens":last["inputTokens"].as_u64(),
                    "cachedInputTokens":last["cachedInputTokens"].as_u64(),
                    "outputTokens":last["outputTokens"].as_u64(),
                    "reasoningOutputTokens":last["reasoningOutputTokens"].as_u64(),
                    "totalTokens":last["totalTokens"].as_u64(),
                }));
            }
            outcome.map_err(post_wire)?;
            if method == "turn/started" {
                if announced { return Err(RpcError::OutcomeUnknown); }
                announced = true;
                if !cancel.load(Ordering::Acquire) {
                    on_started();
                    if let Some(native) = agent.as_mut() {
                        (native.emit)(RenderEvent::Started { turn_id:turn_id.clone() });
                    }
                }
            }
        }
        Err(RpcError::OutcomeUnknown)
    }
}

fn provider_allowance(info: &Value) -> bool {
    ["usageLimitExceeded", "quotaExceeded", "insufficientQuota"].iter().any(|key|
        info.as_str() == Some(*key) || info.get(*key).is_some())
}

fn plan_snapshot(params: &Value) -> Result<RenderEvent> {
    let rows = params["plan"].as_array().filter(|rows| rows.len() <= 32).ok_or(RpcError::Protocol)?;
    let steps = rows.iter().map(|row| {
        let status = match row["status"].as_str() {
            Some("pending") => PlanStatus::Pending,
            Some("inProgress") => PlanStatus::InProgress,
            Some("completed") => PlanStatus::Completed,
            _ => return Err(RpcError::Protocol),
        };
        Ok(PlanStep { step:text_value(&row["step"], 1024)?.to_owned(), status })
    }).collect::<Result<Vec<_>>>()?;
    let explanation = if params["explanation"].is_null() { None }
        else { Some(text_value(&params["explanation"], 2048)?.to_owned()) };
    Ok(RenderEvent::PlanSnapshot { explanation, steps })
}

fn denied_permission(frame: &Value, thread: &str, turn: &str) -> Result<(NativePermission, Value)> {
    let params = &frame["params"];
    let id = &frame["id"];
    if params["threadId"] != thread || params["turnId"] != turn
        || (id.as_u64().is_none() && valid_id(id).is_err()) {
        return Err(RpcError::Protocol);
    }
    let item_id = valid_id(&params["itemId"])?;
    let result = match frame["method"].as_str() {
        Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval") => json!({"decision":"decline"}),
        Some("item/permissions/requestApproval") => json!({"permissions":{},"scope":"turn"}),
        _ => return Err(RpcError::Protocol),
    };
    Ok((NativePermission { request_id:id.clone(),thread_id:thread.into(),turn_id:turn.into(),
        item_id:item_id.into(),reason:None,command:String::new(),can_allow_once:false }, result))
}
