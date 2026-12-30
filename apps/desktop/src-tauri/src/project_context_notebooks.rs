//! Committed Notebook metadata only. Never read output blobs, execute a cell, or infer
//! dependencies from source text. SQL bindings can be conservative and Python state is partial.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{error, storage_error, Result};
use super::{history, label};

const PAGE_BYTES: usize = 12 * 1024;

pub(super) fn page(conn: &Connection, notebook_id: Option<&str>, offset: i64) -> Result<Value> {
    if offset < 0 {
        return Err(error("invalid_offset", "Choose a valid Notebook page offset."));
    }
    let mut response = json!({"state":"committed","unsaved_drafts":"unavailable","offset":offset,"next_offset":null});
    let mut stmt = conn.prepare(
        "SELECT n.id,n.title,n.created_at,n.updated_at,COUNT(b.id),
                COUNT(CASE WHEN b.kind='code' THEN 1 END),
                COUNT(CASE WHEN b.kind='result' THEN 1 END),
                COUNT(CASE WHEN b.kind='chart' THEN 1 END)
         FROM (SELECT id,title,created_at,updated_at FROM notebooks WHERE ?1 IS NULL OR id=?1
               ORDER BY updated_at DESC,id LIMIT 13 OFFSET ?2) n
         LEFT JOIN notebook_blocks b ON b.notebook_id=n.id
         GROUP BY n.id ORDER BY n.updated_at DESC,n.id"
    ).map_err(|_| storage_error())?;
    let mut notebooks = stmt.query_map(params![notebook_id, if notebook_id.is_some() { 0 } else { offset }], |row| {
        Ok(json!({"notebook_id":row.get::<_,String>(0)?, "title":label(&row.get::<_,String>(1)?),
            "created_at":row.get::<_,String>(2)?, "updated_at":row.get::<_,String>(3)?,
            "cell_count":row.get::<_,i64>(4)?, "code_count":row.get::<_,i64>(5)?,
            "result_count":row.get::<_,i64>(6)?, "chart_count":row.get::<_,i64>(7)?}))
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    if let Some(id) = notebook_id {
        let notebook = notebooks.pop().ok_or_else(|| error("notebook_missing", "This Notebook is unavailable in this project."))?;
        let count = notebook["cell_count"].as_i64().unwrap_or_default();
        response["notebook"] = notebook;
        response["freshness_check"] = json!("metadata_only");
        response["lineage"] = json!("Recorded bindings only. SQL may bind unused sources and Python kernel state is unavailable.");
        let mut cells = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT b.id,b.position,b.kind,b.language,b.updated_at,
                CASE WHEN b.kind='code' THEN (
                    SELECT e.id FROM code_execution_outputs o JOIN executions e ON e.id=o.execution_id
                    WHERE o.block_id=b.id AND e.project_id=(SELECT id FROM project LIMIT 1)
                    ORDER BY e.started_at DESC,e.rowid DESC LIMIT 1)
                ELSE b.execution_id END
             FROM notebook_blocks b WHERE b.notebook_id=?1 ORDER BY b.position,b.id LIMIT 5 OFFSET ?2"
        ).map_err(|_| storage_error())?;
        let mut rows = stmt.query(params![id,offset]).map_err(|_| storage_error())?;
        let mut budget = PAGE_BYTES.saturating_sub(response.to_string().len() + 128);
        while let Some(row) = rows.next().map_err(|_| storage_error())? {
            let cell_id: String = row.get(0).map_err(|_| storage_error())?;
            let kind: String = row.get(2).map_err(|_| storage_error())?;
            let execution: Option<String> = row.get(5).map_err(|_| storage_error())?;
            let mut cell = json!({"cell_id":cell_id,"position":row.get::<_,i64>(1).map_err(|_| storage_error())?,
                "kind":kind,"language":row.get::<_,Option<String>>(3).map_err(|_| storage_error())?,
                "updated_at":row.get::<_,String>(4).map_err(|_| storage_error())?});
            if let Some(execution) = execution {
                cell["execution"] = execution_metadata(conn, &cell_id, &execution)?;
                if kind == "chart" {
                    cell["chart"] = chart(conn, id, &cell_id, &execution)?;
                }
            } else if kind == "code" {
                cell["output"] = json!("no_saved_output");
            }
            let bytes = cell.to_string().len() + 1;
            if bytes > budget { break; }
            budget -= bytes;
            cells.push(cell);
        }
        if offset + (cells.len() as i64) < count {
            if cells.is_empty() { return Err(storage_error()); }
            response["next_offset"] = json!(offset + cells.len() as i64);
        }
        response["cells"] = json!(cells);
    } else {
        if notebooks.len() > 12 {
            notebooks.truncate(12);
            response["next_offset"] = json!(offset + 12);
        }
        response["notebooks"] = json!(notebooks);
    }
    if response.to_string().len() > PAGE_BYTES { return Err(storage_error()); }
    Ok(response)
}

fn execution_metadata(conn: &Connection, cell_id: &str, execution: &str) -> Result<Value> {
    let saved = conn.query_row(
        "SELECT e.status,e.operation_type,e.dataset_id,e.source_fingerprint,e.representation_id,
                CASE WHEN length(CAST(e.parameters AS BLOB))<=65536 THEN e.parameters END,
                CASE WHEN b.kind='code' AND length(CAST(e.parameters AS BLOB))<=65536 AND json_valid(e.parameters)
                     THEN b.language=e.operation_type AND b.content=json_extract(e.parameters,
                         CASE b.language WHEN 'python' THEN '$.code' ELSE '$.sql' END) END,
                b.kind,p.hash IS NOT NULL
         FROM executions e JOIN notebook_blocks b ON b.id=?1
         LEFT JOIN code_execution_outputs o ON o.block_id=b.id AND o.execution_id=e.id
         LEFT JOIN code_output_blobs p ON p.hash=o.payload_hash
         WHERE e.id=?2 AND e.project_id=(SELECT id FROM project LIMIT 1)",
        params![cell_id, execution], |row| {
            let mut metadata = json!({"execution_id":execution,"status":label(&row.get::<_,String>(0)?),
                "operation":label(&row.get::<_,String>(1)?)});
            let dataset = row.get::<_,String>(2)?;
            let fingerprint = row.get::<_,String>(3)?;
            let representation = row.get::<_,Option<String>>(4)?;
            let parameters = row.get::<_,Option<String>>(5)?;
            if row.get::<_,String>(7)? == "code" {
                metadata["saved_code_matches"] = json!(row.get::<_,Option<bool>>(6)?);
                metadata["output_blob_present"] = json!(row.get::<_,bool>(8)?);
            }
            Ok((metadata,dataset,fingerprint,representation,parameters))
        }
    ).optional().map_err(|_| storage_error())?;
    let Some((mut metadata,dataset,fingerprint,representation,parameters)) = saved else {
        return Ok(json!({"status":"unavailable"}));
    };
    if !dataset.is_empty() {
        metadata["source"] = json!({"dataset_id":label(&dataset),"source_fingerprint":label(&fingerprint),
            "representation_id":representation.as_deref().map(label),
            "freshness":history::pin(conn,&dataset,&fingerprint,representation.as_deref())?});
    }
    if matches!(metadata["operation"].as_str(), Some("sql" | "python")) {
        metadata["dependencies"] = history::notebook_inputs(conn, parameters.as_deref().unwrap_or_default())?;
    }
    let mut stmt = conn.prepare(
        "SELECT n.id,n.name,n.row_count,n.deleted_at IS NOT NULL,p.hash IS NOT NULL
         FROM named_results n LEFT JOIN code_output_blobs p ON p.hash=n.payload_hash
         WHERE n.execution_id=?1 AND n.project_id=(SELECT id FROM project LIMIT 1)
         ORDER BY n.created_at DESC,n.id LIMIT 5"
    ).map_err(|_| storage_error())?;
    let mut results = stmt.query_map([execution], |row| {
        Ok(json!({"named_result_id":row.get::<_,String>(0)?, "name":row.get::<_,Option<String>>(1)?.as_deref().map(label),
            "row_count":row.get::<_,Option<i64>>(2)?, "released":row.get::<_,bool>(3)?, "blob_present":row.get::<_,bool>(4)?}))
    }).map_err(|_| storage_error())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    if results.len() > 4 {
        results.truncate(4);
        metadata["more_named_results"] = json!(true);
    }
    metadata["named_results"] = json!(results);
    Ok(metadata)
}

fn chart(conn: &Connection, notebook: &str, cell_id: &str, execution: &str) -> Result<Value> {
    let saved = conn.query_row(
        "SELECT c.source_block_id,c.capture,c.config_json,p.hash IS NOT NULL
         FROM notebook_charts c JOIN notebook_blocks b ON b.id=c.block_id AND b.execution_id=c.execution_id
         JOIN executions e ON e.id=c.execution_id AND e.source_fingerprint=c.source_fingerprint
         LEFT JOIN code_output_blobs p ON p.hash=c.preview_hash
         WHERE b.id=?1 AND e.project_id=(SELECT id FROM project LIMIT 1) AND e.status='succeeded'",
        [cell_id], |row| {
            let config = row.get::<_,Option<String>>(2)?;
            let mut chart = json!({"source_cell_id":row.get::<_,String>(0)?,"capture":row.get::<_,String>(1)?,
                "preview_blob_present":row.get::<_,bool>(3)?});
            if let Some(config) = config {
                chart["config"] = history::typed_metadata::<crate::notebook_chart::ChartConfig>(&config)
                    .unwrap_or_else(|| json!({"status":"unavailable"}));
            }
            Ok(chart)
        }
    ).optional().map_err(|_| storage_error())?;
    let Some(mut chart) = saved else { return Ok(json!({"status":"unavailable"})); };
    let source = chart["source_cell_id"].as_str().ok_or_else(storage_error)?;
    let current = crate::notebook_chart::source_current(conn, notebook, source, execution)?;
    chart["source_cell_matches"] = json!(current);
    Ok(chart)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{code_outputs, named_results, notebook, notebook_chart};

    fn fixture() -> (Connection, String) {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE project(id TEXT PRIMARY KEY);
            INSERT INTO project VALUES('p');
            CREATE TABLE datasets(id TEXT PRIMARY KEY,name TEXT,path TEXT,size_bytes INTEGER,
                modified_ns TEXT,fingerprint TEXT,status TEXT);").unwrap();
        crate::create_analytics_tables(&conn).unwrap();
        notebook::create_tables(&conn).unwrap();
        notebook::migrate_v34_to_v35(&conn).unwrap();
        code_outputs::create_tables(&conn).unwrap();
        named_results::create_tables(&conn).unwrap();
        notebook_chart::create_tables(&conn).unwrap();
        let id = notebook::create_in_connection(&conn, "Tier review").unwrap();
        (conn, id)
    }

    #[test]
    fn notebook_metadata_tracks_commits_bindings_and_cleared_output_without_disclosing_contents() {
        let (conn, id) = fixture();
        assert_eq!(page(&conn,None,0).unwrap()["notebooks"][0]["cell_count"], 0);
        let dataset = uuid::Uuid::new_v4().to_string();
        let representation = uuid::Uuid::new_v4().to_string();
        let result = uuid::Uuid::new_v4().to_string();
        let parameters = json!({"sql":"private SQL","inputs":[{"dataset_id":dataset,
            "representation_id":representation,"source_fingerprint":"a".repeat(64),"names":["private alias"]}],
            "result_inputs":[{"result_id":result}]}).to_string();
        conn.execute("INSERT INTO notebook_blocks VALUES('cell',?1,0,'code','private SQL',NULL,'sql','1','1')",[&id]).unwrap();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,
            parameters,started_at,status,schema_version) VALUES('run','p','','','sql',?1,'1','succeeded',2)",[parameters]).unwrap();
        conn.execute_batch("INSERT INTO code_output_blobs VALUES('hash',CAST('private data' AS BLOB));
            INSERT INTO code_execution_outputs VALUES('run','cell','hash');
            INSERT INTO named_results(id,project_id,name,execution_id,payload_hash,created_at)
            VALUES('published','p','totals','run','hash','1');").unwrap();
        let snapshot = page(&conn,Some(&id),0).unwrap();
        let execution = &snapshot["cells"][0]["execution"];
        assert_eq!(execution["saved_code_matches"],true);
        assert_eq!(execution["dependencies"]["inputs"][0]["representation_id"],representation);
        assert_eq!(execution["dependencies"]["inputs"][0]["freshness"]["status"],"unregistered");
        assert_eq!(execution["dependencies"]["inputs"][1]["named_result_id"],result);
        assert_eq!(execution["named_results"][0]["blob_present"],true);
        assert!(!snapshot.to_string().contains("private"));
        conn.execute_batch("UPDATE notebook_blocks SET content='new SQL',updated_at='2';
            UPDATE named_results SET payload_hash=NULL,deleted_at='2';").unwrap();
        let changed = page(&conn,Some(&id),0).unwrap();
        assert_eq!(changed["cells"][0]["execution"]["saved_code_matches"],false);
        assert_eq!(changed["cells"][0]["execution"]["named_results"][0]["released"],true);
        conn.execute_batch("DELETE FROM code_execution_outputs;").unwrap();
        assert_eq!(page(&conn,Some(&id),0).unwrap()["cells"][0]["output"],"no_saved_output");
        assert!(page(&conn,Some("not-this-project"),0).is_err());
    }

    #[test]
    fn chart_tracks_source_edits_and_configuration_while_preserving_its_pinned_execution() {
        let (conn,id) = fixture();
        conn.execute_batch("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,
            parameters,started_at,status,schema_version) VALUES('run','p','','','group','{}','1','succeeded',2);
            INSERT INTO code_output_blobs VALUES('hash',CAST('hidden rows' AS BLOB));").unwrap();
        let source = notebook::add_result_in_connection(&conn,&id,"run").unwrap();
        let chart = notebook::insert_chart(&conn,&id,&source,"run").unwrap();
        let mut config = json!({"schema_version":1,"kind":"bar","x_column_id":"c0","series_column_ids":["c1"],
            "title":"Tier revenue","x_label":"Tier","y_label":"Revenue","show_legend":false});
        conn.execute("INSERT INTO notebook_charts VALUES(?1,?2,'run','','saved','hash',?3)",
            params![chart.id,source,config.to_string()]).unwrap();
        let initial = page(&conn,Some(&id),0).unwrap();
        assert_eq!(initial["cells"][1]["chart"]["config"]["kind"],"bar");
        assert_eq!(initial["cells"][1]["chart"]["source_cell_matches"],true);
        assert!(!initial.to_string().contains("hidden rows"));
        conn.execute("DELETE FROM notebook_blocks WHERE id=?1",[&source]).unwrap();
        config["kind"] = json!("donut");
        conn.execute("UPDATE notebook_charts SET config_json=?1",[config.to_string()]).unwrap();
        let changed = page(&conn,Some(&id),0).unwrap();
        assert_eq!(changed["cells"][0]["execution"]["execution_id"],"run");
        assert_eq!(changed["cells"][0]["chart"]["config"]["kind"],"donut");
        assert_eq!(changed["cells"][0]["chart"]["source_cell_matches"],false);
    }

    #[test]
    fn paged_notebook_cells_preserve_document_order_and_bound_large_content() {
        let (conn,id) = fixture();
        for position in (0..17).rev() {
            conn.execute("INSERT INTO notebook_blocks VALUES(?1,?2,?3,'markdown',?4,NULL,NULL,'0','0')",
                params![position.to_string(),id,position,"private".repeat(2500)]).unwrap();
        }
        let mut offset = 0;
        loop {
            let response = page(&conn,Some(&id),offset).unwrap();
            assert!(response.to_string().len() <= PAGE_BYTES);
            assert!(!response.to_string().contains("private"));
            for cell in response["cells"].as_array().unwrap() {
                assert_eq!(cell["position"],offset);
                offset += 1;
            }
            if response["next_offset"].is_null() { break; }
            assert_eq!(response["next_offset"],offset);
        }
        assert_eq!(offset,17);
        assert!(page(&conn,Some(&id),-1).is_err());
    }
}
