//! One bounded stdio session with Codex App Server v0.172.0.
use std::{
    collections::{HashMap, VecDeque},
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
    history_digest: [u8; 32],
    attempted: bool,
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
    text_value(&single["text"], MAX_ANSWER_BYTES)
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
        let items = turn["items"].as_array().ok_or(RpcError::Protocol)?;
        let mut input = None;
        let mut commentary = Vec::new();
        let mut answer = None;
        for item in items {
            match item["type"].as_str() {
                Some("userMessage") if input.is_none() && answer.is_none() =>
                    input = Some(user_text(item)?),
                Some("reasoning") => (),
                Some("agentMessage") if input.is_some() && answer.is_none() => {
                    let text = text_value(&item["text"], MAX_ANSWER_BYTES)?;
                    match phase(item)? {
                        Phase::Commentary => commentary.push(text.to_owned()),
                        Phase::Answer if !text.trim().is_empty() => answer = Some(text),
                        _ => return Err(RpcError::Protocol),
                    }
                }
                _ => return Err(RpcError::Protocol),
            }
        }
        digest = append_history(digest, id, input.ok_or(RpcError::Protocol)?,
            &commentary, answer.ok_or(RpcError::Protocol)?);
    }
    Ok(digest)
}

fn validate_terminal_items(turn: &Value, item_id: &str, text: &str, digest: [u8; 32]) -> Result<()> {
    let items = turn["items"].as_array().ok_or(RpcError::Protocol)?;
    let matches_answer = |item: &Value| {
        item["type"] == "agentMessage" && item["id"] == item_id && item["text"] == text
            && matches!(phase(item), Ok(Phase::Answer))
    };
    // Codex 0.172.0 normally emits a summary containing only its last assistant item.
    let view = turn.get("itemsView").map_or(Some("full"), Value::as_str);
    let valid = match view {
        Some("notLoaded") => items.is_empty(),
        Some("summary") => matches!(items.as_slice(), [item] if matches_answer(item)),
        Some("full") => {
            items.iter().rev().find(|item| item["type"] == "agentMessage").is_some_and(matches_answer)
                && history(&json!([turn]))? == digest
        }
        _ => false,
    };
    if valid { Ok(()) } else { Err(RpcError::Protocol) }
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
            thread_id: None, last_turn_id: None, model: None,
            history_digest: base_history_digest(), attempted: false,
        };
        session.request("initialize", json!({
            "clientInfo":{"name":"dataforge","title":"DataForge","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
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
        if self.thread_id.is_some() || self.attempted { return Err(RpcError::Protocol); }
        let cwd = crate::shown(&self.cwd);
        let mut params = json!({
            "cwd":cwd,"model":model,"modelProvider":"openai","serviceTier":"default",
            "approvalPolicy":"never","sandbox":"read-only",
        });
        let method = if let Some(id) = resume {
            params["threadId"] = json!(id);
            "thread/resume"
        } else {
            params["ephemeral"] = json!(false);
            params["environments"] = json!([]);
            "thread/start"
        };
        let result = self.request(method, params)?;
        let thread = &result["thread"];
        let id = valid_id(&thread["id"])?;
        if resume.is_some_and(|existing| existing != id)
            || self.announced_thread.as_deref().is_some_and(|announced| announced != id)
            || result["model"] != model || result["modelProvider"] != "openai"
            || thread["modelProvider"] != "openai" || thread["ephemeral"] != false
            || thread["status"]["type"] != "idle" || result["approvalPolicy"] != "never"
            || result["sandbox"]["type"] != "readOnly" || result["sandbox"]["networkAccess"] != false
            || result["serviceTier"] != "default" || result["reasoningEffort"] != "low"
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
        let digest = history(&thread["turns"])?;
        self.thread_id = Some(id.to_owned());
        self.last_turn_id = thread["turns"].as_array().and_then(|turns| turns.last())
            .and_then(|turn| turn["id"].as_str()).map(str::to_owned);
        let queued = self.request("thread/queue/list", json!({"threadId":id,"limit":1}))?;
        if !queued["data"].as_array().is_some_and(Vec::is_empty) || !queued["nextCursor"].is_null() {
            return Err(RpcError::Protocol);
        }
        self.history_digest = digest;
        self.model = Some(model.to_owned());
        Ok(Thread { id: id.to_owned(), history_digest: digest })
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
        readline.createInterface({input:process.stdin}).on('line', line => {
            const {id, method, params} = JSON.parse(line);
            const respond = result => send({id, result});
            switch (method) {
            case 'initialize':
                assert.equal(phase, 'init');
                assert.equal(params.clientInfo.name, 'dataforge');
                assert.equal(params.capabilities.experimentalApi, true);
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
                    status:{type:'idle'}, turns:oldTurns};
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
                // Events can race ahead of the turn/start response.
                begin();
                respond({turn:turn('inProgress', [], current)});
                const scoped = {threadId, turnId:current};
                if (mode === 'disconnect') { process.stdout.write('{"method":', () => process.exit(0)); break; }
                if (mode === 'approval') {
                    send({id:'server-approval',method:'item/commandExecution/requestApproval',params:scoped});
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
                item('started', {...explanation,text:''});
                notify('item/agentMessage/delta', {...scoped,itemId:'context',delta:'Checking.'});
                item('completed', explanation);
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
                if (mode !== 'terminal-not-loaded') {
                    const terminalAnswer = mode === 'moderation-terminal' ? {...answer,moderation:block} :
                        mode === 'terminal-foreign-item' ? {...answer,id:'foreign-item'} :
                        mode === 'terminal-changed-text' ? {...answer,text:'Different answer.'} : answer;
                    const full = ['terminal-full','terminal-full-foreign-item'].includes(mode);
                    terminal = {...terminal, itemsView:full ? 'full' : 'summary',
                        items:full ? [user, explanation, mode === 'terminal-full-foreign-item'
                            ? {...answer,id:'foreign-item'} : answer] : [terminalAnswer]};
                    if (mode === 'terminal-unknown-view') terminal.itemsView = 'future-view';
                }
                notify('turn/completed', {threadId,turn:terminal});
                break;
            }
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
        for mode in ["ok", "terminal-not-loaded", "terminal-full"] {
            let mut server = fixture(mode);
            let thread = server.thread(None, MODEL).unwrap();
            assert!(matches!(server.turn(&thread.id, INPUT, &AtomicBool::new(false), || ()),
                Ok(TurnOutcome::Completed { text, .. }) if text == ANSWER), "{mode}");
        }
        for mode in ["terminal-foreign-item", "terminal-full-foreign-item", "terminal-changed-text", "terminal-unknown-view"] {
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
            assert_eq!(answer_deltas, 2, "{mode}");
        }
    }

    #[test]
    fn codex_rpc_replays_read_state_between_answer_and_terminal() {
        let mut server = fixture("read-state");
        let thread = server.thread(None, MODEL).unwrap();
        let mut streamed = 0;
        let result = server.turn(&thread.id, INPUT, &AtomicBool::new(false), || streamed += 1);
        assert_eq!(streamed, 2);
        assert!(matches!(result, Ok(TurnOutcome::Completed { text, .. }) if text == ANSWER));
    }

    #[test]
    fn codex_rpc_rejects_invalid_read_state_and_still_requires_a_matching_terminal() {
        for mode in ["read-state-foreign", "read-state-malformed", "read-state-invalid-terminal"] {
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
        assert_eq!(deltas, 2);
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
        }
        let mut server = fixture("no-send");
        let thread = server.thread(None, MODEL).unwrap();
        assert_eq!(server.turn(&thread.id, INPUT, &AtomicBool::new(true), || unreachable!()),
            Ok(TurnOutcome::Cancelled));
        assert!(server.request("account/read", json!({})).is_ok());
    }

    #[test]
    fn codex_rpc_fails_closed_on_unexpected_effects_and_lost_turns() {
        let mut warning = fixture("unknown-warning");
        assert!(matches!(warning.thread(None, MODEL), Err(RpcError::Protocol)));
        for mode in ["approval", "tool", "remote-control", "foreign", "early-terminal", "changed-delta",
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
    started: bool,
    saw_error: bool,
    open: HashMap<String, (Phase, String)>,
    finished: std::collections::HashSet<String>,
    commentary: Vec<String>,
    final_answer: Option<(String, String)>,
    moderation_target: Option<String>,
}

impl Stream {
    fn event(
        &mut self, method: &str, params: &Value, thread_id: &str, turn_id: &str, input: &str,
        answer_delta: &mut impl FnMut(),
    ) -> Result<Option<TurnOutcome>> {
        let active_scope = params["threadId"] == thread_id && params["turnId"] == turn_id;
        match method {
            _ if global_information(method, params) || thread_information(method, params, thread_id) => (),
            "remoteControl/status/changed" if disabled_remote_control(params) => (),
            "thread/status/changed" if params["threadId"] == thread_id => {
                let status = &params["status"];
                if status["type"] != "idle" && !(status["type"] == "active" &&
                    status["activeFlags"].as_array().is_some_and(Vec::is_empty)) {
                    return Err(RpcError::Protocol);
                }
            }
            "thread/started" if params["thread"]["id"] == thread_id
                && params["thread"]["status"]["type"] == "idle" && !self.started => (),
            "turn/started" if params["threadId"] == thread_id && params["turn"]["id"] == turn_id
                && params["turn"]["status"] == "inProgress" && !self.started => {
                    self.started = true;
                }
            "error" if active_scope && params["willRetry"] == false => {
                self.saw_error = true;
            }
            "thread/tokenUsage/updated" | "item/reasoning/summaryTextDelta"
                | "item/reasoning/summaryPartAdded" | "item/reasoning/textDelta" if active_scope => (),
            "turn/moderationMetadata" if active_scope && self.started => {
                if let Some(item) = notifications::moderation_target(&params["metadata"])? {
                    if self.moderation_target.as_deref().is_some_and(|previous| previous != item) {
                        return Err(RpcError::Protocol);
                    }
                    self.moderation_target = Some(item.to_owned());
                }
            }
            "item/started" | "item/completed" if active_scope && self.started => {
                let item = &params["item"];
                let item_id = valid_id(&item["id"])?;
                let started = method == "item/started";
                match item["type"].as_str() {
                    Some("userMessage") if user_text(item)? == input => (),
                    Some("reasoning") => (),
                    Some("agentMessage") => {
                        let phase = phase(item)?;
                        if self.final_answer.is_some() || self.finished.contains(item_id) {
                            return Err(RpcError::Protocol);
                        }
                        if started {
                            let initial = text_value(&item["text"], MAX_ANSWER_BYTES)?;
                            if !self.open.is_empty() || !initial.is_empty() {
                                return Err(RpcError::Protocol);
                            }
                            self.open.insert(item_id.to_owned(), (phase, String::new()));
                        } else {
                            let text = text_value(&item["text"], MAX_ANSWER_BYTES)?;
                            if let Some((declared, streamed)) = self.open.remove(item_id) {
                                if declared != phase || (!streamed.is_empty() && streamed != text) {
                                    return Err(RpcError::Protocol);
                                }
                            } else if !self.open.is_empty() {
                                return Err(RpcError::Protocol);
                            }
                            self.finished.insert(item_id.to_owned());
                            match phase {
                                Phase::Commentary => self.commentary.push(text.to_owned()),
                                Phase::Answer if !text.trim().is_empty() => {
                                    self.final_answer = Some((item_id.to_owned(), text.to_owned()));
                                }
                                _ => return Err(RpcError::Protocol),
                            }
                        }
                    }
                    _ => return Err(RpcError::Protocol),
                }
            }
            "item/agentMessage/delta" if active_scope && self.started => {
                let item_id = valid_id(&params["itemId"])?;
                let delta = text_value(&params["delta"], MAX_ANSWER_BYTES)?;
                let (phase, text) = self.open.get_mut(item_id).ok_or(RpcError::Protocol)?;
                if text.len() + delta.len() > MAX_ANSWER_BYTES { return Err(RpcError::Protocol); }
                text.push_str(delta);
                if *phase == Phase::Answer && !delta.is_empty() { answer_delta(); }
            }
            "turn/completed" if params["threadId"] == thread_id && params["turn"]["id"] == turn_id => {
                let turn = &params["turn"];
                let outcome = match turn["status"].as_str() {
                    Some("failed") => TurnOutcome::Failed,
                    Some("interrupted") if turn["error"].is_null() => TurnOutcome::Cancelled,
                    Some("completed") if self.started && !self.saw_error && self.open.is_empty()
                        && turn["error"].is_null() => {
                            let (item_id, text) = self.final_answer.take().ok_or(RpcError::Protocol)?;
                            if self.moderation_target.as_deref().is_some_and(|target| target != item_id) {
                                return Err(RpcError::Protocol);
                            }
                            let history_digest = append_history(base_history_digest(), turn_id,
                                input, &self.commentary, &text);
                            validate_terminal_items(turn, &item_id, &text, history_digest)?;
                            TurnOutcome::Completed { turn_id: turn_id.to_owned(), text, history_digest }
                        }
                    _ => return Err(RpcError::Protocol),
                };
                return Ok(Some(outcome));
            }
            // Unknown notifications can be tool activity or a policy change.
            _ => return Err(RpcError::Protocol),
        }
        Ok(None)
    }
}

impl AppServer {
    pub(crate) fn turn(
        &mut self, thread_id: &str, text: &str, cancel: &AtomicBool,
        mut on_answer_delta: impl FnMut(),
    ) -> Result<TurnOutcome> {
        if self.thread_id.as_deref() != Some(thread_id) || self.attempted || text.is_empty()
            || text.len() > MAX_ANSWER_BYTES
        {
            return Err(RpcError::Protocol);
        }
        let model = self.model.as_deref().ok_or(RpcError::Protocol)?;
        if cancel.load(Ordering::Acquire) { return Ok(TurnOutcome::Cancelled); }
        let mut deadline = Instant::now() + REQUEST_TIMEOUT;
        let params = json!({
            "threadId":thread_id,"input":[{"type":"text","text":text}],
            "environments":[],"cwd":crate::shown(&self.cwd),"model":model,"effort":"low",
            "serviceTierForTurn":"default","approvalPolicy":"never",
            "sandboxPolicy":{"type":"readOnly","networkAccess":false},
        });
        self.attempted = true;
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
                    break valid_id(&turn["id"]).map_err(post_wire)?.to_owned();
                }
                Inbound::Notification(_) => (),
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
            let outcome = outcome.map_err(post_wire)?;
            if let Some(outcome) = outcome {
                return Ok(match outcome {
                    TurnOutcome::Completed { turn_id, text: answer, .. } => TurnOutcome::Completed {
                        history_digest: append_history(self.history_digest, &turn_id, text,
                            &stream.commentary, &answer),
                        turn_id,
                        text: answer,
                    },
                    other => other,
                });
            }
        }
        Err(RpcError::OutcomeUnknown)
    }
}
