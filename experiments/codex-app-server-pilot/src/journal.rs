use crate::{valid_id, Admission, BindingKey, Error, Result, Status, TurnIds};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 512 * 1024;
const VERSION: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Pending,
    Unknown,
    Completed,
    Interrupted,
    Failed,
}

impl TryFrom<Status> for Outcome {
    type Error = Error;

    fn try_from(status: Status) -> Result<Self> {
        match status {
            Status::Completed => Ok(Self::Completed),
            Status::Interrupted => Ok(Self::Interrupted),
            Status::Failed => Ok(Self::Failed),
            Status::InProgress => Err(Error::Protocol),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    conversation: String,
    grant: u64,
    thread: String,
    turn: Option<String>,
    admission: Admission,
    outcome: Outcome,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    project: String,
    claims: Vec<Claim>,
}

pub(crate) struct Journal {
    file: PathBuf,
    record: Record,
    _lock: File,
}

impl Journal {
    pub(crate) fn project(&self) -> &str {
        &self.record.project
    }

    pub(crate) fn open(storage: &Path, project: &str, create: bool) -> Result<Self> {
        if !valid_id(project) {
            return Err(Error::Denied);
        }
        let lock = exclusive_lock(&storage.join("host.lock"), create)?;
        let file = storage.join("bindings.json");
        let record = if create {
            Record {
                version: VERSION,
                project: project.into(),
                claims: Vec::new(),
            }
        } else {
            let mut bytes = Vec::new();
            File::open(&file)?
                .take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(Error::Protocol);
            }
            serde_json::from_slice(&bytes).map_err(|_| Error::Protocol)?
        };
        if record.project != project {
            return Err(Error::Denied);
        }
        record.validate()?;
        let mut journal = Self {
            file,
            record,
            _lock: lock,
        };
        if create {
            journal.save(journal.record.clone())?;
        } else {
            // An app restart has no surviving grant or knowledge of work in flight.
            journal.abandon_pending()?;
        }
        Ok(journal)
    }

    pub(crate) fn latest_grant(&self, conversation: &str) -> Option<u64> {
        self.record
            .claims
            .iter()
            .rev()
            .find(|claim| claim.conversation == conversation)
            .map(|claim| claim.grant)
    }

    pub(crate) fn owns_thread(&self, thread: &str) -> bool {
        self.record
            .claims
            .iter()
            .any(|claim| claim.thread == thread)
    }

    pub(crate) fn claim(
        &mut self,
        conversation: &str,
        grant: u64,
        thread: &str,
        admission: Admission,
    ) -> Result<()> {
        let mut candidate = self.record.clone();
        candidate.claims.push(Claim {
            conversation: conversation.into(),
            grant,
            thread: thread.into(),
            admission,
            turn: None,
            outcome: Outcome::Pending,
        });
        self.save(candidate)
    }

    pub(crate) fn acknowledge(&mut self, ids: &TurnIds) -> Result<()> {
        let mut candidate = self.record.clone();
        let claim = pending(&mut candidate, &ids.thread_id)?;
        if claim.turn.is_some() {
            return Err(Error::Protocol);
        }
        claim.turn = Some(ids.turn_id.clone());
        self.save(candidate)
    }

    pub(crate) fn finish(&mut self, ids: &TurnIds, outcome: Outcome) -> Result<()> {
        let mut candidate = self.record.clone();
        let claim = pending(&mut candidate, &ids.thread_id)?;
        if claim.turn.as_deref() != Some(&ids.turn_id) || outcome == Outcome::Pending {
            return Err(Error::Protocol);
        }
        claim.outcome = outcome;
        self.save(candidate)
    }

    pub(crate) fn abandon_pending(&mut self) -> Result<()> {
        if self
            .record
            .claims
            .last()
            .is_none_or(|claim| claim.outcome != Outcome::Pending)
        {
            return Ok(());
        }
        let mut candidate = self.record.clone();
        candidate.claims.last_mut().ok_or(Error::Protocol)?.outcome = Outcome::Unknown;
        self.save(candidate)
    }

    pub(crate) fn uncertain_owner(&self, conversation: &str, ids: &TurnIds) -> Option<Admission> {
        self.record
            .claims
            .iter()
            .find(|claim| {
                claim.conversation == conversation
                    && claim.thread == ids.thread_id
                    && claim.turn.as_deref() == Some(&ids.turn_id)
                    && claim.outcome == Outcome::Unknown
            })
            .map(|claim| claim.admission)
    }

    pub(crate) fn recovery_keys(&self) -> Vec<BindingKey> {
        self.record
            .claims
            .iter()
            .filter_map(|claim| {
                let turn = claim
                    .turn
                    .as_ref()
                    .filter(|_| claim.outcome == Outcome::Unknown)?;
                Some(BindingKey {
                    project: self.record.project.clone(),
                    conversation: claim.conversation.clone(),
                    thread_id: claim.thread.clone(),
                    turn_id: turn.clone(),
                })
            })
            .collect()
    }

    fn save(&mut self, candidate: Record) -> Result<()> {
        candidate.validate()?;
        let data = serde_json::to_vec(&candidate).map_err(|_| Error::Protocol)?;
        if data.len() as u64 > MAX_BYTES {
            return Err(Error::Denied);
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Io)?
            .as_nanos();
        let staged = self.file.with_extension(format!("{nonce}.pending"));
        // The exclusive host lock serializes snapshot replacement.
        // A crash before replacement leaves the preceding committed snapshot authoritative.
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        output.write_all(&data)?;
        output.sync_all()?;
        drop(output);
        fs::rename(staged, &self.file)?;
        self.record = candidate;
        Ok(())
    }
}

fn pending<'a>(record: &'a mut Record, thread: &str) -> Result<&'a mut Claim> {
    record
        .claims
        .last_mut()
        .filter(|claim| claim.thread == thread && claim.outcome == Outcome::Pending)
        .ok_or(Error::Protocol)
}

