//! Project-wide execution metadata. Row retrieval stays in the scoped result tools.
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::{analytics::AnalyticsRequest, conversation::chart::ChartSpec, error, notebook_chart::ChartConfig,
    storage_error, Result};
use super::{label, sources};

const PAGE_BYTES: usize = 11 * 1024;
const EXECUTIONS: usize = 8;

// Never serialize arbitrary execution parameters or messages. Filter literals can
// contain customer data, and Notebook parameters include executable cell text.
fn scrub(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            if fields.contains_key("op") && fields.remove("value").is_some() {
                fields.insert("value_omitted".into(), Value::Bool(true));
            }
            for item in fields.values_mut() { scrub(item); }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        Value::String(text) => *text = label(text),
        _ => {}
    }
}

pub(super) fn typed_metadata<T: serde::de::DeserializeOwned + serde::Serialize>(text: &str) -> Option<Value> {
    let mut value = serde_json::to_value(serde_json::from_str::<T>(text).ok()?).ok()?;
    scrub(&mut value);
    Some(value)
}

pub(super) fn pin(conn: &Connection, id: &str, fingerprint: &str, representation: Option<&str>) -> Result<Value> {
    let mut freshness = sources::freshness(conn, id, representation)?;
    let current = freshness["registered_fingerprint"].as_str();
    let matches = current.filter(|_| !fingerprint.is_empty()).map(|hash| hash == fingerprint);
    freshness["fingerprint_matches"] = json!(matches);
    if (matches == Some(false) || freshness["representation_status"] == "changed") && freshness["status"] == "ready" {
        freshness["status"] = json!("changed");
    } else if matches.is_none() && freshness["status"] == "ready" {
        freshness["status"] = json!("unverified");
    }
    Ok(freshness)
}

pub(super) fn notebook_inputs(conn: &Connection, text: &str) -> Result<Value> {
    let Ok(record) = serde_json::from_str::<Value>(text) else { return Ok(Value::Null) };
    let Some(inputs) = record["inputs"].as_array() else { return Ok(Value::Null) };
    let mut references = Vec::new();
    let result_inputs = record["result_inputs"].as_array().map(Vec::as_slice).unwrap_or_default();
    for input in inputs.iter().chain(result_inputs).take(8) {
        let kind = input["kind"].as_str();
        let dataset = input["dataset_id"].as_str().or_else(|| match kind {
            Some("dataset" | "file_reference") => input["id"].as_str(),
            _ => None,
        });
        let reference = if let Some(dataset) = dataset {
            let fingerprint = input["source_fingerprint"].as_str().unwrap_or_default();
            let representation = input["representation_id"].as_str().filter(|v| !v.is_empty());
            json!({"dataset_id":label(dataset),"source_fingerprint":label(fingerprint),
                "representation_id":representation.map(label),"freshness":pin(conn, dataset, fingerprint, representation)?})
        } else {
            let id = input["id"].as_str().map(label);
            match kind {
                Some("named_result") => json!({"named_result_id":id}),
                Some("sql_result") => json!({"execution_id":id}),
                _ => json!({"named_result_id":input["result_id"].as_str().map(label),
                    "execution_id":input["execution_id"].as_str().map(label)}),
            }
        };
        references.push(reference);
    }
    Ok(json!({"cell_id":record["code_block_id"].as_str().map(label),
        "inputs_omitted":inputs.len() + result_inputs.len() - references.len(), "inputs":references}))
}

