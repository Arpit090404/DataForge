use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::{storage_error, Result};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TraceActivity {
    ContextPinned { records: usize },
    ProviderStarted,
    ResponseReceived,
    ReasoningSummary { text: String },
    ProposalValidated { count: usize },
    PlanDraftValidated,
    RecommendationValidated,
    SynthesisValidated,
    Issue { message: String },
}

pub(crate) fn create_column(conn: &Connection) -> Result<()> {
    let present: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_turns')
        WHERE name='trace_json')", [], |row| row.get(0)).map_err(|_| storage_error())?;
    if !present {
        conn.execute_batch("ALTER TABLE conversation_turns ADD COLUMN trace_json TEXT NOT NULL DEFAULT '[]'
            CHECK(length(CAST(trace_json AS BLOB)) <= 16384);").map_err(|_| storage_error())?;
    }
    Ok(())
}

pub(super) fn decode(text: &str) -> rusqlite::Result<Vec<TraceActivity>> {
    serde_json::from_str(text).map_err(|_| rusqlite::Error::InvalidQuery)
}

pub(super) fn encode(events: &[TraceActivity]) -> Result<String> {
    serde_json::to_string(events).map_err(|_| storage_error())
}

pub(super) fn save_active(conn: &Connection, conversation_id: &str, turn: &str, events: &[TraceActivity]) -> Result<()> {
    conn.execute("UPDATE conversation_turns SET trace_json=?1 WHERE id=?2 AND conversation_id=?3
        AND status IN ('running','cancel_requested')", params![encode(events)?, turn, conversation_id])
        .map_err(|_| storage_error())?;
    Ok(())
}

pub(super) fn issue(code: &str) -> TraceActivity {
    let message = match code {
        "audit_advisory_timeout" => "Codex did not finish within the time limit. Submit a new request if needed.",
        "audit_advisory_spawn" => "Codex could not start. Check the installation in AI Providers.",
        "audit_advisory_model_rerouted" => "Codex reported a model change. Review the model in AI Providers and authorize a new request.",
        "audit_advisory_provider_failed" => "Codex reported a failure. Check AI Providers before sending again.",
        "audit_advisory_invalid_response" => "The Codex response could not be verified. Check the installed CLI before sending again.",
        "plan_changed" | "plan_binding_invalid" | "plan_turn_unbound" => "The investigation changed. Review its current plan before sending again.",
        code if code.starts_with("conversation_scope_") || code.starts_with("conversation_grant_") =>
            "The conversation scope changed before launch. Review authorization before sending again.",
        _ => "The reply could not be validated. Review the selected sources and request before sending again.",
    };
    TraceActivity::Issue { message: message.into() }
}
