use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::{storage_error, Result};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TraceActivity {
    ContextPinned { records: usize },
    Operation { operation: crate::conversation_rpc::NativeActivity },
    NativeTurn,
    ActivityLimited,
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
    TraceActivity::Issue { message: issue_message(code).into() }
}

pub(super) fn issue_message(code: &str) -> &'static str {
    match code {
        "conversation_native_provider_allowance" => "Codex reported a usage or billing limit. Check your provider account.",
        "conversation_native_provider_access" => "Codex restricted this account, workspace, or model. Check your provider access.",
        "conversation_native_provider_sandbox" => "Codex reported a workspace sandbox error. Check the Windows sandbox and the requested action before sending a new message.",
        "conversation_native_provider_context" => "Codex could not fit this turn in its context. Shorten the request or start a new Chat.",
        "conversation_native_provider_busy" => "Codex reported that the service or model is temporarily unavailable. Wait before starting a new turn.",
        "conversation_native_provider_failed" => "Codex reported a turn failure. Check the provider status and the requested action before sending a new message.",
        "conversation_native_provider_rejected" => "Codex rejected the request before starting the turn. Check the selected model and provider configuration.",
        "conversation_native_provider_interrupted" => "Codex reported that the turn was interrupted. Check for partial workspace changes before proceeding.",
        "conversation_native_provider_disconnected" => "The connection to Codex closed before a final turn event. Check the workspace for partial changes. DataForge did not retry the turn.",
        "conversation_native_provider_event" => "Codex sent an unexpected or invalid turn event. Check the installed Codex version and the workspace before starting a new turn.",
        "conversation_native_outcome_unknown" => "Codex did not confirm how this turn ended. Check the workspace for partial changes. DataForge did not retry the turn.",
        "audit_advisory_timeout" => "Codex did not finish within the time limit. Submit a new request if needed.",
        "audit_advisory_spawn" => "Codex could not start. Check the installation in AI Providers.",
        "audit_advisory_model_rerouted" => "Codex reported a model change. Review the model in AI Providers and authorize a new request.",
        "audit_advisory_provider_failed" => "Codex reported a failure. Check AI Providers before sending again.",
        "audit_advisory_invalid_response" => "The Codex response could not be verified. Check the installed CLI before sending again.",
        "plan_changed" | "plan_binding_invalid" | "plan_turn_unbound" => "The investigation changed. Review its current plan before sending again.",
        code if code.starts_with("conversation_scope_") || code.starts_with("conversation_grant_") =>
            "The conversation scope changed before launch. Review authorization before sending again.",
        _ => "The reply could not be validated. Review the selected sources and request before sending again.",
    }
}
