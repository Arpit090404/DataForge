use super::*;
use crate::conversation_rpc::{AppServer, TurnOutcome};
use std::{collections::VecDeque, ops::Range, sync::OnceLock};

// The accepted exec route is the default until native lifecycle acceptance.
// Explicit selection stays fixed for the lifetime of the desktop process.
pub(super) fn selected() -> bool {
    static NATIVE: OnceLock<bool> = OnceLock::new();
    *NATIVE.get_or_init(|| {
        std::env::var("DATAFORGE_CODEX_CHAT_TRANSPORT").is_ok_and(|value| value == "app-server")
    })
}

#[derive(Debug)]
pub(super) struct Disclosure {
    pub(super) history: Range<usize>,
    pub(super) latest: String,
    pub(super) complete_history: bool,
}

#[derive(PartialEq, Eq)]
struct Scope {
    grant: String,
    evidence: [u8; 32],
}

struct Session {
    project: PathBuf,
    project_id: String,
    conversation: String,
    scope: Option<Scope>,
    identity: ConversationIdentity,
    model: String,
    thread_id: String,
    expected_history: [u8; 32],
    server: AppServer,
    _scratch: Scratch,
}

const MAX_IDLE_SESSIONS: usize = 4;
static IDLE: Mutex<VecDeque<Session>> = Mutex::new(VecDeque::new());

pub(super) struct Retained(Session);

pub(super) fn retire_all() -> Result<()> {
    let sessions = std::mem::take(&mut *IDLE.lock().map_err(|_| storage_error())?);
    drop(sessions);
    Ok(())
}

pub(super) fn retire(project: &Path, conversation: &str) -> Result<()> {
    let mut idle = IDLE.lock().map_err(|_| storage_error())?;
    if let Some(index) = idle
        .iter()
        .position(|session| session.project == project && session.conversation == conversation)
    {
        let session = idle.remove(index);
        drop(idle);
        drop(session);
    }
    Ok(())
}

pub(super) fn retain_identity(identity: &ConversationIdentity) -> Result<()> {
    let mut idle = IDLE.lock().map_err(|_| storage_error())?;
    let (kept, retired) = std::mem::take(&mut *idle)
        .into_iter()
        .partition::<VecDeque<_>, _>(|session| &session.identity == identity);
    *idle = kept;
    drop(idle);
    drop(retired);
    Ok(())
}

pub(super) fn remember(session: Option<Retained>) -> Result<()> {
    let Some(Retained(session)) = session else {
        return Ok(());
    };
    let mut idle = IDLE.lock().map_err(|_| storage_error())?;
    let evicted = (idle.len() == MAX_IDLE_SESSIONS).then(|| idle.pop_front());
    idle.push_back(session);
    drop(idle);
    drop(evicted);
    Ok(())
}

pub(super) fn home(project: &Path) -> Result<PathBuf> {
    let home = fs::canonicalize(project)
        .map_err(|_| storage_error())?
        .join(".dataforge-codex");
    if fs::canonicalize(&home).ok().as_ref() != Some(&home) || !home.is_dir() {
        return Err(error("conversation_native_home",
            "This project needs its own authenticated Codex home in .dataforge-codex to use App Server."));
    }
    Ok(home)
}

