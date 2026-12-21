mod journal;
mod scope;
mod wire;

pub use scope::{Evidence, Scope};
pub use wire::Status;

use journal::{Journal, Outcome};
use serde::{Deserialize, Serialize};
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admission {
    pub account: u64,
    pub policy: u64,
    pub native_subscription_allowed: bool,
}

impl Admission {
    fn allowed(self) -> bool {
        self.native_subscription_allowed && self.account != 0 && self.policy != 0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Started,
    Delta { bytes: usize },
    Finished(Status),
}

#[derive(Debug)]
pub struct Dispatch {
    project: String,
    conversation: String,
    pub thread_id: String,
    pub turn_id: String,
    pub request_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingKey {
    project: String,
    conversation: String,
    thread_id: String,
    turn_id: String,
}

impl Dispatch {
    pub fn key(&self) -> BindingKey {
        BindingKey {
            project: self.project.clone(),
            conversation: self.conversation.clone(),
            thread_id: self.thread_id.clone(),
            turn_id: self.turn_id.clone(),
        }
    }
}

struct Binding {
    id: String,
    retained: Scope,
    claims: u8,
    usable: bool,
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
    journal: Journal,
}

impl Project {
    pub fn create(fixture_executable: &Path, new_storage: &Path, project: &str) -> Result<Self> {
        if !valid_id(project) {
            return Err(Error::Denied);
        }
        std::fs::create_dir(new_storage)?;
        let provider = new_storage.join("provider");
        std::fs::create_dir(&provider)?;
        std::fs::write(provider.join("project.id"), project)?;
        Self::open(fixture_executable, new_storage, project, true)
    }

    pub fn reopen(fixture_executable: &Path, storage: &Path, project: &str) -> Result<Self> {
        Self::open(fixture_executable, storage, project, false)
    }

    fn open(
        fixture_executable: &Path,
        storage: &Path,
        project: &str,
        create: bool,
    ) -> Result<Self> {
        let executable = fixture_executable.canonicalize()?;
        let root = storage.canonicalize()?;
        let storage = root.join("provider");
        verify_provider_storage(&storage, project)?;
        let journal = Journal::open(&root, project, create)?;
        Ok(Self {
            executable,
            storage,
            connection: None,
            identity: None,
            threads: BTreeMap::new(),
            loaded: BTreeSet::new(),
            active: None,
            journal,
        })
    }

    pub fn warm_up(&mut self) -> Result<()> {
        self.connect().map(|_| ())
    }

