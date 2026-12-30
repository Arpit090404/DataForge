use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{db, error, investigation, now, storage_error, Result};

#[path = "conversation_context.rs"]
pub(super) mod context;
#[path = "conversation_preferences.rs"]
pub(super) mod preferences;
#[path = "conversation_provider.rs"]
pub(super) mod provider;
#[path = "conversation_native_tools.rs"]
pub(crate) mod native_tools;
#[path = "conversation_proposal.rs"]
pub(super) mod proposal;
#[path = "conversation_chart.rs"]
pub(super) mod chart;
#[path = "conversation_grants.rs"]
pub(super) mod grants;
#[path = "conversation_mentions.rs"]
pub(super) mod mentions;
#[path = "conversation_trace.rs"]
pub(super) mod trace;
#[path = "conversation_title.rs"]
pub(super) mod title;
#[path = "conversation_handoff.rs"]
pub(super) mod handoff;

const DEFAULT_TITLE: &str = "New conversation";
pub(crate) const MAX_CONVERSATIONS: i64 = 200;
const MAX_MESSAGES: i64 = 200;
const MAX_TITLE_BYTES: usize = 120;
const MAX_MESSAGE_BYTES: usize = 16 * 1024;

#[derive(Debug, Serialize)]
pub(super) struct ConversationSummary {
    configuration: Option<preferences::Configuration>,
    id: String,
    project_id: String,
    investigation_id: String,
    title: String,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Serialize)]
