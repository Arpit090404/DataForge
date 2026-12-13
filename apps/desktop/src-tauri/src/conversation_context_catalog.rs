use std::path::Path;

use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;

use super::{read, records, EvidenceNotice, Selection, MAX_SELECTIONS};
use crate::{conversation, error, storage_error, Result};

const PAGE_SIZE: usize = 100;
const MAX_QUERY_CHARS: usize = 128;

// Search metadata only. Do not hydrate Notebook content, source files, or saved output bodies.
const CATALOG: &str = "WITH numbered_cells AS (
    SELECT id,notebook_id,kind,language,ROW_NUMBER() OVER(PARTITION BY notebook_id ORDER BY position,id) AS cell_number
    FROM notebook_blocks
), options(kind,id,label,detail,listed) AS (
    SELECT 'dataset',d.id,substr(d.name,1,255),'Registered dataset',1 FROM datasets d
    UNION ALL
    SELECT 'notebook_cell',b.id,substr(n.title,1,120) || ' · Cell ' || b.cell_number,
        CASE b.kind WHEN 'markdown' THEN 'Text cell' WHEN 'code' THEN upper(b.language) || ' cell' ELSE 'Result cell' END,1
        FROM numbered_cells b JOIN notebooks n ON n.id=b.notebook_id
    UNION ALL
    SELECT 'retained_output',e.id,
        COALESCE(substr(n.title,1,120) || ' · Cell ' || b.cell_number, 'Notebook output'),
        upper(e.operation_type) || ' output · ' || substr(e.started_at,1,25),1
        FROM code_execution_outputs o JOIN executions e ON e.id=o.execution_id AND e.project_id=?1
        LEFT JOIN numbered_cells b ON b.id=o.block_id LEFT JOIN notebooks n ON n.id=b.notebook_id
        WHERE e.operation_type IN ('sql','python')
    UNION ALL
    SELECT 'analytical_result',r.id,COALESCE(substr(r.name,1,64),'Session result ' || substr(r.id,1,8)),
        'Named result · ' || substr(r.created_at,1,25),r.deleted_at IS NULL
        FROM named_results r JOIN executions e ON e.id=r.execution_id AND e.project_id=r.project_id
        WHERE r.project_id=?1
    UNION ALL
    SELECT 'analytical_result',e.id,
        CASE e.operation_type WHEN 'rows' THEN 'Rows' ELSE 'Group summary' END ||
        COALESCE(' · ' || substr(d.name,1,255),''),
        'Recorded execution · ' || substr(e.started_at,1,25),1
        FROM executions e LEFT JOIN datasets d ON d.id=e.dataset_id
        WHERE e.project_id=?1 AND e.status='succeeded' AND e.operation_type IN ('rows','group')
) ";

