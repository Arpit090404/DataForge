//! Diagnostic classification of the 87 notifications exported by Codex App Server 0.172.0.
//! This list names diagnostics. Request and turn validation decide acceptance separately.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{valid_id, Result, RpcError};

pub(super) enum Inbound<'a> {
    Reply,
    Notification(&'a str),
    ServerRequest,
    Invalid,
}

pub(super) fn inbound(frame: &Value) -> Inbound<'_> {
    let Some(fields) = frame.as_object() else { return Inbound::Invalid };
    if fields.get("jsonrpc").is_some_and(|version| version != "2.0") {
        return Inbound::Invalid;
    }
    match (fields.get("method"), fields.contains_key("id")) {
        (None, true) => Inbound::Reply,
        (Some(method), has_id) if !fields.contains_key("result") && !fields.contains_key("error") => {
            let Some(method) = method.as_str().filter(|value| !value.is_empty()) else {
                return Inbound::Invalid;
            };
            if has_id { Inbound::ServerRequest } else { Inbound::Notification(method) }
        }
        _ => Inbound::Invalid,
    }
}

pub(super) fn global_information(method: &str, params: &Value) -> bool {
    matches!(method, "account/rateLimits/updated" | "configWarning" | "deprecationNotice")
        && params.as_object().is_some_and(|fields| {
            !fields.contains_key("threadId") && !fields.contains_key("turnId")
        })
}

pub(super) fn thread_information(method: &str, params: &Value, thread: &str) -> bool {
    if params["threadId"] != thread || params.get("turnId").is_some() { return false; }
    match method {
        "thread/readState/changed" => {
            let state = &params["readState"];
            let position = &state["firstUnread"];
            // An unread receipt may point to an older turn of this thread.
            valid_id(&state["revision"]).is_ok() && (position.is_null()
                || position["type"] == "threadStart"
                || (position["type"] == "turn" && valid_id(&position["turnId"]).is_ok()))
        }
        "thread/name/updated" => params["threadName"].is_null() || params["threadName"].is_string(),
        "thread/section/changed" => params.get("sectionId")
            .is_some_and(|section| section.is_null() || valid_id(section).is_ok()),
        _ => false,
    }
}

// The public envelope leaves metadata opaque. The pinned Responses implementation
// documents the inline hint and consumes the nested final-answer decision.
pub(super) fn moderation_target(metadata: &Value) -> Result<Option<&str>> {
    let fields = metadata.as_object().ok_or(RpcError::Protocol)?;
    if fields.is_empty() || fields.keys().any(|key| !matches!(key.as_str(), "presentation" | "final_answer_moderation"))
        || fields.get("presentation").is_some_and(|value| value != "inline")
    {
        return Err(RpcError::Protocol);
    }
    let Some(marker) = fields.get("final_answer_moderation") else { return Ok(None); };
    let marker_fields = marker.as_object().ok_or(RpcError::Protocol)?;
    if marker["moderated"] != false || !marker["display"].is_null()
        || marker_fields.keys().any(|key| !matches!(key.as_str(), "item_id" | "moderated" | "display"))
    {
        return Err(RpcError::Protocol);
    }
    valid_id(&marker["item_id"]).map(Some)
}

const INFORMATIONAL: &[&str] = &[
    "account/rateLimits/updated",
    "deprecationNotice",
    "configWarning",
    "warning",
    "thread/readState/changed",
    "thread/name/updated",
    "thread/section/changed",
    "thread/tokenUsage/updated",
    "item/reasoning/summaryTextDelta",
    "item/reasoning/summaryPartAdded",
    "item/reasoning/textDelta",
    "thread/search/partial",
    "fuzzyFileSearch/sessionUpdated",
    "fuzzyFileSearch/sessionCompleted",
];

const LIFECYCLE: &[&str] = &[
    "error",
    "thread/started",
    "thread/status/changed",
    "thread/archived",
    "thread/deleted",
    "thread/unarchived",
    "thread/closed",
    "thread/reverted",
    "thread/queue/changed",
    "thread/compacted",
    "turn/started",
    "turn/completed",
    "item/started",
    "item/completed",
    "item/agentMessage/delta",
    "turn/plan/updated",
    "item/plan/delta",
    "thread/realtime/started",
    "thread/realtime/itemAdded",
    "thread/realtime/item/started",
    "thread/realtime/item/transcript/delta",
    "thread/realtime/item/completed",
    "thread/realtime/transcript/delta",
    "thread/realtime/transcript/done",
    "thread/realtime/outputAudio/delta",
    "thread/realtime/sdp",
    "thread/realtime/error",
    "thread/realtime/closed",
];

