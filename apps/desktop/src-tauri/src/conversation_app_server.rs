//! Native Codex App Server client.
//! Dispatch, streaming, and lifecycle adapted from T3 Code (MIT, T3 Tools Inc.,
//! 2026), revision 47d3de98526d35ac31406840ef302d3db5d3f1d7.
//! See third-party/T3-LICENSE.txt.

use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::audit::advisory::process::Process;

#[path = "native_activity.rs"]
mod native_activity;
pub(crate) use native_activity::{basename as activity_basename, NativeActivity};

#[path = "conversation_rpc_diagnostics.rs"]
mod diagnostics;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(25);
const FRAME_LIMIT: usize = 4 * 1024 * 1024;
const TEXT_LIMIT: usize = 64 * 1024;
const HISTORY_LIMIT: usize = 100;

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
pub(crate) enum NativeProviderFailure {
    Sandbox,
    Context,
    Busy,
    Other,
}
type Result<T> = std::result::Result<T, RpcError>;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TurnOutcome {
    Completed {
        turn_id: String,
        text: String,
        history_digest: [u8; 32],
    },
    Cancelled,
}
pub(crate) struct Thread {
    pub(crate) id: String,
    pub(crate) history_activity: Vec<(String, NativeActivity)>,
}

pub(crate) struct NativePermission {
    pub(crate) item_id: String,
    pub(crate) summary: String,
    pub(crate) request_id: Value,
    pub(crate) command: String,
    pub(crate) can_allow_once: bool,
}
impl NativePermission {
    pub(crate) fn activity_id(&self, approval: &str) -> String {
        format!("approval:{}:{approval}", self.item_id)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PermissionDecision {
    AllowOnce,
    Deny,
}
pub(crate) struct PendingPermission {
    pub(crate) id: String,
    pub(crate) receiver: Receiver<PermissionDecision>,
}

pub(crate) struct DynamicToolCall {
    pub(crate) call_id: String,
    pub(crate) name: String,
    pub(crate) arguments: Value,
}

type ToolResult = std::result::Result<Value, String>;

pub(crate) struct PendingTool {
    receiver: Receiver<ToolResult>,
    cancel: Arc<AtomicBool>,
}

impl PendingTool {
    pub(crate) fn spawn(run: impl FnOnce(&AtomicBool) -> ToolResult + Send + 'static) -> Option<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        thread::Builder::new().name("dataforge-native-tool".into())
            .spawn(move || { let _ = sender.send(run(&worker_cancel)); }).ok()?;
        Some(Self { receiver, cancel })
    }
}

impl Drop for PendingTool {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn tool_response(result: &ToolResult, structured: bool) -> Value {
    match result {
        Ok(value) if structured => json!({"success":true,"structuredContent":value}),
        Ok(value) => json!({"success":true,"contentItems":[{"type":"inputText","text":value.to_string()}]}),
        Err(message) if structured => json!({"success":false,"errorMessage":message}),
        Err(message) => json!({"success":false,"contentItems":[{"type":"inputText","text":message}]}),
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct PlanStep {
    pub(crate) step: String,
    pub(crate) status: PlanStatus,
}
pub(crate) enum RenderEvent {
    Operation(NativeActivity),
    ToolFinished { call_id: String, result: ToolResult },
    Started {
        turn_id: String,
    },
    TextDelta {
        item_id: String,
        text: String,
    },
    TextSnapshot {
        item_id: String,
        text: String,
    },
    PlanSnapshot {
        explanation: Option<String>,
        steps: Vec<PlanStep>,
    },
    PermissionClosed {
        id: String,
    },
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
    thread: Option<AttachedThread>,
}

struct AttachedThread {
    id: String,
    model: String,
    effort: String,
    completed: Vec<String>,
    digest: [u8; 32],
}

enum Envelope<'a> {
    Notification(&'a str),
    Request(&'a str),
    Reply,
}

fn envelope(frame: &Value) -> Result<Envelope<'_>> {
    let fields = frame.as_object().ok_or(RpcError::Protocol)?;
    if fields
        .get("jsonrpc")
        .is_some_and(|version| version != "2.0")
    {
        return Err(RpcError::Protocol);
    }
    let id = fields.get("id");
    let result = fields.contains_key("result");
    let error = fields.contains_key("error");
    match fields.get("method") {
        Some(method) if !result && !error => {
            let method = method
                .as_str()
                .filter(|method| !method.is_empty())
                .ok_or(RpcError::Protocol)?;
            match id {
                Some(id) if valid_request_id(id) => Ok(Envelope::Request(method)),
                None => Ok(Envelope::Notification(method)),
                _ => Err(RpcError::Protocol),
            }
        }
        None if id.is_some_and(valid_request_id) && result != error => Ok(Envelope::Reply),
        _ => Err(RpcError::Protocol),
    }
}

fn read_frames(output: impl Read, enqueue: SyncSender<Result<Value>>) {
    let mut input = BufReader::new(output);
    loop {
        let mut line = Vec::new();
        let frame = match (&mut input)
            .take(FRAME_LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => return,
            Ok(size) if size <= FRAME_LIMIT && line.last() == Some(&b'\n') => {
                serde_json::from_slice::<Value>(&line).map_err(|_| RpcError::Protocol)
            }
            Ok(_) => Err(RpcError::Protocol),
            Err(_) => Err(RpcError::Unavailable),
        };
        let failed = frame.is_err();
        if enqueue.send(frame).is_err() || failed {
            return;
        }
    }
}

fn opaque_id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        .ok_or(RpcError::Protocol)
}
fn valid_request_id(id: &Value) -> bool {
    id.as_i64().is_some() || id.as_u64().is_some() || opaque_id(id).is_ok()
}
fn bounded_text(value: &Value, limit: usize) -> Option<&str> {
    value.as_str().filter(|s| {
        s.len() <= limit
            && s.chars()
                .all(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
    })
}
fn base_digest() -> [u8; 32] {
    Sha256::digest(b"DataForge Codex opaque thread text history v1").into()
}
fn checkpoint(previous: [u8; 32], id: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"dataforge-native-completed-turn-v1\0");
    hash.update(previous);
    hash.update(id.as_bytes());
    hash.finalize().into()
}

fn response(frame: Value, id: u64) -> Result<Value> {
    if frame["id"] != id {
        return Err(RpcError::Protocol);
    }
    if let Some(error) = frame.get("error") {
        if !error["code"].is_i64() || !error["message"].is_string() {
            return Err(RpcError::Protocol);
        }
        return Err(restriction(&error["data"]["codexErrorInfo"]).unwrap_or(RpcError::Rejected));
    }
    if !frame["result"].is_object() {
        return Err(RpcError::Protocol);
    }
    Ok(frame["result"].clone())
}

impl AppServer {
    pub(crate) fn launch_native(mut command: Command) -> Result<Self> {
        let cwd = fs::canonicalize(command.get_current_dir().ok_or(RpcError::Protocol)?)
            .map_err(|_| RpcError::Unavailable)?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut process = Process::spawn(&mut command).map_err(|_| RpcError::Unavailable)?;
        let stdout = process.child.stdout.take().ok_or(RpcError::Unavailable)?;
        let mut stdin = process.child.stdin.take().ok_or(RpcError::Unavailable)?;
        let (frames, output) = mpsc::sync_channel(16);
        let (input, writes) = mpsc::sync_channel::<WriteFrame>(1);
        let reader = thread::Builder::new()
            .spawn(move || read_frames(stdout, frames))
            .map_err(|_| RpcError::Unavailable)?;
        let writer = thread::Builder::new()
            .spawn(move || {
                while let Ok(frame) = writes.recv() {
                    let written = stdin
                        .write_all(&frame.bytes)
                        .and_then(|_| stdin.flush())
                        .is_ok();
                    let _ = frame.ack.send(written);
                    if !written {
                        break;
                    }
                }
            })
            .map_err(|_| RpcError::Unavailable)?;
        let mut server = Self {
            process,
            input: Some(input),
            output: Some(output),
            reader: Some(reader),
            writer: Some(writer),
            cwd,
            request_id: 0,
            thread: None,
        };
        server.request("initialize", json!({
            "clientInfo":{"name":"dataforge","title":"DataForge","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true,"optOutNotificationMethods":[
                "thread/readState/changed","thread/name/updated","thread/section/changed",
                "rawResponseItem/completed","rawResponse/completed"
            ]}
        }))?;
        server.send(
            json!({"method":"initialized"}),
            Instant::now() + REQUEST_TIMEOUT,
        )?;
        Ok(server)
    }

    pub(crate) fn shutdown(mut self) {
        self.close();
    }

    fn close(&mut self) {
        if self.input.take().is_none() {
            return;
        }
        self.output.take();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline && matches!(self.process.child.try_wait(), Ok(None)) {
            thread::sleep(POLL);
        }
        self.process.terminate();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    fn send(&self, message: Value, deadline: Instant) -> Result<()> {
        diagnostics::record(
            "wire",
            "sent",
            &message,
            self.thread.as_ref().map(|thread| thread.id.as_str()),
            None,
        );
        let mut bytes = serde_json::to_vec(&message).map_err(|_| RpcError::Protocol)?;
        bytes.push(b'\n');
        if bytes.len() > FRAME_LIMIT {
            return Err(RpcError::Protocol);
        }
        let (ack, received) = mpsc::sync_channel(1);
        self.input
            .as_ref()
            .ok_or(RpcError::Unavailable)?
            .try_send(WriteFrame { bytes, ack })
            .map_err(|_| RpcError::Unavailable)?;
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(true) => Ok(()),
            _ => Err(RpcError::Unavailable),
        }
    }

    fn next(&self, deadline: Instant) -> Result<Option<Value>> {
        match self
            .output
            .as_ref()
            .ok_or(RpcError::Unavailable)?
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(result) => result.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(RpcError::Unavailable),
        }
    }

    fn begin(&mut self, method: &str, params: Value, deadline: Instant) -> Result<u64> {
        self.request_id += 1;
        self.send(
            json!({"id":self.request_id,"method":method,"params":params}),
            deadline,
        )?;
        Ok(self.request_id)
    }

    fn reject_request(&self, id: &Value, deadline: Instant) -> Result<()> {
        self.send(json!({"id":id,"error":{"code":-32601,"message":"DataForge does not support this request."}}), deadline)
    }

    pub(crate) fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let bound = self
            .thread
            .as_ref()
            .map(|thread| thread.id.clone())
            .or_else(|| {
                (method == "thread/resume")
                    .then(|| params["threadId"].as_str().map(str::to_owned))
                    .flatten()
            });
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let id = self.begin(method, params, deadline)?;
        let mut announced = None;
        loop {
            let frame = self.next(deadline)?.ok_or(RpcError::Unavailable)?;
            diagnostics::record("request", "received", &frame, bound.as_deref(), None);
            let outcome = match envelope(&frame)? {
                Envelope::Reply => {
                    let reply = response(frame, id)?;
                    if announced
                        .as_deref()
                        .is_some_and(|thread| reply["thread"]["id"] != thread)
                    {
                        return Err(RpcError::Protocol);
                    }
                    return Ok(reply);
                }
                Envelope::Request(_) => self.reject_request(&frame["id"], deadline),
                Envelope::Notification(event) => {
                    let params = &frame["params"];
                    if event == "thread/started"
                        && matches!(method, "thread/start" | "thread/resume")
                    {
                        let thread = opaque_id(&params["thread"]["id"])?;
                        if bound
                            .as_deref()
                            .or(announced.as_deref())
                            .is_some_and(|bound| bound != thread)
                        {
                            return Err(RpcError::Protocol);
                        }
                        announced = Some(thread.to_owned());
                    }
                    self.session_notice(event, params, bound.as_deref().or(announced.as_deref()))
                }
            };
            if outcome.is_err() {
                diagnostics::record("request", "rejected_event", &frame, bound.as_deref(), None);
            }
            outcome?;
        }
    }

    fn session_notice(&self, method: &str, params: &Value, thread: Option<&str>) -> Result<()> {
        match method {
            "account/updated"
                if params["authMode"] == "chatgpt"
                    && params["reason"] == "workspaceRoutingReady" =>
            {
                ()
            }
            "account/updated"
                if thread.is_none()
                    && params.get("authMode").is_some()
                    && (params["authMode"].is_null() || params["authMode"] == "chatgpt") =>
            {
                ()
            }
            "account/updated"
            | "account/gatewayOAuth/changed"
            | "modelProvider/authRecoveryStarted" => {
                return Err(RpcError::ProviderRestriction(
                    ProviderRestriction::AccountOrEntitlement,
                ))
            }
            "remoteControl/status/changed"
                if params["status"] == "disabled" && params["environmentId"].is_null() =>
            {
                ()
            }
            "remoteControl/status/changed" | "model/rerouted" => return Err(RpcError::Protocol),
            "thread/settings/updated" if thread.is_some() => {
                if params["threadId"] != thread.unwrap_or_default()
                    || !self.workspace_settings(&params["threadSettings"])
                {
                    return Err(RpcError::Protocol);
                }
            }
            "thread/closed" | "thread/deleted" | "thread/archived" | "thread/reverted"
                if thread.is_some_and(|id| params["threadId"] == id) =>
            {
                return Err(RpcError::Unavailable)
            }
            "thread/status/changed"
                if thread.is_some_and(|id| params["threadId"] == id)
                    && params["status"]["type"] == "systemError" =>
            {
                return Err(RpcError::Unavailable)
            }
            _ => (),
        }
        Ok(())
    }

    fn same_cwd(&self, value: &Value) -> bool {
        value.as_str().is_some_and(|path| {
            Path::new(path).is_absolute()
                && crate::shown(Path::new(path)) == crate::shown(&self.cwd)
        })
    }

    fn workspace_sandbox(&self, sandbox: &Value) -> bool {
        sandbox["type"] == "workspaceWrite"
            && sandbox["networkAccess"] == false
            && sandbox.get("writableRoots").is_none_or(|roots| {
                roots
                    .as_array()
                    .is_some_and(|roots| roots.iter().all(|root| self.same_cwd(root)))
            })
    }

    fn workspace_settings(&self, settings: &Value) -> bool {
        settings["approvalPolicy"] == "on-request"
            && settings["approvalsReviewer"] == "user"
            && self.same_cwd(&settings["cwd"])
            && settings["modelProvider"] == "openai"
            && self.workspace_sandbox(&settings["sandboxPolicy"])
    }

    pub(crate) fn agent_thread(
        &mut self,
        model: &str,
        effort: &str,
        resume: Option<(&str, &str, [u8; 32])>,
    ) -> Result<Thread> {
        if self.thread.is_some() {
            return Err(RpcError::Protocol);
        }
        let config = self.request("config/read", json!({"includeLayers":false}))?;
        if config["config"]["features"]["goals"] != false {
            return Err(RpcError::Protocol);
        }
        let mut params = json!({
            "cwd":crate::shown(&self.cwd),"model":model,"modelProvider":"openai","serviceTier":"default",
            "approvalPolicy":"on-request","approvalsReviewer":"user","sandbox":"workspace-write",
            "config":{"model_reasoning_effort":effort},
            "developerInstructions":crate::conversation::native_tools::INSTRUCTIONS
        });
        let mut history_activity = Vec::new();
        let (method, completed, digest) = if let Some((id, last, expected)) = resume {
            let stored =
                self.request("thread/read", json!({"threadId":id,"includeTurns":false}))?;
            let stored = &stored["thread"];
            if stored["id"] != id
                || stored["ephemeral"] != false
                || stored["modelProvider"] != "openai"
                || !matches!(
                    stored["status"]["type"].as_str(),
                    Some("notLoaded" | "idle")
                )
                || !self.same_cwd(&stored["cwd"])
            {
                return Err(RpcError::Protocol);
            }
            let list = self.request("thread/turns/list",
                json!({"threadId":id,"limit":HISTORY_LIMIT,"sortDirection":"asc","itemsView":"summary"}))?;
            let turns = list["data"]
                .as_array()
                .filter(|turns| turns.len() <= HISTORY_LIMIT)
                .ok_or(RpcError::Protocol)?;
            if !list["nextCursor"].is_null() {
                return Err(RpcError::Protocol);
            }
            let mut digest = base_digest();
            let mut completed = Vec::new();
            for turn in turns {
                let turn_id = opaque_id(&turn["id"])?.to_owned();
                if turn["status"] != "completed"
                    || !turn["error"].is_null()
                    || completed.contains(&turn_id)
                {
                    return Err(RpcError::Protocol);
                }
                digest = checkpoint(digest, &turn_id);
                completed.push(turn_id);
            }
            if digest != expected || completed.last().map(String::as_str) != Some(last) {
                return Err(RpcError::Protocol);
            }
            // Some summary views omit items entirely. Never request full transcripts for display.
            history_activity = native_activity::history(turns);
            params["threadId"] = json!(id);
            params["excludeTurns"] = json!(true);
            ("thread/resume", completed, digest)
        } else {
            params["ephemeral"] = json!(false);
            params["dynamicTools"] = crate::conversation::native_tools::specs();
            params["allowProviderModelFallback"] = json!(false);
            ("thread/start", Vec::new(), base_digest())
        };
        let result = self.request(method, params)?;
        let thread = &result["thread"];
        let id = opaque_id(&thread["id"])?.to_owned();
        if resume.is_some_and(|(expected, _, _)| id != expected)
            || thread["ephemeral"] != false
            || thread["status"]["type"] != "idle"
            || thread["modelProvider"] != "openai"
            || result["modelProvider"] != "openai"
            || result["model"] != model
            || result["reasoningEffort"] != effort
            || result["serviceTier"] != "default"
            || result["approvalPolicy"] != "on-request"
            || result["approvalsReviewer"] != "user"
            || !self.workspace_sandbox(&result["sandbox"])
            || !self.same_cwd(&result["cwd"])
            || !self.same_cwd(&thread["cwd"])
            || !result["instructionSources"]
                .as_array()
                .is_some_and(Vec::is_empty)
            || !result["runtimeWorkspaceRoots"]
                .as_array()
                .is_some_and(|roots| roots.iter().all(|root| self.same_cwd(root)))
            || !thread["turns"].as_array().is_some_and(Vec::is_empty)
        {
            return Err(RpcError::Protocol);
        }
        self.thread = Some(AttachedThread {
            id: id.clone(),
            model: model.to_owned(),
            effort: effort.to_owned(),
            completed,
            digest,
        });
        let queue = self.request("thread/queue/list", json!({"threadId":id,"limit":1}))?;
        if !queue["data"].as_array().is_some_and(Vec::is_empty) || !queue["nextCursor"].is_null() {
            return Err(RpcError::Protocol);
        }
        Ok(Thread { id, history_activity })
    }
}

impl Drop for AppServer {
    fn drop(&mut self) {
        self.close();
    }
}

struct Approval {
    request: NativePermission,
    denial: Value,
    pending: PendingPermission,
    deadline: Instant,
}

impl Approval {
    fn activity(&self, status: &str) -> RenderEvent {
        RenderEvent::Operation(NativeActivity {
            item_id: self.request.activity_id(&self.pending.id),
            kind: "permission".into(),
            title: self.request.summary.clone(),
            status: status.into(),
            detail: None,
            duration_ms: None,
        })
    }
}

#[derive(Default)]
struct TurnItems {
    text: Vec<(String, String, bool)>,
    shown: HashSet<String>,
    withheld: HashSet<String>,
    withheld_all: bool,
    buffering: bool,
    file_previews: std::collections::HashMap<String, String>,
    streamed: usize,
}

impl TurnItems {
    fn withheld(&self, id: &str) -> bool {
        self.withheld_all || self.withheld.contains(id)
    }