// Link transformed charts through their original query, and require a live
// Session Result payload for charts created from named results. No payload or
// preview body is selected. Guarded and Notebook charts retain their own IDs.
const ARTIFACTS: &str = "
    SELECT CASE WHEN a.chart_json IS NULL THEN 'native_result' ELSE 'native_chart' END AS kind,
        a.id AS id,a.title AS title,t.conversation_id AS conversation_id,a.source_result_id AS source_result_id,
        base.named_result_id AS named_result_id,a.chart_json AS config,
        CASE WHEN base.named_result_id IS NOT NULL AND blob.hash IS NULL THEN 'unavailable'
             WHEN base.preview_json IS NOT NULL THEN 'saved_preview' ELSE 'unavailable' END AS availability,
        a.created_at AS saved_at, NULL AS notebook_id, NULL AS evidence_id
    FROM conversation_native_results base
    JOIN conversation_native_results a ON a.id=base.id OR a.source_result_id=base.id
    JOIN conversation_turns t ON t.id=a.turn_id
    JOIN conversation_turns origin ON origin.id=base.turn_id AND origin.conversation_id=t.conversation_id
    JOIN conversations c ON c.id=t.conversation_id AND c.project_id=(SELECT id FROM project LIMIT 1)
    LEFT JOIN named_results n ON n.id=base.named_result_id AND n.execution_id=base.execution_id
        AND n.project_id=c.project_id AND n.deleted_at IS NULL
    LEFT JOIN code_output_blobs blob ON blob.hash=n.payload_hash
    WHERE base.execution_id=?1
    UNION ALL
    SELECT 'session_result',n.id,n.name,NULL,NULL,n.id,NULL,
        CASE WHEN n.deleted_at IS NOT NULL THEN 'released' WHEN b.hash IS NULL THEN 'unavailable' ELSE 'stored' END,
        n.created_at,NULL,NULL
    FROM named_results n LEFT JOIN code_output_blobs b ON b.hash=n.payload_hash
    WHERE n.execution_id=?1 AND n.project_id=(SELECT id FROM project LIMIT 1)
    UNION ALL
    SELECT 'guarded_result',p.id,NULL,p.conversation_id,NULL,NULL,g.config_json,
        CASE WHEN p.result_preview_json IS NOT NULL THEN 'saved_preview' ELSE 'unavailable' END,
        p.created_at,NULL,p.evidence_id
    FROM conversation_proposals p JOIN conversations c ON c.id=p.conversation_id
    LEFT JOIN analytical_chart_configs g ON g.execution_id=p.execution_id AND g.evidence_id=p.evidence_id
        AND g.source_fingerprint=p.source_fingerprint
    WHERE p.execution_id=?1 AND p.run_status='succeeded' AND c.project_id=(SELECT id FROM project LIMIT 1)
    UNION ALL
    SELECT 'notebook_chart',g.block_id,NULL,NULL,NULL,NULL,g.config_json,
        CASE WHEN h.hash IS NULL THEN 'unavailable' ELSE 'saved_preview' END,b.updated_at,b.notebook_id,NULL
    FROM notebook_charts g JOIN notebook_blocks b ON b.id=g.block_id AND b.execution_id=g.execution_id
    LEFT JOIN code_output_blobs h ON h.hash=g.preview_hash
    WHERE g.execution_id=?1 AND g.source_fingerprint=(SELECT source_fingerprint FROM executions WHERE id=?1)
    UNION ALL
    SELECT 'notebook_output',o.block_id,NULL,NULL,NULL,NULL,NULL,
        CASE WHEN h.hash IS NULL THEN 'unavailable' ELSE 'stored' END,NULL,b.notebook_id,NULL
    FROM code_execution_outputs o LEFT JOIN notebook_blocks b ON b.id=o.block_id
    LEFT JOIN code_output_blobs h ON h.hash=o.payload_hash WHERE o.execution_id=?1
    UNION ALL
    SELECT 'evidence',v.id,i.title,NULL,NULL,v.result_id,NULL,'reference',v.created_at,NULL,v.id
    FROM investigation_evidence v JOIN investigations i ON i.id=v.investigation_id
    WHERE v.execution_id=?1 AND i.project_id=(SELECT id FROM project LIMIT 1)
    ORDER BY saved_at DESC,id DESC,kind LIMIT ?2 OFFSET ?3";

fn artifacts(conn: &Connection, id: &str, offset: i64, detail: bool) -> Result<(Vec<Value>, bool)> {
    let limit = if detail { 12 } else { 3 };
    let mut stmt = conn.prepare_cached(ARTIFACTS).map_err(|_| storage_error())?;
    let rows = stmt.query_map(params![id, limit + 1, offset], |row| {
        let kind: String = row.get("kind")?;
        let mut item = json!({"kind":kind,"id":label(&row.get::<_,String>("id")?),
            "availability":row.get::<_,String>("availability")?});
        for key in ["title","conversation_id","source_result_id","named_result_id","notebook_id","evidence_id"] {
            if let Some(text) = row.get::<_,Option<String>>(key)? { item[key] = json!(label(&text)); }
        }
        if let Some(config) = row.get::<_,Option<String>>("config")? {
            let spec = if kind == "notebook_chart" { typed_metadata::<ChartConfig>(&config) }
                else { typed_metadata::<ChartSpec>(&config) };
            item["chart"] = spec.filter(|value| value["schema_version"] == 1)
                .unwrap_or_else(|| json!({"status":"unverified"}));
        }
        Ok(item)
    }).map_err(|_| storage_error())?;
    let mut items = Vec::new();
    let mut bytes = 0;
    for row in rows {
        let item = row.map_err(|_| storage_error())?;
        bytes += item.to_string().len() + 1;
        if items.len() == limit || bytes > 5 * 1024 { return Ok((items, true)); }
        items.push(item);
    }
    Ok((items, false))
}

