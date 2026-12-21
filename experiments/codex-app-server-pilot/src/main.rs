use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::PathBuf,
};

fn main() -> io::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--fixture-server") => server(),
        Some("--fixture-exec") => {
            let input = io::stdin().lock().lines().next().transpose()?;
            if input.is_none() {
                return Err(io::Error::other("missing fixture input"));
            }
            println!(r#"{{"type":"turn.completed"}}"#);
            Ok(())
        }
        _ => Err(io::Error::other("use cargo test to run the pilot")),
    }
}

fn send(out: &mut impl Write, message: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &message)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn reply(out: &mut impl Write, id: &Value, result: Value) -> io::Result<()> {
    send(out, json!({"id":id,"result":result}))
}

fn notice(out: &mut impl Write, method: &str, params: Value) -> io::Result<()> {
    send(out, json!({"method":method,"params":params}))
}

fn turn(id: &str, status: &str, items: Value) -> Value {
    json!({"id":id,"status":status,"items":items,"error":null})
}

fn save(thread: &str, turn: &Value) -> io::Result<()> {
    let mut file = OpenOptions::new().append(true).open(thread_file(thread)?)?;
    serde_json::to_writer(&mut file, turn)?;
    file.write_all(b"\n")
}

fn thread_file(id: &str) -> io::Result<PathBuf> {
    let number = id
        .strip_prefix("thread-")
        .and_then(|n| n.parse::<usize>().ok())
        .ok_or_else(|| io::Error::other("invalid fixture thread"))?;
    Ok(PathBuf::from(format!("thread-{number}.jsonl")))
}

fn fixture_policy() -> Value {
    json!({
        "goals": false,
        "dynamicTools": false,
        "builtInTools": false,
        "approvalPolicy": "never",
        "sandbox": "read-only"
    })
}

fn restrictive(params: &Value) -> bool {
    params["approvalPolicy"] == "never" && params["sandbox"] == "read-only"
}

fn read_turns(thread: &str) -> io::Result<Vec<Value>> {
    BufReader::new(fs::File::open(thread_file(thread)?)?)
        .lines()
        .map(|line| Ok(serde_json::from_str::<Value>(&line?)?))
        .collect()
}

fn fixture_resume(turns: &[Value], active: bool) -> Value {
    let has = |marker| {
        turns
            .iter()
            .any(|turn| turn["fixtureResumeHazard"] == marker)
    };
    json!({
        "hasGoal": has("persist-goal"),
        "hasTools": has("persist-tools"),
        "idle": !active && !has("persist-active"),
    })
}