    fn withhold(&mut self, id: Option<&str>, emit: &mut impl FnMut(RenderEvent)) {
        if let Some(id) = id {
            self.withheld.insert(id.to_owned());
            self.text.retain(|(item, _, _)| item != id);
            if self.shown.remove(id) {
                emit(RenderEvent::TextSnapshot {
                    item_id: id.to_owned(),
                    text: String::new(),
                });
            }
        } else {
            self.withheld_all = true;
            self.text.clear();
            for item_id in self.shown.drain() {
                emit(RenderEvent::TextSnapshot {
                    item_id,
                    text: String::new(),
                });
            }
        }
    }

    fn item(
        &mut self,
        item: &Value,
        completed: bool,
        emit: &mut impl FnMut(RenderEvent),
    ) -> Result<()> {
        let id = opaque_id(&item["id"])?;
        if let Some(activity) = native_activity::operation(item, completed) {
            emit(RenderEvent::Operation(activity));
        }
        if item["type"] == "agentMessage" && withheld_by(&item["moderation"]) {
            self.withhold(Some(id), emit);
        }
        match item["type"].as_str() {
            Some("agentMessage" | "plan") if completed => {
                if !self.withheld(id) {
                    let text = bounded_text(&item["text"], TEXT_LIMIT).ok_or(RpcError::Protocol)?;
                    let presented = (
                        id.to_owned(),
                        text.to_owned(),
                        item["phase"] != "commentary",
                    );
                    if let Some(previous) = self.text.iter_mut().find(|item| item.0 == id) {
                        *previous = presented;
                    } else {
                        if self.text.len() >= 128 {
                            return Err(RpcError::Protocol);
                        }
                        self.text.push(presented);
                    }
                    self.shown.insert(id.to_owned());
                    emit(RenderEvent::TextSnapshot {
                        item_id: id.to_owned(),
                        text: text.to_owned(),
                    });
                }
            }
            Some("fileChange") if !completed && self.file_previews.len() < 32 => {
                if let Some(preview) = file_preview(item) {
                    self.file_previews.insert(id.to_owned(), preview);
                }
            }
            Some("fileChange") => {
                self.file_previews.remove(id);
            }
            Some(_) => (),
            None => return Err(RpcError::Protocol),
        }
        Ok(())
    }