pub(super) struct ConversationDetail {
    #[serde(flatten)]
    summary: ConversationSummary,
    messages: Vec<ConversationMessage>,
    turns: Vec<ConversationTurn>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum MessageStatus {
    Saved,
}

#[derive(Debug, Serialize)]
struct ConversationMessage {
    id: String,
    conversation_id: String,
    turn_id: String,
    sequence: i64,
    schema_version: i64,
    role: MessageRole,
    status: MessageStatus,
    text: String,
    created_at: String,
    citations: Vec<context::Citation>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum TurnStatus {
    LocalOnly,
    Prepared,
    Running,
    CancelRequested,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
    OutcomeUnknown,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RequestOrigin {
    #[default]
    Analyst,
    PlanTool,
}

impl RequestOrigin {
    pub(crate) fn as_str(self) -> &'static str {
        match self { Self::Analyst => "analyst", Self::PlanTool => "plan_tool" }
    }
}

#[derive(Debug, Serialize)]
struct ConversationTurn {
    id: String,
    conversation_id: String,
    sequence: i64,
    schema_version: i64,
    status: TurnStatus,
    created_at: String,
    updated_at: String,
    request_origin: RequestOrigin,
    purpose: String,
    provider_model: Option<String>,
    reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    analysis_handoff: Option<handoff::Action>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trace: Vec<trace::TraceActivity>,
}

pub(crate) fn create_provider_choice_columns(conn: &Connection) -> Result<()> {
    let mut statement = conn.prepare("PRAGMA table_info(conversation_turns)").map_err(|_| storage_error())?;
    let columns = statement.query_map([], |row| row.get::<_, String>(1)).map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    if !columns.iter().any(|column| column == "provider_model") {
        conn.execute_batch("ALTER TABLE conversation_turns ADD COLUMN provider_model TEXT;
            ALTER TABLE conversation_turns ADD COLUMN reasoning_effort TEXT;").map_err(|_| storage_error())?;
    }
    Ok(())
}

pub(crate) fn create_lifecycle_columns(conn: &Connection) -> Result<()> {
    let columns = conn.prepare("PRAGMA table_info(conversation_turns)").map_err(|_| storage_error())?
        .query_map([], |r| r.get::<_,String>(1)).map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    if !columns.iter().any(|name| name == "request_origin") {
        conn.execute_batch("ALTER TABLE conversation_turns ADD COLUMN request_origin TEXT NOT NULL DEFAULT 'analyst'
            CHECK(request_origin IN ('analyst','plan_tool'));
            ALTER TABLE conversation_turns ADD COLUMN purpose TEXT NOT NULL DEFAULT 'ask'
            CHECK(purpose IN ('local_note','investigation_objective','ask','analyze','plan','step_proposal','progress','synthesis'));
            UPDATE conversation_turns SET purpose='local_note' WHERE status='local_only';
            UPDATE conversation_turns SET purpose=(SELECT purpose FROM investigation_plan_requests r WHERE r.turn_id=conversation_turns.id)
                WHERE EXISTS(SELECT 1 FROM investigation_plan_requests r WHERE r.turn_id=conversation_turns.id);")
            .map_err(|_| storage_error())?;
    }
    if !columns.iter().any(|name| name == "request_text") {
        conn.execute_batch("ALTER TABLE conversation_turns ADD COLUMN request_text TEXT
            CHECK(request_text IS NULL OR length(CAST(request_text AS BLOB)) <= 16384);
            ALTER TABLE conversation_turns ADD COLUMN payload_snapshot TEXT
            CHECK(payload_snapshot IS NULL OR length(CAST(payload_snapshot AS BLOB)) <= 49152)
            CHECK((request_text IS NULL AND payload_snapshot IS NULL) OR (request_text IS NOT NULL AND payload_snapshot IS NOT NULL));")
            .map_err(|_| storage_error())?;
    }
    let columns = conn.prepare("PRAGMA table_info(investigation_plans)").map_err(|_| storage_error())?
        .query_map([], |r| r.get::<_,String>(1)).map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    if !columns.iter().any(|name| name == "origin_turn_id") {
        conn.execute_batch("ALTER TABLE investigation_plans ADD COLUMN origin_turn_id TEXT REFERENCES conversation_turns(id);
            CREATE UNIQUE INDEX investigation_plan_origin_turn ON investigation_plans(origin_turn_id) WHERE origin_turn_id IS NOT NULL;")
            .map_err(|_| storage_error())?;
    }
    Ok(())
}

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_settings (
            project_id TEXT PRIMARY KEY REFERENCES project(id),
            investigation_id TEXT NOT NULL REFERENCES investigations(id)
        );
        CREATE TABLE IF NOT EXISTS conversations (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL REFERENCES project(id),
            investigation_id TEXT NOT NULL REFERENCES investigations(id),
            title TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS conversations_project_order
            ON conversations(project_id, updated_at DESC, id DESC);
        CREATE TABLE IF NOT EXISTS conversation_turns (
            id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            sequence INTEGER NOT NULL CHECK(sequence > 0),
            schema_version INTEGER NOT NULL DEFAULT 1,
            status TEXT NOT NULL CHECK(status IN (
                'local_only','prepared','running','cancel_requested','completed','failed',
                'cancelled','interrupted','outcome_unknown'
            )),
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(conversation_id, sequence),
            UNIQUE(conversation_id, id)
        );
        CREATE TABLE IF NOT EXISTS conversation_messages (
            id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            sequence INTEGER NOT NULL CHECK(sequence > 0),
            schema_version INTEGER NOT NULL DEFAULT 1,
            role TEXT NOT NULL CHECK(role IN ('user','assistant')),
            status TEXT NOT NULL CHECK(status = 'saved'),
            body TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE(conversation_id, sequence),
            FOREIGN KEY(conversation_id, turn_id)
                REFERENCES conversation_turns(conversation_id, id) ON DELETE CASCADE
        );",
    )
    .map_err(|_| storage_error())
}

fn connected(project: &Path, expected_project_id: &str) -> Result<Connection> {
    let conn = db(project)?;
    let project_id: String = conn
        .query_row("SELECT id FROM project LIMIT 1", [], |row| row.get(0))
        .map_err(|_| storage_error())?;
    if project_id != expected_project_id {
        return Err(error("project_changed", "The active project changed. Open the conversation again."));
    }
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(|_| storage_error())?;
    Ok(conn)
}

fn summary_from_row(row: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    Ok(ConversationSummary {
        configuration: row.get::<_, Option<String>>(6)?.zip(row.get(7)?)
            .map(|(model, effort)| preferences::Configuration { model, effort }),
        id: row.get(0)?,
        project_id: row.get(1)?,
        investigation_id: row.get(2)?,
        title: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn message_from_row(row: &Row<'_>) -> rusqlite::Result<ConversationMessage> {
    let role = match row.get::<_, String>(5)?.as_str() {
        "user" => MessageRole::User,
        "assistant" => MessageRole::Assistant,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let status = match row.get::<_, String>(6)?.as_str() {
        "saved" => MessageStatus::Saved,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(ConversationMessage {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        turn_id: row.get(2)?,
        sequence: row.get(3)?,
        schema_version: row.get(4)?,
        role,
        status,
        text: row.get(7)?,
        created_at: row.get(8)?,
        citations: Vec::new(),
    })
}

fn turn_from_row(row: &Row<'_>) -> rusqlite::Result<ConversationTurn> {
    let status = match row.get::<_, String>(4)?.as_str() {
        "local_only" => TurnStatus::LocalOnly,
        "prepared" => TurnStatus::Prepared,
        "running" => TurnStatus::Running,
        "cancel_requested" => TurnStatus::CancelRequested,
        "completed" => TurnStatus::Completed,
        "failed" => TurnStatus::Failed,
        "cancelled" => TurnStatus::Cancelled,
        "interrupted" => TurnStatus::Interrupted,
        "outcome_unknown" => TurnStatus::OutcomeUnknown,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(ConversationTurn {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        sequence: row.get(2)?,
        schema_version: row.get(3)?,
        status,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        request_origin: match row.get::<_,String>(7)?.as_str() {
            "analyst" => RequestOrigin::Analyst,
            "plan_tool" => RequestOrigin::PlanTool,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        purpose: row.get(8)?,
        trace: {
            let mut events = trace::decode(&row.get::<_, String>(9)?)?;
            if row.get::<_,bool>(14)? && !events.contains(&trace::TraceActivity::NativeTurn) {
                events.push(trace::TraceActivity::NativeTurn);
            }
            events
        },
        provider_model: row.get(10)?,
        reasoning_effort: row.get(11)?,
        analysis_handoff: row.get::<_, bool>(12)?.then(|| row.get(13).map(handoff::Action::new)).transpose()?,
    })
}

fn missing() -> crate::AppError {
    error("conversation_missing", "This conversation is not in the active project.")
}

fn summary(conn: &Connection, project_id: &str, id: &str) -> Result<ConversationSummary> {
    conn.query_row(
        "SELECT id, project_id, investigation_id, title, created_at, updated_at, chat_model, chat_effort
         FROM conversations WHERE project_id=?1 AND id=?2",
        params![project_id, id],
        summary_from_row,
    )
    .optional()
    .map_err(|_| storage_error())?
    .ok_or_else(missing)
}

fn detail(conn: &Connection, summary: ConversationSummary) -> Result<ConversationDetail> {
    let mut messages = conn
        .prepare(
            "SELECT id, conversation_id, turn_id, sequence, schema_version, role, status, body, created_at
             FROM conversation_messages WHERE conversation_id=?1 ORDER BY sequence",
        )
        .map_err(|_| storage_error())?;
    let mut messages = messages
        .query_map([&summary.id], message_from_row)
        .map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| storage_error())?;
    for message in &mut messages {
        if matches!(&message.role, MessageRole::Assistant) {
            message.citations = context::citations(conn, &summary.id, &message.turn_id, &message.text)?;
        }
    }
    let mut turns = conn
        .prepare(
            "SELECT t.id, t.conversation_id, t.sequence, t.schema_version, t.status, t.created_at, t.updated_at,
                t.request_origin, t.purpose, t.trace_json, t.provider_model, t.reasoning_effort,
                t.status='completed' AND t.purpose='ask' AND t.request_origin='analyst' AND NOT ?2
                    AND (a.kind IS NULL OR a.kind='analysis_needed')
                    AND EXISTS(SELECT 1 FROM conversation_messages m WHERE m.turn_id=t.id AND m.role='assistant')
                    AND NOT EXISTS(SELECT 1 FROM conversation_proposals p WHERE p.turn_id=t.id), a.reason,
                EXISTS(SELECT 1 FROM conversation_native_turns n WHERE n.turn_id=t.id)
             FROM conversation_turns t LEFT JOIN conversation_ask_outcomes a ON a.turn_id=t.id
             WHERE t.conversation_id=?1 ORDER BY t.sequence",
        )
        .map_err(|_| storage_error())?;
    let turns = turns
        .query_map(params![summary.id, investigation::plan::is_managed(conn, &summary.investigation_id)?], turn_from_row)
        .map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| storage_error())?;
    Ok(ConversationDetail { summary, messages, turns })
}

pub(super) fn list(project: &Path, project_id: &str) -> Result<Vec<ConversationSummary>> {
    let conn = connected(project, project_id)?;
    let mut stmt = conn.prepare(
        "SELECT id, project_id, investigation_id, title, created_at, updated_at, chat_model, chat_effort
         FROM conversations WHERE project_id=?1 ORDER BY updated_at DESC, id DESC",
    ).map_err(|_| storage_error())?;
    let rows = stmt.query_map([project_id], summary_from_row).map_err(|_| storage_error())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())
}

pub(super) fn open(project: &Path, project_id: &str, id: &str) -> Result<ConversationDetail> {
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction().map_err(|_| storage_error())?;
    detail(&tx, summary(&tx, project_id, id)?)
}

#[cfg(test)]
pub(super) fn create(project: &Path, project_id: &str) -> Result<ConversationDetail> {
    create_with_defaults(project, project_id, None)
}

pub(super) fn create_with_defaults(project: &Path, project_id: &str, defaults: Option<preferences::Configuration>) -> Result<ConversationDetail> {
    if let Some(value) = &defaults { value.validate()?; }
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM conversations WHERE project_id=?1",
        [project_id],
        |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if count >= MAX_CONVERSATIONS {
        return Err(error("conversation_limit", "This project has reached its conversation limit."));
    }
    let investigation_id: Option<String> = tx.query_row(
        "SELECT s.investigation_id FROM conversation_settings s
         JOIN investigations i ON i.id=s.investigation_id AND i.project_id=s.project_id
         WHERE s.project_id=?1",
        [project_id],
        |row| row.get(0),
    ).optional().map_err(|_| storage_error())?;
    let investigation_id = match investigation_id {
        Some(id) => id,
        None => {
            let id = investigation::insert(&tx, "Project conversations", "Record project questions and notes.")?;
            tx.execute(
                "INSERT INTO conversation_settings(project_id, investigation_id) VALUES(?1,?2)",
                params![project_id, id],
            ).map_err(|_| storage_error())?;
            id
        }
    };
    let id = Uuid::new_v4().to_string();
    let timestamp = now();
    tx.execute(
        "INSERT INTO conversations(id, project_id, investigation_id, title, created_at, updated_at, title_finalized, chat_model, chat_effort)
         VALUES(?1,?2,?3,?4,?5,?5,0,?6,?7)",
        params![id, project_id, investigation_id, DEFAULT_TITLE, timestamp,
            defaults.as_ref().map(|v| &v.model), defaults.as_ref().map(|v| &v.effort)],
    ).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(ConversationDetail {
        summary: ConversationSummary {
            configuration: defaults,
            id,
            project_id: project_id.to_owned(),
            investigation_id,
            title: DEFAULT_TITLE.to_owned(),
            created_at: timestamp.clone(),
            updated_at: timestamp,
        },
        messages: Vec::new(),
        turns: Vec::new(),
    })
}

pub(super) fn rename(project: &Path, project_id: &str, id: &str, title: &str) -> Result<ConversationSummary> {
    if title.chars().any(char::is_control) || title.trim().is_empty() || title.trim().len() > MAX_TITLE_BYTES {
        return Err(error("invalid_conversation_title", "Use a nonempty title of up to 120 UTF-8 bytes."));
    }
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    let updated = tx.execute(
        "UPDATE conversations SET title=?1, updated_at=?2, title_finalized=1 WHERE project_id=?3 AND id=?4",
        params![title.trim(), now(), project_id, id],
    ).map_err(|_| storage_error())?;
    if updated == 0 {
        return Err(missing());
    }
    let renamed = summary(&tx, project_id, id)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(renamed)
}

pub(super) fn delete(project: &Path, project_id: &str, id: &str) -> Result<()> {
    let conn = connected(project, project_id)?;
    if conn.query_row("SELECT EXISTS(SELECT 1 FROM investigation_plans WHERE conversation_id=?1)", [id], |row| row.get::<_, bool>(0))
        .map_err(|_| storage_error())? {
        return Err(error("plan_managed", "Planned conversations retain their plan and evidence history."));
    }
    let deleted = conn.execute(
        "DELETE FROM conversations WHERE project_id=?1 AND id=?2 AND NOT EXISTS (
            SELECT 1 FROM conversation_turns WHERE conversation_id=?2
              AND status IN ('prepared','running','cancel_requested'))",
        params![project_id, id],
    ).map_err(|_| storage_error())?;
    if deleted == 0 {
        summary(&conn, project_id, id)?;
        return Err(error("conversation_busy", "Stop the active Codex turn before deleting this conversation."));
    }
    Ok(())
}

fn validate_message(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > MAX_MESSAGE_BYTES
        || text.chars().any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
    {
        return Err(error("invalid_conversation_message", "Use a nonempty message of up to 16 KiB."));
    }
    Ok(())
}

/// Save the exact locally submitted objective and its one-turn attachment snapshot
/// in the same transaction as investigation creation. Selections remain available
/// for the next explicitly authorized plan request.
pub(crate) fn record_investigation_objective(tx: &rusqlite::Transaction<'_>, project_id: &str,
    id: &str, message_id: &str, text: &str) -> Result<()> {
    if !Uuid::parse_str(message_id).is_ok_and(|uuid| uuid.to_string() == message_id) {
        return Err(error("invalid_message_id", "Use a canonical message UUID."));
    }
    validate_message(text)?;
    summary(tx,project_id,id)?;
    let (count,running): (i64,bool) = tx.query_row("SELECT
        (SELECT COUNT(*) FROM conversation_messages WHERE conversation_id=?1),
        EXISTS(SELECT 1 FROM conversation_turns WHERE conversation_id=?1 AND status IN ('prepared','running','cancel_requested'))",
        [id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_| storage_error())?;
    if running { return Err(error("conversation_busy", "Wait for the active Codex turn to end before starting an investigation.")); }
    if count >= MAX_MESSAGES { return Err(error("conversation_message_limit", "This conversation has reached its message limit. Start a new conversation.")); }
    let collision: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM conversation_messages WHERE id=?1)
        OR EXISTS(SELECT 1 FROM conversation_turns WHERE id=?1)",[message_id],|r|r.get(0)).map_err(|_| storage_error())?;
    if collision { return Err(error("conversation_message_conflict", "That message ID is already in use.")); }
    let evidence = context::assemble_temporary(tx,project_id,id,24 * 1024)?;
    let timestamp = now();
    tx.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at,purpose)
        SELECT ?1,?2,COALESCE(MAX(sequence),0)+1,'local_only',?3,?3,'investigation_objective'
        FROM conversation_turns WHERE conversation_id=?2",params![message_id,id,timestamp]).map_err(|_| storage_error())?;
    tx.execute("INSERT INTO conversation_messages(id,conversation_id,turn_id,sequence,role,status,body,created_at)
        SELECT ?1,?2,?1,COALESCE(MAX(sequence),0)+1,'user','saved',?3,?4
        FROM conversation_messages WHERE conversation_id=?2",params![message_id,id,text,timestamp]).map_err(|_| storage_error())?;
    context::pin(tx,message_id,&evidence)?;
    tx.execute("UPDATE conversations SET updated_at=?1 WHERE project_id=?2 AND id=?3",
        params![timestamp,project_id,id]).map_err(|_| storage_error())?;
    Ok(())
}

pub(super) fn save_message(
    project: &Path, project_id: &str, id: &str, message_id: &str, text: &str,
) -> Result<ConversationDetail> {
    if !Uuid::parse_str(message_id).is_ok_and(|uuid| uuid.to_string() == message_id) {
        return Err(error("invalid_message_id", "Use a canonical message UUID."));
    }
    validate_message(text)?;
    let mut conn = connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| storage_error())?;
    let current = summary(&tx, project_id, id)?;
    let existing = tx.query_row(
        "SELECT conversation_id, body, role FROM conversation_messages WHERE id=?1",
        [message_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
    ).optional().map_err(|_| storage_error())?;
    if let Some((owner, body, role)) = existing {
        if owner != id || body != text || role != "user" {
            return Err(error("conversation_message_conflict", "That message ID is already in use."));
        }
        return detail(&tx, current);
    }
    let running: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversation_turns WHERE conversation_id=?1
                       AND status IN ('prepared','running','cancel_requested'))",
        [id], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if running {
        return Err(error("conversation_busy", "Wait for the active Codex turn to end before saving another message."));
    }
    let (count, last_sequence): (i64, i64) = tx.query_row(
        "SELECT COUNT(*), COALESCE(MAX(sequence), 0) FROM conversation_messages WHERE conversation_id=?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|_| storage_error())?;
    if count >= MAX_MESSAGES {
        return Err(error("conversation_message_limit", "This conversation has reached its message limit. Start a new conversation."));
    }
    let turn_id = Uuid::new_v4().to_string();
    let timestamp = now();
    let evidence = context::assemble_temporary(&tx, project_id, id, 24 * 1024)?;
    tx.execute(
        "INSERT INTO conversation_turns(id, conversation_id, sequence, status, created_at, updated_at,purpose)
         SELECT ?1,?2,COALESCE(MAX(sequence), 0) + 1,'local_only',?3,?3,'local_note'
         FROM conversation_turns WHERE conversation_id=?2",
        params![turn_id, id, timestamp],
    ).map_err(|_| storage_error())?;
    tx.execute(
        "INSERT INTO conversation_messages(id, conversation_id, turn_id, sequence, role, status, body, created_at)
         VALUES(?1,?2,?3,?4,'user','saved',?5,?6)",
        params![message_id, id, turn_id, last_sequence + 1, text, timestamp],
    ).map_err(|_| storage_error())?;
    context::pin(&tx, &turn_id, &evidence)?;
    context::clear_after_pin(&tx, id)?;
    tx.execute(
        "UPDATE conversations SET updated_at=?1 WHERE project_id=?2 AND id=?3",
        params![timestamp, project_id, id],
    ).map_err(|_| storage_error())?;
    let saved = detail(&tx, summary(&tx, project_id, id)?)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct ProjectFixture {
        root: PathBuf,
        path: PathBuf,
        id: String,
    }

    impl ProjectFixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("dataforge-chat-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let project = crate::create_project_inner("Study", root.to_str().unwrap()).unwrap().project;
            Self { root, path: PathBuf::from(project.path), id: project.id }
        }
    }

    impl Drop for ProjectFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn conversation_preferences_survive_reopen_without_leaking_between_chats() {
        let fixture = ProjectFixture::new();
        let choice = |model: &str, effort: &str| preferences::Configuration { model: model.into(), effort: effort.into() };
        let create_chat = |config| create_with_defaults(&fixture.path, &fixture.id, Some(config)).unwrap().summary.id;
        let first = create_chat(choice("one", "low"));
        let second = create_chat(choice("two", "high"));
        preferences::set(&fixture.path, &fixture.id, Some(&first), choice("selected", "medium")).unwrap();
        crate::open_project_inner(fixture.path.to_str().unwrap()).unwrap();
        let read = |id: &str| open(&fixture.path, &fixture.id, id).unwrap().summary.configuration.unwrap();
        let a = read(&first);
        let b = read(&second);
        assert_eq!((a.model.as_str(), a.effort.as_str()), ("selected", "medium"));
        assert_eq!((b.model.as_str(), b.effort.as_str()), ("two", "high"));
    }

    #[test]
    fn migrates_schema_15_and_reopens_ordered_local_messages() {
        let fixture = ProjectFixture::new();
        let old = investigation::create(&fixture.path, "Existing investigation", "Compare samples").unwrap();
        let conn = db(&fixture.path).unwrap();
        conn.execute_batch(
            "DROP TABLE investigation_syntheses; DROP TABLE investigation_recommendations; DROP TABLE conversation_proposals;
             DROP TABLE investigation_plan_requests; DROP TABLE investigation_plan_revisions;
             DROP TABLE investigation_plan_drafts; DROP TABLE investigation_plans;
             DROP TABLE conversation_messages; DROP TABLE conversation_turns;
             DROP TABLE conversations; DROP TABLE conversation_settings; PRAGMA user_version=15;",
        ).unwrap();
        drop(conn);
        crate::open_project_inner(fixture.path.to_str().unwrap()).unwrap();
        assert!(list(&fixture.path, &fixture.id).unwrap().is_empty());

        let chat = create(&fixture.path, &fixture.id).unwrap();
        let id = chat.summary.id;
        assert_eq!(chat.summary.title, DEFAULT_TITLE);
        let renamed = rename(&fixture.path, &fixture.id, &id, " Compare results ").unwrap();
        assert_eq!(renamed.title, "Compare results");
        let first = Uuid::new_v4().to_string();
        let second = Uuid::new_v4().to_string();
        let body = "Check the null counts.\n\nInspect the source.";
        save_message(&fixture.path, &fixture.id, &id, &first, body).unwrap();
        save_message(&fixture.path, &fixture.id, &id, &second, "Compare groups.").unwrap();

        crate::open_project_inner(fixture.path.to_str().unwrap()).unwrap();
        let reopened = open(&fixture.path, &fixture.id, &id).unwrap();
        let wire = serde_json::to_value(&reopened).unwrap();
        assert_eq!(wire["id"], id);
        assert_eq!(wire["title"], "Compare results");
        assert_eq!(wire["messages"][0]["id"], first);
        assert_eq!(wire["messages"][0]["text"], body);
        assert_eq!(wire["messages"][0]["role"], "user");
        assert_eq!(wire["messages"][0]["status"], "saved");
        assert_eq!(wire["messages"][0]["turn_id"], wire["turns"][0]["id"]);
        assert_eq!(wire["messages"][1]["id"], second);
        assert_eq!(wire["turns"][1]["status"], "local_only");
        assert_eq!(wire["turns"][1]["sequence"], 2);
        assert_eq!(wire["turns"][1]["schema_version"], 1);
        assert_eq!(list(&fixture.path, &fixture.id).unwrap()[0].id, id);
        assert!(investigation::get(&fixture.path, &old.summary.id).is_ok());
    }

    #[test]
    fn keeps_retries_idempotent_and_rejects_foreign_conversations() {
        let fixture = ProjectFixture::new();
        let other = ProjectFixture::new();
        let chat = create(&fixture.path, &fixture.id).unwrap();
        let sibling = create(&fixture.path, &fixture.id).unwrap();
        let id = &chat.summary.id;
        let message = Uuid::new_v4().to_string();
        save_message(&fixture.path, &fixture.id, id, &message, "Question").unwrap();
        let retry = save_message(&fixture.path, &fixture.id, id, &message, "Question").unwrap();
        assert_eq!(retry.messages.len(), 1);
        assert_eq!(retry.turns.len(), 1);
        assert_eq!(
            save_message(&fixture.path, &fixture.id, id, &message, "Changed").unwrap_err().code,
            "conversation_message_conflict"
        );
        assert_eq!(
            save_message(&fixture.path, &fixture.id, &sibling.summary.id, &message, "Question").unwrap_err().code,
            "conversation_message_conflict"
        );
        assert_eq!(open(&other.path, &other.id, id).unwrap_err().code, "conversation_missing");
        assert_eq!(delete(&fixture.path, &other.id, id).unwrap_err().code, "project_changed");
        assert!(open(&fixture.path, &fixture.id, id).is_ok());
    }

    #[test]
    fn deletes_only_the_selected_transcript_and_its_turns() {
        let fixture = ProjectFixture::new();
        let first = create(&fixture.path, &fixture.id).unwrap();
        let second = create(&fixture.path, &fixture.id).unwrap();
        let owner = &first.summary.investigation_id;
        assert_eq!(owner, &second.summary.investigation_id);
        for chat in [&first, &second] {
            save_message(&fixture.path, &fixture.id, &chat.summary.id, &Uuid::new_v4().to_string(), "Note").unwrap();
        }
        delete(&fixture.path, &fixture.id, &first.summary.id).unwrap();
        assert_eq!(open(&fixture.path, &fixture.id, &first.summary.id).unwrap_err().code, "conversation_missing");
        assert_eq!(open(&fixture.path, &fixture.id, &second.summary.id).unwrap().messages.len(), 1);
        let conn = db(&fixture.path).unwrap();
        let (messages, turns): (i64, i64) = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM conversation_messages), (SELECT COUNT(*) FROM conversation_turns)",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!((messages, turns), (1, 1));
        delete(&fixture.path, &fixture.id, &second.summary.id).unwrap();
        assert!(investigation::get(&fixture.path, owner).is_ok());
        assert_eq!(&create(&fixture.path, &fixture.id).unwrap().summary.investigation_id, owner);
    }

    #[test]
    fn rejects_invalid_input_and_rolls_back_failed_messages() {
        let fixture = ProjectFixture::new();
        let chat = create(&fixture.path, &fixture.id).unwrap();
        let id = &chat.summary.id;
        let message = Uuid::new_v4().to_string();
        assert_eq!(rename(&fixture.path, &fixture.id, id, &"é".repeat(61)).unwrap_err().code, "invalid_conversation_title");
        assert_eq!(save_message(&fixture.path, &fixture.id, id, "not-a-uuid", "Note").unwrap_err().code, "invalid_message_id");
        for invalid in [" ".to_owned(), "Bell\u{0007}".to_owned(), "é".repeat(MAX_MESSAGE_BYTES / 2 + 1)] {
            assert_eq!(
                save_message(&fixture.path, &fixture.id, id, &message, &invalid).unwrap_err().code,
                "invalid_conversation_message"
            );
        }
        db(&fixture.path).unwrap().execute_batch(
            "CREATE TRIGGER reject_test_message BEFORE INSERT ON conversation_messages
             BEGIN SELECT RAISE(ABORT, 'test only'); END;",
        ).unwrap();
        assert_eq!(save_message(&fixture.path, &fixture.id, id, &message, "Note").unwrap_err().code, "storage_error");
        let reopened = open(&fixture.path, &fixture.id, id).unwrap();
        assert!(reopened.turns.is_empty());
        assert!(reopened.messages.is_empty());
        assert_eq!(reopened.summary.updated_at, chat.summary.updated_at);
    }
}
