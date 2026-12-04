use std::{io::{BufRead, BufReader, Read, Write}, process::{Command, Stdio}, sync::mpsc::{self, RecvTimeoutError}, thread, time::{Duration, Instant}};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{invalid_response, process::Process, validate, Advisory, ReviewInput};
use crate::{error, Result};

const STREAM_BYTES: usize = 256 * 1024;
const LINE_BYTES: usize = 64 * 1024;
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
    TurnCompleted,
    #[serde(rename = "turn.failed")]
    TurnFailed,
    #[serde(rename = "error")]
    Error,
    #[serde(rename = "item.started")]
    ItemStarted { item: Value },
    #[serde(rename = "item.updated")]
    ItemUpdated { item: Value },
    #[serde(rename = "item.completed")]
    ItemCompleted { item: Value },
}

pub(super) fn review(
    command: &mut Command, input: &ReviewInput, timeout: Duration,
    cancelled: &mut dyn FnMut() -> Result<bool>, progress: &mut dyn FnMut(Progress),
) -> Result<Advisory> {
    let check = |cancelled: &mut dyn FnMut() -> Result<bool>, deadline: Instant| {
        if cancelled()? { return Err(error("audit_advisory_cancelled", "Advisory review was cancelled.")); }
        if Instant::now() >= deadline { return Err(error("audit_advisory_timeout", "Codex did not finish before the advisory deadline.")); }
        Ok(())
    };
    let deadline = Instant::now() + timeout;
    check(cancelled, deadline)?;
    let mut process = Process::spawn(command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()))
        .map_err(|_| error("audit_advisory_spawn", "Could not start Codex with process-tree containment."))?;
    let mut stdin = process.child.stdin.take().ok_or_else(invalid_response)?;
    let stdout = process.child.stdout.take().ok_or_else(invalid_response)?;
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
                _ => { let _ = sender.send(Err(invalid_response())); break; }
            }
        }
    });
    let result = (|| {
        let mut connected = false;
        let mut started = false;
        let mut finished = false;
        let mut final_text = None;
        loop {
            check(cancelled, deadline)?;
            let line = match receiver.recv_timeout(POLL) {
                Ok(Ok(Some(line))) => line,
                Ok(Ok(None)) => break,
                Ok(Err(failure)) => return Err(failure),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(invalid_response()),
            };
            if finished { return Err(invalid_response()); }
            match serde_json::from_slice::<Event>(&line).map_err(|_| invalid_response())? {
                Event::ThreadStarted { thread_id } if !connected && !thread_id.is_empty() => {
                    connected = true;
                    progress(Progress::Connected);
                }
                Event::TurnStarted if connected && !started => {
                    started = true;
                    progress(Progress::Reviewing);
                }
                Event::ItemCompleted { item } if started && item["type"] == "agent_message" => {
                    final_text = Some(item["text"].as_str().ok_or_else(invalid_response)?.to_owned());
                    progress(Progress::ResponseReceived);
                }
                Event::ItemStarted { item } | Event::ItemUpdated { item } | Event::ItemCompleted { item }
                    if started && item["type"] == "reasoning" => {}
                Event::TurnCompleted if started && final_text.is_some() => {
                    finished = true;
                    progress(Progress::Finishing);
                }
                Event::TurnFailed | Event::Error => return Err(error("audit_advisory_provider_failed", "Codex reported a failed advisory turn.")),
                _ => return Err(invalid_response()),
            }
        }
        if !finished { return Err(invalid_response()); }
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
    let advisory = result?;
    if !wrote || !read { return Err(invalid_response()); }
    check(cancelled, deadline)?;
    Ok(advisory)
}
