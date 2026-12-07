use std::path::Path;

use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{analytics::{self, AnalyticsRequest}, error, now, storage_error, Result};

use super::{connected, context, summary};

const MAX_RESPONSE_BYTES: usize = 16 * 1024;
const MAX_PER_TURN: i64 = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposalResponse {
    schema_version: u32,
    dataset_id: String,
    request: AnalyticsRequest,
}

#[derive(Debug, Serialize)]
pub(super) struct Proposal {
    id: String,
    conversation_id: String,
    turn_id: String,
    investigation_id: String,
    dataset_id: String,
    source_fingerprint: String,
    request: AnalyticsRequest,
    created_at: String,
}

pub(crate) fn create_tables(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_proposals (
            id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            investigation_id TEXT NOT NULL REFERENCES investigations(id),
            dataset_id TEXT NOT NULL,
            source_fingerprint TEXT NOT NULL,
            request_json TEXT NOT NULL,
            schema_version INTEGER NOT NULL CHECK(schema_version=1),
            created_at TEXT NOT NULL,
            FOREIGN KEY(conversation_id,turn_id)
                REFERENCES conversation_turns(conversation_id,id) ON DELETE CASCADE,
            UNIQUE(turn_id,dataset_id,request_json)
        );
        CREATE INDEX IF NOT EXISTS conversation_proposals_order
            ON conversation_proposals(conversation_id,created_at,id);",
    ).map_err(|_| storage_error())
}

pub(super) fn propose(project: &Path, project_id: &str, conversation_id: &str, turn_id: &str, response: &str) -> Result<Proposal> {
    if response.is_empty() || response.len() > MAX_RESPONSE_BYTES {
        return Err(error("invalid_proposal", "The analytical proposal must be at most 16 KiB."));
    }
    let parsed: ProposalResponse = serde_json::from_str(response)
        .map_err(|_| error("invalid_proposal", "Use the versioned rows/group proposal format."))?;
    if parsed.schema_version != 1 || Uuid::parse_str(&parsed.dataset_id).ok()
        .filter(|id| id.get_version_num() == 4 && id.to_string() == parsed.dataset_id).is_none() {
        return Err(error("invalid_proposal", "Use version 1 and a registered dataset ID."));
    }
    let mut conn = connected(project, project_id)?;
    let conversation = summary(&conn, project_id, conversation_id)?;
    let turn_status: Option<String> = conn.query_row(
        "SELECT status FROM conversation_turns WHERE id=?1 AND conversation_id=?2",
        params![turn_id, conversation_id], |row| row.get(0),
    ).optional().map_err(|_| storage_error())?;
    if !matches!(turn_status.as_deref(), Some("running" | "completed")) {
        return Err(error("proposal_turn_missing", "The originating provider turn is unavailable."));
    }
    let dataset = analytics::validate_proposed_request(project, &parsed.dataset_id, &parsed.request)?;
    let request_json = serde_json::to_string(&parsed.request).map_err(|_| storage_error())?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let current_status: Option<String> = tx.query_row(
        "SELECT status FROM conversation_turns WHERE id=?1 AND conversation_id=?2",
        params![turn_id, conversation_id], |row| row.get(0),
    ).optional().map_err(|_| storage_error())?;
    if !matches!(current_status.as_deref(), Some("running" | "completed")) {
        return Err(error("proposal_turn_missing", "The originating provider turn is unavailable."));
    }
    let disclosed = context::pinned_dataset_fingerprint(&tx, conversation_id, turn_id, &parsed.dataset_id)?;
    if disclosed.as_deref() != Some(&dataset.fingerprint) {
        return Err(error("proposal_evidence_missing", "This dataset and revision were not disclosed for the originating turn."));
    }
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM conversation_proposals WHERE turn_id=?1", [turn_id], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if count >= MAX_PER_TURN { return Err(error("proposal_limit", "This turn has reached its proposal limit.")); }
    let duplicate: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversation_proposals WHERE turn_id=?1 AND dataset_id=?2 AND request_json=?3)",
        params![turn_id, parsed.dataset_id, request_json], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if duplicate { return Err(error("proposal_duplicate", "This turn already proposed that operation.")); }
    let item = Proposal {
        id: Uuid::new_v4().to_string(), conversation_id: conversation_id.into(), turn_id: turn_id.into(),
        investigation_id: conversation.investigation_id, dataset_id: parsed.dataset_id,
        source_fingerprint: dataset.fingerprint, request: parsed.request, created_at: now(),
    };
    tx.execute(
        "INSERT INTO conversation_proposals(id,conversation_id,turn_id,investigation_id,dataset_id,
            source_fingerprint,request_json,schema_version,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8)",
        params![item.id,item.conversation_id,item.turn_id,item.investigation_id,item.dataset_id,
            item.source_fingerprint,request_json,item.created_at],
    ).map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(item)
}