    fn finish(
        mut self,
        terminal: &Value,
        prior: [u8; 32],
        emit: &mut impl FnMut(RenderEvent),
    ) -> Result<TurnOutcome> {
        if let Some(error) = restriction(&terminal["error"]["codexErrorInfo"]) {
            return Err(error);
        }
        match terminal["status"].as_str() {
            Some("interrupted") => return Ok(TurnOutcome::Cancelled),
            Some("failed") => return Err(provider_failure(&terminal["error"])),
            Some("completed") if terminal["error"].is_null() => (),
            _ => return Err(RpcError::Protocol),
        }
        let canonical = terminal["items"].as_array().ok_or(RpcError::Protocol)?;
        if terminal["itemsView"] == "full" {
            self.text.clear();
        }
        for item in canonical {
            if matches!(item["type"].as_str(), Some("agentMessage" | "plan")) {
                self.item(item, true, emit)?;
            } else if let Some(activity) = native_activity::operation(item, true) {
                emit(RenderEvent::Operation(activity));
            }
        }
        let has_answer = self
            .text
            .iter()
            .any(|(_, text, answer)| *answer && !text.trim().is_empty());
        let mut answer = String::new();
        for (_, text, final_text) in self.text {
            if (has_answer && !final_text) || text.trim().is_empty() {
                continue;
            }
            let separator = if answer.is_empty() { "" } else { "\n\n" };
            if answer.len() + separator.len() + text.len() > TEXT_LIMIT {
                return Err(RpcError::Protocol);
            }
            answer.push_str(separator);
            answer.push_str(&text);
        }
        if answer.is_empty() && (self.withheld_all || !self.withheld.is_empty()) {
            answer.push_str("Codex withheld this response.");
        }
        let turn = opaque_id(&terminal["id"])?;
        Ok(TurnOutcome::Completed {
            turn_id: turn.to_owned(),
            text: answer,
            history_digest: checkpoint(prior, turn),
        })
    }
}

// The envelope's metadata is deliberately opaque. Only the documented targeted
// decision and canonical item's display mode have a bearing on publication.
fn withheld_by(moderation: &Value) -> bool {
    if moderation.is_null() {
        return false;
    }
    match moderation["display"]["mode"].as_str() {
        Some("show") if moderation["display"]["version"] == 1 => false,
        Some(_) => true,
        None => !moderation["display"].is_null() || moderation["moderated"] != false,
    }
}

fn file_preview(item: &Value) -> Option<String> {
    let changes = item["changes"]
        .as_array()
        .filter(|changes| !changes.is_empty() && changes.len() <= 8)?;
    let mut lines = Vec::new();
    for change in changes {
        let path = bounded_text(&change["path"], 512)?;
        let operation = match change["kind"]["type"].as_str()? {
            "add" => "Add",
            "delete" => "Delete",
            "update" => "Update",
            _ => return None,
        };
        let destination = change["kind"]
            .get("move_path")
            .or_else(|| change["kind"].get("movePath"));
        if let Some(destination) = destination.filter(|value| !value.is_null()) {
            lines.push(format!(
                "Move {path} to {}",
                bounded_text(destination, 512)?
            ));
        } else {
            lines.push(format!("{operation} {path}"));
        }
    }
    Some(lines.join("\n"))
}

fn request_approval(
    frame: &Value,
    previews: &std::collections::HashMap<String, String>,
) -> Result<(NativePermission, Value)> {
    let p = &frame["params"];
    let item = opaque_id(&p["itemId"])?;
    let (preview, denial) = match frame["method"].as_str() {
        Some("item/commandExecution/requestApproval") => {
            let kind = p["kind"].as_str().ok_or(RpcError::Protocol)?;
            if !matches!(kind, "command" | "writeStdin" | "humanCommand") {
                return Err(RpcError::Protocol);
            }
            let offered = |choice: &str| {
                p["availableDecisions"].is_null()
                    || p["availableDecisions"]
                        .as_array()
                        .is_some_and(|list| list.iter().any(|value| value == choice))
            };
            let denial = if offered("decline") {
                "decline"
            } else if offered("cancel") {
                "cancel"
            } else {
                return Err(RpcError::Protocol);
            };
            let preview = if kind == "command"
                && offered("accept")
                && p["networkApprovalContext"].is_null()
                && p["additionalPermissions"].is_null()
                && p["proposedNetworkPolicyAmendments"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            {
                match (
                    bounded_text(&p["cwd"], 512),
                    bounded_text(&p["command"], 4096),
                ) {
                    (Some(cwd), Some(command))
                        if Path::new(cwd).is_absolute() && !command.trim().is_empty() =>
                    {
                        Some(format!("Run in {cwd}\n{command}"))
                    }
                    _ => None,
                }
            } else {
                None
            };
            (preview, json!({"decision":denial}))
        }
        Some("item/fileChange/requestApproval") => (
            if p["grantRoot"].is_null() {
                previews.get(item).cloned()
            } else {
                None
            },
            json!({"decision":"decline"}),
        ),
        Some("item/permissions/requestApproval") => {
            (None, json!({"permissions":{},"scope":"turn"}))
        }
        _ => return Err(RpcError::Protocol),
    };
    let can_allow_once = preview.is_some();
    Ok((
        NativePermission {
            item_id: item.to_owned(),
            summary: native_activity::approval(frame, previews.get(item)),
            request_id: frame["id"].clone(),
            command: preview.unwrap_or_default(),
            can_allow_once,
        },
        denial,
    ))
}

impl AppServer {
    pub(crate) fn agent_turn(
        &mut self,
        thread_id: &str,
        text: &str,
        cancel: &AtomicBool,
        plan_mode: bool,
        mut emit: impl FnMut(RenderEvent),
        mut respond: impl FnMut(&NativePermission) -> Option<PendingPermission>,
        mut execute: impl FnMut(DynamicToolCall) -> Option<PendingTool>,
    ) -> Result<TurnOutcome> {
        if cancel.load(Ordering::Acquire) {
            return Ok(TurnOutcome::Cancelled);
        }
        let mut pending = None;
        let outcome = self.run_turn(
            thread_id,
            text,
            cancel,
            plan_mode,
            &mut emit,
            &mut respond,
            &mut execute,
            &mut pending,
        );
        if let Some(approval) = pending {
            emit(approval.activity("interrupted"));
            emit(RenderEvent::PermissionClosed {
                id: approval.pending.id,
            });
        }
        if let Ok(TurnOutcome::Completed {
            turn_id,
            history_digest,
            ..
        }) = &outcome
        {
            if !cancel.load(Ordering::Acquire) {
                let thread = self.thread.as_mut().ok_or(RpcError::Protocol)?;
                thread.completed.push(turn_id.clone());
                thread.digest = *history_digest;
                return outcome;
            }
        }
        if outcome.is_err() {
            diagnostics::record_failure("turn", "native_turn_failed");
        }
        self.close();
        if matches!(outcome, Ok(TurnOutcome::Completed { .. })) {
            return Ok(TurnOutcome::Cancelled);
        }
        outcome
    }

    fn run_turn(
        &mut self,
        thread_id: &str,
        text: &str,
        cancel: &AtomicBool,
        plan_mode: bool,
        emit: &mut impl FnMut(RenderEvent),
        respond: &mut impl FnMut(&NativePermission) -> Option<PendingPermission>,
        execute: &mut impl FnMut(DynamicToolCall) -> Option<PendingTool>,
        pending: &mut Option<Approval>,
    ) -> Result<TurnOutcome> {
        let thread = self
            .thread
            .as_ref()
            .filter(|thread| thread.id == thread_id && thread.completed.len() < HISTORY_LIMIT)
            .ok_or(RpcError::Protocol)?;
        if text.trim().is_empty() || text.len() > 48 * 1024 {
            return Err(RpcError::Protocol);
        }
        let prior = thread.digest;
        let params = json!({
            "threadId":thread_id,"input":[{"type":"text","text":text}],
            "cwd":crate::shown(&self.cwd),"model":thread.model,"effort":thread.effort,
            "serviceTierForTurn":"default","approvalPolicy":"on-request","approvalsReviewer":"user",
            "sandboxPolicy":{"type":"workspaceWrite","writableRoots":[],"networkAccess":false,
                "excludeTmpdirEnvVar":true,"excludeSlashTmp":true},
            "collaborationMode":{"mode":if plan_mode {"plan"} else {"default"},
                "settings":{"model":thread.model,"reasoning_effort":thread.effort,"developer_instructions":null}}
        });
        let start_deadline = Instant::now() + REQUEST_TIMEOUT;
        let start = self
            .begin("turn/start", params, start_deadline)
            .map_err(|_| RpcError::OutcomeUnknown)?;
        let mut early = VecDeque::new();
        let mut early_bytes = 0usize;
        let turn = loop {
            let frame = self.next(start_deadline)?.ok_or(RpcError::OutcomeUnknown)?;
            diagnostics::record("turn_start", "received", &frame, Some(thread_id), None);
            match envelope(&frame)? {
                Envelope::Reply => {
                    let reply = response(frame, start)?;
                    let id = opaque_id(&reply["turn"]["id"])?.to_owned();
                    if self
                        .thread
                        .as_ref()
                        .is_some_and(|thread| thread.completed.contains(&id))
                    {
                        return Err(RpcError::Protocol);
                    }
                    break id;
                }
                Envelope::Notification(method) if !turn_event(method) => {
                    self.session_notice(method, &frame["params"], Some(thread_id))?
                }
                _ => {
                    early_bytes += frame.to_string().len();
                    if early.len() >= 128 || early_bytes > FRAME_LIMIT {
                        return Err(RpcError::OutcomeUnknown);
                    }
                    early.push_back(frame);
                }
            }
        };
        emit(RenderEvent::Started {
            turn_id: turn.clone(),
        });
        let mut deadline = Instant::now() + TURN_TIMEOUT;
        let mut interrupt = None;
        let mut items = TurnItems::default();
        let mut queue = VecDeque::<(NativePermission, Value)>::new();
        let mut requests = Vec::new();
        let mut tool_calls = HashSet::new();
        let mut tool = None::<(Value, bool, PendingTool, String)>;
        let mut failure = None;
        for _ in 0..65_536 {
            if Instant::now() >= deadline {
                break;
            }
            let stopping = cancel.load(Ordering::Acquire);
            if stopping && interrupt.is_none() {
                tool = None;
                deadline = deadline.min(Instant::now() + INTERRUPT_TIMEOUT);
                interrupt = Some(self.begin(
                    "turn/interrupt",
                    json!({"threadId":thread_id,"turnId":turn}),
                    deadline,
                )?);
            }
            if let Some((id, structured, work, call_id)) = tool.as_ref() {
                let result = match work.receiver.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => Some(Err("DataForge could not complete the tool.".into())),
                };
                if let Some(result) = result {
                    self.send(json!({"id":id,"result":tool_response(&result, *structured)}), deadline)?;
                    emit(RenderEvent::ToolFinished { call_id: call_id.clone(), result });
                    tool = None;
                }
            }
            if let Some(approval) = pending.as_ref() {
                let decision = if stopping || Instant::now() >= approval.deadline {
                    Some(PermissionDecision::Deny)
                } else {
                    match approval.pending.receiver.try_recv() {
                        Ok(decision) => Some(decision),
                        Err(mpsc::TryRecvError::Empty) => None,
                        Err(mpsc::TryRecvError::Disconnected) => Some(PermissionDecision::Deny),
                    }
                };
                if let Some(decision) = decision {
                    let approval = pending.take().ok_or(RpcError::Protocol)?;
                    let result = if decision == PermissionDecision::AllowOnce
                        && approval.request.can_allow_once
                        && !cancel.load(Ordering::Acquire)
                    {
                        json!({"decision":"accept"})
                    } else {
                        approval.denial.clone()
                    };
                    let status = if result["decision"] == "accept" { "granted" } else { "denied" };
                    let activity = approval.activity(status);
                    emit(RenderEvent::PermissionClosed {
                        id: approval.pending.id,
                    });
                    self.send(
                        json!({"id":approval.request.request_id,"result":result}),
                        deadline,
                    )?;
                    emit(activity);
                }
            }
            if pending.is_none() {
                if let Some((request, denial)) = queue.pop_front() {
                    if let Some(wait) = (!stopping).then(|| respond(&request)).flatten() {
                        *pending = Some(Approval {
                            request,
                            denial,
                            pending: wait,
                            deadline: Instant::now() + Duration::from_secs(30),
                        });
                    } else {
                        self.send(json!({"id":request.request_id,"result":denial}), deadline)?;
                    }
                }
            }
            let frame = match early.pop_front() {
                Some(frame) => frame,
                None => match self.next(deadline.min(Instant::now() + POLL))? {
                    Some(frame) => frame,
                    None => continue,
                },
            };
            diagnostics::record("turn", "received", &frame, Some(thread_id), Some(&turn));
            let p = &frame["params"];
            let valid_turn = p["threadId"] == thread_id && p["turnId"] == turn;
            let invalid = || {
                diagnostics::record(
                    "turn",
                    "rejected_event",
                    &frame,
                    Some(thread_id),
                    Some(&turn),
                );
                RpcError::Protocol
            };
            match envelope(&frame).map_err(|_| invalid())? {
                Envelope::Reply => {
                    let id = interrupt.take().filter(|id| *id != 0).ok_or_else(invalid)?;
                    // Either acknowledgement or a rejected interrupt may race the same terminal.
                    match response(frame.clone(), id) {
                        Ok(_) | Err(RpcError::Rejected) => (),
                        Err(error) => return Err(error),
                    }
                    // Mark that interrupt was sent without reopening eligibility for another.
                    interrupt = Some(0);
                }
                Envelope::Request(method) => {
                    if p.get("threadId").is_some() && p["threadId"] != thread_id
                        || p.get("turnId").is_some() && p["turnId"] != turn
                    {
                        return Err(invalid());
                    }
                    if requests.contains(&frame["id"]) || requests.len() >= 256 {
                        return Err(invalid());
                    }
                    requests.push(frame["id"].clone());
                    match method {
                        "item/commandExecution/requestApproval"
                        | "item/fileChange/requestApproval"
                        | "item/permissions/requestApproval"
                            if valid_turn =>
                        {
                            queue.push_back(
                                request_approval(&frame, &items.file_previews)
                                    .map_err(|_| invalid())?,
                            );
                        }
                        "item/commandExecution/requestApproval"
                        | "item/fileChange/requestApproval"
                        | "item/permissions/requestApproval" => return Err(invalid()),
                        "item/tool/call" if valid_turn => {
                            let call_id = opaque_id(&p["callId"]).map_err(|_| invalid())?;
                            let name = opaque_id(&p["tool"]).map_err(|_| invalid())?;
                            let arguments = p.get("arguments").ok_or_else(invalid)?;
                            let structured = p["supportedResultFormat"] == "structuredContent";
                            if !tool_calls.insert(call_id.to_owned()) {
                                return Err(invalid());
                            }
                            let rejection = if stopping {
                                Some("The turn is stopping.")
                            } else if failure.is_some() {
                                Some("Codex reported a terminal error for this turn.")
                            } else if tool_calls.len() > 16 {
                                Some("This turn reached its DataForge tool limit.")
                            } else if tool.is_some() {
                                Some("Wait for the current DataForge tool before calling another.")
                            } else if p.get("namespace").is_some_and(|value| !value.is_null()) || !name.starts_with("dataforge_") {
                                Some("This tool is unavailable in DataForge.")
                            } else if arguments.to_string().len() > 16 * 1024 {
                                Some("DataForge tool arguments are too large.")
                            } else if plan_mode && !crate::conversation::native_tools::read_only(name, arguments) {
                                Some("Plan mode can inspect saved metadata and results. Use a regular turn for computation or presentation changes.")
                            } else {
                                None
                            };
                            let work = if rejection.is_none() {
                                execute(DynamicToolCall { call_id: call_id.to_owned(), name: name.to_owned(), arguments: arguments.clone() })
                            } else { None };
                            if let Some(work) = work {
                                tool = Some((frame["id"].clone(), structured, work, call_id.to_owned()));
                            } else {
                                let result = Err(rejection.unwrap_or("DataForge could not start the tool.").into());
                                self.send(json!({"id":frame["id"],"result":tool_response(&result, structured)}), deadline)?;
                                emit(RenderEvent::ToolFinished { call_id: call_id.to_owned(), result });
                            }
                        }
                        "item/tool/call" => return Err(invalid()),
                        _ => self.reject_request(&frame["id"], deadline)?,
                    }
                }
                Envelope::Notification(method) => match method {
                    "turn/started" | "turn/completed" => {
                        if p["threadId"] != thread_id || p["turn"]["id"] != turn {
                            return Err(invalid());
                        }
                        if method == "turn/completed" {
                            if tool.is_some() && p["turn"]["status"] == "completed" {
                                return Err(invalid());
                            }
                            if p["turn"]["status"] == "failed" && p["turn"]["error"].is_null() {
                                if let Some(error) = failure {
                                    return Err(error);
                                }
                            }
                            return items.finish(&p["turn"], prior, emit);
                        }
                    }
                    "item/agentMessage/delta" | "item/plan/delta" if valid_turn => {
                        let id = opaque_id(&p["itemId"]).map_err(|_| invalid())?;
                        let text = bounded_text(&p["delta"], TEXT_LIMIT).ok_or_else(invalid)?;
                        items.streamed += text.len();
                        if !items.buffering && !items.withheld(id) && items.streamed <= TEXT_LIMIT {
                            items.shown.insert(id.to_owned());
                            emit(RenderEvent::TextDelta {
                                item_id: id.to_owned(),
                                text: text.to_owned(),
                            });
                        }
                    }
                    "item/started" | "item/completed" if valid_turn => {
                        items
                            .item(&p["item"], method == "item/completed", emit)
                            .map_err(|_| invalid())?;
                    }
                    "turn/plan/updated" if valid_turn => {
                        let snapshot = plan_snapshot(p).map_err(|_| invalid())?;
                        if let RenderEvent::PlanSnapshot { steps, .. } = &snapshot {
                            emit(RenderEvent::Operation(native_activity::plan(steps)));
                        }
                        emit(snapshot)
                    }
                    "model/safetyBuffering/updated" if valid_turn => {
                        items.buffering = p["showBufferingUi"] == true
                    }
                    "turn/moderationMetadata" if valid_turn => {
                        let decision = &p["metadata"]["final_answer_moderation"];
                        if !decision.is_null() && withheld_by(decision) {
                            items.withhold(opaque_id(&decision["item_id"]).ok(), emit);
                        }
                    }
                    "serverRequest/resolved"
                        if p["threadId"] == thread_id && valid_request_id(&p["requestId"]) =>
                    {
                        let id = &p["requestId"];
                        if tool.as_ref().is_some_and(|(request, _, _, _)| request == id) {
                            tool = None;
                        }
                        queue.retain(|(request, _)| &request.request_id != id);
                        if pending
                            .as_ref()
                            .is_some_and(|approval| &approval.request.request_id == id)
                        {
                            if let Some(approval) = pending.take() {
                                emit(approval.activity("interrupted"));
                                emit(RenderEvent::PermissionClosed {
                                    id: approval.pending.id,
                                });
                            }
                        }
                    }
                    "error" if valid_turn && p["willRetry"].is_boolean() => {
                        if let Some(error) = restriction(&p["error"]["codexErrorInfo"]) {
                            return Err(error);
                        }
                        if p["willRetry"] == false {
                            failure = Some(provider_failure(&p["error"]));
                        }
                    }
                    method if turn_event(method) => return Err(invalid()),
                    "thread/goal/updated" | "autoApprovalReview/strictReviewRequired" => {
                        return Err(invalid())
                    }
                    _ => self.session_notice(method, p, Some(thread_id))?,
                },
            }
        }
        Err(RpcError::OutcomeUnknown)
    }
}

fn turn_event(method: &str) -> bool {
    matches!(
        method,
        "turn/started"
            | "turn/completed"
            | "item/agentMessage/delta"
            | "item/plan/delta"
            | "item/started"
            | "item/completed"
            | "turn/plan/updated"
            | "model/safetyBuffering/updated"
            | "turn/moderationMetadata"
            | "serverRequest/resolved"
            | "error"
    )
}

fn plan_snapshot(p: &Value) -> Result<RenderEvent> {
    let plan = p["plan"]
        .as_array()
        .filter(|plan| plan.len() <= 32)
        .ok_or(RpcError::Protocol)?;
    let steps = plan
        .iter()
        .map(|step| {
            Ok(PlanStep {
                step: bounded_text(&step["step"], 1024)
                    .ok_or(RpcError::Protocol)?
                    .to_owned(),
                status: match step["status"].as_str() {
                    Some("pending") => PlanStatus::Pending,
                    Some("inProgress") => PlanStatus::InProgress,
                    Some("completed") => PlanStatus::Completed,
                    _ => return Err(RpcError::Protocol),
                },
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(RenderEvent::PlanSnapshot {
        explanation: bounded_text(&p["explanation"], 2048).map(str::to_owned),
        steps,
    })
}

fn restriction(info: &Value) -> Option<RpcError> {
    use ProviderRestriction::{AccountOrEntitlement, UsageOrBilling};
    let reason = match info.as_str() {
        Some(
            "usageLimitExceeded"
            | "rateLimitExceeded"
            | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded"
            | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded",
        ) => UsageOrBilling,
        Some(
            "unauthorized" | "modelNotFound" | "inferenceHookDenied" | "policyCapacityUnavailable",
        ) => AccountOrEntitlement,
        _ => {
            let details = [
                "httpConnectionFailed",
                "responseStreamConnectionFailed",
                "responseStreamDisconnected",
                "responseTooManyFailedAttempts",
            ]
            .into_iter()
            .find_map(|kind| info.get(kind))?;
            match details["httpStatusCode"].as_u64()? {
                401 | 403 => AccountOrEntitlement,
                402 | 429 => UsageOrBilling,
                _ => return None,
            }
        }
    };
    Some(RpcError::ProviderRestriction(reason))
}

fn provider_failure(error: &Value) -> RpcError {
    let info = &error["codexErrorInfo"];
    restriction(info).unwrap_or(RpcError::NativeProviderFailure(match info.as_str() {
        Some("sandboxError") => NativeProviderFailure::Sandbox,
        Some("contextWindowExceeded") => NativeProviderFailure::Context,
        Some("serverOverloaded" | "flexUnavailable") => NativeProviderFailure::Busy,
        _ => NativeProviderFailure::Other,
    }))
}

#[cfg(all(test, windows))]
#[path = "conversation_app_server_tests.rs"]
mod tests;