pub(super) fn page(conn: &Connection, execution_id: Option<&str>, offset: i64) -> Result<Value> {
    if !(0..=i64::MAX - 12).contains(&offset) {
        return Err(error("invalid_offset", "Choose a valid nonnegative history offset."));
    }
    let detail = execution_id.is_some();
    let artifact_offset = if detail { offset } else { 0 };
    let selection = if detail { "AND id=?1" } else { "" };
    let mut stmt = conn.prepare(&format!(
        "SELECT id,dataset_id,source_fingerprint,representation_id,operation_type,status,started_at,
            result_row_count,investigation_id,duckdb_version,schema_version,
            CASE WHEN length(CAST(parameters AS BLOB))<=65536 THEN parameters END
         FROM executions WHERE project_id=(SELECT id FROM project LIMIT 1)
            {selection} ORDER BY started_at DESC,id DESC LIMIT ?2 OFFSET ?3"
    )).map_err(|_| storage_error())?;
    let mut rows = stmt.query(params![execution_id, EXECUTIONS + 1, if detail { 0 } else { offset }])
        .map_err(|_| storage_error())?;
    let mut items = Vec::new();
    let mut bytes = 0;
    let mut next_offset = None;
    while let Some(row) = rows.next().map_err(|_| storage_error())? {
        if items.len() == EXECUTIONS {
            next_offset = Some(offset + items.len() as i64);
            break;
        }
        let text = |index| row.get::<_,String>(index).map_err(|_| storage_error());
        let optional = |index| row.get::<_,Option<String>>(index).map_err(|_| storage_error());
        let id = text(0)?;
        let dataset = text(1)?;
        let fingerprint = text(2)?;
        let representation = optional(3)?;
        let operation = text(4)?;
        let mut item = json!({"execution_id":label(&id),"operation":label(&operation),"status":label(&text(5)?),
            "started_at":label(&text(6)?),
            "result_row_count":row.get::<_,Option<i64>>(7).map_err(|_| storage_error())?,
            "investigation_id":optional(8)?.as_deref().map(label),"duckdb_version":optional(9)?.as_deref().map(label),
            "schema_version":row.get::<_,i64>(10).map_err(|_| storage_error())?});
        if !dataset.is_empty() {
            item["dataset_id"] = json!(label(&dataset));
            item["source_fingerprint"] = json!(label(&fingerprint));
            item["representation_id"] = json!(representation.as_deref().map(label));
            item["freshness"] = pin(conn, &dataset, &fingerprint, representation.as_deref())?;
        }
        let parameters = optional(11)?.unwrap_or_default();
        let metadata = match operation.as_str() {
            "group" | "rows" => typed_metadata::<AnalyticsRequest>(&parameters).unwrap_or_default(),
            "sql" | "python" => notebook_inputs(conn, &parameters)?,
            _ => Value::Null,
        };
        if metadata.is_null() || metadata.to_string().len() > 4096 {
            item["request_status"] = json!("unavailable_or_oversized");
        } else {
            item["request"] = metadata;
        }
        let (linked, more) = artifacts(conn, &id, artifact_offset, detail)?;
        if more {
            item["next_artifact_offset"] = json!(artifact_offset + linked.len() as i64);
            if detail { next_offset = Some(offset + linked.len() as i64); }
        }
        item["result_status"] = json!(if item["status"] != "succeeded" {
            "no_successful_result"
        } else if linked.iter().any(|link| matches!(link["availability"].as_str(), Some("stored" | "saved_preview"))) {
            "stored_output_or_preview"
        } else if more || artifact_offset > 0 {
            "see_other_artifact_pages"
        } else if matches!(operation.as_str(), "rows" | "group") && representation.is_some() {
            "pinned_replay_unverified"
        } else {
            "no_saved_output"
        });
        item["artifacts"] = json!(linked);
        bytes += item.to_string().len() + 1;
        if bytes > PAGE_BYTES {
            if items.is_empty() { return Err(error("project_context_size", "Saved execution metadata exceeds the context limit.")); }
            next_offset = Some(offset + items.len() as i64);
            break;
        }
        items.push(item);
    }
    if detail && items.is_empty() {
        return Err(error("execution_missing", "This execution is unavailable in the active project."));
    }
    Ok(json!({"executions":items,"next_offset":next_offset}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    #[test]
    fn bounded_history_preserves_query_and_chart_pins_without_disclosing_rows_or_code() {
        let root = std::env::temp_dir().join(format!("dataforge-history-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Context", root.to_str().unwrap()).unwrap();
        let path = Path::new(&state.project.path);
        let source = root.join("Sales.csv");
        fs::write(&source, "tier,revenue\nprivate-row,50\n").unwrap();
        let dataset = crate::register_csv_inner(path, source.to_str().unwrap()).unwrap();
        crate::conversation::create(path, &state.project.id).unwrap();
        let conn = crate::db(path).unwrap();
        let request = json!({"kind":"group","group_by":["tier"],"limit":10,
            "aggregations":[{"op":"sum","column":"revenue","alias":"total"}],
            "filters":{"op":"eq","column":"tier","value":"secret-filter"}});
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,
            parameters,started_at,status,schema_version,result_row_count)
            VALUES('run',?1,?2,?3,'group',?4,'2026','succeeded',1,1)",
            params![state.project.id,dataset.id,dataset.fingerprint,request.to_string()]).unwrap();
        conn.execute_batch("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at,
                request_origin,purpose,request_text,payload_snapshot)
            SELECT 'turn',id,1,'running','2026','2026','analyst','ask','secret-question','secret-snapshot'
            FROM conversations LIMIT 1;
            INSERT INTO conversation_native_results(id,turn_id,execution_id,dataset_name,preview_json,title,created_at)
            VALUES('original','turn','run','Sales','{\"rows\":[[\"private-row\"]]}','Revenue by tier','2026');
            INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES('foreign','other-project','','','rows','{}','2026','succeeded',1);
            INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            SELECT 'code',id,'','','python','{\"code\":\"secret-code\",\"inputs\":[]}','2025','succeeded',3 FROM project;").unwrap();
        let spec = json!({"schema_version":1,"kind":"bar","category":"tier","value":"total",
            "x_label":"Tier","y_label":"Revenue","show_legend":false});
        for i in 0..16 {
            conn.execute("INSERT INTO conversation_native_results(id,turn_id,source_result_id,chart_json,title,created_at)
                VALUES(?1,'turn','original',?2,'Revenue by tier','2027')",
                params![format!("chart-{i:02}"),spec.to_string()]).unwrap();
        }
        let result = page(&conn, None, 0).unwrap();
        assert_eq!(result["executions"].as_array().unwrap().len(), 2);
        let first = &result["executions"][0];
        assert_eq!(first["request"]["group_by"][0], "tier");
        assert_eq!(first["request"]["aggregations"][0]["op"], "sum");
        assert_eq!(first["request"]["filters"]["value_omitted"], true);
        assert_eq!(first["freshness"]["fingerprint_matches"], true);
        assert_eq!(first["artifacts"][0]["chart"], spec);
        assert_eq!(first["artifacts"][0]["source_result_id"], "original");
        for private in ["private-row","secret-filter","secret-code","secret-question","secret-snapshot","foreign"] {
            assert!(!result.to_string().contains(private));
        }
        assert!(page(&conn, Some("foreign"), 0).is_err());
        assert!(page(&conn, None, -1).is_err());

        conn.execute("UPDATE conversation_native_results SET chart_json=?1 WHERE id='chart-15'",
            [spec.to_string().replace("\"bar\"", "\"donut\"")]).unwrap();
        conn.execute("UPDATE datasets SET fingerprint=?1", ["a".repeat(64)]).unwrap();
        drop(conn);
        let conn = crate::db(path).unwrap();
        let updated = page(&conn, Some("run"), 0).unwrap();
        let execution = &updated["executions"][0];
        assert_eq!(execution["source_fingerprint"], dataset.fingerprint);
        assert_eq!(execution["freshness"]["status"], "changed");
        assert_eq!(execution["artifacts"][0]["chart"]["kind"], "donut");
        let after = updated["next_offset"].as_i64().unwrap();
        let remaining = page(&conn, Some("run"), after).unwrap();
        assert_eq!(after as usize + remaining["executions"][0]["artifacts"].as_array().unwrap().len(), 17);
        conn.execute_batch("WITH RECURSIVE runs(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM runs WHERE n < 250)
            INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            SELECT 'saved-' || n,project.id,'','','rows','{\"kind\":\"rows\"}','2028','succeeded',1 FROM runs,project;").unwrap();
        let history = page(&conn, None, 0).unwrap();
        assert!(history.to_string().len() <= 12 * 1024);
        assert_eq!(history["next_offset"], EXECUTIONS);
        assert_ne!(history["executions"][0]["execution_id"], page(&conn, None, EXECUTIONS as i64).unwrap()["executions"][0]["execution_id"]);
        drop(conn);
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }
}
