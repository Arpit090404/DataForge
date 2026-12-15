use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, atomic::{AtomicUsize, Ordering}},
    time::{Duration, Instant},
};

use rusqlite::OptionalExtension;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    Result, db, error, load_datasets, source_metadata_status, storage_error,
    analytics::{self, ResultColumn},
    conversation::grants::ProjectSession,
    named_results,
};

const MAX_WORKERS: usize = 4;
const MAX_REGISTRY_ENTRIES: usize = 512;
const MAX_RELATIONS: usize = 256;
const MAX_SCHEMA_BYTES: usize = 64 * 1024;
const MAX_INLINE_SCHEMA_BYTES: usize = 128 * 1024;
const MAX_IDENTIFIER_BYTES: usize = 255;
const INSPECTION_DEADLINE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct WorkLimit(Arc<AtomicUsize>);

pub(super) struct Permit(Arc<AtomicUsize>);

impl WorkLimit {
    pub(super) fn acquire(&self) -> Result<Permit> {
        self.0.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |workers| {
            (workers < MAX_WORKERS).then_some(workers + 1)
        }).map_err(|_| error("completion_busy", "SQL schema inspection is busy."))?;
        Ok(Permit(self.0.clone()))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Debug, Serialize)]
pub(super) struct Catalog {
    project_id: String,
    relations: Vec<Relation>,
    truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RelationKind {
    Table,
    View,
}

#[derive(Debug, Serialize)]
struct Relation {
    name: String,
    kind: RelationKind,
    schema_key: String,
    columns: Option<Vec<ResultColumn>>,
}

#[derive(Debug, Serialize)]
pub(super) struct Schema {
    project_id: String,
    schema_key: String,
    columns: Option<Vec<ResultColumn>>,
}

fn session_check(session: &ProjectSession) -> Result<()> {
    session.guard().map(drop)
        .map_err(|_| error("project_changed", "Open the selected project again."))
}

fn metadata(session: &ProjectSession) -> Result<rusqlite::Connection> {
    session_check(session)?;
    let conn = db(session.path())?;
    let project_id: String = conn.query_row("SELECT id FROM project LIMIT 1", [], |row| row.get(0))
        .map_err(|_| storage_error())?;
    if project_id != session.project_id() {
        return Err(error("project_changed", "Open the selected project again."));
    }
    Ok(conn)
}

fn identifier_is_bounded(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_IDENTIFIER_BYTES && !name.chars().any(char::is_control)
}

fn projection(columns: Vec<ResultColumn>) -> Vec<ResultColumn> {
    columns.into_iter().filter(|column| identifier_is_bounded(&column.name)).map(|column| ResultColumn {
        name: column.name,
        data_type: analytics::notebook_sql_type(&column.data_type).into(),
    }).collect()
}

fn inline_columns(columns: &Option<Vec<ResultColumn>>, remaining: &mut usize) -> Option<Vec<ResultColumn>> {
    let columns = columns.as_ref()?;
    let bytes = serde_json::to_vec(columns).ok()?.len();
    *remaining = remaining.checked_sub(bytes)?;
    Some(columns.clone())
}

pub(super) fn catalog(session: &ProjectSession) -> Result<Catalog> {
    let conn = metadata(session)?;
    let mut registrations = load_datasets(&conn, (MAX_REGISTRY_ENTRIES + 1) as i64)?;
    let dataset_overflow = registrations.len() > MAX_REGISTRY_ENTRIES;
    registrations.truncate(MAX_REGISTRY_ENTRIES);
    let mut results = named_results::completion_metadata(&conn, None, MAX_RELATIONS + 1, MAX_SCHEMA_BYTES)?;
    let result_overflow = results.len() > MAX_RELATIONS;
    results.truncate(MAX_RELATIONS);

    let mut datasets = Vec::with_capacity(registrations.len());
    for (mut dataset, stored) in registrations {
        session_check(session)?;
        if dataset.status == "ready" {
            let (path, modified) = stored.split_once('\0').ok_or_else(storage_error)?;
            dataset.status = source_metadata_status(Path::new(path), dataset.size_bytes, modified).into();
        }
        datasets.push(dataset);
    }
    let names = analytics::dataset_names(&datasets);
    let dataset_names: HashSet<_> = datasets.iter().map(|item| item.name.to_lowercase()).collect();
    let result_names: HashSet<_> = results.iter().filter_map(|item| item.name.as_ref().map(|name| name.to_lowercase())).collect();
    let mut relations = Vec::new();
    let mut remaining = MAX_INLINE_SCHEMA_BYTES;
    let mut truncated = dataset_overflow || result_overflow;
    let include_aliases = !dataset_overflow && !result_overflow;
    let legacy_source = include_aliases && !result_names.contains("source") && analytics::legacy_source_allowed(&datasets, false);
    let mut add = |name: &str, kind, key: &str, columns: &Option<Vec<ResultColumn>>, remaining: &mut usize| {
        if !identifier_is_bounded(name) { return; }
        if relations.len() >= MAX_RELATIONS {
            truncated = true;
            return;
        }
        relations.push(Relation {
            name: name.into(),
            kind,
            schema_key: key.into(),
            columns: inline_columns(columns, remaining),
        });
    };

    for dataset in &datasets {
        if dataset.status != "ready" || !analytics::is_sql_source_size(dataset.size_bytes) { continue; }
        let key = format!("d:{}:{}", dataset.id, dataset.fingerprint);
        let columns = if remaining > 0 {
            analytics::cached_sql_columns(&conn, &dataset.id, &dataset.fingerprint, MAX_SCHEMA_BYTES)?.map(projection)
        } else {
            None
        };
        add(&analytics::dataset_handle(&dataset.id), RelationKind::Table, &key, &columns, &mut remaining);
        if include_aliases {
            for name in names[&dataset.id].iter().skip(1) {
                if !result_names.contains(&name.to_lowercase()) {
                    add(name, RelationKind::Table, &key, &columns, &mut remaining);
                }
            }
            if legacy_source {
                add("source", RelationKind::Table, &key, &columns, &mut remaining);
            }
        }
    }
    for item in results {
        let key = format!("r:{}", item.id);
        let columns = item.columns.map(projection);
        add(&analytics::result_handle(&item.id), RelationKind::View, &key, &columns, &mut remaining);
        if let Some(name) = item.name.filter(|name| include_aliases && !dataset_names.contains(&name.to_lowercase())) {
            add(&name, RelationKind::View, &key, &columns, &mut remaining);
        }
    }
    session_check(session)?;
    Ok(Catalog { project_id: session.project_id().into(), relations, truncated })
}

fn canonical_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

fn dataset_columns(conn: &rusqlite::Connection, id: &str, fingerprint: &str,
    check_next: impl Fn() -> Result<()>) -> Result<Option<Vec<ResultColumn>>> {
    let row: Option<(String, u64, String, String)> = conn.query_row(
        "SELECT path,size_bytes,modified_ns,fingerprint FROM datasets WHERE id=?1 AND status='ready'",
        [id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((path, size, modified, registered_fingerprint)) = row else { return Ok(None); };
    let path = Path::new(&path);
    if fingerprint != registered_fingerprint || !analytics::is_sql_source_size(size)
        || source_metadata_status(path, size, &modified) != "ready" {
        return Ok(None);
    }
    if let Some(columns) = analytics::cached_sql_columns(conn, id, fingerprint, MAX_SCHEMA_BYTES)? {
        return Ok(Some(columns));
    }
    match analytics::inspect_sql_columns(path, size, fingerprint, check_next) {
        Ok(columns) => {
            // A source may also be removed while its schema is being inferred.
            let registered = conn.query_row(
                "SELECT 1 FROM datasets WHERE id=?1 AND fingerprint=?2 AND status='ready'", [id, fingerprint], |_| Ok(())
            ).optional().map_err(|_| storage_error())?;
            Ok(registered.filter(|_| source_metadata_status(path, size, &modified) == "ready").map(|_| columns))
        }
        Err(issue) if matches!(issue.code, "completion_timeout" | "project_changed") => Err(issue),
        Err(_) => Ok(None),
    }
}

pub(super) fn schema(session: &ProjectSession, key: &str) -> Result<Schema> {
    if key.len() > 103 {
        return Err(error("invalid_schema_key", "The SQL schema key is invalid."));
    }
    let conn = metadata(session)?;
    let deadline = Instant::now() + INSPECTION_DEADLINE;
    let check_next = || {
        session_check(session)?;
        if Instant::now() >= deadline {
            return Err(error("completion_timeout", "SQL schema inspection timed out."));
        }
        Ok(())
    };
    let fields: Vec<_> = key.splitn(4, ':').collect();
    let columns = match fields.as_slice() {
        ["d", id, fingerprint] if canonical_id(id)
            && fingerprint.len() == 64 && fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()) => {
                dataset_columns(&conn, id, fingerprint, &check_next)?
            }
        ["r", id] if canonical_id(id) => {
            named_results::completion_metadata(&conn, Some(id), 1, MAX_SCHEMA_BYTES)?
                .into_iter().next().and_then(|item| item.columns)
        }
        _ => return Err(error("invalid_schema_key", "The SQL schema key is invalid.")),
    };
    check_next()?;
    Ok(Schema { project_id: session.project_id().into(), schema_key: key.into(), columns: columns.map(projection) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::{Path, PathBuf}};
    use rusqlite::params;

    struct Workspace {
        root: PathBuf,
        session: ProjectSession,
    }

    impl Workspace {
        fn create() -> Self {
            let root = std::env::temp_dir().join(format!("dataforge-completion-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let project = crate::create_project_inner("Completion", root.to_str().unwrap()).unwrap().project;
            let session = ProjectSession::new(PathBuf::from(project.path), project.id);
            Self { root, session }
        }

        fn register(&self, file: &str, csv: &str) -> (PathBuf, crate::Dataset) {
            let path = self.root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, csv).unwrap();
            let dataset = crate::register_csv_inner(self.session.path(), path.to_str().unwrap()).unwrap();
            (path, dataset)
        }

        fn open(&self) -> rusqlite::Connection {
            db(self.session.path()).unwrap()
        }
    }

    impl Drop for Workspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn cold_and_cached_schemas_expose_duckdb_types_without_materialization() {
        let workspace = Workspace::create();
        let (_, dataset) = workspace.register("Store Sales.csv", "\"order id\",\"Notes \"\"quoted\"\"\",total,active\n1,private-value,1.5,true\n");
        let catalog = catalog(&workspace.session).unwrap();
        let relation = catalog.relations.iter().find(|item| item.name == "Store Sales.csv").unwrap();
        assert_eq!(relation.kind, RelationKind::Table);
        assert!(relation.columns.is_none());
        assert_eq!(
            catalog.relations.iter().find(|item| item.name == "source").unwrap().schema_key,
            relation.schema_key,
        );
        let columns = schema(&workspace.session, &relation.schema_key).unwrap().columns.unwrap();
        assert_eq!(
            columns.iter().map(|column| (column.name.as_str(), column.data_type.as_str())).collect::<Vec<_>>(),
            vec![("order id","BIGINT"),("Notes \"quoted\"","VARCHAR"),("total","DOUBLE"),("active","BOOLEAN")],
        );
        assert!(!serde_json::to_string(&columns).unwrap().contains("private-value"));

        let conn = workspace.open();
        let count = conn.query_row("SELECT COUNT(*) FROM representations", [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(count, 0);
        assert!(!Path::new(workspace.session.path()).join("analytics.duckdb").exists());
        conn.execute(
            "INSERT INTO representations (id,dataset_id,source_fingerprint,table_name,duckdb_version,materializer_version,schema_json,created_at,status)
             VALUES ('fixture',?1,?2,'r_0123456789abcdef0123456789abcdef','test','csv-text-v1',?3,?4,'ready')",
            params![dataset.id, dataset.fingerprint, r#"[{"name":"cached","data_type":"integer","physical":"c0"}]"#, crate::now()],
        ).unwrap();
        let cached = super::catalog(&workspace.session).unwrap();
        let cached = cached.relations.iter().find(|item| item.name == "Store Sales.csv").unwrap();
        assert_eq!(cached.columns.as_ref().unwrap()[0].name, "cached");
        assert_eq!(schema(&workspace.session, &relation.schema_key).unwrap().columns.unwrap()[0].name, "cached");
    }

    #[test]
    fn aliases_keep_execution_collision_and_readiness_rules() {
        let workspace = Workspace::create();
        let (_, first) = workspace.register("left/Report.csv", "amount\n1\n");
        let (second_path, second) = workspace.register("right/report.csv", "other\n2\n");
        let both = catalog(&workspace.session).unwrap();
        let labels: Vec<_> = both.relations.iter().map(|item| item.name.clone()).collect();
        assert_eq!(labels, vec![analytics::dataset_handle(&first.id), analytics::dataset_handle(&second.id)]);

        let second_key = both.relations[1].schema_key.clone();
        fs::write(second_path, "changed\n123\n").unwrap();
        assert!(schema(&workspace.session, &second_key).unwrap().columns.is_none());
        let available = catalog(&workspace.session).unwrap();
        assert_eq!(available.relations.iter().map(|item| item.name.clone()).collect::<Vec<_>>(),
            vec![analytics::dataset_handle(&first.id), "source".into()]);
    }

    #[test]
    fn cold_schema_uses_the_registered_fingerprint_even_when_file_metadata_matches() {
        let workspace = Workspace::create();
        let (_, dataset) = workspace.register("sales.csv", "price\n1\n");
        let wrong_fingerprint = "0".repeat(64);
        workspace.open().execute(
            "UPDATE datasets SET fingerprint=?1 WHERE id=?2",
            params![wrong_fingerprint, dataset.id],
        ).unwrap();
        let key = format!("d:{}:{wrong_fingerprint}", dataset.id);
        assert!(schema(&workspace.session, &key).unwrap().columns.is_none());
    }

    #[test]
    fn results_keep_available_historical_views_until_release() {
        let workspace = Workspace::create();
        let conn = workspace.open();
        conn.execute(
            "INSERT INTO executions (id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
             VALUES ('fixture',?1,'','','sql','{}',?2,'succeeded',2)",
            params![workspace.session.project_id(), crate::now()],
        ).unwrap();
        let table = named_results::Table {
            columns: vec![ResultColumn { name: "region".into(), data_type: "text".into() }],
            rows: vec![vec![Some("never-return-this".into())]],
        };
        let historical = named_results::publish(&conn, "daily_sales", "fixture", &table, None).unwrap();
        let current = named_results::publish(&conn, "daily_sales", "fixture", &table, None).unwrap();
        let results = catalog(&workspace.session).unwrap();
        let named = results.relations.iter().find(|item| item.name == "daily_sales").unwrap();
        assert_eq!(named.kind, RelationKind::View);
        assert_eq!(named.schema_key, format!("r:{}", current.id));
        let historical_alias = analytics::result_handle(&historical.id);
        let previous = results.relations.iter().find(|item| item.name == historical_alias).unwrap();
        assert_eq!(previous.columns.as_ref().unwrap()[0].data_type, "VARCHAR");
        assert!(!serde_json::to_string(&results).unwrap().contains("never-return-this"));
        named_results::release(workspace.session.path(), &historical.id).unwrap();
        assert!(schema(&workspace.session, &previous.schema_key).unwrap().columns.is_none());
        assert!(!catalog(&workspace.session).unwrap().relations.iter().any(|item| item.name == historical_alias));

        let payload: String = conn.query_row(
            "SELECT payload_hash FROM named_results WHERE id=?1", [&current.id], |row| row.get(0),
        ).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        {
            let mut insert = tx.prepare(
                "INSERT INTO named_results (id,project_id,execution_id,payload_hash,row_count,columns_json,created_at)
                 VALUES (?1,?2,'fixture',?3,1,?4,?5)"
            ).unwrap();
            let columns = serde_json::to_string(&table.columns).unwrap();
            let timestamp = crate::now();
            for _ in 0..MAX_RELATIONS {
                insert.execute(params![Uuid::new_v4().to_string(), workspace.session.project_id(), payload, columns, timestamp]).unwrap();
            }
        }
        tx.commit().unwrap();
        let bounded = catalog(&workspace.session).unwrap();
        assert!(bounded.truncated);
        assert_eq!(bounded.relations.len(), MAX_RELATIONS);
        assert!(bounded.relations.iter().all(|item| item.name.starts_with("result_")));
    }

    #[test]
    fn invalid_stale_and_foreign_schema_requests_are_bounded() {
        let first = Workspace::create();
        let second = Workspace::create();
        let (_, dataset) = first.register("private.csv", "secret\n1\n");
        let key = format!("d:{}:{}", dataset.id, dataset.fingerprint);
        assert!(schema(&second.session, &key).unwrap().columns.is_none());
        let false_owner = ProjectSession::new(first.session.path().to_path_buf(), second.session.project_id().into());
        assert_eq!(catalog(&false_owner).unwrap_err().code, "project_changed");
        assert_eq!(schema(&first.session, "d:C:/unregistered.csv").unwrap_err().code, "invalid_schema_key");
        assert_eq!(schema(&first.session, &"x".repeat(4096)).unwrap_err().code, "invalid_schema_key");
        first.session.close().unwrap();
        assert_eq!(schema(&first.session, &key).unwrap_err().code, "project_changed");

        let limit = WorkLimit::default();
        let holds: Vec<_> = (0..MAX_WORKERS).map(|_| limit.acquire().unwrap()).collect();
        assert!(matches!(limit.acquire(), Err(issue) if issue.code == "completion_busy"));
        drop(holds);
        assert!(limit.acquire().is_ok());

        let columns = Some(vec![ResultColumn { name: "region".into(), data_type: "VARCHAR".into() }]);
        let mut budget = 1;
        assert!(inline_columns(&columns, &mut budget).is_none());
        assert_eq!(budget, 1);
    }
}
