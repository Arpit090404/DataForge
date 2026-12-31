use super::*;
use serde_json::Value;
use std::time::Instant;

pub(super) fn merge(events: &mut Vec<TraceActivity>, next: NativeActivity) -> bool {
    if let Some(TraceActivity::Operation { operation }) = events.iter_mut().find(|event|
        matches!(event, TraceActivity::Operation { operation } if operation.item_id == next.item_id)) {
        if operation == &next || (!matches!(operation.status.as_str(), "running" | "waiting")
            && matches!(next.status.as_str(), "running" | "waiting")) { return false; }
        *operation = next;
    } else {
        events.push(TraceActivity::Operation { operation: next });
    }
    true
}

// Reserve room for a terminal issue in the existing 16 KiB turn trace.
pub(super) fn bound(events: &mut Vec<TraceActivity>) -> Result<()> {
    if trace::encode(events)?.len() <= 15000 {
        return Ok(());
    }
    for event in events.iter_mut() {
        if let TraceActivity::Operation { operation } = event {
            operation.detail = None;
        }
    }
    while trace::encode(events)?.len() > 14800 {
        let Some(i) = events
            .iter()
            .position(|e| matches!(e, TraceActivity::Operation { .. }))
        else {
            break;
        };
        events.remove(i);
    }
    if !events
        .iter()
        .any(|e| matches!(e, TraceActivity::ActivityLimited))
    {
        events.push(TraceActivity::ActivityLimited);
    }
    Ok(())
}

pub(super) fn restore(
    conn: &Connection,
    chat: &str,
    thread: &str,
    harness: &str,
    account: &[u8],
    history: &[(String, NativeActivity)],
) -> Result<()> {
    if history.is_empty() {
        return Ok(());
    }
    let mut lookup = conn
        .prepare(
            "SELECT t.id,t.trace_json FROM conversation_turns t
        JOIN conversation_native_turns n ON n.turn_id=t.id WHERE t.conversation_id=?1
        AND n.thread_id=?2 AND n.harness=?3 AND n.account_digest=?4 AND n.native_turn_id=?5
        AND t.status='completed'",
        )
        .map_err(|_| storage_error())?;
    for (native_id, op) in history {
        let mut rows = lookup
            .query(params![chat, thread, harness, account, native_id])
            .map_err(|_| storage_error())?;
        let Some(row) = rows.next().map_err(|_| storage_error())? else {
            continue;
        };
        let id: String = row.get(0).map_err(|_| storage_error())?;
        let raw: String = row.get(1).map_err(|_| storage_error())?;
        drop(rows);
        let mut events = trace::decode(&raw).map_err(|_| storage_error())?;
        if events.iter().any(|e| matches!(e, TraceActivity::ActivityLimited)
            || matches!(e, TraceActivity::Operation { operation } if operation.item_id == op.item_id)) { continue; }
        merge(&mut events, op.clone());
        bound(&mut events)?;
        conn.execute(
            "UPDATE conversation_turns SET trace_json=?1 WHERE id=?2 AND trace_json=?3",
            params![trace::encode(&events)?, id, raw],
        )
        .map_err(|_| storage_error())?;
    }
    Ok(())
}

pub(super) struct Tool(pub NativeActivity, Instant);
impl Tool {
    pub(super) fn start(id: &str, name: &str, args: &Value) -> Self {
        let title = match name {
            "dataforge_list_datasets" if args["action"] == "profile" => "Inspect saved dataset profile",
            "dataforge_list_datasets" if args["action"] == "refresh" => "Refresh dataset profile",
            "dataforge_list_datasets" if args["action"] == "discover" => "Find candidate relationships",
            "dataforge_list_datasets" if args["action"] == "relationships" => "Inspect relationship evidence",
            "dataforge_list_datasets" if args["action"] == "validate" => "Check relationship against data",
            "dataforge_list_datasets" if args.get("dataset_id").is_some() => {
                "Inspect dataset metadata"
            }
            "dataforge_list_datasets" => "List registered datasets",
            "dataforge_describe_dataset" => "Inspect dataset schema",
            "dataforge_query" => "Execute DuckDB analysis",
            "dataforge_list_results" if args["scope"] == "project" => {
                "Retrieve project execution history"
            }
            "dataforge_list_results" => "Retrieve saved results and charts",
            "dataforge_list_notebooks" => "Retrieve Notebook work",
            "dataforge_create_chart" if args.get("chart").is_none() => "Retrieve saved chart",
            "dataforge_create_chart" if args.get("chart_id").is_some() => "Transform chart",
            "dataforge_create_chart" => "Create chart",
            "dataforge_present_result" => "Display saved result",
            _ => "DataForge tool",
        };
        Self(
            NativeActivity {
                item_id: format!("tool:{id}"),
                kind: "analytics".into(),
                title: title.into(),
                status: "running".into(),
                duration_ms: None,
                detail: None,
            },
            Instant::now(),
        )
    }

