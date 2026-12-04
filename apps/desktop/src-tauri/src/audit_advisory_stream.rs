use std::{io::{BufRead, BufReader, Read, Write}, process::{Command, Stdio}, sync::mpsc::{self, RecvTimeoutError}, thread, time::{Duration, Instant}};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{invalid_response, process::Process, validate, Advisory, ReviewInput};
use crate::{error, Result};

const STREAM_BYTES: usize = 256 * 1024;
const LINE_BYTES: usize = 64 * 1024;
const STDERR_SUMMARY_BYTES: usize = 16 * 1024;
const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Progress { Connected, Reviewing, ResponseReceived, Finishing }

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Event {
    #[serde(rename = "thread.started")]
    ThreadStarted { thread_id: String },
    #[serde(rename = "turn.started")]
    TurnStarted,
    #[serde(rename = "turn.completed")]
    TurnCompleted { #[serde(rename = "usage")] _usage: Usage },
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

#[derive(Deserialize)]
struct Usage {
    #[serde(rename = "input_tokens")]
    _input_tokens: u64,
    #[serde(rename = "cached_input_tokens")]
    _cached_input_tokens: u64,
    #[serde(default, rename = "cache_write_input_tokens")]
    _cache_write_input_tokens: u64,
    #[serde(rename = "output_tokens")]
    _output_tokens: u64,
    #[serde(rename = "reasoning_output_tokens")]
    _reasoning_output_tokens: u64,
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
pub(super) struct Diagnostics {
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
    command: &mut Command, input: &ReviewInput, timeout: Duration,
    cancelled: &mut dyn FnMut() -> Result<bool>, progress: &mut dyn FnMut(Progress),
    diagnostics: &mut Diagnostics,
) -> Result<Advisory> {
    let check = |cancelled: &mut dyn FnMut() -> Result<bool>, deadline: Instant| {
        if cancelled()? { return Err(error("audit_advisory_cancelled", "Advisory review was cancelled.")); }
        if Instant::now() >= deadline { return Err(error("audit_advisory_timeout", "Codex did not finish before the advisory deadline.")); }
        Ok(())
    };
    let deadline = Instant::now() + timeout;
    check(cancelled, deadline)?;
    let mut process = Process::spawn(command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()))
        .map_err(|_| error("audit_advisory_spawn", "Could not start Codex with process-tree containment."))?;
    let mut stdin = process.child.stdin.take().ok_or_else(invalid_response)?;
    let stdout = process.child.stdout.take().ok_or_else(invalid_response)?;
    let stderr = process.child.stderr.take().ok_or_else(invalid_response)?;
    let stderr_reader = thread::spawn(move || summarize_stderr(stderr));
    let markdown = input.disclosure.markdown.clone();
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
                    if !id.trim().is_empty() && !text.trim().is_empty() => {}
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
                (Phase::InTurn, Event::TurnCompleted { .. }) if final_text.is_some() => {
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
        let advisory = serde_json::from_str::<Advisory>(&final_text.ok_or_else(invalid_response)?)
            .map_err(|_| invalid_response())?;
        validate(&advisory, &input.evidence)?;
        Ok(advisory)
    })();
    process.terminate();
    drop(receiver);
    let wrote = writer.join().is_ok_and(|result| result.is_ok());
    let read = reader.join().is_ok();
    (diagnostics.stderr_bytes, diagnostics.stderr_truncated, diagnostics.stderr_read_failed) =
        stderr_reader.join().unwrap_or((0, false, true));
    let advisory = result?;
    if !wrote || !read { return Err(invalid_response()); }
    check(cancelled, deadline)?;
    Ok(advisory)
}
