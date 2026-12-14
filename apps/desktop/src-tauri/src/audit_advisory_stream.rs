use std::{io::{BufRead, BufReader, Read, Write}, process::{Command, Stdio}, sync::mpsc::{self, RecvTimeoutError}, thread, time::{Duration, Instant}};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{invalid_response, process::Process, validate, Advisory, CompletedReview, Provider, ReviewInput, Technical};
use crate::{error, Result};

const STREAM_BYTES: usize = 256 * 1024;
const LINE_BYTES: usize = 64 * 1024;
const STDERR_SUMMARY_BYTES: usize = 16 * 1024;
const CHAT_SUMMARY_BYTES: usize = 4096;
const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Progress { Preflight, Claimed, Connected, Reviewing, ResponseReceived, Finishing }

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Event {
    #[serde(rename = "thread.started")]
    ThreadStarted { thread_id: String },
    #[serde(rename = "turn.started")]
    TurnStarted,
    #[serde(rename = "turn.completed")]
    TurnCompleted { usage: Usage },
    #[serde(rename = "turn.failed")]
    TurnFailed { error: StreamError },
    #[serde(rename = "error")]
    Error { message: String },
    #[serde(rename = "item.started")]
    ItemStarted,
    #[serde(rename = "item.updated")]
    ItemUpdated,
    #[serde(rename = "item.completed")]
    ItemCompleted { item: Item },
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Usage {
    input_tokens: u64,
    cached_input_tokens: u64,
    #[serde(default, deserialize_with = "present_token_count", skip_serializing_if = "Option::is_none")]
    cache_write_input_tokens: Option<u64>,
    output_tokens: u64,
    reasoning_output_tokens: u64,
}

fn present_token_count<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Option<u64>, D::Error> {
    u64::deserialize(deserializer).map(Some)
}

#[cfg(test)]
#[test]
fn terminal_usage_preserves_absent_optional_cache_count_and_rejects_null() {
    let mut wire = serde_json::json!({
        "input_tokens": 20, "cached_input_tokens": 0, "output_tokens": 10, "reasoning_output_tokens": 2
    });
    let usage: Usage = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(usage).unwrap(), wire);
    wire["cache_write_input_tokens"] = Value::Null;
    assert!(serde_json::from_value::<Usage>(wire).is_err());
}

