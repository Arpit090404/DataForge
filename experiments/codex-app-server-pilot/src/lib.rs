mod scope;
mod wire;

pub use scope::{Evidence, Scope};
pub use wire::Status;

use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Instant,
};
use wire::{Connection, Input, Item, Notice, ThreadResult, TurnIds, TurnResult, TIMEOUT};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Io,
    Closed,
    Protocol,
    Timeout,
    Rejected,
    Busy,
    Denied,
    ReviewRequired,
    OutcomeUnknown,
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

/// Synthetic analogue of the host's independently fetched admission result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admission {
    pub account: u64,
    pub policy: u64,
    pub native_subscription_allowed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Started,
    Delta { bytes: usize },
    Finished(Status),
}

#[derive(Debug)]
pub struct Dispatch {
    pub thread_id: String,
    pub turn_id: String,
    pub request_bytes: usize,
}

struct Binding {
    id: String,
    retained: Scope,
    claims: u8,
    usable: bool,
    seen_turns: BTreeSet<String>,
}

struct Active {
    conversation: String,
    ids: TurnIds,
    early: VecDeque<Notice>,
    deadline: Instant,
    started: bool,
    stop_requested: bool,
    delta_item: Option<String>,
    text: String,
    disclosed_input: String,
}

/// One fixture runner serializes access to a project's child and thread registry.
/// The executable in this experiment implements a deterministic peer only.
pub struct Project {
    executable: PathBuf,
    storage: PathBuf,
    connection: Option<Connection>,
    identity: Option<Admission>,
    threads: BTreeMap<String, Binding>,
    loaded: BTreeSet<String>,
    active: Option<Active>,
    unknown: BTreeSet<(String, String, String)>,
}

impl Project {
    pub fn create(fixture_executable: &Path, new_storage: &Path) -> Result<Self> {
        let executable = fixture_executable.canonicalize()?;
        // Exclusive directory creation makes even two owners of the same path fail closed.
        std::fs::create_dir(new_storage)?;
        let storage = new_storage.canonicalize()?;
        Ok(Self {
            executable,
            storage,
            connection: None,
            identity: None,
            threads: BTreeMap::new(),
            loaded: BTreeSet::new(),
            active: None,
            unknown: BTreeSet::new(),
        })
    }

    pub fn warm_up(&mut self) -> Result<()> {
        self.connect().map(|_| ())
    }

    fn connect(&mut self) -> Result<&mut Connection> {
        if self.connection.is_none() {
            self.connection = Some(Connection::launch(
                Command::new(&self.executable)
                    .arg("--fixture-server")
                    .current_dir(&self.storage)
                    .env_clear(),
            )?);
        }
        self.connection.as_mut().ok_or(Error::Closed)
    }

    fn disconnect(&mut self) {
        self.connection = None;
        self.loaded.clear();
    }

    pub fn restart(&mut self) {
        if let Some(active) = self.active.take() {
            self.invalidate(&active.conversation);
            self.unknown.insert((
                active.conversation,
                active.ids.thread_id,
                active.ids.turn_id,
            ));
        }
        self.disconnect();
    }

    fn invalidate(&mut self, conversation: &str) {
        if let Some(binding) = self.threads.get_mut(conversation) {
            binding.usable = false;
        }
    }

