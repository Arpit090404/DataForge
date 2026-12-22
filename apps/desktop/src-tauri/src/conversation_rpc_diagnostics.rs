//! Opt-in, local diagnostics for the pinned Codex App Server protocol.
//!
//! Only schema names, structural summaries, and static caller labels reach disk.
//! Unexpected method names are fingerprinted because the provider can put
//! arbitrary text in that field.

use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_BYTES: u64 = 256 * 1024;
const FILE_NAME: &str = "codex-protocol.jsonl";
static FILE_LOCK: Mutex<()> = Mutex::new(());

// ServerNotification, ServerRequest, and the client methods used by DataForge
// from the installed Codex 0.177.3 experimental bindings.
const METHODS: &[&str] = &[
    "error", "thread/started", "thread/status/changed", "thread/readState/changed",
    "thread/archived", "thread/deleted", "thread/unarchived", "thread/closed", "thread/reverted",
    "skills/changed", "thread/name/updated", "thread/section/changed", "thread/attachment/updated",
    "thread/goal/updated", "thread/prediction/updated", "thread/goal/cleared", "thread/queue/changed",
    "project/changed", "thread/project/updated", "thread/environment/connected",
    "thread/environment/disconnected", "thread/settings/updated", "thread/tokenUsage/updated",
    "thread/sample/textDelta", "turn/started", "hook/started", "turn/completed", "hook/completed",
    "turn/diff/updated", "turn/plan/updated", "item/started", "item/autoApprovalReview/started",
    "item/autoApprovalReview/completed", "autoApprovalReview/strictReviewRequired", "item/completed",
    "rawResponseItem/completed", "rawResponse/completed", "item/agentMessage/delta", "item/plan/delta",
    "command/exec/outputDelta", "process/outputDelta", "thread/search/partial", "process/exited",
    "item/commandExecution/outputDelta", "item/commandExecution/terminalInteraction",
    "item/fileChange/outputDelta", "item/fileChange/patchUpdated", "serverRequest/resolved",
    "item/mcpToolCall/progress", "mcpServer/oauthLogin/completed", "mcpServer/startupStatus/updated",
    "mcpServer/event/stream/notification", "account/updated", "account/gatewayOAuth/changed",
    "account/rateLimits/updated", "app/list/updated", "remoteControl/status/changed",
    "externalAgentConfig/import/progress", "externalAgentConfig/import/completed", "fs/changed",
    "item/reasoning/summaryTextDelta", "item/reasoning/summaryPartAdded", "item/reasoning/textDelta",
    "thread/compacted", "model/rerouted", "model/verification", "modelProvider/authRecoveryStarted",
    "modelProvider/authRecoveryCompleted", "turn/moderationMetadata", "model/safetyBuffering/updated",
    "warning", "guardianWarning", "deprecationNotice", "configWarning", "fuzzyFileSearch/sessionUpdated",
    "fuzzyFileSearch/sessionCompleted", "thread/realtime/started", "thread/realtime/itemAdded",
    "thread/realtime/item/started", "thread/realtime/item/transcript/delta", "thread/realtime/item/completed",
    "thread/realtime/transcript/delta", "thread/realtime/transcript/done", "thread/realtime/outputAudio/delta",
    "thread/realtime/sdp", "thread/realtime/error", "thread/realtime/closed", "windows/worldWritableWarning",
    "windowsSandbox/setupCompleted", "account/login/completed",
    "item/commandExecution/requestApproval", "item/fileChange/requestApproval", "item/tool/requestUserInput",
    "mcpServer/elicitation/request", "item/permissions/requestApproval", "item/tool/call",
    "account/chatgptAuthTokens/refresh", "attestation/generate", "applyPatchApproval", "execCommandApproval",
    "initialize", "initialized", "config/read", "configRequirements/read", "account/read",
    "windowsSandbox/readiness", "model/list", "experimentalFeature/list", "thread/start", "thread/read",
    "thread/resume", "thread/queue/list", "thread/turns/list", "turn/start", "turn/interrupt",
    "mcpServerStatus/list",
];

const KEYS: &[&str] = &[
    "jsonrpc", "id", "method", "params", "result", "error", "threadId", "turnId", "itemId",
    "thread", "turn", "item", "items", "itemsView", "status", "type", "phase", "activeFlags",
    "delta", "text", "plan", "step", "explanation", "responseId", "usage", "usageMetadata",
    "requestId", "metadata", "codexErrorInfo", "willRetry", "code", "data", "message",
    "cwd", "availableDecisions", "approvalPolicy", "approvalsReviewer", "sandboxPolicy",
    "additionalPermissions", "networkApprovalContext", "grantRoot", "changes", "command",
    "authMode", "planType", "reason", "threadSettings", "modelProvider", "environmentId",
    "display", "moderated", "final_answer_moderation", "item_id", "presentation",
];

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn shape(value: &Value) -> Value {
    let Some(fields) = value.as_object() else { return json!(kind(value)); };
    let known: serde_json::Map<String, Value> = KEYS.iter().filter_map(|key| {
        fields.get(*key).map(|value| ((*key).to_owned(), json!(kind(value))))
    }).collect();
    json!({"fields":known,"otherFields":fields.len() - known.len()})
}

fn scope(value: Option<&Value>, expected: Option<&str>) -> &'static str {
    match (value, expected) {
        (None | Some(Value::Null), _) => "absent",
        (Some(Value::String(_)), None) => "unbound",
        (Some(Value::String(actual)), Some(expected)) if actual == expected => "matches",
        (Some(Value::String(_)), Some(_)) => "mismatch",
        _ => "invalid_type",
    }
}