    fn connect(&mut self) -> Result<&mut Connection> {
        if self.connection.is_none() {
            verify_provider_storage(&self.storage, self.journal.project())?;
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

    pub fn restart(&mut self) -> Result<()> {
        if let Some(active) = self.active.take() {
            self.invalidate(&active.conversation);
        }
        self.disconnect();
        self.journal.abandon_pending()
    }

    fn invalidate(&mut self, conversation: &str) {
        if let Some(binding) = self.threads.get_mut(conversation) {
            binding.usable = false;
        }
    }

    fn observe_admission(&mut self, admission: Admission) -> Result<()> {
        if self.identity.is_some_and(|previous| {
            previous.account != admission.account || previous.policy != admission.policy
        }) {
            self.threads
                .values_mut()
                .for_each(|binding| binding.usable = false);
            self.disconnect();
            self.identity = None;
        }
        if !admission.allowed() {
            return Err(Error::Denied);
        }
        self.identity = Some(admission);
        Ok(())
    }

    pub fn revoke(&mut self, conversation: &str) -> Result<()> {
        self.invalidate(conversation);
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.conversation == conversation)
        {
            self.restart()?;
        }
        Ok(())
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
        self.observe_admission(admission)?;

        let existing = self.threads.get(conversation);
        if existing.is_none()
            && self
                .journal
                .latest_grant(conversation)
                .is_some_and(|grant| scope.grant <= grant)
        {
            return Err(Error::ReviewRequired);
        }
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
        let result = self.attach(previous_id.as_deref().filter(|_| reuse));
        let thread_id = match result {
            Ok(id) => id,
            Err(error) => {
                self.invalidate(conversation);
                self.disconnect();
                return Err(error);
            }
        };
        if let Err(error) = self
            .journal
            .claim(conversation, scope.grant, &thread_id, admission)
        {
            self.invalidate(conversation);
            self.disconnect();
            return Err(error);
        }
        self.threads.insert(
            conversation.into(),
            Binding {
                id: thread_id.clone(),
                retained: scope,
                claims,
                usable: false,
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
                let _ = self.restart();
                return Err(Error::OutcomeUnknown);
            }
        };
        let ids = TurnIds {
            thread_id: thread_id.clone(),
            turn_id: reply.turn.id,
        };
        if reply.turn.status != Status::InProgress
            || !valid_id(&ids.turn_id)
            || reply.turn.error.is_some()
            || self.journal.acknowledge(&ids).is_err()
        {
            let _ = self.restart();
            return Err(Error::OutcomeUnknown);
        }
        let turn_id = ids.turn_id.clone();
        self.active = Some(Active {
            conversation: conversation.into(),
            ids,
            early: early.into(),
            deadline: Instant::now() + TIMEOUT,
            started: false,
            stop_requested: false,
            delta_item: None,
            text: String::new(),
            disclosed_input: text,
        });
        Ok(Dispatch {
            project: self.journal.project().into(),
            conversation: conversation.into(),
            thread_id,
            turn_id,
            request_bytes,
        })
    }

    fn attach(&mut self, previous_id: Option<&str>) -> Result<String> {
        if let Some(id) = previous_id {
            let (read, notices): (ThreadResult, _) = self
                .connect()?
                .call("thread/read", json!({"threadId":id,"includeTurns":false}))?;
            if read.thread.id != id
                || !read.thread.turns.is_empty()
                || !notices.is_empty()
                || !read.fixture_resume.is_some_and(|state| state.safe())
            {
                return Err(Error::ReviewRequired);
            }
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
                    "ephemeral":false,"approvalPolicy":"never","sandbox":"read-only","dynamicTools":[]
                }),
            )?,
        };
        let id = reply.thread.id;
        if !valid_id(&id)
            || !notices.is_empty()
            || !reply.thread.turns.is_empty()
            || !reply
                .fixture_policy
                .is_some_and(|policy| policy.restricted())
            || previous_id.is_some_and(|expected| expected != id)
            || (previous_id.is_none() && self.journal.owns_thread(&id))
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
                let outcome = Outcome::try_from(status)?;
                if self.journal.finish(&active.ids, outcome).is_err() {
                    let _ = self.restart();
                    return Err(Error::OutcomeUnknown);
                }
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
                let _ = self.restart();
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
                let _ = self.restart();
                Err(Error::OutcomeUnknown)
            }
        }
    }

    pub fn recovery_keys(&self) -> Vec<BindingKey> {
        self.journal.recovery_keys()
    }

    /// Read only the known uncertain turn. Even a completed provider status does
    /// not establish a valid DataForge answer or make that generation reusable.
    pub fn reconcile(
        &mut self,
        conversation: &str,
        binding: &BindingKey,
        admit: impl FnOnce() -> Result<Admission>,
    ) -> Result<Option<Status>> {
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        if binding.project != self.journal.project() || binding.conversation != conversation {
            return Ok(None);
        }
        let ids = TurnIds {
            thread_id: binding.thread_id.clone(),
            turn_id: binding.turn_id.clone(),
        };
        let Some(owner) = self.journal.uncertain_owner(conversation, &ids) else {
            return Ok(None);
        };
        let admission = admit()?;
        self.observe_admission(admission)?;
        if admission != owner {
            return Err(Error::Denied);
        }
        let TurnIds { thread_id, turn_id } = ids;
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

fn verify_provider_storage(storage: &Path, project: &str) -> Result<()> {
    use std::io::Read;
    if !storage.is_dir() || storage.canonicalize()? != storage {
        return Err(Error::Denied);
    }
    let mut owner = Vec::new();
    std::fs::File::open(storage.join("project.id"))?
        .take(129)
        .read_to_end(&mut owner)?;
    if owner != project.as_bytes() {
        return Err(Error::Denied);
    }
    Ok(())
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
