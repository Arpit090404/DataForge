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

#[path = "conversation_rpc_diagnostics.rs"]
mod diagnostics;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(8);
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_SESSION_BYTES: usize = 8 * 1024 * 1024;
const MAX_ANSWER_BYTES: usize = 16 * 1024;
const MAX_NATIVE_ANSWER_BYTES: usize = 64 * 1024;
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
    ProviderRestriction(ProviderRestriction),
    NativeProviderFailure(NativeProviderFailure),
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum ProviderRestriction {
    UsageOrBilling,
    AccountOrEntitlement,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum NativeProviderFailure { Sandbox, Context, Busy, Other }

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
    workspace_tools: bool,
    native_protocol: bool,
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
        (None, Some(error)) if error["code"].is_i64() && error["message"].is_string() => {
            Err(provider_restriction(&error["data"]["codexErrorInfo"]).unwrap_or(RpcError::Rejected))
        }
        _ => Err(RpcError::Protocol),
    }
}

fn disabled_remote_control(params: &Value) -> bool {
    params["status"] == "disabled" && params["environmentId"].is_null()
}

fn subscription_routing_ready(params: &Value) -> bool {
    params["authMode"] == "chatgpt" && params["reason"] == "workspaceRoutingReady"
}

// Native notifications that can affect the turn, its output, or its authority.
// The rest are observations. They never invoke tools, make decisions, or settle a turn.
fn native_control(method: &str) -> bool {
    matches!(method,
        "account/updated" | "account/gatewayOAuth/changed" | "remoteControl/status/changed"
        | "model/rerouted" | "modelProvider/authRecoveryStarted" | "modelProvider/authRecoveryCompleted"
        | "thread/started" | "thread/status/changed" | "thread/settings/updated"
        | "thread/archived" | "thread/deleted" | "thread/closed" | "thread/reverted"
        | "thread/goal/updated" | "thread/goal/cleared" | "autoApprovalReview/strictReviewRequired"
        | "turn/started" | "turn/completed" | "turn/moderationMetadata" | "turn/plan/updated"
        | "item/started" | "item/completed" | "item/agentMessage/delta" | "item/plan/delta"
        | "serverRequest/resolved" | "error")
}

fn native_scope(params: &Value, thread: Option<&str>, turn: Option<&str>, last: Option<&str>) -> Result<()> {
    if !params.is_object() && !params.is_null() { return Err(RpcError::Protocol); }
    for (field, expected, previous) in [("threadId", thread, None), ("turnId", turn, last)] {
        if !params[field].is_null() {
            let id = valid_id(&params[field])?;
            if expected.is_some_and(|expected| id != expected) && previous != Some(id) {
                return Err(RpcError::Protocol);
            }
        }
    }
    Ok(())
}

fn native_thread_status(status: &Value) -> Result<&str> {
    match status["type"].as_str() {
        Some(kind @ ("idle" | "notLoaded" | "systemError")) => Ok(kind),
        Some("active") if status["activeFlags"].as_array().is_some_and(|flags|
            flags.iter().all(|flag| matches!(flag.as_str(), Some("waitingOnApproval" | "waitingOnUserInput")))) => Ok("active"),
        _ => Err(RpcError::Protocol),
    }
}

fn valid_request_id(id: &Value) -> bool {
    id.as_i64().is_some() || id.as_u64().is_some() || valid_id(id).is_ok()
}

fn startup_feature_warning(params: &Value, workspace_tools: bool) -> bool {
    const SUFFIX_PREFIX: &str = concat!(
        "Under-development features are incomplete and may behave unpredictably. ",
        "To suppress this warning, set `suppress_unstable_features_warning = true` in "
    );
    let Some(message) = params["message"].as_str()
        .and_then(|message| message.strip_prefix("Under-development features enabled: ")) else { return false; };
    let Some((features, detail)) = message.split_once(". ") else { return false; };
    (features == "skip_host_skill_discovery" || workspace_tools && features == "prefer_mxc, skip_host_skill_discovery")
        && detail.strip_prefix(SUFFIX_PREFIX).is_some_and(|path| path.ends_with("config.toml."))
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

fn check_item_moderation(item: &Value) -> Result<()> {
    let moderation = &item["moderation"];
    if !moderation.is_null() && !moderation.as_object().is_some_and(|fields| {
        moderation["moderated"] == false && moderation["display"].is_null()
            && fields.keys().all(|key| matches!(key.as_str(), "moderated" | "display"))
    }) {
        return Err(RpcError::Protocol);
    }
    Ok(())
}

fn phase(item: &Value) -> Result<Phase> {
    check_item_moderation(item)?;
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

fn history(turns: &Value, workspace_tools: bool) -> Result<[u8; 32]> {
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
        let (input, commentary, answer) = turn_text(turn, workspace_tools)?;
        digest = append_turn_history(digest, id, input, &commentary, answer["text"].as_str().ok_or(RpcError::Protocol)?, turn, workspace_tools)?;
    }
    Ok(digest)
}

fn history_ids(turns: &Value) -> Result<Vec<String>> {
    let turns = turns.as_array().filter(|turns| turns.len() <= MAX_HISTORY_TURNS)
        .ok_or(RpcError::Protocol)?;
    turns.iter().map(|turn| valid_id(&turn["id"]).map(str::to_owned)).collect()
}

fn append_native_turn(previous: [u8; 32], id: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"dataforge-native-completed-turn-v1\0");
    hash.update(previous);
    hash.update(id.as_bytes());
    hash.finalize().into()
}

fn native_history(turns: &Value) -> Result<([u8; 32], Vec<String>)> {
    let ids = history_ids(turns)?;
    let mut seen = std::collections::HashSet::new();
    let mut digest = base_history_digest();
    for (turn, id) in turns.as_array().ok_or(RpcError::Protocol)?.iter().zip(&ids) {
        if turn["status"] != "completed" || !turn["error"].is_null() || !seen.insert(id) {
            return Err(RpcError::Protocol);
        }
        digest = append_native_turn(digest, id);
    }
    Ok((digest, ids))
}

