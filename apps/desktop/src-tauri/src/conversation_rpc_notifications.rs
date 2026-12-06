//! Message envelopes and the notification policies used by the Chat adapter.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::valid_id;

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

pub(super) const PRESENTATION: &[&str] = &[
    "thread/readState/changed", "thread/name/updated", "thread/section/changed",
];

pub(super) fn thread_information(method: &str, params: &Value, thread: &str) -> bool {
    PRESENTATION.contains(&method) && params["threadId"] == thread
}

// The public envelope leaves metadata opaque. The pinned Responses implementation
// documents the inline hint and consumes the nested final-answer decision.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ModerationRejection {
    ThreadScope, TurnScope, MissingMetadata, MetadataType, EmptyMetadata, UnknownMetadataField,
    Presentation, DecisionType, MissingModerated, InvalidModerated, Moderated, Display,
    UnknownDecisionField, MissingItemId, InvalidItemId, ConflictingTarget,
}

pub(super) fn moderation_target(metadata: Option<&Value>) -> Result<Option<&str>, ModerationRejection> {
    use ModerationRejection::*;
    let fields = metadata.ok_or(MissingMetadata)?.as_object().ok_or(MetadataType)?;
    if fields.is_empty() { return Err(EmptyMetadata); }
    if fields.keys().any(|key| !matches!(key.as_str(), "presentation" | "final_answer_moderation")) {
        return Err(UnknownMetadataField);
    }
    if fields.get("presentation").is_some_and(|value| value != "inline") { return Err(Presentation); }
    let Some(marker) = fields.get("final_answer_moderation") else { return Ok(None); };
    let marker_fields = marker.as_object().ok_or(DecisionType)?;
    if marker.get("moderated").ok_or(MissingModerated)?.as_bool().ok_or(InvalidModerated)? {
        return Err(Moderated);
    }
    if !marker["display"].is_null() { return Err(Display); }
    if marker_fields.keys().any(|key| !matches!(key.as_str(), "item_id" | "moderated" | "display")) {
        return Err(UnknownDecisionField);
    }
    valid_id(marker.get("item_id").ok_or(MissingItemId)?).map(Some).map_err(|_| InvalidItemId)
}

pub(super) fn moderation_shape(params: &Value) -> String {
    fn kind(value: Option<&Value>) -> &'static str {
        match value {
            None => "missing", Some(Value::Null) => "null", Some(Value::Bool(_)) => "boolean",
            Some(Value::Number(_)) => "number", Some(Value::String(_)) => "string",
            Some(Value::Array(_)) => "array", Some(Value::Object(_)) => "object",
        }
    }
    let metadata = &params["metadata"];
    let decision = &metadata["final_answer_moderation"];
    let extra = |value: &Value, keys: &[&str]| value.as_object().map_or(0, |fields| {
        fields.keys().filter(|key| !keys.contains(&key.as_str())).count()
    });
    format!("threadId={} turnId={} metadata={} presentation={} final_answer_moderation={} item_id={} moderated={} display={} extra_metadata_fields={} extra_decision_fields={}",
        kind(params.get("threadId")), kind(params.get("turnId")), kind(params.get("metadata")),
        kind(metadata.get("presentation")), kind(metadata.get("final_answer_moderation")),
        kind(decision.get("item_id")), kind(decision.get("moderated")), kind(decision.get("display")),
        extra(metadata, &["presentation", "final_answer_moderation"]), extra(decision, &["item_id", "moderated", "display"]))
}

fn known(method: &str) -> Option<&'static str> {
    match method {
        "turn/moderationMetadata" | "mcpServer/startupStatus/updated"
            | "remoteControl/status/changed" | "account/updated" => Some("security-sensitive"),
        "thread/started" | "thread/status/changed" | "turn/started" | "turn/completed"
            | "item/started" | "item/completed" | "item/agentMessage/delta" | "error" =>
            Some("lifecycle-critical"),
        _ if PRESENTATION.contains(&method) => Some("informational"),
        _ => None,
    }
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
    fn moderation_rejection_reports_structure_without_values() {
        let params = json!({"threadId":"private-id","metadata":{"private-field":"private-value"}});
        assert_eq!(moderation_target(params.get("metadata")), Err(ModerationRejection::UnknownMetadataField));
        let shape = moderation_shape(&params);
        assert!(shape.contains("threadId=string turnId=missing metadata=object"));
        assert!(shape.contains("extra_metadata_fields=1"));
        assert!(!shape.contains("private"));
    }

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