#[derive(Debug, Serialize)]
pub(crate) struct ContextOption {
    #[serde(flatten)]
    notice: EvidenceNotice,
    label: String,
    detail: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Options {
    items: Vec<ContextOption>,
    has_more: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct State {
    selected: Vec<ContextOption>,
    limit: usize,
}

fn selection_kind(selection: &Selection) -> &'static str {
    match selection {
        Selection::Dataset { .. } => "dataset",
        Selection::NotebookCell { .. } => "notebook_cell",
        Selection::RetainedOutput { .. } => "retained_output",
        Selection::AnalyticalResult { .. } => "analytical_result",
    }
}

pub(super) fn label_for(conn: &rusqlite::Connection, project_id: &str, item: &Selection) -> Result<(String, Option<String>)> {
    let sql = format!("{CATALOG} SELECT label,detail FROM options WHERE kind=?2 AND id=?3 LIMIT 1");
    let label = conn.query_row(&sql, params![project_id, selection_kind(item), item.id()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    }).optional().map_err(|_| storage_error())?;
    Ok(label.unwrap_or_else(|| {
        let kind = match item {
            Selection::Dataset { .. } => "Missing dataset",
            Selection::NotebookCell { .. } => "Missing Notebook cell",
            Selection::RetainedOutput { .. } => "Missing retained output",
            Selection::AnalyticalResult { .. } => "Missing session result",
        };
        (kind.to_owned(), Some(item.id()[..8].to_owned()))
    }))
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<ContextOption> {
    let id = row.get(1)?;
    let selection = match row.get::<_, String>(0)?.as_str() {
        "dataset" => Selection::Dataset { id },
        "notebook_cell" => Selection::NotebookCell { id },
        "retained_output" => Selection::RetainedOutput { id },
        "analytical_result" => Selection::AnalyticalResult { id },
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(ContextOption {
        notice: EvidenceNotice { selection, status: None, limitations: Vec::new() },
        label: row.get(2)?,
        detail: row.get(3)?,
    })
}

pub(crate) fn list(project: &Path, project_id: &str, id: &str, query: &str) -> Result<Options> {
    let query = query.trim();
    if query.chars().take(MAX_QUERY_CHARS + 1).count() > MAX_QUERY_CHARS {
        return Err(error("invalid_context_query", "Use up to 128 characters to search context."));
    }
    let conn = conversation::connected(project, project_id)?;
    conversation::summary(&conn, project_id, id)?;
    let sql = format!("{CATALOG} SELECT kind,id,label,detail FROM (
        SELECT kind,id,label,detail,ROW_NUMBER() OVER(PARTITION BY kind ORDER BY label COLLATE NOCASE,id) AS rank
        FROM options WHERE listed=1 AND (instr(lower(label),lower(?2))>0 OR instr(lower(detail),lower(?2))>0
            OR instr(replace(kind,'_',' '),lower(?2))>0)) ORDER BY rank,kind LIMIT ?3");
    let mut stmt = conn.prepare(&sql).map_err(|_| storage_error())?;
    let rows = stmt.query_map(params![project_id, query, PAGE_SIZE + 1], from_row).map_err(|_| storage_error())?;
    let mut items = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| storage_error())?;
    let has_more = items.len() > PAGE_SIZE;
    items.truncate(PAGE_SIZE);
    Ok(Options { items, has_more })
}

pub(crate) fn state(project: &Path, project_id: &str, id: &str) -> Result<State> {
    let mut conn = conversation::connected(project, project_id)?;
    let tx = conn.transaction().map_err(|_| storage_error())?;
    conversation::summary(&tx, project_id, id)?;
    let selection = read(&tx, id)?.1;
    let mut selected = Vec::with_capacity(selection.len());
    if !selection.is_empty() {
        let sql = format!("{CATALOG} SELECT label,detail FROM options WHERE kind=?2 AND id=?3 LIMIT 1");
        let mut stmt = tx.prepare(&sql).map_err(|_| storage_error())?;
        for item in selection {
            let (label, detail) = stmt.query_row(params![project_id, selection_kind(&item), item.id()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            }).optional().map_err(|_| storage_error())?.unwrap_or_else(|| {
                let label = match item {
                    Selection::Dataset { .. } => "Missing dataset",
                    Selection::NotebookCell { .. } => "Missing Notebook cell",
                    Selection::RetainedOutput { .. } => "Missing retained output",
                    Selection::AnalyticalResult { .. } => "Missing session result",
                };
                (label.to_owned(), Some(item.id()[..8].to_owned()))
            });
            let snapshot = records::resolve(&tx, project_id, &item)?;
            selected.push(ContextOption { notice: EvidenceNotice::from_snapshot(item, &snapshot), label, detail });
        }
    }
    tx.commit().map_err(|_| storage_error())?;
    Ok(State { selected, limit: MAX_SELECTIONS })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn picker_searches_all_record_kinds_and_only_returns_labels() {
        let root = std::env::temp_dir().join(format!("chat-catalog-{}", Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Catalog", root.to_str().unwrap()).unwrap().project;
        let path = PathBuf::from(project.path);
        let first = conversation::create(&path, &project.id).unwrap().summary.id;
        let second = conversation::create(&path, &project.id).unwrap().summary.id;
        let conn = crate::db(&path).unwrap();
        let csv = root.join("Revenue 100%.csv");
        std::fs::write(&csv, "region\nwest\n").unwrap();
        let dataset = crate::register_csv_inner(&path, csv.to_str().unwrap()).unwrap();
        let notebook = crate::notebook::create_in_connection(&conn, "Revenue plan").unwrap();
        let block = crate::notebook::add_block_inner(&path, &notebook, "code", "DO_NOT_EXPORT_CELL_CODE",
            None, None, None, Some("python")).unwrap();
        let cell = serde_json::to_value(block).unwrap()["id"].as_str().unwrap().to_owned();
        conn.execute("UPDATE notebook_blocks SET position=5 WHERE id=?1", [&cell]).unwrap();
        let execution = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,
            started_at,status,schema_version) VALUES(?1,?2,'','','python',?3,?4,'succeeded',1)", params![execution,
            project.id, json!({"code":"DO_NOT_EXPORT_CELL_CODE"}).to_string(), crate::now()]).unwrap();
        crate::code_outputs::store(&conn, &cell, &execution, "python", &json!({"outputs":[
            {"kind":"stdout","text":"DO_NOT_EXPORT_OUTPUT"}
        ]})).unwrap();
        let result = crate::named_results::publish(&conn, "Revenue_summary", &execution, &crate::named_results::Table {
            columns: vec![crate::analytics::ResultColumn { name: "region".into(), data_type: "text".into() }],
            rows: vec![vec![Some("DO_NOT_EXPORT_RESULT".into())]],
        }, None).unwrap();

        let found = list(&path, &project.id, &first, "  reVENue  ").unwrap();
        assert_eq!(found.items.len(), 4);
        assert!(!found.has_more);
        assert_eq!(found.items.iter().filter(|option| option.label.ends_with("Cell 1")).count(), 2);
        let records = found.items.iter().map(|option| option.notice.selection.clone()).collect::<std::collections::HashSet<_>>();
        assert!(records.contains(&Selection::NotebookCell { id: cell }));
        assert!(records.contains(&Selection::RetainedOutput { id: execution }));
        assert!(records.contains(&Selection::AnalyticalResult { id: result.id }));
        let csv_selection = Selection::Dataset { id: dataset.id.clone() };
        assert!(records.contains(&csv_selection));
        let serialized = serde_json::to_string(&found).unwrap();
        assert!(!serialized.contains("DO_NOT_EXPORT"));
        assert!(!serialized.contains(&dataset.path));
        assert_eq!(list(&path, &project.id, &first, "%").unwrap().items.len(), 1);
        assert!(list(&path, &project.id, &first, &"x".repeat(MAX_QUERY_CHARS + 1)).is_err());
        assert!(list(&path, "foreign-project", &first, "").is_err());
        assert!(list(&path, &project.id, "foreign-conversation", "").is_err());

        let missing = Selection::RetainedOutput { id: Uuid::new_v4().to_string() };
        super::super::set(&path, &project.id, &first, vec![missing.clone(), csv_selection.clone()]).unwrap();
        std::fs::write(&csv, "region\nnorth east\n").unwrap();
        let selected = state(&path, &project.id, &first).unwrap();
        assert_eq!(selected.limit, MAX_SELECTIONS);
        assert_eq!(selected.selected[0].notice.selection, missing);
        assert_eq!(selected.selected[0].notice.status.as_deref(), Some("missing"));
        assert_eq!(selected.selected[1].notice.selection, csv_selection);
        assert_eq!(selected.selected[1].notice.status.as_deref(), Some("stale"));
        assert!(state(&path, &project.id, &second).unwrap().selected.is_empty());
        super::super::set(&path, &project.id, &first, vec![]).unwrap();
        assert!(state(&path, &project.id, &first).unwrap().selected.is_empty());

        for index in 1..=PAGE_SIZE {
            conn.execute("INSERT INTO notebook_blocks(id,notebook_id,position,kind,content,created_at,updated_at)
                VALUES(?1,?2,?3,'markdown','',?4,?4)", params![Uuid::new_v4().to_string(), notebook, index, crate::now()]).unwrap();
        }
        let bounded = list(&path, &project.id, &first, "").unwrap();
        assert!(bounded.has_more);
        assert_eq!(bounded.items.len(), PAGE_SIZE);
        assert!(bounded.items.iter().any(|option| option.notice.selection == csv_selection));
    }
}