fn is_workspace_tool(item: &Value) -> bool {
    matches!(item["type"].as_str(), Some("commandExecution" | "fileChange"))
}

fn append_turn_history(
    previous: [u8; 32], id: &str, input: &str, commentary: &[String], text: &str,
    turn: &Value, workspace_tools: bool,
) -> Result<[u8; 32]> {
    let digest = append_history(previous, id, input, commentary, text);
    if !workspace_tools { return Ok(digest); }
    let items = turn["items"].as_array().ok_or(RpcError::Protocol)?;
    let mut hasher = Sha256::new();
    hasher.update(b"dataforge-workspace-tool-history-v1\0");
    hasher.update(digest);
    for item in items.iter().filter(|item| is_workspace_tool(item)) {
        let bytes = serde_json::to_vec(item).map_err(|_| RpcError::Protocol)?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    Ok(hasher.finalize().into())
}

fn turn_text(turn: &Value, workspace_tools: bool) -> Result<(&str, Vec<String>, &Value)> {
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
            _ if workspace_tools && input.is_some() && is_workspace_tool(item) => {
                valid_id(&item["id"])?;
                if !matches!(item["status"].as_str(), Some("completed" | "failed" | "declined")) {
                    return Err(RpcError::Protocol);
                }
            }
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
    pub(crate) fn launch(command: Command) -> Result<Self> { Self::launch_with_protocol(command, false) }

    pub(crate) fn launch_native(command: Command) -> Result<Self> { Self::launch_with_protocol(command, true) }

    fn launch_with_protocol(mut command: Command, native_protocol: bool) -> Result<Self> {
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
            thread_id: None, last_turn_id: None, workspace_tools: false, native_protocol, model: None, effort: "low".into(),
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
        if self.native_protocol {
            diagnostics::record("wire", "sent", &message, self.thread_id.as_deref(), None);
        }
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
            let frame = match self.receive(deadline) {
                Ok(Some(frame)) => frame,
                outcome => {
                    if self.native_protocol { diagnostics::record_failure("request", "receive_failed_or_timed_out"); }
                    return Err(outcome.err().unwrap_or(RpcError::Unavailable));
                }
            };
            if self.native_protocol {
                let expected = self.thread_id.as_deref().or(resuming_thread.as_deref()).or(self.announced_thread.as_deref());
                diagnostics::record("request", "received", &frame, expected, None);
                let result = match inbound(&frame) {
                    Inbound::Reply => {
                        let reply = rpc_result(frame.clone(), id);
                        if reply.is_err() { diagnostics::record("request", "rejected_reply", &frame, expected, None); }
                        return reply;
                    }
                    Inbound::Notification(notice) => self.native_request_notification(method, resuming_thread.as_deref(), notice, &frame["params"]),
                    Inbound::ServerRequest | Inbound::Invalid => Err(RpcError::Protocol),
                };
                if result.is_err() {
                    let expected = self.thread_id.as_deref().or(resuming_thread.as_deref()).or(self.announced_thread.as_deref());
                    diagnostics::record("request", "rejected_event", &frame, expected, None);
                }
                result?;
                continue;
            }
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
                "warning" if startup_feature_warning(params, self.workspace_tools) => {
                    if expected_thread.is_some_and(|thread| params["threadId"] == thread) {
                        continue;
                    }
                    if self.workspace_tools && method == "thread/start" && expected_thread.is_none() {
                        if !params["threadId"].is_null() {
                            self.announced_thread = Some(valid_id(&params["threadId"])?.to_owned());
                        }
                        continue;
                    }
                    return Err(RpcError::Protocol);
                }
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
                "thread/settings/updated" if self.workspace_tools
                    && expected_thread.is_some_and(|id| params["threadId"] == id)
                    && self.workspace_settings(&params["threadSettings"]) => (),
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

    fn native_request_notification(&mut self, request: &str, resuming: Option<&str>, method: &str, params: &Value) -> Result<()> {
        let expected = self.thread_id.as_deref().or(resuming).or(self.announced_thread.as_deref());
        native_scope(params, expected, None, None)?;
        let attaching = matches!(request, "thread/start" | "thread/resume");
        match method {
            "thread/started" => {
                let id = valid_id(&params["thread"]["id"])?;
                native_thread_status(&params["thread"]["status"])?;
                if expected.map_or(!attaching, |expected| expected != id) { return Err(RpcError::Protocol); }
                if attaching { self.announced_thread = Some(id.to_owned()); }
            }
            "thread/status/changed" | "thread/settings/updated" => {
                let id = valid_id(&params["threadId"])?;
                if expected.map_or(!attaching, |expected| expected != id) { return Err(RpcError::Protocol); }
                if method == "thread/status/changed" {
                    if native_thread_status(&params["status"])? == "systemError" { return Err(RpcError::Unavailable); }
                } else if !self.workspace_settings(&params["threadSettings"]) { return Err(RpcError::Protocol); }
                if attaching { self.announced_thread = Some(id.to_owned()); }
            }
            "account/updated" if subscription_routing_ready(params) || expected.is_none()
                && params.get("authMode").is_some() && (params["authMode"].is_null() || params["authMode"] == "chatgpt") => (),
            "account/updated" | "account/gatewayOAuth/changed" =>
                return Err(RpcError::ProviderRestriction(ProviderRestriction::AccountOrEntitlement)),
            "remoteControl/status/changed" if disabled_remote_control(params) => (),
            "serverRequest/resolved" if expected.is_some_and(|id| params["threadId"] == id)
                && valid_request_id(&params["requestId"]) => (),
            _ if !native_control(method) => (),
            _ => return Err(RpcError::Protocol),
        }
        Ok(())
    }

    pub(crate) fn thread(&mut self, resume: Option<&str>, model: &str) -> Result<Thread> {
        self.attach_thread(resume, model, "low", None, false)
    }

    fn attach_thread(
        &mut self, resume: Option<&str>, model: &str, effort: &str,
        observed: Option<([u8; 32], Vec<String>)>,
        workspace_tools: bool,
    ) -> Result<Thread> {
        if self.thread_id.is_some() || self.input.is_none() { return Err(RpcError::Protocol); }
        let cwd = crate::shown(&self.cwd);
        let mut params = json!({
            "cwd":cwd,"model":model,"modelProvider":"openai","serviceTier":"default",
            "approvalPolicy":"never","sandbox":"read-only",
        });
        if workspace_tools {
            self.workspace_tools = true;
            params["approvalPolicy"] = json!("on-request");
            params["approvalsReviewer"] = json!("user");
            params["sandbox"] = json!("workspace-write");
        }
        let method = if let Some(id) = resume {
            params["threadId"] = json!(id);
            if observed.is_some() { params["excludeTurns"] = json!(true); }
            "thread/resume"
        } else {
            params["ephemeral"] = json!(false);
            if !workspace_tools { params["environments"] = json!([]); }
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
            || thread["status"]["type"] != "idle"
            || result["approvalPolicy"] != if workspace_tools { "on-request" } else { "never" }
            || result["sandbox"]["type"] != if workspace_tools { "workspaceWrite" } else { "readOnly" }
            || result["sandbox"]["networkAccess"] != false
            || workspace_tools && (result["approvalsReviewer"] != "user"
                || !result["sandbox"].get("writableRoots").is_none_or(|roots| roots.as_array()
                    .is_some_and(|roots| roots.iter().all(|root| self.same_cwd(root)))))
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
                let digest = history(&thread["turns"], workspace_tools)?;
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
        self.workspace_tools = workspace_tools;
        self.completed_turn_ids = completed_turn_ids;
        self.model = Some(model.to_owned());
        self.effort = effort.to_owned();
        Ok(Thread { id: id.to_owned(), history_digest: digest })
    }

    pub(crate) fn agent_thread(
        &mut self, model: &str, effort: &str, resume: Option<(&str, &str, [u8; 32])>,
    ) -> Result<Thread> {
        if self.thread_id.is_some() { return Err(RpcError::Protocol); }
        self.native_protocol = true;
        let config = self.request("config/read", json!({"includeLayers":false}))?;
        if config["config"]["features"]["goals"] != false {
            return Err(RpcError::Protocol);
        }
        let Some((id, last_turn, expected_history)) = resume else {
            return self.attach_thread(None, model, effort, None, true);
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
        let (stored_history, ids) = native_history(turns)?;
        if ids.last().map(String::as_str) != Some(last_turn)
            || (stored_history != expected_history && history(turns, true).ok() != Some(expected_history)) {
            return Err(RpcError::Protocol);
        }
        match self.attach_thread(Some(id), model, effort, Some((stored_history, ids)), true) {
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

    fn workspace_settings(&self, settings: &Value) -> bool {
        let sandbox = &settings["sandboxPolicy"];
        settings["approvalPolicy"] == "on-request" && settings["approvalsReviewer"] == "user"
            && self.same_cwd(&settings["cwd"]) && settings["modelProvider"] == "openai"
            && sandbox["type"] == "workspaceWrite" && sandbox["networkAccess"] == false
            && sandbox.get("writableRoots").is_none_or(|roots| roots.as_array()
                .is_some_and(|roots| roots.iter().all(|root| self.same_cwd(root))))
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
            ('Under-development features enabled: ' + (workspace ? 'prefer_mxc, ' : '') +
            'skip_host_skill_discovery. Under-development features are incomplete and may behave unpredictably. To suppress this warning, set ' +
            '`suppress_unstable_features_warning = true` in synthetic/config.toml.')});
        let phase = 'init';
        let workspace = false;
        let current;
        let restoring = false;
        let receivedTurns = 0;
        const command = {id:'command',type:'commandExecution',command:'Get-ChildItem',cwd:process.cwd(),status:'completed'};
        readline.createInterface({input:process.stdin}).on('line', line => {
            const {id, method, params, result} = JSON.parse(line);
            if (id === 'native-approval' && method === undefined) {
                assert.deepEqual(result, {decision:restoring ? 'decline' : 'accept'});
                notify('serverRequest/resolved', {threadId,requestId:id});
                const completed = {...command,status:restoring ? 'declined' : 'completed'};
                item('completed', completed);
                item('completed', answer);
                notify('turn/completed', {threadId,turn:turn('completed',[user,completed,answer],current)});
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
                    status:{type:'notLoaded'},turns:[turn('completed',[user,command,answer])]}});
                break;
            case 'thread/start':
            case 'thread/resume': {
                assert.equal(phase, 'thread');
                workspace = params.approvalPolicy === 'on-request';
                assert.equal(params.approvalPolicy, workspace ? 'on-request' : 'never');
                assert.equal(params.approvalsReviewer, workspace ? 'user' : undefined);
                assert.equal(params.sandbox, workspace ? 'workspace-write' : 'read-only');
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
                    assert.deepEqual(params.environments, workspace ? undefined : []);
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
                    if (workspace) skillWarning(threadId);
                    notify('thread/started', {thread:{...thread, turns:[]}});
                }
                respond({thread, model:params.model, modelProvider:'openai', serviceTier:'default',
                    cwd:params.cwd, runtimeWorkspaceRoots:[params.cwd], instructionSources:[],
                    reasoningEffort:'low', approvalPolicy:params.approvalPolicy, approvalsReviewer:params.approvalsReviewer,
                    sandbox:{type:workspace ? 'workspaceWrite' : 'readOnly',networkAccess:mode === 'network'}});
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
                assert.equal(params.approvalPolicy, workspace ? 'on-request' : 'never');
                assert.equal(params.approvalsReviewer, workspace ? 'user' : undefined);
                assert.equal(params.effort, 'low');
                assert.equal(params.serviceTierForTurn, 'default');
                assert.deepEqual(params.environments, workspace ? undefined : []);
                assert.deepEqual(params.sandboxPolicy, workspace ? {type:'workspaceWrite',writableRoots:[],networkAccess:false,
                    excludeTmpdirEnvVar:true,excludeSlashTmp:true} : {type:'readOnly',networkAccess:false});
                assert.deepEqual(params.input, [{type:'text',text:input}]);
                assert.equal(params.toolOutput, undefined);
                if (mode === 'no-send') process.exit(9);
                if (mode === 'rejection') { send({id,error:{code:-32602,message:'fixture rejected'}}); break; }
                if (mode === 'native-entitlement') {
                    send({id,error:{code:-32600,message:'fixture denied',data:{codexErrorInfo:'modelNotFound'}}});
                    break;
                }
                phase = 'running';
                if (mode === 'native-schema') {
                    for (let i = 0; i < 24; i++) notify('provider/futureTelemetry', {threadId});
                }
                if (++receivedTurns > 1) {
                    notify('thread/tokenUsage/updated', {threadId,turnId:current,tokenUsage:{last:{totalTokens:12}}});
                    if (mode !== 'warm-duplicate') current = 'fixture-warm-turn-' + receivedTurns;
                }
                // Events can race ahead of the turn/start response.
                if (mode !== 'terminal-only') begin();
                respond({turn:turn('inProgress', [], current)});
                const scoped = {threadId, turnId:current};
                if (mode === 'native-schema') {
                    begin();
                    notify('thread/status/changed',{threadId,status:{type:'active',activeFlags:['waitingOnUserInput','waitingOnApproval']}});
                    notify('serverRequest/resolved',{threadId,requestId:-42});
                    for (const method of ['rawResponseItem/completed','rawResponse/completed','item/fileChange/patchUpdated',
                        'thread/environment/connected','model/safetyBuffering/updated','thread/sample/textDelta','provider/futureTelemetry']) {
                        notify(method,scoped);
                    }
                    item('completed', answer);
                    notify('turn/completed',{threadId,turn:turn('completed',[],current)});
                    break;
                }
                if (mode === 'native-unsupported-request') {
                    send({id:86,method:'provider/futureRequest',params:scoped});
                    break;
                }
                if (mode === 'native-foreign-telemetry') {
                    notify('provider/futureTelemetry',{...scoped,threadId:'other-thread'});
                    break;
                }
                if (mode === 'native-recorded-tool') {
                    item('completed', user);
                    item('completed', explanation);
                    notify('rawResponse/completed', {...scoped,responseId:'fixture-tool-response'});
                    notify('rawResponseItem/completed', {...scoped,item:{type:'custom_tool_call',name:'exec'}});
                    item('started', {id:'exec-fixture',type:'commandExecution',status:'inProgress'});
                    item('completed', {id:'exec-fixture',type:'commandExecution',status:'completed'});
                    item('completed', {...answer,id:'first-answer',text:'First part.'});
                    item('completed', {...answer,id:'second-answer',text:'Second part.'});
                    notify('turn/completed', {threadId,turn:turn('completed',[],current)});
                    break;
                }
                if (mode === 'native-tool-only') {
                    item('completed', {id:'exec-fixture',type:'commandExecution',status:'completed'});
                    notify('turn/completed', {threadId,turn:turn('completed',[],current)});
                    break;
                }
                if (mode === 'native-sandbox') {
                    const error = {codexErrorInfo:'sandboxError',message:'synthetic provider detail'};
                    notify('error', {...scoped,willRetry:false,error});
                    notify('turn/completed', {threadId,turn:{...turn('failed',[],current),error}});
                    break;
                }
                if (mode === 'native-billing') {
                    notify('error',{...scoped,willRetry:true,error:{codexErrorInfo:'organizationSpendLimitExceeded'}});
                    break;
                }
                if (mode === 'native-account-revoked') {
                    notify('account/updated',{authMode:null,planType:null});
                    break;
                }
                if (mode === 'native-quota-terminal') {
                    notify('turn/completed',{threadId,turn:{...turn('failed',[],current),
                        error:{codexErrorInfo:{responseStreamConnectionFailed:{httpStatusCode:429}}}}});
                    break;
                }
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
                    notify('thread/settings/updated',{threadId,threadSettings:{cwd:params.cwd,modelProvider:'openai',
                        approvalPolicy:params.approvalPolicy,approvalsReviewer:params.approvalsReviewer,sandboxPolicy:params.sandboxPolicy}});
                    notify('turn/plan/updated',{...scoped,explanation:'Check inputs',plan:[{step:'Inspect',status:'inProgress'}]});
                    notify('item/agentMessage/delta',{...scoped,itemId:answer.id,delta:answer.text});
                    item('started', {...command,status:'inProgress'});
                    notify('thread/status/changed',{threadId,status:{type:'active',activeFlags:['waitingOnApproval']}});
                    send({id:'native-approval',method:'item/commandExecution/requestApproval',
                        params:{...scoped,kind:'command',itemId:'command',command:command.command,cwd:command.cwd,availableDecisions:['accept','decline']}});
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
            assert!(request.can_allow_once);
            assert!(request.command.contains("Get-ChildItem"));
            saw_permission.set(true);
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
    fn agent_consumes_native_tool_response_and_completes_from_items() {
        let mut server = fixture("native-recorded-tool");
        let thread = server.agent_thread(MODEL, "low", None).unwrap();
        let result = server.agent_turn(&thread.id, INPUT, &AtomicBool::new(false), false,
            |_| {}, |_,_,_| PermissionDecision::Deny);
        assert!(matches!(&result, Ok(TurnOutcome::Completed { text, .. })
            if text == "First part.\n\nSecond part."), "{result:?}");
    }

    #[test]
    fn agent_schema_dispatch_ignores_observations_and_preserves_authority() {
        let cancel = AtomicBool::new(false);
        let mut server = fixture("native-schema");
        let thread = server.agent_thread(MODEL, "low", None).unwrap();
        let mut starts = 0;
        let outcome = server.agent_turn(&thread.id, INPUT, &cancel, false, |event| {
            if matches!(event, RenderEvent::Started { .. }) { starts += 1; }
        }, |_,_,_| panic!("observations cannot request permissions"));
        assert_eq!(starts, 1);
        assert!(matches!(outcome, Ok(TurnOutcome::Completed { text, .. }) if text == ANSWER));
        for mode in ["native-unsupported-request", "native-foreign-telemetry", "foreign", "remote-control"] {
            let mut server = fixture(mode);
            let thread = server.agent_thread(MODEL, "low", None).unwrap();
            let outcome = server.agent_turn(&thread.id, INPUT, &cancel, false, |_| {},
                |_,_,_| panic!("a foreign or unsupported frame cannot request permissions"));
            assert_eq!(outcome, Err(RpcError::Protocol), "{mode}");
        }
    }

    #[test]
    fn agent_stdin_approval_cannot_escalate_through_command_preview() {
        let frame = json!({"id":-3,"method":"item/commandExecution/requestApproval","params":{
            "kind":"writeStdin","threadId":"thread","turnId":"turn","itemId":"item",
            "cwd":"C:\\Fixture","command":"synthetic","availableDecisions":["accept","cancel"]
        }});
        let (approval, denial) = native_permission(&frame,"thread","turn",true,&Default::default()).unwrap();
        assert!(!approval.can_allow_once);
        assert_eq!(denial, json!({"decision":"cancel"}));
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
    fn agent_distinguishes_tool_only_completion_from_reported_provider_failure() {
        let cancel = AtomicBool::new(false);
        let mut tools = fixture("native-tool-only");
        let thread = tools.agent_thread(MODEL, "low", None).unwrap();
        let outcome = tools.agent_turn(&thread.id, INPUT, &cancel, false,
            |_| {}, |_,_,_| PermissionDecision::Deny);
        assert!(matches!(outcome, Ok(TurnOutcome::Completed { text, .. }) if text.is_empty()));
        let mut failure = fixture("native-sandbox");
        let thread = failure.agent_thread(MODEL, "low", None).unwrap();
        let outcome = failure.agent_turn(&thread.id, INPUT, &cancel, false,
            |_| {}, |_,_,_| PermissionDecision::Deny);
        assert_eq!(outcome, Err(RpcError::NativeProviderFailure(NativeProviderFailure::Sandbox)));
        assert!(failure.input.is_none());
    }

    #[test]
    fn native_file_approval_is_bound_to_a_preview_and_declines_broader_grants() {
        let item = json!({"id":"change","type":"fileChange","status":"completed","changes":[
            {"path":"sample.csv","kind":{"type":"update"}}
        ]});
        let previews = std::collections::HashMap::from([("change".into(), file_change_summary(&item).unwrap())]);
        let mut frame = json!({"id":22,"method":"item/fileChange/requestApproval","params":{
            "itemId":"change","threadId":"thread","turnId":"turn","grantRoot":null
        }});
        let (request, denial) = native_permission(&frame, "thread", "turn", true, &previews).unwrap();
        assert!(request.can_allow_once);
        assert_eq!(request.command, "Update sample.csv");
        assert_eq!(denial, json!({"decision":"decline"}));
        frame["params"]["grantRoot"] = json!("C:/outside");
        assert!(!native_permission(&frame, "thread", "turn", true, &previews).unwrap().0.can_allow_once);
        assert!(native_permission(&frame, "different", "turn", true, &previews).is_err());
    }

    #[test]
    fn agent_retires_connection_on_provider_restriction() {
        use ProviderRestriction::{AccountOrEntitlement, UsageOrBilling};
        for (mode, restriction) in [
            ("native-entitlement", AccountOrEntitlement),
            ("native-billing", UsageOrBilling),
            ("native-account-revoked", AccountOrEntitlement),
            ("native-quota-terminal", UsageOrBilling),
        ] {
            let mut server = fixture(mode);
            let thread = server.agent_thread(MODEL, "low", None).unwrap();
            let outcome = server.agent_turn(&thread.id, INPUT, &AtomicBool::new(false), false,
                |_| {}, |_,_,_| panic!("a provider restriction cannot request permission"));
            assert_eq!(outcome, Err(RpcError::ProviderRestriction(restriction)), "{mode}");
            assert!(server.input.is_none(), "{mode}");
        }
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

#[derive(PartialEq, Eq, Clone, Copy)]
enum NativeTextKind { Answer, Plan, Commentary }

#[derive(Default)]
struct NativeReply {
    items: Vec<(String, NativeTextKind, String)>,
    failure: Option<RpcError>,
}

impl NativeReply {
    fn record(&mut self, item: &Value) -> Result<()> {
        let kind = match item["type"].as_str() {
            Some("agentMessage") => {
                check_item_moderation(item)?;
                if item["phase"] == "commentary" { NativeTextKind::Commentary } else { NativeTextKind::Answer }
            }
            Some("plan") => NativeTextKind::Plan,
            _ => return Ok(()),
        };
        let id = valid_id(&item["id"])?;
        let text = text_value(&item["text"], MAX_NATIVE_ANSWER_BYTES)?;
        if let Some(existing) = self.items.iter_mut().find(|existing| existing.0 == id) {
            *existing = (id.to_owned(), kind, text.to_owned());
        } else {
            if self.items.len() >= 128 { return Err(RpcError::Protocol); }
            self.items.push((id.to_owned(), kind, text.to_owned()));
        }
        Ok(())
    }

    fn complete(mut self, terminal: &Value, turn_id: &str, checkpoint: [u8; 32],
        moderation_target: Option<&str>,
    ) -> Result<TurnOutcome> {
        match terminal["status"].as_str() {
            Some("failed") if !terminal["error"].is_null() =>
                return Err(native_provider_failure(&terminal["error"])),
            Some("failed") => return Err(self.failure.unwrap_or(RpcError::NativeProviderFailure(NativeProviderFailure::Other))),
            Some("interrupted") => return match provider_restriction(&terminal["error"]["codexErrorInfo"]) {
                Some(restriction) => Err(restriction),
                None => Ok(TurnOutcome::Cancelled),
            },
            Some("completed") if terminal["error"].is_null() && self.failure.is_none() => (),
            _ => return Err(self.failure.unwrap_or(RpcError::Protocol)),
        }
        let items = terminal["items"].as_array().ok_or(RpcError::Protocol)?;
        if terminal["itemsView"] == "full" {
            self.items.clear();
        }
        for item in items { self.record(item)?; }
        let kind = [NativeTextKind::Answer, NativeTextKind::Plan, NativeTextKind::Commentary]
            .into_iter().find(|kind| self.items.iter().any(|item| item.1 == *kind && !item.2.trim().is_empty()));
        let visible = || self.items.iter().filter(|item| Some(item.1) == kind && !item.2.trim().is_empty());
        if moderation_target.is_some_and(|target| !visible().any(|item| item.0 == target)) {
            return Err(RpcError::Protocol);
        }
        let mut text = String::new();
        for (_, _, part) in visible() {
            let separator = if text.is_empty() { "" } else { "\n\n" };
            if text.len() + separator.len() + part.len() > MAX_NATIVE_ANSWER_BYTES { return Err(RpcError::Protocol); }
            text.push_str(separator);
            text.push_str(part);
        }
        Ok(TurnOutcome::Completed {
            turn_id: turn_id.to_owned(), text, history_digest: append_native_turn(checkpoint, turn_id),
        })
    }
}

impl Stream {
    fn moderation_event(&mut self, params: &Value, thread_id: &str, turn_id: &str) -> Result<()> {
        use notifications::ModerationRejection;
        let target = if params["threadId"] != thread_id {
            Err(ModerationRejection::ThreadScope)
        } else if params["turnId"] != turn_id {
            Err(ModerationRejection::TurnScope)
        } else {
            notifications::moderation_target(params.get("metadata")).and_then(|target| {
                if target.zip(self.moderation_target.as_deref()).is_some_and(|(item, prior)| item != prior) {
                    Err(ModerationRejection::ConflictingTarget)
                } else { Ok(target) }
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
        Ok(())
    }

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
                self.moderation_event(params, thread_id, turn_id)?;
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
            Some("failed") => {
                return match provider_restriction(&terminal["error"]["codexErrorInfo"]) {
                    Some(restriction) => Err(restriction),
                    None => Ok(TurnOutcome::Failed),
                };
            }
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
                let (submitted, commentary, answer) = turn_text(turn, false)?;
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
        if self.native_protocol {
            if let Err(error) = &result {
                let reason = match error {
                    RpcError::Protocol => "invalid_frame_or_scope",
                    RpcError::Rejected => "request_rejected",
                    RpcError::Unavailable => "connection_ended",
                    RpcError::OutcomeUnknown => "no_confirmed_outcome",
                    RpcError::ProviderRestriction(_) => "provider_restriction",
                    RpcError::NativeProviderFailure(_) => "provider_failure",
                };
                diagnostics::record_failure("turn", reason);
            }
        }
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
        if self.workspace_tools {
            params.as_object_mut().ok_or(RpcError::Protocol)?.remove("environments");
            params["approvalPolicy"] = json!("on-request");
            params["approvalsReviewer"] = json!("user");
            params["sandboxPolicy"] = json!({"type":"workspaceWrite","writableRoots":[],"networkAccess":false,
                "excludeTmpdirEnvVar":true,"excludeSlashTmp":true});
        }
        // A lost write acknowledgement does not prove that turn/start never reached Codex.
        let start_id = self.begin("turn/start", params, deadline).map_err(|_| RpcError::OutcomeUnknown)?;
        let native_turn = agent.is_some();
        let post_wire = |cause| match cause {
            RpcError::ProviderRestriction(_) | RpcError::NativeProviderFailure(_) => cause,
            RpcError::Protocol | RpcError::Unavailable if native_turn => cause,
            _ => RpcError::OutcomeUnknown,
        };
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
            if native_turn { diagnostics::record("turn_start", "received", &frame, Some(thread_id), None); }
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
                Inbound::Notification(method) if native_turn && !native_control(method) => {
                    if let Err(error) = native_scope(&frame["params"], Some(thread_id), None, None) {
                        diagnostics::record("turn_start", "rejected_scope", &frame, Some(thread_id), None);
                        return Err(error);
                    }
                    continue;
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
        let mut native_reply = NativeReply::default();
        let mut announced = native_turn;
        if let Some(native) = agent.as_mut() {
            (native.emit)(RenderEvent::Started { turn_id:turn_id.clone() });
        }
        let mut permission_ids = Vec::new();
        let mut pending_file_changes = std::collections::HashMap::new();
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
            if native_turn { diagnostics::record("turn", "received", &frame, Some(thread_id), Some(&turn_id)); }
            let method = match inbound(&frame) {
                Inbound::Notification(method) => method,
                Inbound::ServerRequest if agent.is_some() => {
                    let native = agent.as_mut().ok_or(RpcError::OutcomeUnknown)?;
                    let (request, denied) = native_permission(&frame, thread_id, &turn_id, self.workspace_tools,
                        &pending_file_changes).map_err(|error| {
                            diagnostics::record("turn", "rejected_request", &frame, Some(thread_id), Some(&turn_id));
                            post_wire(error)
                        })?;
                    if permission_ids.len() >= MAX_TURN_EVENTS || permission_ids.contains(&request.request_id) {
                        diagnostics::record("turn", "invalid_request_id", &frame, Some(thread_id), Some(&turn_id));
                        return Err(RpcError::Protocol);
                    }
                    permission_ids.push(request.request_id.clone());
                    let decision = if cancel.load(Ordering::Acquire) { PermissionDecision::Deny }
                        else { (native.respond)(&request, deadline.min(Instant::now() + Duration::from_secs(30)), cancel) };
                    let result = if request.can_allow_once && decision == PermissionDecision::AllowOnce
                        && !cancel.load(Ordering::Acquire) { json!({"decision":"accept"}) } else { denied };
                    self.send(json!({"id":request.request_id,"result":result}), deadline).map_err(post_wire)?;
                    continue;
                }
                Inbound::ServerRequest | Inbound::Invalid => {
                    report_rejected_frame("turn", &frame);
                    if native_turn { diagnostics::record("turn", "invalid_envelope", &frame, Some(thread_id), Some(&turn_id)); }
                    return Err(post_wire(RpcError::Protocol));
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
                                Err(cause) => return Err(post_wire(cause)),
                                Ok(_) => return Err(RpcError::OutcomeUnknown),
                            }
                        }
                        _ => return Err(RpcError::OutcomeUnknown),
                    }
                    continue;
                }
            };
            if self.historical_usage(method, &frame["params"]) { continue; }
            let params = &frame["params"];
            if method == "error" && params["threadId"] == thread_id && params["turnId"] == turn_id {
                if let Some(restriction) = provider_restriction(&params["error"]["codexErrorInfo"]) {
                    return Err(restriction);
                }
            }
            if agent.is_some() && method == "account/updated" && params.get("authMode").is_some()
                && params["authMode"] != "chatgpt" {
                return Err(RpcError::ProviderRestriction(ProviderRestriction::AccountOrEntitlement));
            }
            if let Some(native) = agent.as_mut() {
                let rejected = |error| {
                    diagnostics::record("turn", "rejected_event", &frame, Some(thread_id), Some(&turn_id));
                    post_wire(error)
                };
                let informational = !native_control(method);
                native_scope(params, Some(thread_id), Some(&turn_id),
                    if informational { self.last_turn_id.as_deref() } else { None }).map_err(rejected)?;
                if informational { continue; }
                let active = params["threadId"] == thread_id && params["turnId"] == turn_id;
                match method {
                    "serverRequest/resolved" if params["threadId"] == thread_id
                        && valid_request_id(&params["requestId"]) => continue,
                    "account/updated" if subscription_routing_ready(params) => continue,
                    "account/updated" | "account/gatewayOAuth/changed" =>
                        return Err(rejected(RpcError::ProviderRestriction(ProviderRestriction::AccountOrEntitlement))),
                    "remoteControl/status/changed" if disabled_remote_control(params) => continue,
                    "thread/started" if params["thread"]["id"] == thread_id => {
                        native_thread_status(&params["thread"]["status"]).map_err(rejected)?;
                        continue;
                    }
                    "turn/started" if params["threadId"] == thread_id && params["turn"]["id"] == turn_id
                        && params["turn"]["status"] == "inProgress" => continue,
                    "turn/plan/updated" if active => {
                        let event = plan_snapshot(params).map_err(rejected)?;
                        if !cancel.load(Ordering::Acquire) { (native.emit)(event); }
                        continue;
                    }
                    "item/plan/delta" if active => {
                        valid_id(&params["itemId"]).map_err(rejected)?;
                        continue;
                    }
                    "error" if active && params["willRetry"].is_boolean() && params["error"].is_object() => {
                        if params["willRetry"] == false {
                            native_reply.failure = Some(native_provider_failure(&params["error"]));
                        }
                        continue;
                    }
                    "thread/settings/updated" if self.workspace_tools && params["threadId"] == thread_id
                        && self.workspace_settings(&params["threadSettings"]) => continue,
                    "thread/status/changed" if params["threadId"] == thread_id => {
                        if matches!(native_thread_status(&params["status"]).map_err(rejected)?, "notLoaded" | "systemError") {
                            return Err(rejected(RpcError::Unavailable));
                        }
                        continue;
                    }
                    "item/started" | "item/completed" if self.workspace_tools && active
                        && is_workspace_tool(&params["item"]) => {
                        let item = &params["item"];
                        let id = valid_id(&item["id"]).map_err(rejected)?;
                        if item["type"] == "fileChange" {
                            if method == "item/started" && pending_file_changes.len() < 16 {
                                if let Some(summary) = file_change_summary(item) { pending_file_changes.insert(id.to_owned(), summary); }
                            } else { pending_file_changes.remove(id); }
                        }
                        continue;
                    }
                    "item/started" | "item/completed" if active => {
                        let item = &params["item"];
                        valid_id(&item["id"]).map_err(rejected)?;
                        if item["type"].as_str().is_none() { return Err(rejected(RpcError::Protocol)); }
                        if item["type"] == "agentMessage" { check_item_moderation(item).map_err(rejected)?; }
                        if method == "item/completed" { native_reply.record(item).map_err(rejected)?; }
                        continue;
                    }
                    "item/agentMessage/delta" if active => {
                        let text = text_value(&params["delta"], MAX_NATIVE_ANSWER_BYTES).map_err(rejected)?;
                        let item_id = valid_id(&params["itemId"]).map_err(rejected)?;
                        streamed = streamed.saturating_add(text.len());
                        if streamed <= MAX_NATIVE_ANSWER_BYTES && !cancel.load(Ordering::Acquire) { (native.emit)(RenderEvent::TextDelta {
                            item_id:item_id.to_owned(),text:text.to_owned(),
                        }); }
                        continue;
                    }
                    "turn/completed" if params["threadId"] == thread_id && params["turn"]["id"] == turn_id =>
                        return native_reply.complete(&params["turn"], &turn_id, self.history_digest,
                            stream.moderation_target.as_deref()).map_err(rejected),
                    "turn/moderationMetadata" => {
                        stream.moderation_event(params, thread_id, &turn_id).map_err(rejected)?;
                        continue;
                    }
                    _ => return Err(rejected(RpcError::Protocol)),
                }
            }
            if method == "turn/completed" {
                let params = &frame["params"];
                let terminal = &params["turn"];
                let outcome = if params["threadId"] == thread_id && terminal["id"] == turn_id {
                    self.complete_turn(thread_id, &turn_id, text, terminal, &stream)
                } else { Err(RpcError::Protocol) };
                if outcome.is_err() { report_rejected_frame("turn", &frame); }
                return outcome.map_err(post_wire);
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

fn provider_restriction(info: &Value) -> Option<RpcError> {
    use ProviderRestriction::{AccountOrEntitlement, UsageOrBilling};
    let restriction = match info.as_str() {
        Some("usageLimitExceeded" | "rateLimitExceeded" | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded" | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded") => UsageOrBilling,
        Some("unauthorized" | "modelNotFound" | "inferenceHookDenied" | "policyCapacityUnavailable") =>
            AccountOrEntitlement,
        _ => {
            let details = ["httpConnectionFailed", "responseStreamConnectionFailed",
                "responseStreamDisconnected", "responseTooManyFailedAttempts"]
                .into_iter().find_map(|kind| info.get(kind))?;
            match details["httpStatusCode"].as_u64()? {
                401 | 403 => AccountOrEntitlement,
                402 | 429 => UsageOrBilling,
                _ => return None,
            }
        }
    };
    Some(RpcError::ProviderRestriction(restriction))
}

fn native_provider_failure(error: &Value) -> RpcError {
    let info = &error["codexErrorInfo"];
    if let Some(restriction) = provider_restriction(info) { return restriction; }
    RpcError::NativeProviderFailure(match info.as_str() {
        Some("sandboxError") => NativeProviderFailure::Sandbox,
        Some("contextWindowExceeded") => NativeProviderFailure::Context,
        Some("serverOverloaded" | "flexUnavailable") => NativeProviderFailure::Busy,
        _ => NativeProviderFailure::Other,
    })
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

fn file_change_summary(item: &Value) -> Option<String> {
    let changes = item["changes"].as_array().filter(|changes| !changes.is_empty() && changes.len() <= 8)?;
    let paths = changes.iter().map(|change| {
        let path = text_value(&change["path"], 512).ok().filter(|path| !path.trim().is_empty())?;
        let operation = match change["kind"]["type"].as_str()? {
            "add" => "Add",
            "delete" => "Delete",
            "update" => "Update",
            _ => return None,
        };
        if let Some(destination) = change["kind"]["move_path"].as_str()
            .or_else(|| change["kind"]["movePath"].as_str()) {
            text_value(&json!(destination), 512).ok()?;
            return Some(format!("Move {path} to {destination}"));
        }
        Some(format!("{operation} {path}"))
    }).collect::<Option<Vec<_>>>()?;
    Some(paths.join("\n"))
}

fn native_permission(
    frame: &Value, thread: &str, turn: &str, workspace_tools: bool,
    pending_file_changes: &std::collections::HashMap<String, String>,
) -> Result<(NativePermission, Value)> {
    let params = &frame["params"];
    let id = &frame["id"];
    if params["threadId"] != thread || params["turnId"] != turn
        || !valid_request_id(id) {
        return Err(RpcError::Protocol);
    }
    let item_id = valid_id(&params["itemId"])?;
    let (command, result) = match frame["method"].as_str() {
        Some("item/commandExecution/requestApproval") => {
            let decision = &params["availableDecisions"];
            let offered = |choice: &str| decision.is_null() || decision.as_array().is_some_and(|choices|
                choices.iter().any(|value| value == choice));
            let denied = if offered("decline") { "decline" } else if offered("cancel") { "cancel" }
                else { return Err(RpcError::Protocol); };
            let kind = params["kind"].as_str().ok_or(RpcError::Protocol)?;
            if !matches!(kind, "command" | "humanCommand" | "writeStdin") { return Err(RpcError::Protocol); }
            let command = text_value(&params["command"], 4096).ok().filter(|command| !command.trim().is_empty());
            let cwd = text_value(&params["cwd"], 512).ok().filter(|cwd| Path::new(cwd).is_absolute());
            let preview = match (command, cwd) {
                (Some(command), Some(cwd)) if kind == "command" && params["networkApprovalContext"].is_null()
                    && params["additionalPermissions"].is_null()
                    && offered("accept") =>
                    Some(format!("Run in {cwd}\n{command}")),
                _ => None,
            };
            (preview, json!({"decision":denied}))
        }
        Some("item/fileChange/requestApproval") => {
            let preview = if params["grantRoot"].is_null() { pending_file_changes.get(item_id).cloned() }
                else { None };
            (preview, json!({"decision":"decline"}))
        }
        Some("item/permissions/requestApproval") => (None, json!({"permissions":{},"scope":"turn"})),
        _ => return Err(RpcError::Protocol),
    };
    let can_allow_once = workspace_tools && command.is_some();
    let reason = text_value(&params["reason"], 1024).ok().map(str::to_owned);
    Ok((NativePermission { request_id:id.clone(),thread_id:thread.into(),turn_id:turn.into(),
        item_id:item_id.into(),reason,command:command.unwrap_or_default(),can_allow_once }, result))
}
