//! Metadata projections never open a CSV. The existing describe/query paths verify content.
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use crate::{analytics, error, source_metadata_status, source_schema, storage_error, Result};
use super::label;

const PAGE_BYTES: usize = 12 * 1024;
const OVERVIEW_BYTES: usize = 1800;

// Keep the source path local to the metadata check. Only explicit fields cross the tool boundary.
pub(super) struct Registration {
    id: String,
    name: String,
    pub(super) fingerprint: String,
    size: u64,
    pub(super) status: &'static str,
}

impl Registration {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let id: String = row.get("id")?;
        let fingerprint: String = row.get("fingerprint")?;
        if !uuid::Uuid::parse_str(&id).is_ok_and(|value| value.to_string() == id)
            || fingerprint.len() != 64 || !fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let path: String = row.get("path")?;
        let size = row.get("size_bytes")?;
        let modified: String = row.get("modified_ns")?;
        let stored: String = row.get("status")?;
        let observed = source_metadata_status(Path::new(&path), size, &modified);
        // Matching timestamps alone cannot clear a previous failed content check.
        let status = match (observed, stored.as_str()) {
            ("ready", "changed") => "changed",
            ("ready", status) if status != "ready" => "unverified",
            _ => observed,
        };
        Ok(Self {
            id,
            name: label(&row.get::<_, String>("name")?),
            fingerprint,
            size,
            status,
        })
    }

    fn summary(&self, compact: bool) -> Value {
        let mut item = json!({"dataset_id":self.id,"name":self.name,"status":self.status});
        if !compact {
            item["source_fingerprint"] = json!(self.fingerprint);
            item["size_bytes"] = json!(self.size);
        }
        item
    }
}

pub(super) fn registration(conn: &Connection, id: &str) -> Result<Option<Registration>> {
    conn.query_row("SELECT * FROM datasets WHERE id=?1", [id], Registration::read)
        .optional().map_err(|_| storage_error())
}

pub(super) fn freshness(conn: &Connection, dataset_id: &str, representation: Option<&str>) -> Result<Value> {
    let Some(dataset) = registration(conn, dataset_id)? else {
        return Ok(json!({"status":"unregistered","representation_status":"unverified"}));
    };
    let representation_status = match representation {
        None => "unverified",
        Some(id) => {
            let pin = conn.query_row(
                "SELECT source_fingerprint,status FROM representations WHERE id=?1 AND dataset_id=?2",
                params![id,dataset_id], |row| Ok((row.get::<_,String>(0)?, row.get::<_,String>(1)?)),
            ).optional().map_err(|_| storage_error())?;
            match pin {
                None => "unavailable",
                Some((fingerprint, _)) if fingerprint != dataset.fingerprint => "changed",
                Some((_, state)) if state == "ready" => "registered_revision",
                _ => "unavailable",
            }
        }
    };
    Ok(json!({"status":dataset.status,"registered_fingerprint":dataset.fingerprint,
        "representation_status":representation_status,"freshness_check":"metadata_only"}))
}

pub(super) fn overview(conn: &Connection) -> Result<Value> {
    inventory(conn, 0, true)
}

fn inventory(conn: &Connection, offset: i64, compact: bool) -> Result<Value> {
    let (limit, budget) = if compact { (12, OVERVIEW_BYTES) } else { (32, PAGE_BYTES) };
    let mut statement = conn.prepare(
        "SELECT * FROM datasets ORDER BY registered_at DESC,id LIMIT ?1 OFFSET ?2"
    ).map_err(|_| storage_error())?;
    let mut rows = statement.query(params![limit + 1, offset]).map_err(|_| storage_error())?;
    let mut items = Vec::new();
    let mut next_offset = None;
    // Leave space for the envelope, separators and pagination.
    let mut remaining = budget - 128;
    while let Some(row) = rows.next().map_err(|_| storage_error())? {
        let item = Registration::read(row).map_err(|_| storage_error())?.summary(compact);
        let bytes = item.to_string().len() + 1;
        if items.len() == limit || bytes > remaining {
            if items.is_empty() { return Err(storage_error()); }
            next_offset = Some(offset + items.len() as i64);
            break;
        }
        remaining -= bytes;
        items.push(item);
    }
    Ok(json!({"datasets":items,"freshness_check":"metadata_only","next_offset":next_offset}))
}