    pub fn revoke(&mut self, conversation: &str) {
        self.invalidate(conversation);
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.conversation == conversation)
        {
            self.restart();
        }
    }

    pub fn start(
        &mut self,
        conversation: &str,
        scope: Scope,
        now: u64,
        question: &str,
        admit: impl FnOnce() -> Result<Admission>,
    ) -> Result<Dispatch> {
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        if !scope.validate(now)
            || !valid_id(conversation)
            || question.is_empty()
            || question.len() > 24 * 1024
        {
            return Err(Error::Denied);
        }
        let admission = admit()?;
        if self.identity.is_some_and(|previous| {
            previous.account != admission.account || previous.policy != admission.policy
        }) {
            self.threads
                .values_mut()
                .for_each(|binding| binding.usable = false);
            self.disconnect();
        }
        if !admission.native_subscription_allowed || admission.account == 0 || admission.policy == 0
        {
            return Err(Error::Denied);
        }
        self.identity = Some(admission);

        let existing = self.threads.get(conversation);
        let retained = match existing {
            Some(binding) if scope.grant < binding.retained.grant => {
                return Err(Error::ReviewRequired);
            }
            Some(binding) if scope.grant == binding.retained.grant => {
                if !binding.usable
                    || binding.claims >= 20
                    || !scope.permits_retained(&binding.retained)
                {
                    self.invalidate(conversation);
                    return Err(Error::ReviewRequired);
                }
                Some(&binding.retained)
            }
            _ => None,
        };
        #[derive(Serialize)]
        struct Disclosure<'a> {
            question: &'a str,
            evidence: BTreeMap<&'a str, &'a str>,
        }
        let text = serde_json::to_string(&Disclosure {
            question,
            evidence: scope
                .new_evidence(retained)
                .into_iter()
                .map(|(id, entry)| (id.as_str(), entry.projection.as_str()))
                .collect(),
        })
        .map_err(|_| Error::Protocol)?;
        if text.len() > 48 * 1024 {
            return Err(Error::Denied);
        }
        let reuse = retained.is_some();
        let previous_id = existing.map(|binding| binding.id.clone());
        let claims = if reuse {
            existing.ok_or(Error::Protocol)?.claims + 1
        } else {
            1
        };
        let seen_turns = existing
            .filter(|_| reuse)
            .map_or_else(BTreeSet::new, |binding| binding.seen_turns.clone());
        let result = self.attach(previous_id.as_deref().filter(|_| reuse));
        let thread_id = match result {
            Ok(id) => id,
            Err(error) => {
                self.invalidate(conversation);
                self.disconnect();
                return Err(error);
            }
        };
        self.threads.insert(
            conversation.into(),
            Binding {
                id: thread_id.clone(),
                retained: scope,
                claims,
                usable: false,
                seen_turns,
            },
        );
        let result = self.connect()?.measured_call::<TurnResult>(
            "turn/start",
            json!({
                "threadId": thread_id,
                "input": [{"type":"text","text":text,"text_elements":[]}],
            }),
        );
        let (reply, early, request_bytes) = match result {
            Ok(reply) => reply,
            Err(_) => {
                self.disconnect();
                return Err(Error::OutcomeUnknown);
            }
        };
        if reply.turn.status != Status::InProgress
            || !valid_id(&reply.turn.id)
            || reply.turn.error.is_some()
            || !self
                .threads
                .get_mut(conversation)
                .ok_or(Error::Protocol)?
                .seen_turns
                .insert(reply.turn.id.clone())
        {
            self.disconnect();
            return Err(Error::OutcomeUnknown);
        }
        let turn_id = reply.turn.id;
        self.active = Some(Active {
            conversation: conversation.into(),
            ids: TurnIds {
                thread_id: thread_id.clone(),
                turn_id: turn_id.clone(),
            },
            early: early.into(),
            deadline: Instant::now() + TIMEOUT,
            started: false,
            stop_requested: false,
            delta_item: None,
            text: String::new(),
            disclosed_input: text,
        });
        Ok(Dispatch {
            thread_id,
            turn_id,
            request_bytes,
        })
    }

    fn attach(&mut self, previous_id: Option<&str>) -> Result<String> {
        if let Some(id) = previous_id {
            if self.loaded.contains(id) {
                return Ok(id.into());
            }
        }
        let (reply, notices): (ThreadResult, _) = match previous_id {
            Some(id) => self.connect()?.call(
                "thread/resume",
                json!({
                    "threadId":id,"excludeTurns":true,"approvalPolicy":"never","sandbox":"read-only"
                }),
            )?,
            None => self.connect()?.call(
                "thread/start",
                json!({
                    "ephemeral":false,"approvalPolicy":"never","sandbox":"read-only"
                }),
            )?,
        };
        let id = reply.thread.id;
        if !valid_id(&id)
            || !notices.is_empty()
            || !reply.thread.turns.is_empty()
            || previous_id.is_some_and(|expected| expected != id)
            || (previous_id.is_none() && self.threads.values().any(|binding| binding.id == id))
        {
            return Err(Error::Protocol);
        }
        self.loaded.insert(id.clone());
        Ok(id)
    }

    pub fn next_event(&mut self) -> Result<Progress> {
        let mut active = self.active.take().ok_or(Error::Denied)?;
        let notice = match active.early.pop_front() {
            Some(notice) => Ok(notice),
            None => self
                .connection
                .as_ref()
                .ok_or(Error::Closed)
                .and_then(|connection| connection.next(active.deadline)),
        };
        match notice.and_then(|notice| active.observe(notice)) {
            Ok(Progress::Finished(status)) if active.early.is_empty() => {
                if status == Status::Completed && !active.stop_requested {
                    self.threads
                        .get_mut(&active.conversation)
                        .ok_or(Error::Protocol)?
                        .usable = true;
                } else {
                    self.disconnect();
                }
                Ok(Progress::Finished(status))
            }
            Ok(Progress::Finished(_)) | Err(_) => {
                self.active = Some(active);
                self.restart();
                Err(Error::OutcomeUnknown)
            }
            Ok(progress) => {
                self.active = Some(active);
                Ok(progress)
            }
        }
    }

    pub fn interrupt(&mut self) -> Result<()> {
        let active = self.active.as_mut().ok_or(Error::Denied)?;
        if active.stop_requested {
            return Err(Error::Busy);
        }
        active.stop_requested = true;
        let result = self
            .connection
            .as_mut()
            .ok_or(Error::Closed)
            .and_then(|connection| connection.call::<Value>("turn/interrupt", &active.ids));
        match result {
            Ok((response, early))
                if response.as_object().is_some_and(|object| object.is_empty()) =>
            {
                active.early.extend(early);
                Ok(())
            }
            _ => {
                self.restart();
                Err(Error::OutcomeUnknown)
            }
        }
    }

    /// Read only the known uncertain turn. Even a completed provider status does
    /// not establish a valid DataForge answer or make that generation reusable.
    pub fn reconcile(
        &mut self,
        conversation: &str,
        dispatched: &Dispatch,
    ) -> Result<Option<Status>> {
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        let key = (
            conversation.to_owned(),
            dispatched.thread_id.clone(),
            dispatched.turn_id.clone(),
        );
        if !self.unknown.contains(&key) {
            return Ok(None);
        }
        let (_, thread_id, turn_id) = key;
        let result = self.connect()?.call::<ThreadResult>(
            "thread/read",
            json!({
                "threadId":thread_id, "includeTurns":true
            }),
        );
        match result {
            Ok((reply, early)) if early.is_empty() && reply.thread.id == thread_id => {
                let mut matches = reply.thread.turns.iter().filter(|turn| turn.id == turn_id);
                let status = matches.next().map(|turn| turn.status);
                if matches.next().is_none() {
                    return Ok(status.filter(|status| *status != Status::InProgress));
                }
            }
            _ => {}
        }
        self.disconnect();
        Err(Error::OutcomeUnknown)
    }
}