const SECURITY: &[&str] = &[
    "skills/changed",
    "thread/attachment/updated",
    "thread/goal/updated",
    "thread/prediction/updated",
    "thread/goal/cleared",
    "project/changed",
    "thread/project/updated",
    "thread/environment/connected",
    "thread/environment/disconnected",
    "thread/settings/updated",
    "hook/started",
    "hook/completed",
    "turn/diff/updated",
    "item/autoApprovalReview/started",
    "item/autoApprovalReview/completed",
    "autoApprovalReview/strictReviewRequired",
    "command/exec/outputDelta",
    "process/outputDelta",
    "process/exited",
    "item/commandExecution/outputDelta",
    "item/commandExecution/terminalInteraction",
    "item/fileChange/outputDelta",
    "item/fileChange/patchUpdated",
    "serverRequest/resolved",
    "item/mcpToolCall/progress",
    "mcpServer/oauthLogin/completed",
    "mcpServer/startupStatus/updated",
    "mcpServer/event/stream/notification",
    "account/updated",
    "account/gatewayOAuth/changed",
    "app/list/updated",
    "remoteControl/status/changed",
    "externalAgentConfig/import/progress",
    "externalAgentConfig/import/completed",
    "fs/changed",
    "model/rerouted",
    "model/verification",
    "modelProvider/authRecoveryStarted",
    "modelProvider/authRecoveryCompleted",
    "turn/moderationMetadata",
    "model/safetyBuffering/updated",
    "guardianWarning",
    "windows/worldWritableWarning",
    "windowsSandbox/setupCompleted",
    "account/login/completed",
];

// Generated as payload schemas, but omitted from the public notification union.
const INTERNAL: &[&str] = &["rawResponseItem/completed", "rawResponse/completed"];

const SERVER_REQUESTS: &[&str] = &[
    "item/commandExecution/requestApproval", "item/fileChange/requestApproval",
    "item/tool/requestUserInput", "mcpServer/elicitation/request",
    "item/permissions/requestApproval", "item/tool/call", "account/chatgptAuthTokens/refresh",
    "attestation/generate", "applyPatchApproval", "execCommandApproval",
];

fn known(method: &str) -> Option<&'static str> {
    if SERVER_REQUESTS.contains(&method) { Some("server-request") }
    else if INFORMATIONAL.contains(&method) { Some("informational") }
    else if LIFECYCLE.contains(&method) { Some("lifecycle-critical") }
    else if SECURITY.contains(&method) || INTERNAL.contains(&method) { Some("security-sensitive") }
    else { None }
}

pub(super) fn describe(frame: &Value) -> String {
    let Some(method) = frame["method"].as_str() else {
        return "method=missing-or-invalid".to_owned();
    };
    let name = match known(method) {
        Some(category) => format!("method={method} category={category}"),
        None => {
            let digest = Sha256::digest(method.as_bytes());
            let fingerprint = digest[..8].iter().map(|byte| format!("{byte:02x}")).collect::<String>();
            format!("method=unrecognized fingerprint={fingerprint}")
        }
    };
    let request = frame.get("id").is_some();
    format!("{name} has_request_id={request}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn diagnoses_known_methods_and_redacts_untrusted_fields() {
        let description = describe(&json!({
            "method":"mcpServer/startupStatus/updated",
            "id":"private-request", "params":{"name":"private-server"},
        }));
        assert_eq!(description, "method=mcpServer/startupStatus/updated category=security-sensitive has_request_id=true");
        let frame = json!({"method":"private-method\n".repeat(500), "params":{"secret":"private-content"}});
        let description = describe(&frame);
        assert!(description.starts_with("method=unrecognized fingerprint="));
        assert!(description.len() < 96);
        assert!(!description.contains("private"));
        assert_eq!(description, describe(&frame));
    }

    #[test]
    fn distinguishes_notifications_requests_and_mixed_frames() {
        let params = json!({"threadId":"thread-1","readState":{"revision":"r1"}});
        assert!(matches!(inbound(&json!({"method":"thread/readState/changed","params":params})),
            Inbound::Notification("thread/readState/changed")));
        assert!(matches!(inbound(&json!({"method":"thread/readState/changed","id":42,"params":params})),
            Inbound::ServerRequest));
        assert!(matches!(inbound(&json!({"method":"thread/readState/changed","result":{}})),
            Inbound::Invalid));
        assert!(matches!(inbound(&json!({"jsonrpc":"2.0","id":42,"result":{}})), Inbound::Reply));
    }
}