#[cfg(all(test, windows))]
#[test]
fn chat_rejects_a_tool_notification_before_accepting_a_terminal_answer() {
    let mut command = Command::new("node.exe");
    command.args(["-e", r#"
        require('node:fs').readFileSync(0);
        for (const event of [
            {type:'thread.started',thread_id:'fixture'},
            {type:'turn.started'},
            {type:'item.started',item:{type:'command_execution',id:'tool'}},
            {type:'item.completed',item:{type:'agent_message',id:'reply',text:'18'}},
            {type:'turn.completed',usage:{input_tokens:5,cached_input_tokens:0,output_tokens:2,reasoning_output_tokens:0}},
        ]) console.log(JSON.stringify(event));
    "#]);
    let mut diagnostics = Diagnostics::default();
    assert!(chat_text(&mut command, "Synthetic context".into(), &mut || Ok(false), &mut |_| (), &mut diagnostics, true).is_err());
    assert_eq!(diagnostics.rejected.unwrap().reason, "unexpected_chat_item");
}

#[derive(Deserialize)]
struct StreamError { message: String }

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(flatten)]
    kind: ItemKind,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ItemKind { AgentMessage { text: String }, Reasoning { text: String }, Error { message: String } }

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase { AwaitingThread, AwaitingTurn, InTurn, Finished }

#[derive(Default, Debug, Deserialize, Serialize)]
pub(crate) struct Diagnostics {
    rejected: Option<Rejection>,
    stderr_bytes: usize,
    stderr_truncated: bool,
    stderr_read_failed: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct Rejection {
    reason: String,
    phase: Phase,
    event: Option<String>,
    item: Option<String>,
    frame_bytes: usize,
}

impl Diagnostics {
    pub(super) fn has_details(&self) -> bool {
        self.rejected.is_some() || self.stderr_bytes != 0 || self.stderr_read_failed
    }

    fn reject(&mut self, phase: Phase, reason: &'static str, frame: Option<&[u8]>, frame_bytes: usize) {
        // Store allowlisted labels only. Unknown tags can themselves contain sensitive data.
        let frame = frame.and_then(|line| serde_json::from_slice::<Value>(line).ok());
        let label = |value: &Value, allowed: &[&str]| value.as_str().map(|name| {
            if allowed.contains(&name) { name.to_owned() } else { "unknown".into() }
        });
        self.rejected = Some(Rejection {
            reason: reason.into(),
            phase,
            event: frame.as_ref().and_then(|value| label(&value["type"], &[
                "thread.started", "turn.started", "turn.completed", "turn.failed", "error",
                "item.started", "item.updated", "item.completed",
            ])),
            item: frame.as_ref().and_then(|value| label(&value["item"]["type"], &[
                "agent_message", "reasoning", "error", "command_execution", "file_change",
                "mcp_tool_call", "collab_tool_call", "web_search", "todo_list",
            ])),
            frame_bytes,
        });
    }
}

fn summarize_stderr(mut stderr: impl Read) -> (usize, bool, bool) {
    let mut bytes = 0;
    let mut truncated = false;
    let mut buffer = [0; 4096];
    loop {
        match stderr.read(&mut buffer) {
            Ok(0) => return (bytes, truncated, false),
            Ok(count) => {
                truncated |= bytes + count > STDERR_SUMMARY_BYTES;
                bytes = (bytes + count).min(STDERR_SUMMARY_BYTES);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return (bytes, truncated, true),
        }
    }
}

pub(super) fn review(
    command: &mut Command, input: &ReviewInput, model: &str, timeout: Duration,
    cancelled: &mut dyn FnMut() -> Result<bool>, progress: &mut dyn FnMut(Progress),
    diagnostics: &mut Diagnostics,
) -> Result<CompletedReview> {
    let started = Instant::now();
    let (text, token_usage) = execute_text(command, input.disclosure.markdown.clone(), timeout,
        cancelled, progress, diagnostics, false, None)?;
    let advisory = serde_json::from_str::<Advisory>(&text).map_err(|_| invalid_response())?;
    validate(&advisory, &input.evidence)?;
    if cancelled()? { return Err(error("audit_advisory_cancelled", "Advisory review was cancelled.")); }
    if started.elapsed() >= timeout { return Err(error("audit_advisory_timeout", "Codex did not finish before the advisory deadline.")); }
    let technical = Technical { provider: Provider::Codex, model: model.to_owned(),
        duration_ms: started.elapsed().as_millis() as u64, token_usage };
    Ok(CompletedReview { advisory, technical })
}

pub(crate) fn chat_text(
    command: &mut Command, markdown: String, cancelled: &mut dyn FnMut() -> Result<bool>,
    progress: &mut dyn FnMut(Progress), diagnostics: &mut Diagnostics, verified_summary_stream: bool,
) -> Result<(String, Usage, Option<String>)> {
    let mut summary = ChatSummary::default();
    let (text, usage) = execute_text(command, markdown, Duration::from_secs(120), cancelled,
        progress, diagnostics, true, verified_summary_stream.then_some(&mut summary))?;
    Ok((text, usage, (!summary.text.is_empty()).then_some(summary.text)))
}

#[derive(Default)]
struct ChatSummary {
    text: String,
    items: Vec<String>,
}

impl ChatSummary {
    fn observe_completed(&mut self, line: &[u8], id: String, text: &str) {
        // The reviewed exec wire shape has no raw-content field or extensions.
        let exact_shape = serde_json::from_slice::<Value>(line).ok().is_some_and(|frame| {
            frame.as_object().is_some_and(|fields| fields.len() == 2)
                && frame["item"].as_object().is_some_and(|fields| fields.len() == 3
                    && fields.contains_key("type") && fields.contains_key("id") && fields.contains_key("text"))
        });
        let text = text.trim();
        if !exact_shape || self.items.len() >= 4 || id.len() > 128 || self.items.contains(&id)
            || self.text.len() + text.len() + 2 > CHAT_SUMMARY_BYTES
            || text.chars().any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        {
            return;
        }
        if !self.text.is_empty() { self.text.push_str("\n\n"); }
        self.text.push_str(text);
        self.items.push(id);
    }
}

fn execute_text(
    command: &mut Command, markdown: String, timeout: Duration,
    cancelled: &mut dyn FnMut() -> Result<bool>, progress: &mut dyn FnMut(Progress),
    diagnostics: &mut Diagnostics, text_only: bool, mut chat_summary: Option<&mut ChatSummary>,
) -> Result<(String, Usage)> {
    let check = |cancelled: &mut dyn FnMut() -> Result<bool>, deadline: Instant| {
        if cancelled()? { return Err(error("audit_advisory_cancelled", "Advisory review was cancelled.")); }
        if Instant::now() >= deadline { return Err(error("audit_advisory_timeout", "Codex did not finish before the advisory deadline.")); }
        Ok(())
    };
    let started = Instant::now();
    let deadline = started + timeout;
    check(cancelled, deadline)?;
    let mut process = Process::spawn(command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()))
        .map_err(|_| error("audit_advisory_spawn", "Could not start Codex with process-tree containment."))?;
    let mut stdin = process.child.stdin.take().ok_or_else(invalid_response)?;
    let stdout = process.child.stdout.take().ok_or_else(invalid_response)?;
    let stderr = process.child.stderr.take().ok_or_else(invalid_response)?;
    let stderr_reader = thread::spawn(move || summarize_stderr(stderr));
    let writer = thread::spawn(move || stdin.write_all(markdown.as_bytes()));
    let (sender, receiver) = mpsc::sync_channel(8);
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut total = 0;
        loop {
            let mut line = Vec::new();
            let result = (&mut reader).take((LINE_BYTES + 1) as u64).read_until(b'\n', &mut line);
            match result {
                Ok(0) => { let _ = sender.send(Ok(None)); break; }
                Ok(count) if count <= LINE_BYTES && total + count <= STREAM_BYTES && line.last() == Some(&b'\n') => {
                    total += count;
                    if sender.send(Ok(Some(line))).is_err() { break; }
                }
                _ => { let _ = sender.send(Err(line.len())); break; }
            }
        }
    });
    let result = (|| {
        let mut phase = Phase::AwaitingThread;
        let mut final_text = None;
        let mut token_usage = None;
        loop {
            check(cancelled, deadline)?;
            let line = match receiver.recv_timeout(POLL) {
                Ok(Ok(Some(line))) => line,
                Ok(Ok(None)) => break,
                Ok(Err(bytes)) => {
                    diagnostics.reject(phase, "invalid_frame_boundary", None, bytes);
                    return Err(invalid_response());
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(invalid_response()),
            };
            let mut reject = |reason| diagnostics.reject(phase, reason, Some(&line), line.len());
            if matches!(phase, Phase::Finished) {
                reject("event_after_completion");
                return Err(invalid_response());
            }
            let event = serde_json::from_slice::<Event>(&line).map_err(|_| {
                reject("invalid_event_shape");
                invalid_response()
            })?;
            if text_only && matches!(event, Event::ItemStarted | Event::ItemUpdated | Event::ItemCompleted { .. }) {
                let frame: Value = serde_json::from_slice(&line).map_err(|_| invalid_response())?;
                if !matches!(frame["item"]["type"].as_str(), Some("agent_message" | "reasoning" | "error")) {
                    reject("unexpected_chat_item");
                    return Err(invalid_response());
                }
                if !frame["item"]["moderation"].is_null() {
                    reject("unsupported_chat_item_moderation");
                    return Err(invalid_response());
                }
                if matches!(event, Event::ItemStarted | Event::ItemUpdated) { continue; }
            }
            match (phase, event) {
                (Phase::AwaitingThread, Event::ThreadStarted { thread_id }) if !thread_id.trim().is_empty() => {
                    phase = Phase::AwaitingTurn;
                    progress(Progress::Connected);
                }
                (Phase::AwaitingTurn, Event::TurnStarted) => {
                    phase = Phase::InTurn;
                    progress(Progress::Reviewing);
                }
                (Phase::InTurn, Event::ItemCompleted { item: Item { id, kind: ItemKind::AgentMessage { text } } })
                    if !id.trim().is_empty() && !text.trim().is_empty() => {
                    final_text = Some(text);
                    progress(Progress::ResponseReceived);
                }
                (Phase::InTurn, Event::ItemCompleted { item: Item { id, kind: ItemKind::Reasoning { text } } })
                    if !id.trim().is_empty() && !text.trim().is_empty() => {
                    if let Some(summary) = chat_summary.as_deref_mut() {
                        summary.observe_completed(&line, id, &text);
                    }
                }
                (Phase::AwaitingTurn | Phase::InTurn, Event::ItemCompleted { item: Item { id, kind: ItemKind::Error { message } } })
                    if !id.trim().is_empty() && !message.trim().is_empty() => {
                    // The pinned CLI multiplexes reroutes and dropped-event notices into warning items.
                    let message = message.trim_start();
                    if message.starts_with("model rerouted:") {
                        reject("model_rerouted");
                        return Err(error("audit_advisory_model_rerouted", "Codex reported an unapproved model reroute."));
                    }
                    if message.starts_with("in-process app-server event stream lagged; dropped ") {
                        reject("events_dropped");
                        return Err(invalid_response());
                    }
                }
                (Phase::InTurn, Event::TurnCompleted { usage }) if final_text.is_some() => {
                    token_usage = Some(usage);
                    phase = Phase::Finished;
                    progress(Progress::Finishing);
                }
                (_, Event::TurnFailed { error: StreamError { message } } | Event::Error { message }) if !message.trim().is_empty() => {
                    reject("provider_error");
                    return Err(error("audit_advisory_provider_failed", "Codex reported a failed advisory turn."));
                }
                _ => {
                    reject("unexpected_event");
                    return Err(invalid_response());
                }
            }
        }
        if !matches!(phase, Phase::Finished) {
            diagnostics.reject(phase, "missing_completion", None, 0);
            return Err(invalid_response());
        }
        loop {
            check(cancelled, deadline)?;
            match process.child.try_wait().map_err(|_| invalid_response())? {
                Some(status) if status.success() => break,
                Some(_) => return Err(error("audit_advisory_provider_failed", "Codex exited unsuccessfully.")),
                None => thread::sleep(POLL),
            }
        }
        Ok((final_text.ok_or_else(invalid_response)?, token_usage.ok_or_else(invalid_response)?))
    })();
    process.terminate();
    drop(receiver);
    let wrote = writer.join().is_ok_and(|result| result.is_ok());
    let read = reader.join().is_ok();
    (diagnostics.stderr_bytes, diagnostics.stderr_truncated, diagnostics.stderr_read_failed) =
        stderr_reader.join().unwrap_or((0, false, true));
    let completed = result?;
    if !wrote || !read { return Err(invalid_response()); }
    check(cancelled, deadline)?;
    Ok(completed)
}