impl Active {
    fn check(&self, thread: &str, turn: &str) -> Result<()> {
        if self.ids.thread_id == thread && self.ids.turn_id == turn {
            Ok(())
        } else {
            Err(Error::Protocol)
        }
    }

    fn observe(&mut self, notice: Notice) -> Result<Progress> {
        match notice {
            Notice::Started(event) => {
                self.check(&event.thread_id, &event.turn.id)?;
                if self.started
                    || event.turn.status != Status::InProgress
                    || !event.turn.items.is_empty()
                    || event.turn.error.is_some()
                {
                    return Err(Error::Protocol);
                }
                self.started = true;
                Ok(Progress::Started)
            }
            Notice::Delta(delta) => {
                self.check(&delta.ids.thread_id, &delta.ids.turn_id)?;
                if !self.started
                    || !valid_id(&delta.item_id)
                    || delta.delta.is_empty()
                    || self
                        .delta_item
                        .as_ref()
                        .is_some_and(|id| id != &delta.item_id)
                    || self.text.len() + delta.delta.len() > 24 * 1024
                {
                    return Err(Error::Protocol);
                }
                self.delta_item = Some(delta.item_id);
                self.text.push_str(&delta.delta);
                Ok(Progress::Delta {
                    bytes: delta.delta.len(),
                })
            }
            Notice::Completed(event) => {
                self.check(&event.thread_id, &event.turn.id)?;
                if !self.started || event.turn.status == Status::InProgress {
                    return Err(Error::Protocol);
                }
                if event.turn.status == Status::Completed {
                    let mut answer = None;
                    let mut matched_input = false;
                    if event.turn.error.is_some() {
                        return Err(Error::Protocol);
                    }
                    for item in &event.turn.items {
                        match item {
                            Item::UserMessage { id, content }
                                if !matched_input
                                    && valid_id(id)
                                    && matches!(content.as_slice(), [Input::Text { text }] if text == &self.disclosed_input) =>
                            {
                                matched_input = true;
                            }
                            Item::AgentMessage { id, text }
                                if answer.is_none()
                                    && valid_id(id)
                                    && !text.is_empty()
                                    && text.len() <= 24 * 1024 =>
                            {
                                answer = Some((id, text));
                            }
                            _ => return Err(Error::Protocol),
                        }
                    }
                    let (id, text) = answer.ok_or(Error::Protocol)?;
                    if !matched_input
                        || self
                            .delta_item
                            .as_ref()
                            .is_some_and(|seen| seen != id || self.text != *text)
                    {
                        return Err(Error::Protocol);
                    }
                }
                Ok(Progress::Finished(event.turn.status))
            }
        }
    }
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Launch the same deterministic binary in a one-shot, fresh-exec-shaped mode.
pub fn fresh_fixture_turn(executable: &Path, input: &str) -> Result<()> {
    if input.contains('\n') || input.len() > 48 * 1024 {
        return Err(Error::Denied);
    }
    let mut process = wire::Process::spawn(
        Command::new(executable)
            .arg("--fixture-exec")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let mut stdin = process.child.stdin.take().ok_or(Error::Closed)?;
    let stdout = process.child.stdout.take().ok_or(Error::Closed)?;
    let mut payload = input.as_bytes().to_vec();
    payload.push(b'\n');
    let (send, receive) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        let result = stdin
            .write_all(&payload)
            .map_err(Error::from)
            .and_then(|()| {
                drop(stdin);
                wire::read_frame(&mut BufReader::new(stdout))
            });
        let _ = send.send(result);
    })?;
    let result = receive
        .recv_timeout(TIMEOUT)
        .map_err(|_| Error::Timeout)??;
    if serde_json::from_slice::<Value>(&result).map_err(|_| Error::Protocol)?
        != json!({"type":"turn.completed"})
    {
        return Err(Error::Protocol);
    }
    Ok(())
}
