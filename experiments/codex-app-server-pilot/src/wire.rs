use crate::{Error, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

#[path = "../../../apps/desktop/src-tauri/src/audit_advisory_process.rs"]
mod process;
pub(crate) use process::Process;

const MAX_FRAME: usize = 128 * 1024;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TurnIds {
    pub thread_id: String,
    pub turn_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TurnEvent {
    pub thread_id: String,
    pub turn: Turn,
}

#[derive(Deserialize)]
pub(crate) struct Turn {
    pub id: String,
    pub status: Status,
    pub error: Option<Value>,
    #[serde(default)]
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    InProgress,
    Completed,
    Interrupted,
    Failed,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Item {
    AgentMessage { id: String, text: String },
    UserMessage { id: String, content: Vec<Input> },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum Input {
    Text { text: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadResult {
    pub thread: Thread,
    pub fixture_policy: Option<FixturePolicy>,
    pub fixture_resume: Option<FixtureResume>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FixturePolicy {
    goals: bool,
    dynamic_tools: bool,
    built_in_tools: bool,
    approval_policy: String,
    sandbox: String,
}

impl FixturePolicy {
    pub(crate) fn restricted(&self) -> bool {
        !self.goals
            && !self.dynamic_tools
            && !self.built_in_tools
            && self.approval_policy == "never"
            && self.sandbox == "read-only"
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FixtureResume {
    has_goal: bool,
    has_tools: bool,
    idle: bool,
}

impl FixtureResume {
    pub(crate) fn safe(&self) -> bool {
        !self.has_goal && !self.has_tools && self.idle
    }
}

#[cfg(test)]
#[test]
fn scope_attestations_require_explicit_restricted_values() {
    let policy = serde_json::json!({
        "goals":false,"dynamicTools":false,"builtInTools":false,
        "approvalPolicy":"never","sandbox":"read-only"
    });
    assert!(decode::<FixturePolicy>(policy.clone())
        .unwrap()
        .restricted());
    for (key, value) in [
        ("goals", true.into()),
        ("dynamicTools", true.into()),
        ("builtInTools", true.into()),
        ("approvalPolicy", "on-request".into()),
        ("sandbox", "workspace-write".into()),
    ] {
        let mut changed = policy.clone();
        changed[key] = value;
        assert!(!decode::<FixturePolicy>(changed).unwrap().restricted());
    }
    assert!(decode::<FixturePolicy>(serde_json::json!({"goals":false})).is_err());
    assert!(decode::<FixtureResume>(serde_json::json!({"hasGoal":false,"idle":true})).is_err());
}

#[derive(Deserialize)]
pub(crate) struct Thread {
    pub id: String,
    #[serde(default)]
    pub turns: Vec<Turn>,
}

#[derive(Deserialize)]
pub(crate) struct TurnResult {
    pub turn: Turn,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Delta {
    #[serde(flatten)]
    pub ids: TurnIds,
    pub item_id: String,
    pub delta: String,
}

pub(crate) enum Notice {
    Started(TurnEvent),
    Delta(Delta),
    Completed(TurnEvent),
}

#[derive(Deserialize)]
struct Envelope {
    id: Option<Value>,
    method: Option<String>,
    params: Option<Value>,
    result: Option<Value>,
    error: Option<Value>,
}

enum Frame {
    Reply(u64, Option<Value>),
    Notice(Notice),
}

pub(crate) fn decode<T: DeserializeOwned>(payload: Value) -> Result<T> {
    serde_json::from_value(payload).map_err(|_| Error::Protocol)
}

fn frame(line: &[u8]) -> Result<Frame> {
    let envelope: Envelope = serde_json::from_slice(line).map_err(|_| Error::Protocol)?;
    match (
        envelope.id,
        envelope.method,
        envelope.params,
        envelope.result,
        envelope.error,
    ) {
        (Some(id), None, None, result, error) if result.is_some() != error.is_some() => {
            Ok(Frame::Reply(id.as_u64().ok_or(Error::Protocol)?, result))
        }
        (None, Some(method), Some(params), None, None) => {
            let notice = match method.as_str() {
                "turn/started" => Notice::Started(decode(params)?),
                "item/agentMessage/delta" => Notice::Delta(decode(params)?),
                "turn/completed" => Notice::Completed(decode(params)?),
                _ => return Err(Error::Protocol),
            };
            Ok(Frame::Notice(notice))
        }
        // Reject all server-initiated requests and unreviewed notifications.
        _ => Err(Error::Protocol),
    }
}

pub(crate) struct Connection {
    _process: Process,
    send: SyncSender<Vec<u8>>,
    receive: Receiver<Result<Frame>>,
    id: u64,
}

impl Connection {
    pub(crate) fn launch(command: &mut Command) -> Result<Self> {
        let mut process = Process::spawn(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        )?;
        let mut stdin = process.child.stdin.take().ok_or(Error::Closed)?;
        let stdout = process.child.stdout.take().ok_or(Error::Closed)?;
        let (send, outbound) = mpsc::sync_channel::<Vec<u8>>(2);
        let (inbound, receive) = mpsc::sync_channel(32);
        thread::Builder::new().spawn(move || {
            while let Ok(message) = outbound.recv() {
                if stdin
                    .write_all(&message)
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;
        thread::Builder::new().spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Ok(line) = read_frame(&mut reader) {
                let parsed = frame(&line);
                let failed = parsed.is_err();
                if inbound.try_send(parsed).is_err() || failed {
                    break;
                }
            }
        })?;
        let mut connection = Self {
            _process: process,
            send,
            receive,
            id: 0,
        };
        let (response, early): (Value, _) = connection.call(
            "initialize",
            serde_json::json!({
                "clientInfo": {"name":"dataforge_fixture","version":"1"}
            }),
        )?;
        if response["userAgent"].as_str() != Some("dataforge-fixture/1")
            || !decode::<FixturePolicy>(response["fixturePolicy"].clone())?.restricted()
            || !early.is_empty()
        {
            return Err(Error::Protocol);
        }
        connection.write(&serde_json::json!({"method":"initialized"}))?;
        Ok(connection)
    }

    fn write(&self, message: &impl Serialize) -> Result<usize> {
        let mut encoded = serde_json::to_vec(message).map_err(|_| Error::Protocol)?;
        encoded.push(b'\n');
        let bytes = encoded.len();
        if bytes > MAX_FRAME {
            return Err(Error::Protocol);
        }
        self.send.try_send(encoded).map_err(|_| Error::Closed)?;
        Ok(bytes)
    }

    pub(crate) fn call<T: DeserializeOwned>(
        &mut self,
        method: &'static str,
        params: impl Serialize,
    ) -> Result<(T, Vec<Notice>)> {
        self.measured_call(method, params)
            .map(|(result, notices, _)| (result, notices))
    }

    pub(crate) fn measured_call<T: DeserializeOwned>(
        &mut self,
        method: &'static str,
        params: impl Serialize,
    ) -> Result<(T, Vec<Notice>, usize)> {
        #[derive(Serialize)]
        struct Request<P> {
            method: &'static str,
            id: u64,
            params: P,
        }
        self.id = self.id.checked_add(1).ok_or(Error::Protocol)?;
        let bytes = self.write(&Request {
            method,
            id: self.id,
            params,
        })?;
        let deadline = Instant::now() + TIMEOUT;
        let mut early = Vec::new();
        loop {
            match self.receive(deadline)? {
                Frame::Reply(id, value) if id == self.id => {
                    return Ok((decode(value.ok_or(Error::Rejected)?)?, early, bytes));
                }
                Frame::Notice(notice) if early.len() < 16 => early.push(notice),
                _ => return Err(Error::Protocol),
            }
        }
    }

    fn receive(&self, deadline: Instant) -> Result<Frame> {
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        self.receive
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => Error::Timeout,
                mpsc::RecvTimeoutError::Disconnected => Error::Closed,
            })?
    }

    pub(crate) fn next(&self, deadline: Instant) -> Result<Notice> {
        match self.receive(deadline)? {
            Frame::Notice(notice) => Ok(notice),
            Frame::Reply(..) => Err(Error::Protocol),
        }
    }
}

pub(crate) fn read_frame(reader: &mut impl BufRead) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Err(Error::Closed);
        }
        let newline = chunk
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|at| at + 1);
        let count = newline.unwrap_or(chunk.len());
        if line.len() + count > MAX_FRAME {
            return Err(Error::Protocol);
        }
        line.extend_from_slice(&chunk[..count]);
        reader.consume(count);
        if newline.is_some() {
            return Ok(line);
        }
    }
}