fn fingerprint(method: &str) -> String {
    Sha256::digest(method.as_bytes())[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

fn frame_record(stage: &str, decision: &str, frame: &Value, expected_thread: Option<&str>, expected_turn: Option<&str>) -> Value {
    let method = frame.get("method").and_then(Value::as_str);
    let safe_method = method.filter(|name| METHODS.contains(name));
    let method_hash = method.filter(|_| safe_method.is_none()).map(fingerprint);
    let params = &frame["params"];
    let result = &frame["result"];
    let thread = params.get("threadId").or_else(|| params["thread"].get("id"))
        .or_else(|| result["thread"].get("id"));
    let turn = params.get("turnId").or_else(|| params["turn"].get("id"))
        .or_else(|| result["turn"].get("id"));
    let tag = |value: &Value, allowed: &[&str]| value.as_str().filter(|tag| allowed.contains(tag)).map(str::to_owned);
    let status = params.get("status").or_else(|| params["turn"].get("status"));
    let status_tag = status.and_then(|value| tag(value, &["inProgress", "completed", "interrupted", "failed"])
        .or_else(|| tag(&value["type"], &["active", "idle", "notLoaded", "systemError"])));
    let item_tag = tag(&params["item"]["type"], &["agentMessage", "userMessage", "reasoning", "plan",
        "commandExecution", "fileChange", "mcpToolCall", "dynamicToolCall", "contextCompaction", "custom_tool_call"]);
    json!({
        "stage": stage, "decision": decision,
        "direction": if decision == "sent" { "outgoing" } else { "incoming" },
        "method": safe_method, "unknownMethodFingerprint": method_hash,
        "statusTag":status_tag, "itemType":item_tag,
        "shape": shape(frame), "paramsShape": shape(params), "resultShape":shape(result),
        "errorShape":shape(&frame["error"]), "turnShape":shape(&params["turn"]),
        "itemShape":shape(&params["item"]), "statusShape":shape(&params["status"]),
        "threadScope":scope(thread, expected_thread), "turnScope":scope(turn, expected_turn),
    })
}

fn path() -> Option<PathBuf> {
    if env::var_os("DATAFORGE_CODEX_PROTOCOL_DIAGNOSTICS")?.as_os_str() != "1" { return None; }
    let root = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    root.is_absolute().then(|| root.join("dev.dataforge.desktop").join(FILE_NAME))
}

fn append(path: &std::path::Path, mut value: Value) -> std::io::Result<()> {
    let Ok(_guard) = FILE_LOCK.lock() else { return Ok(()); };
    value["version"] = json!(1);
    value["timeMs"] = json!(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis());
    let mut bytes = serde_json::to_vec(&value).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    if fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file()) { return Ok(()); }
    if bytes.len() as u64 > MAX_BYTES { return Ok(()); }
    let mut file = OpenOptions::new().append(true).create(true).open(path)?;
    if file.metadata()?.len().saturating_add(bytes.len() as u64) > MAX_BYTES {
        drop(file);
        fs::remove_file(path)?;
        file = OpenOptions::new().create_new(true).append(true).open(path)?;
    }
    file.write_all(&bytes)?;
    Ok(())
}

pub(super) fn record(stage: &'static str, decision: &'static str, frame: &Value, expected_thread: Option<&str>, expected_turn: Option<&str>) {
    if let Some(path) = path() {
        let _ = append(&path, frame_record(stage, decision, frame, expected_thread, expected_turn));
    }
}

pub(super) fn record_failure(stage: &'static str, reason: &'static str) {
    if let Some(path) = path() {
        let _ = append(&path, json!({"stage":stage,"decision":"failure","reason":reason}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_diagnostics_keeps_known_event_name_and_redacts_values_and_keys() {
        let frame = json!({"id":"secret-request","method":"item/commandExecution/requestApproval","params":{
            "threadId":"secret-thread","turnId":"wrong-turn","cwd":"C:\\secret-path",
            "secret-field":"secret-value","command":"secret-command"}
        });
        let line = frame_record("turn", "rejected", &frame, Some("secret-thread"), Some("right-turn"));
        assert_eq!(line["method"], "item/commandExecution/requestApproval");
        assert_eq!(line["threadScope"], "matches");
        assert_eq!(line["turnScope"], "mismatch");
        assert_eq!(line["paramsShape"]["otherFields"], 1);
        assert!(!line.to_string().contains("secret"));
        assert!(!line.to_string().contains("wrong-turn"));
    }

    #[test]
    fn protocol_diagnostics_hashes_unknown_names_and_bounds_writes() {
        let name = "provider/unknown-secret";
        let line = frame_record("turn", "ignored", &json!({"method":name}), None, None);
        assert!(line["method"].is_null());
        assert_eq!(line["unknownMethodFingerprint"], fingerprint(name));
        assert!(!line.to_string().contains(name));
        let path = env::temp_dir().join(format!("dataforge-diagnostics-test-{}.jsonl", uuid::Uuid::new_v4()));
        append(&path, line.clone()).unwrap();
        let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored["version"], 1);
        OpenOptions::new().write(true).open(&path).unwrap().set_len(MAX_BYTES).unwrap();
        append(&path, line).unwrap();
        assert!(fs::metadata(&path).unwrap().len() < MAX_BYTES);
        assert!(serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).is_ok());
        fs::remove_file(path).unwrap();
    }
}