pub(super) fn list(project: &Path, project_id: &str, conversation_id: &str) -> Result<Vec<Proposal>> {
    let conn = connected(project, project_id)?;
    summary(&conn, project_id, conversation_id)?;
    let mut stmt = conn.prepare(
        "SELECT id,conversation_id,turn_id,investigation_id,dataset_id,source_fingerprint,request_json,created_at
         FROM conversation_proposals WHERE conversation_id=?1 ORDER BY created_at,id",
    ).map_err(|_| storage_error())?;
    let rows = stmt.query_map([conversation_id], |row| Ok((
        row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
        row.get::<_, String>(3)?, row.get::<_, String>(4)?, row.get::<_, String>(5)?,
        row.get::<_, String>(6)?, row.get::<_, String>(7)?,
    ))).map_err(|_| storage_error())?;
    rows.map(|row| {
        let (id,conversation_id,turn_id,investigation_id,dataset_id,source_fingerprint,request_json,created_at) =
            row.map_err(|_| storage_error())?;
        Ok(Proposal { id, conversation_id, turn_id, investigation_id, dataset_id, source_fingerprint,
            request: serde_json::from_str(&request_json).map_err(|_| storage_error())?, created_at })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{conversation, db};
    use serde_json::{json, Value};
    use std::{fs, path::PathBuf};

    fn setup() -> (PathBuf, String, String, String, String, PathBuf) {
        let root = std::env::temp_dir().join(format!("dataforge-proposal-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Proposal fixture", root.to_str().unwrap()).unwrap();
        let project = PathBuf::from(&state.project.path);
        let source = root.join("synthetic.csv");
        fs::write(&source, "Category,Amount\nA,7\nA,11\nB,2\n").unwrap();
        let dataset = crate::register_csv_inner(&project, source.to_str().unwrap()).unwrap();
        let chat = conversation::create(&project, &state.project.id).unwrap();
        context::set(&project, &state.project.id, &chat.summary.id,
            vec![context::Selection::Dataset { id: dataset.id.clone() }]).unwrap();
        let conn = db(&project).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        let turn = Uuid::new_v4().to_string();
        let timestamp = now();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,1,'running',?3,?3)", params![turn,chat.summary.id,timestamp]).unwrap();
        let evidence = context::assemble(&conn, &state.project.id, &chat.summary.id, 24 * 1024).unwrap();
        context::pin(&conn, &turn, &evidence).unwrap();
        (project,state.project.id,chat.summary.id,turn,dataset.id,source)
    }

    fn response(dataset: &str, request: Value) -> String {
        json!({"schema_version":1,"dataset_id":dataset,"request":request}).to_string()
    }

    #[test]
    fn synthetic_rows_and_group_proposals_persist_without_execution_or_authorization() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let rows = response(&dataset, json!({"kind":"rows","filters":{"op":"gt","column":"Amount","value":"5"},
            "sort":[{"column":"Amount","direction":"desc","nulls":"last"}],"limit":10,"offset":0}));
        let first = propose(&project,&project_id,&conversation_id,&turn,&rows).unwrap();
        let grouped = response(&dataset, json!({"kind":"group","group_by":["Category"],
            "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],
            "sort":[{"column":"total","direction":"desc","nulls":"last"}],"limit":10}));
        let second = propose(&project,&project_id,&conversation_id,&turn,&grouped).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(first.conversation_id, conversation_id);
        assert_eq!(first.turn_id, turn);
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&rows).unwrap_err().code,"proposal_duplicate");
        let conn = db(&project).unwrap();
        let counts: (i64,i64,i64) = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM plan_steps), (SELECT COUNT(*) FROM executions),
                (SELECT COUNT(*) FROM representations)", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(counts, (0,0,0));
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let saved = list(&project,&project_id,&conversation_id).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].investigation_id, first.investigation_id);
        assert_eq!(saved[1].source_fingerprint, first.source_fingerprint);
    }

    #[test]
    fn rejects_untrusted_parameters_foreign_turns_and_changed_sources() {
        let (project,project_id,conversation_id,turn,dataset,source) = setup();
        let valid = response(&dataset, json!({"kind":"rows","limit":10}));
        let other = conversation::create(&project,&project_id).unwrap();
        assert_eq!(propose(&project,&project_id,&other.summary.id,&turn,&valid).unwrap_err().code,"proposal_turn_missing");
        assert!(propose(&project,"another-project",&conversation_id,&turn,&valid).is_err());
        for request in [
            json!({"kind":"rows","filters":{"op":"eq","column":"Unknown","value":"1"}}),
            json!({"kind":"rows","filters":{"op":"gt","column":"Category","value":"1"}}),
            json!({"kind":"rows","filters":{"op":"gt","column":"Amount","value":"not-a-number"}}),
            json!({"kind":"rows","sort":[{"column":"Unknown","direction":"asc","nulls":"last"}]}),
            json!({"kind":"rows","limit":201}),
            json!({"kind":"group","group_by":["Unknown"],"aggregations":[{"op":"count","column":null,"alias":"n"}]}),
            json!({"kind":"group","aggregations":[{"op":"sum","column":"Category","alias":"total"}]}),
            json!({"kind":"group","aggregations":[{"op":"median","column":"Amount","alias":"median"}]}),
            json!({"kind":"sql","sql":"SELECT * FROM datasets"}),
            json!({"kind":"rows","python":"print(1)"}),
        ] {
            assert!(propose(&project,&project_id,&conversation_id,&turn,&response(&dataset,request)).is_err());
        }
        assert!(propose(&project,&project_id,&conversation_id,&turn,&response(&Uuid::new_v4().to_string(),json!({"kind":"rows"}))).is_err());
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&"x".repeat(MAX_RESPONSE_BYTES + 1)).unwrap_err().code,"invalid_proposal");
        let other_source = source.with_file_name("undisclosed.csv");
        fs::write(&other_source,"Category,Amount\nA,1\n").unwrap();
        let undisclosed = crate::register_csv_inner(&project,other_source.to_str().unwrap()).unwrap();
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&response(&undisclosed.id,json!({"kind":"rows"}))).unwrap_err().code,"proposal_evidence_missing");
        let mut unknown: Value = serde_json::from_str(&valid).unwrap();
        unknown["unexpected"] = json!(true);
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&unknown.to_string()).unwrap_err().code,"invalid_proposal");
        unknown = serde_json::from_str(&valid).unwrap();
        unknown["schema_version"] = json!(2);
        assert_eq!(propose(&project,&project_id,&conversation_id,&turn,&unknown.to_string()).unwrap_err().code,"invalid_proposal");
        fs::write(&source,"Category,Amount\nA,70\nA,11\nB,2\n").unwrap();
        assert!(propose(&project,&project_id,&conversation_id,&turn,&valid).is_err());
        assert!(list(&project,&project_id,&conversation_id).unwrap().is_empty());
    }

    #[test]
    fn migrates_existing_conversation_project_and_rejects_unpinned_turns() {
        let (project,project_id,conversation_id,turn,dataset,_) = setup();
        let conn = db(&project).unwrap();
        conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1", [&turn]).unwrap();
        conn.execute_batch("DROP TABLE conversation_proposals; PRAGMA user_version=18;").unwrap();
        drop(conn);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let valid = response(&dataset,json!({"kind":"rows"}));
        assert!(propose(&project,&project_id,&conversation_id,&turn,&valid).is_ok());
        let conn = db(&project).unwrap();
        let local_turn = Uuid::new_v4().to_string();
        let timestamp = now();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,2,'local_only',?3,?3)", params![local_turn,conversation_id,timestamp]).unwrap();
        assert_eq!(propose(&project,&project_id,&conversation_id,&local_turn,&valid).unwrap_err().code,"proposal_turn_missing");
        let unpinned_turn = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,3,'completed',?3,?3)", params![unpinned_turn,conversation_id,timestamp]).unwrap();
        assert_eq!(propose(&project,&project_id,&conversation_id,&unpinned_turn,&valid).unwrap_err().code,"proposal_evidence_missing");
        drop(conn);
        conversation::delete(&project,&project_id,&conversation_id).unwrap();
        let conn = db(&project).unwrap();
        let remaining: i64 = conn.query_row("SELECT COUNT(*) FROM conversation_proposals",[],|row|row.get(0)).unwrap();
        assert_eq!(remaining,0);
    }
}