    pub(super) fn target(&mut self, name: &str) {
        if let Some(label) = crate::conversation_rpc::activity_basename(name) {
            self.0.title.push_str(&format!(" / {label}"));
        }
    }

    pub(super) fn finish(mut self, result: std::result::Result<Value, String>) -> NativeActivity {
        self.0.duration_ms = Some(self.1.elapsed().as_millis() as u64);
        self.0.status = if result.is_ok() {
            "completed"
        } else {
            "failed"
        }
        .into();
        self.0.detail = match result {
            Ok(v) => {
                if let Some(name) = v["dataset_name"].as_str() {
                    self.target(name);
                }
                let mut details = Vec::new();
                if let Some(kind @ ("bar" | "line" | "area" | "donut")) =
                    v["chart"]["kind"].as_str()
                {
                    details.push(format!("{kind} chart"));
                }
                if let Some(n) = v["saved_row_count"].as_u64() {
                    details.push(format!("{n} saved rows"));
                }
                for key in ["datasets", "columns", "results", "charts", "notebooks", "relationships"] {
                    if let Some(list) = v[key].as_array() {
                        details.push(format!("{} {key}", list.len()));
                    }
                }
                for key in [
                    "dataset_id",
                    "relationship_id",
                    "execution_id",
                    "chart_id",
                    "result_id",
                    "notebook_id",
                ] {
                    if let Some(id) = v[key].as_str().and_then(|s| Uuid::parse_str(s).ok()) {
                        details.push(format!("{} {id}", key.trim_end_matches("_id")));
                    }
                }
                (!details.is_empty()).then(|| details.join(" / "))
            }
            Err(message) => Some(match message.as_str() {
                "This dataset is not registered in the active project."
                | "The registered source revision changed. Inspect it again before querying."
                | "A bounded schema is unavailable for the registered revision."
                | "The registered source could not be opened."
                | "The registered source could not be inspected."
                | "The stored preview is truncated. Run a narrower query before charting it."
                | "That published result is unavailable in the active project."
                | "A new chart requires a title and chart specification."
                | "The DataForge tool arguments exceed the size limit." => message,
                _ => "DataForge could not complete this operation.".into(),
            }),
        };
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn operations_keep_identity_bound_details_and_exclude_rows() {
        let mut events = vec![TraceActivity::NativeTurn];
        let query = Tool::start("a", "dataforge_query", &json!({"title":"private"}));
        let start = query.0.clone();
        assert!(merge(&mut events, start.clone()));
        assert!(!merge(&mut events, start.clone()));
        let done = query.finish(Ok(json!({"saved_row_count":16,"rows":[["private"]]})));
        assert!(merge(&mut events, done.clone()));
        assert!(!merge(&mut events, start));
        assert!(!merge(&mut events, done));
        let failed =
            Tool::start("b", "dataforge_query", &Value::Null).finish(Err("private".into()));
        assert_eq!(failed.status, "failed");
        assert!(merge(&mut events, failed));
        let raw = trace::encode(&events).unwrap();
        assert!(!raw.contains("private"));
        assert!(raw.contains("16 saved rows"));
        assert_eq!(trace::decode(&raw).unwrap().len(), 3);
        for i in 0..160 {
            merge(
                &mut events,
                Tool::start(&i.to_string(), "dataforge_list_results", &Value::Null).0,
            );
        }
        bound(&mut events).unwrap();
        assert!(trace::encode(&events).unwrap().len() <= 15000);
        assert!(events.contains(&TraceActivity::ActivityLimited));
    }

    #[test]
    fn history_is_bound_to_original_thread_turn_conversation_and_account() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE conversation_turns(id,conversation_id,status,trace_json);
            CREATE TABLE conversation_native_turns(turn_id,thread_id,harness,account_digest,native_turn_id);
            INSERT INTO conversation_turns VALUES ('t','c','completed','[]');
            INSERT INTO conversation_native_turns VALUES ('t','thread','cli',x'01','turn');").unwrap();
        let history = vec![(
            "turn".into(),
            Tool::start("a", "dataforge_query", &Value::Null).finish(Ok(Value::Null)),
        )];
        let count = || {
            conn.query_row("SELECT trace_json FROM conversation_turns", [], |r| {
                Ok(trace::decode(&r.get::<_, String>(0)?)?.len())
            })
            .unwrap()
        };
        restore(&conn, "other", "thread", "cli", &[1], &history).unwrap();
        restore(&conn, "c", "replacement", "cli", &[1], &history).unwrap();
        restore(&conn, "c", "thread", "cli", &[2], &history).unwrap();
        assert_eq!(count(), 0);
        for _ in 0..2 {
            restore(&conn, "c", "thread", "cli", &[1], &history).unwrap();
        }
        assert_eq!(count(), 1);
    }
}
