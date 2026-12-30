//! Display-only projection of Codex ThreadItems. Never retain arguments, command
//! lines, outputs, search queries, diffs, model text or arbitrary tool errors.
use super::{opaque_id, PlanStatus, PlanStep};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeActivity {
    pub item_id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub detail: Option<String>,
    pub duration_ms: Option<u64>,
}

pub(crate) fn basename(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next()?;
    let lower = name.to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 80
        || name.starts_with('.')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " .-_()".contains(c))
        || [
            "secret",
            "token",
            "credential",
            "password",
            "auth",
            "key",
            "sk-",
            ".env",
            ".pem",
            ".pfx",
            "id_rsa",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        return None;
    }
    Some(name)
}

fn target(action: &str, path: Option<&str>) -> String {
    match path.and_then(basename) {
        Some(name) => format!("{action} · {name}"),
        None => action.to_owned(),
    }
}

fn command(item: &Value) -> String {
    let action = &item["commandActions"][0];
    let path = action["path"].as_str();
    match action["type"].as_str() {
        Some("read") => target("Read file", path),
        Some("search") => target("Search files", path),
        Some("listFiles") => target("List files", path),
        _ => {
            let program = item["command"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .trim_matches('"')
                .to_ascii_lowercase();
            match program.trim_end_matches(".exe") {
                name @ ("git" | "python" | "node" | "powershell" | "pwsh" | "bash" | "cmd"
                | "rg" | "cargo" | "npm") => format!("Run command · {name}"),
                _ => "Run command".into(),
            }
        }
    }
}

pub(super) fn approval(frame: &Value, preview: Option<&String>) -> String {
    match frame["method"].as_str() {
        Some("item/commandExecution/requestApproval") => command(&frame["params"]),
        Some("item/fileChange/requestApproval") => preview
            .and_then(|s| s.lines().next())
            .and_then(|s| s.split_once(' '))
            .map(|(verb, path)| {
                target(
                    match verb {
                        "Add" => "Create file",
                        "Delete" => "Delete file",
                        "Move" => "Move file",
                        _ => "Edit file",
                    },
                    path.split_once(" to ")
                        .map_or(Some(path), |(from, _)| Some(from)),
                )
            })
            .unwrap_or_else(|| "Modify files".into()),
        _ => "Additional workspace permissions".into(),
    }
}

pub(super) fn operation(item: &Value, completed: bool) -> Option<NativeActivity> {
    let item_id = opaque_id(&item["id"]).ok()?.to_owned();
    let kind = item["type"].as_str()?;
    let mut detail = None;
    let title = match kind {
        "commandExecution" => {
            if let Some(code) = item["exitCode"].as_i64() {
                detail = Some(format!("Exit code {code}"));
            } else if let Some(actions) = item["commandActions"].as_array().filter(|a| a.len() > 1)
            {
                detail = Some(format!("{} command actions", actions.len()));
            }
            command(item)
        }
        "fileChange" => {
            let changes = &item["changes"];
            if let Some(files) = changes.as_array().filter(|a| a.len() > 1) {
                detail = Some(format!("{} file changes", files.len()));
            }
            let change = &changes[0];
            target(
                match change["kind"]["type"].as_str() {
                    Some("add") => "Create file",
                    Some("delete") => "Delete file",
                    _ => "Edit file",
                },
                change["path"].as_str(),
            )
        }
        "mcpToolCall" => "Call MCP tool".into(),
        "webSearch" => "Search the web".into(),
        "imageView" => target("Inspect image", item["path"].as_str()),
        "imageGeneration" => "Generate image".into(),
        "collabAgentToolCall" => "Coordinate agent work".into(),
        "contextCompaction" => "Compact conversation context".into(),
        "sleep" => "Wait".into(),
        // DataForge dynamic tools have their own validated host execution records.
        _ => return None,
    };
    let status = if !completed {
        "running"
    } else {
        match item["status"].as_str() {
            Some("declined") => "denied",
            Some("interrupted" | "cancelled") => "interrupted",
            Some("failed") => "failed",
            _ if item["exitCode"].as_i64().is_some_and(|code| code != 0)
                || !item["failure"].is_null()
                || !item["error"].is_null() =>
            {
                "failed"
            }
            Some("completed") => "completed",
            None if matches!(
                kind,
                "webSearch" | "imageView" | "contextCompaction" | "sleep"
            ) =>
            {
                "completed"
            }
            _ => return None,
        }
    };
    Some(NativeActivity {
        item_id,
        kind: kind.into(),
        title,
        status: status.into(),
        detail,
        duration_ms: item["durationMs"].as_u64(),
    })
}

pub(super) fn history(turns: &[Value]) -> Vec<(String, NativeActivity)> {
    turns
        .iter()
        .rev()
        .flat_map(|turn| {
            turn["items"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .filter_map(move |item| {
                    Some((
                        opaque_id(&turn["id"]).ok()?.to_owned(),
                        operation(item, true)?,
                    ))
                })
        })
        .take(512)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

pub(super) fn plan(steps: &[PlanStep]) -> NativeActivity {
    let done = steps
        .iter()
        .filter(|step| matches!(step.status, PlanStatus::Completed))
        .count();
    NativeActivity {
        item_id: "plan:update".into(),
        kind: "plan".into(),
        title: "Updated plan".into(),
        status: "completed".into(),
        detail: Some(format!("{done} of {} steps completed", steps.len())),
        duration_ms: None,
    }
}