impl Record {
    fn validate(&self) -> Result<()> {
        let mut generations = BTreeMap::new();
        let mut owners = BTreeMap::new();
        let mut latest_grants = BTreeMap::new();
        let mut turns = BTreeSet::new();
        if self.version != VERSION || !valid_id(&self.project) {
            return Err(Error::Protocol);
        }
        for (ordinal, claim) in self.claims.iter().enumerate() {
            if !valid_id(&claim.conversation)
                || !valid_id(&claim.thread)
                || claim.grant == 0
                || !claim.admission.allowed()
                || (claim.outcome == Outcome::Pending && ordinal + 1 != self.claims.len())
                || (claim.turn.is_none()
                    && !matches!(claim.outcome, Outcome::Pending | Outcome::Unknown))
            {
                return Err(Error::Protocol);
            }
            if let Some(turn) = &claim.turn {
                if !valid_id(turn) || !turns.insert((&claim.thread, turn)) {
                    return Err(Error::Protocol);
                }
            }
            let owner = (&claim.conversation, claim.grant, claim.admission);
            if owners
                .insert(&claim.thread, owner)
                .is_some_and(|old| old != owner)
                || latest_grants
                    .insert(&claim.conversation, claim.grant)
                    .is_some_and(|old| old > claim.grant)
            {
                return Err(Error::Protocol);
            }
            let entry = generations
                .entry((&claim.conversation, claim.grant))
                .or_insert((&claim.thread, 0, false));
            if entry.0 != &claim.thread || entry.1 >= 20 || entry.2 {
                return Err(Error::Protocol);
            }
            entry.1 += 1;
            entry.2 = claim.outcome != Outcome::Completed;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn exclusive_lock(path: &Path, create: bool) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(create)
        .share_mode(0)
        .open(path)?)
}

#[cfg(not(windows))]
fn exclusive_lock(_: &Path, _: bool) -> Result<File> {
    Err(Error::Io)
}