pub(crate) fn create_native_tables(conn: &rusqlite::Connection) -> Result<()> {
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

fn scope(grant: &Grant, disclosure: &Disclosure) -> Option<Scope> {
    let scoped = grant.scoped.as_ref()?;
    if !disclosure.complete_history
        || grant.mode != ReplyMode::Ask
        || grant.request_origin != RequestOrigin::Analyst
        || grant.replace
        || disclosure.latest
            != quoted_section(
                "Latest user message",
                &mentions::display_history(&grant.text),
            )
    {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(scoped.evidence_digest.as_bytes());
    hash.update(grant.evidence.markdown.as_bytes());
    Some(Scope {
        grant: scoped.grant_id.clone(),
        evidence: hash.finalize().into(),
    })
}

fn history_after(previous: &[u8], question: &str, answer: &str) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(previous);
    digest.update(quoted_section("User", &mentions::display_history(question)));
    digest.update(quoted_section(
        "Assistant",
        &mentions::display_history(answer),
    ));
    digest.finalize().into()
}

fn retained_context_matches(
    retained: Option<&Scope>,
    reviewed: Option<&Scope>,
    expected_history: [u8; 32],
    reviewed_history: [u8; 32],
) -> bool {
    reviewed.is_some() && retained == reviewed && expected_history == reviewed_history
}

pub(super) fn run(
    grant: &Grant,
    diagnostic: &codex::Diagnostic,
    scratch: Scratch,
    disclosure: Disclosure,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(stream::Progress),
) -> Result<(String, Option<Retained>)> {
    let home = home(&grant.project)?;
    let identity = codex::chat_admission(diagnostic, &grant.model, &grant.effort)?;
    let scope = scope(grant, &disclosure);
    let earlier = grant
        .markdown
        .get(disclosure.history.clone())
        .ok_or_else(storage_error)?;
    let history_hash: [u8; 32] = Sha256::digest(earlier.as_bytes()).into();
    let candidate = {
        let mut idle = IDLE.lock().map_err(|_| storage_error())?;
        let index = idle.iter().position(|session| {
            session.project == grant.project
                && session.project_id == grant.project_id
                && session.conversation == grant.conversation_id
        });
        index.and_then(|index| idle.remove(index))
    };
    let usable = candidate.filter(|session| {
        retained_context_matches(
            session.scope.as_ref(),
            scope.as_ref(),
            session.expected_history,
            history_hash,
        ) && session.identity == identity
            && session.model == grant.model
    });
    let (mut session, wire) = match usable {
        Some(mut session) => {
            codex::verify_chat_app_server(
                &mut session.server,
                diagnostic,
                &grant.model,
                &grant.effort,
                &home,
            )?;
            (session, disclosure.latest.as_str())
        }
        None => {
            let mut server = codex::open_chat_app_server(
                diagnostic,
                &grant.model,
                &grant.effort,
                &scratch.0,
                &home,
            )?;
            // Only attach owned new threads. A dead child never triggers a
            // native resume or a retry after an uncertain start.
            let thread = server
                .thread(None, &grant.model)
                .map_err(|_| provider_error())?;
            (
                Session {
                    project: grant.project.clone(),
                    project_id: grant.project_id.clone(),
                    conversation: grant.conversation_id.clone(),
                    scope,
                    identity,
                    model: grant.model.clone(),
                    thread_id: thread.id,
                    expected_history: history_hash,
                    server,
                    _scratch: scratch,
                },
                grant.markdown.as_str(),
            )
        }
    };
    progress(stream::Progress::Connected);
    if cancel.load(Ordering::Acquire) {
        return Err(error(
            "audit_advisory_cancelled",
            "The Codex turn was stopped.",
        ));
    }
    let token = grant.token.to_string();
    let conn = connected(&grant.project, &grant.project_id)?;
    let wire_digest = Sha256::digest(wire.as_bytes());
    // Opening or checking a child can take several seconds. Repeat the same
    // late scope/source check after those RPCs and before submitting text.
    if let Some(scoped) = &grant.scoped {
        super::super::grants::prelaunch_check(
            &scoped.session,
            &grant.conversation_id,
            &scoped.grant_id,
            &token,
            &grant.markdown,
        )?;
    }
    conn.execute(
        "INSERT INTO conversation_native_turns
        (turn_id,thread_id,harness,account_digest,wire_digest) VALUES (?1,?2,?3,?4,?5)",
        params![
            token,
            session.thread_id,
            session.identity.harness,
            &session.identity.account[..],
            &wire_digest[..]
        ],
    )
    .map_err(|_| storage_error())?;
    let outcome = session
        .server
        .turn_with_progress(&session.thread_id, wire, cancel, || {
            progress(stream::Progress::Reviewing)
        })
        .map_err(|_| provider_error())?;
    match outcome {
        TurnOutcome::Completed {
            turn_id,
            text,
            history_digest,
        } => {
            conn.execute(
                "UPDATE conversation_native_turns SET native_turn_id=?1,history_digest=?2
                WHERE turn_id=?3 AND native_turn_id IS NULL",
                params![turn_id, &history_digest[..], token],
            )
            .map_err(|_| storage_error())?;
            progress(stream::Progress::ResponseReceived);
            let keep = session.scope.is_some()
                && session.server.can_retain_answer_only()
                && mentions::display_history(&text) == text
                && !cancel.load(Ordering::Acquire);
            session.expected_history = history_after(earlier.as_bytes(), &grant.text, &text);
            Ok((text, keep.then_some(Retained(session))))
        }
        TurnOutcome::Cancelled => Err(error(
            "audit_advisory_cancelled",
            "The Codex turn was stopped.",
        )),
        TurnOutcome::Failed => Err(error(
            "audit_advisory_provider_failed",
            "Codex reported a failed turn.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_retention_requires_the_same_grant_evidence_and_entire_reviewed_transcript() {
        let recorded = Scope {
            grant: "first".into(),
            evidence: [1; 32],
        };
        let changed_grant = Scope {
            grant: "second".into(),
            evidence: [1; 32],
        };
        let changed_source = Scope {
            grant: "first".into(),
            evidence: [2; 32],
        };
        let prior = b"## User\n\n    Hello\n\n";
        let expected = history_after(prior, "fixture question", "fixture answer");
        let exact = [
            prior.as_slice(),
            b"## User\n\n    fixture question\n\n",
            b"## Assistant\n\n    fixture answer\n\n",
        ]
        .concat();
        let reviewed: [u8; 32] = Sha256::digest(exact).into();
        assert!(retained_context_matches(
            Some(&recorded),
            Some(&recorded),
            expected,
            reviewed
        ));
        assert!(!retained_context_matches(
            Some(&recorded),
            None,
            expected,
            reviewed
        ));
        assert!(!retained_context_matches(
            Some(&recorded),
            Some(&changed_grant),
            expected,
            reviewed
        ));
        assert!(!retained_context_matches(
            Some(&recorded),
            Some(&changed_source),
            expected,
            reviewed
        ));
        assert!(!retained_context_matches(
            Some(&recorded),
            Some(&recorded),
            expected,
            history_after(b"", "fixture question", "fixture answer")
        ));
    }

    #[test]
    fn native_turn_binding_does_not_alias_a_second_host_turn() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
            CREATE TABLE conversation_turns(id TEXT PRIMARY KEY);
            INSERT INTO conversation_turns VALUES ('first'),('second');",
        )
        .unwrap();
        create_native_tables(&conn).unwrap();
        let bind = |host| {
            conn.execute(
                "INSERT INTO conversation_native_turns
            (turn_id,thread_id,native_turn_id,harness,account_digest,wire_digest)
            VALUES (?1,'thread','provider-turn','harness',zeroblob(32),zeroblob(32))",
                [host],
            )
        };
        bind("first").unwrap();
        assert!(bind("second").is_err());
    }
}