fn server() -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    let mut initialized = false;
    let mut loaded = BTreeSet::new();
    let mut inspected = BTreeSet::<String>::new();
    let mut held: Option<(String, String)> = None;
    for line in io::stdin().lock().lines() {
        let frame: Value = serde_json::from_str(&line?)?;
        let id = &frame["id"];
        let params = &frame["params"];
        let method = frame["method"].as_str().unwrap_or_default();
        let thread = params["threadId"].as_str().unwrap_or_default();
        if !initialized && !matches!(method, "initialize" | "initialized") {
            return Err(io::Error::other("uninitialized fixture"));
        }
        match method {
            "initialize" => reply(
                &mut out,
                id,
                json!({"userAgent":"dataforge-fixture/1","fixturePolicy":fixture_policy()}),
            )?,
            "initialized" => initialized = true,
            "thread/start"
                if restrictive(params)
                    && params["ephemeral"] == false
                    && params["dynamicTools"] == json!([]) =>
            {
                let number = fs::read_dir(".")?
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| {
                        entry
                            .path()
                            .extension()
                            .is_some_and(|extension| extension == "jsonl")
                    })
                    .count()
                    + 1;
                let thread = format!("thread-{number}");
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(thread_file(&thread)?)?;
                loaded.insert(thread.clone());
                reply(
                    &mut out,
                    id,
                    json!({"thread":{"id":thread},"fixturePolicy":fixture_policy()}),
                )?;
            }
            "thread/resume" if restrictive(params) && params["excludeTurns"] == true => {
                let state = fixture_resume(&read_turns(thread)?, held.is_some());
                if !inspected.remove(thread)
                    || state["hasGoal"] != false
                    || state["hasTools"] != false
                    || state["idle"] != true
                {
                    return Err(io::Error::other("unsafe fixture resume"));
                }
                loaded.insert(thread.into());
                reply(
                    &mut out,
                    id,
                    json!({"thread":{"id":thread},"fixturePolicy":fixture_policy()}),
                )?;
            }
            "thread/read" if params["includeTurns"] == true => {
                let turns = read_turns(thread)?;
                reply(&mut out, id, json!({"thread":{"id":thread,"turns":turns}}))?;
            }
            "thread/read" if params["includeTurns"] == false => {
                let active = held.as_ref().is_some_and(|(owner, _)| owner == thread);
                let state = fixture_resume(&read_turns(thread)?, active);
                inspected.insert(thread.into());
                reply(
                    &mut out,
                    id,
                    json!({"thread":{"id":thread},"fixtureResume":state}),
                )?;
            }
            "turn/start" if loaded.contains(thread) && held.is_none() => {
                let submitted = params["input"][0]["text"].as_str().unwrap_or_default();
                let input: Value = serde_json::from_str(submitted)?;
                let question = input["question"].as_str().unwrap_or_default();
                let stored = BufReader::new(fs::File::open(thread_file(thread)?)?)
                    .lines()
                    .collect::<io::Result<Vec<_>>>()?;
                let tid = if question == "duplicate-turn" {
                    "turn-1".to_string()
                } else {
                    format!("turn-{}", stored.len() + 1)
                };
                if matches!(question, "recall" | "assert-empty") {
                    let remembered = stored.iter().any(|line| {
                        line.contains("remember-marker") && line.contains("synthetic-A")
                    });
                    let has_new_evidence = input["evidence"]
                        .as_object()
                        .is_some_and(|evidence| !evidence.is_empty());
                    if (question == "recall" && (!remembered || has_new_evidence))
                        || (question == "assert-empty" && remembered)
                    {
                        return Err(io::Error::other("unexpected retained fixture context"));
                    }
                }
                let pending = turn(&tid, "inProgress", json!([]));
                // Exercise notification delivery before the start reply.
                notice(
                    &mut out,
                    "turn/started",
                    json!({"threadId":thread,"turn":pending}),
                )?;
                if question == "lost-ack" {
                    return Ok(());
                }
                reply(&mut out, id, json!({"turn":pending}))?;
                if matches!(question, "hold" | "timeout") {
                    held = Some((thread.into(), tid));
                    continue;
                }
                if question == "tool" {
                    send(
                        &mut out,
                        json!({"id":"server-request","method":"item/commandExecution/requestApproval",
                        "params":{"threadId":thread,"turnId":tid}}),
                    )?;
                    continue;
                }
                if question == "moderation" {
                    notice(
                        &mut out,
                        "turn/moderationMetadata",
                        json!({"threadId":thread,"turnId":tid}),
                    )?;
                    continue;
                }
                let routed = if question == "foreign" {
                    "thread-foreign"
                } else {
                    thread
                };
                for delta in ["fixture", " reply"] {
                    notice(
                        &mut out,
                        "item/agentMessage/delta",
                        json!({"threadId":routed,"turnId":tid,"itemId":"answer","delta":delta}),
                    )?;
                }
                let text = if question == "mismatch" {
                    "different answer"
                } else {
                    "fixture reply"
                };
                let echoed = if question == "wrong-input" {
                    "wrong"
                } else {
                    submitted
                };
                let mut complete = turn(
                    &tid,
                    "completed",
                    json!([
                        {"type":"userMessage","id":"input","content":[{"type":"text","text":echoed,"text_elements":[]}]},
                        {"type":"agentMessage","id":"answer","text":text}
                    ]),
                );
                if matches!(
                    question,
                    "persist-goal" | "persist-tools" | "persist-active"
                ) {
                    complete["fixtureResumeHazard"] = json!(question);
                }
                save(thread, &complete)?;
                if question == "lost-terminal" {
                    return Ok(());
                }
                notice(
                    &mut out,
                    "turn/completed",
                    json!({"threadId":thread,"turn":complete}),
                )?;
            }
            "turn/interrupt" => {
                let Some((active_thread, tid)) = held.take() else {
                    return Err(io::Error::other("no held fixture turn"));
                };
                if active_thread != thread || params["turnId"] != tid {
                    return Err(io::Error::other("wrong fixture turn"));
                }
                let interrupted = turn(&tid, "interrupted", json!([]));
                save(thread, &interrupted)?;
                notice(
                    &mut out,
                    "turn/completed",
                    json!({"threadId":thread,"turn":interrupted}),
                )?;
                reply(&mut out, id, json!({}))?;
            }
            _ => return Err(io::Error::other("unsupported fixture request")),
        }
    }
    Ok(())
}
