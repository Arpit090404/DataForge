use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{connected, context, summary};
use crate::{error, storage_error, Result};

const MAX_REASON_BYTES: usize = 320;

#[derive(Debug, Serialize)]
pub(super) struct Action {
    schema_version: u32,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

impl Action {
    pub(super) fn new(reason: Option<String>) -> Self {
        Self { schema_version: 1, kind: "analysis_needed", reason }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnalysisNeeded {
    reason: String,
}

impl AnalysisNeeded {
    pub(super) fn reason(self) -> Option<String> {
        let reason = self.reason.trim();
        (!reason.is_empty() && self.reason.len() <= MAX_REASON_BYTES && !self.reason.chars().any(char::is_control))
            .then(|| reason.to_owned())
    }
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS conversation_ask_outcomes (
        turn_id TEXT PRIMARY KEY REFERENCES conversation_turns(id) ON DELETE CASCADE,
        schema_version INTEGER NOT NULL CHECK(schema_version=1),
        kind TEXT NOT NULL CHECK(kind IN ('answer','analysis_needed')),
        reason TEXT CHECK(reason IS NULL OR length(CAST(reason AS BLOB)) BETWEEN 1 AND 320),
        CHECK((kind='answer' AND reason IS NULL) OR (kind='analysis_needed' AND reason IS NOT NULL))
    );").map_err(|_| storage_error())
}

pub(super) fn save(conn: &Connection, turn: &str, reason: Option<&str>) -> Result<()> {
    conn.execute("INSERT INTO conversation_ask_outcomes (turn_id,schema_version,kind,reason) VALUES (?1,1,?2,?3)",
        params![turn, if reason.is_some() { "analysis_needed" } else { "answer" }, reason])
        .map(|_| ()).map_err(|_| storage_error())
}

#[derive(Debug, Serialize)]
pub(crate) struct Preview {
    pub(super) question: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) notice: Option<&'static str>,
}

pub(crate) fn resolve(project: &Path, project_id: &str, id: &str, turn: &str) -> Result<Preview> {
    let conn = connected(project, project_id)?;
    checked(&conn, project_id, id, turn)
}

pub(super) fn checked(conn: &Connection, project_id: &str, id: &str, turn: &str) -> Result<Preview> {
    let chat = summary(conn, project_id, id)?;
    if crate::investigation::plan::is_managed(conn, &chat.investigation_id)? {
        return Err(error("conversation_handoff_unavailable", "Use the accepted investigation plan for analytical requests."));
    }
    let question: String = conn.query_row(
        "SELECT q.body FROM conversation_turns t JOIN conversation_messages q ON q.turn_id=t.id
         LEFT JOIN conversation_ask_outcomes a ON a.turn_id=t.id
         WHERE t.id=?1 AND t.conversation_id=?2 AND t.status='completed' AND t.purpose='ask'
         AND t.request_origin='analyst' AND q.role='user' AND q.conversation_id=?2
         AND (a.kind IS NULL OR a.kind='analysis_needed')
         AND EXISTS(SELECT 1 FROM conversation_messages m WHERE m.turn_id=t.id AND m.role='assistant')
         AND NOT EXISTS(SELECT 1 FROM conversation_proposals p WHERE p.turn_id=t.id)",
        params![turn, id], |row| row.get(0),
    ).optional().map_err(|_| storage_error())?.ok_or_else(||
        error("conversation_handoff_unavailable", "This Ask reply has no Analyze handoff."))?;
    super::validate_message(&question)?;
    let notice = context::handoff_notice(conn, project_id, id, turn, &question)?;
    Ok(Preview { question, notice })
}