pub(super) fn page(conn: &Connection, dataset_id: Option<&str>, offset: i64) -> Result<Value> {
    if offset < 0 {
        return Err(error("invalid_offset", "Choose a nonnegative metadata offset."));
    }
    let Some(id) = dataset_id else { return inventory(conn, offset, false); };
    let dataset = registration(conn, id)?.ok_or_else(||
        error("dataset_missing", "This dataset is not registered in the active project."))?;
    let (schema_source, columns) = match source_schema::cached(conn, id, &dataset.fingerprint)? {
        Some(Some(columns)) => ("registration", columns),
        _ => match analytics::cached_sql_columns(conn, id, &dataset.fingerprint, source_schema::MAX_SCHEMA_BYTES)? {
            Some(columns) => ("representation", columns),
            None => ("unavailable", Vec::new()),
        },
    };
    let mut result = json!({"dataset":dataset.summary(false),"freshness_check":"metadata_only",
        "schema_source":schema_source,"schema_scope":"registered_revision","profile_status":super::profiles::status(conn,id)?,
        "column_count":(!columns.is_empty()).then_some(columns.len()),"offset":offset,"next_offset":null});
    let mut remaining = PAGE_BYTES.checked_sub(result.to_string().len() + 64).ok_or_else(storage_error)?;
    let mut visible = Vec::new();
    for (index, column) in columns.iter().enumerate().skip(offset as usize) {
        let name = label(&column.name);
        let mut item = json!({"name":name,"data_type":label(&column.data_type)});
        if name != column.name { item["name_elided"] = json!(true); }
        let bytes = item.to_string().len() + 1;
        if bytes > remaining {
            result["next_offset"] = json!(index);
            break;
        }
        remaining -= bytes;
        visible.push(item);
    }
    result["columns"] = json!(visible);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn registration_schema_and_pins_refresh_without_reading_rows_or_rewriting_history() {
        let root = std::env::temp_dir().join(format!("dataforge-source-index-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Source index", root.to_str().unwrap()).unwrap().project;
        let path = Path::new(&project.path);
        let csv = root.join("sales.csv");
        fs::write(&csv, "tier,revenue\nPrivateRowValue,12.25\n").unwrap();
        let conn = crate::db(path).unwrap();
        assert_eq!(overview(&conn).unwrap()["datasets"], json!([]));
        let dataset = crate::register_csv_inner(path, csv.to_str().unwrap()).unwrap();
        let id = &dataset.id;
        let inventory = overview(&conn).unwrap();
        assert_eq!(inventory["datasets"][0]["dataset_id"], *id);
        assert_eq!(inventory["datasets"][0]["status"], "ready");
        assert!(!inventory.to_string().contains("PrivateRowValue"));
        let details = page(&conn, Some(id), 0).unwrap();
        assert_eq!(details["schema_source"], "registration");
        assert_eq!(details["columns"][1], json!({"name":"revenue","data_type":"decimal"}));
        assert!(!details.to_string().contains("PrivateRowValue"));
        assert!(!details.to_string().contains("dataforge-source-index-"));

        let pin = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO representations VALUES(?1,?2,?3,'r_test','v1','m1','[]','1','ready')",
            params![pin,id,dataset.fingerprint]).unwrap();
        assert_eq!(freshness(&conn, id, Some(&pin)).unwrap()["representation_status"], "registered_revision");
        conn.execute("UPDATE representations SET source_fingerprint='older' WHERE id=?1", [&pin]).unwrap();
        assert_eq!(freshness(&conn, id, Some(&pin)).unwrap()["representation_status"], "changed");
        let updated = r#"[{"name":"revised","data_type":"text"}]"#;
        crate::source_schema::store(&conn, id, &dataset.fingerprint, Some(updated)).unwrap();
        assert_eq!(page(&conn, Some(id), 0).unwrap()["columns"][0]["name"], "revised");

        let wide: Vec<_> = (0..128).map(|index|
            json!({"name":format!("column_{index}_{}", "quantity_".repeat(8)), "data_type":"integer"})
        ).collect();
        let schema = json!(wide).to_string();
        assert!(schema.len() <= source_schema::MAX_SCHEMA_BYTES);
        crate::source_schema::store(&conn, id, &dataset.fingerprint, Some(&schema)).unwrap();
        let first = page(&conn, Some(id), 0).unwrap();
        let next = first["next_offset"].as_i64().unwrap();
        let last = page(&conn, Some(id), next).unwrap();
        assert!(first.to_string().len() <= PAGE_BYTES && last.to_string().len() <= PAGE_BYTES);
        assert_eq!(first["columns"].as_array().unwrap().len(), next as usize);
        assert_eq!(last["columns"][0], wide[next as usize]);
        assert!(last["next_offset"].is_null());

        fs::write(&csv, "tier,revenue\nnew,1\n").unwrap();
        assert_eq!(page(&conn, None, 0).unwrap()["datasets"][0]["status"], "changed");
        assert_eq!(freshness(&conn, id, Some(&pin)).unwrap()["registered_fingerprint"], dataset.fingerprint);
        fs::remove_file(&csv).unwrap();
        assert_eq!(overview(&conn).unwrap()["datasets"][0]["status"], "missing");
        let stored: String = conn.query_row("SELECT status FROM datasets WHERE id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(stored, "ready", "metadata reads must not rewrite the registry");
        crate::unregister_source_inner(path, id).unwrap();
        assert_eq!(freshness(&conn, id, Some(&pin)).unwrap()["status"], "unregistered");
        assert_eq!(page(&conn, Some(id), 0).unwrap_err().code, "dataset_missing");
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inventory_is_bounded_and_pages_continue_in_stable_order() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE datasets(id TEXT PRIMARY KEY,name TEXT,path TEXT,
            size_bytes INTEGER,modified_ns TEXT,fingerprint TEXT,registered_at TEXT,status TEXT)").unwrap();
        let mut expected = Vec::new();
        for i in 0..80 {
            let id = Uuid::new_v4().to_string();
            conn.execute("INSERT INTO datasets VALUES(?1,?2,'',1,'1',?3,'1','ready')",
                params![id,format!("sales-{i}-{}.csv", "a".repeat(100)), "a".repeat(64)]).unwrap();
            expected.push(id);
        }
        expected.sort();
        let first = overview(&conn).unwrap();
        assert!(first.to_string().len() <= OVERVIEW_BYTES);
        let mut actual = Vec::new();
        let mut next = Some(first);
        while let Some(result) = next {
            assert!(result.to_string().len() <= PAGE_BYTES);
            for item in result["datasets"].as_array().unwrap() {
                actual.push(item["dataset_id"].as_str().unwrap().to_owned());
            }
            next = result["next_offset"].as_i64().map(|offset| {
                assert_eq!(offset as usize, actual.len());
                page(&conn, None, offset).unwrap()
            });
        }
        assert_eq!(actual, expected);
    }
}
