use std::{collections::HashSet, fs::{self, File}, io::{BufReader, Read}, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{Manager, State};

mod analytics;
mod named_results;
mod sql_completion;
mod project_files;
mod project_context;
mod source_schema;
pub fn run_sql_worker() -> i32 { analytics::sql_worker_main() }
mod notebook;
mod notebook_chart;
mod notebook_ipynb;
mod chart_validation;
mod python_kernel;
mod code_outputs;
mod investigation;
mod evidence;
mod audit;
mod conversation;
#[path = "conversation_app_server.rs"]
mod conversation_rpc;

const SCHEMA_VERSION: i64 = 46;
const MAX_SCAN_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SCAN_ROWS: usize = 20_000;
const MAX_COLUMNS: usize = 128;
const MAX_PREVIEW_ROWS: usize = 200;
const MAX_PREVIEW_BYTES: usize = 1024 * 1024;
const MAX_DISTINCT: usize = 10_000;

#[derive(Default)]
struct ActiveProject(Arc<Mutex<Option<conversation::grants::ProjectSession>>>);

#[derive(Debug, Serialize)]
pub struct AppError { code: &'static str, message: String }
type Result<T> = std::result::Result<T, AppError>;
fn error(code: &'static str, message: impl Into<String>) -> AppError { AppError { code, message: message.into() } }
fn storage_error() -> AppError { error("storage_error", "Project storage could not be read or written. Check access and available disk space.") }
fn now() -> String { chrono::Utc::now().to_rfc3339() }
fn shown(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") { format!(r"\\{rest}") }
    else { s.strip_prefix(r"\\?\").unwrap_or(&s).to_string() }
}
fn modified_ns(metadata: &fs::Metadata) -> Result<u128> {
    metadata.modified().map_err(|_| error("file_error", "The file modification time is unavailable."))?
        .duration_since(UNIX_EPOCH).map(|d| d.as_nanos())
        .map_err(|_| error("file_error", "The file modification time is invalid."))
}
fn hash_file(path: &Path) -> Result<String> {
    hash_file_checked(path, || Ok(()))
}
fn hash_file_checked(path: &Path, check_next: impl Fn() -> Result<()>) -> Result<String> {
    let file = File::open(path).map_err(|_| error("file_error", "The source file cannot be opened for reading."))?;
    hash_reader(BufReader::new(file), check_next)
}
fn hash_reader(mut reader: impl Read, check_next: impl Fn() -> Result<()>) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_next()?;
        let count = reader.read(&mut buffer).map_err(|_| error("file_error", "The source file could not be read."))?;
        if count == 0 { break; }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
fn source_info(path: &Path) -> Result<(u64, u128, String)> {
    source_info_checked(path, || Ok(()))
}
fn source_info_checked(path: &Path, check_next: impl Fn() -> Result<()>) -> Result<(u64, u128, String)> {
    let before = fs::metadata(path).map_err(|_| error("file_missing", "The source file is missing or cannot be accessed."))?;
    if !before.is_file() { return Err(error("invalid_file", "Choose a CSV file, not a folder.")); }
    let before_time = modified_ns(&before)?;
    let hash = hash_file_checked(path, check_next)?;
    let after = fs::metadata(path).map_err(|_| error("file_missing", "The source file is missing or cannot be accessed."))?;
    if before.len() != after.len() || before_time != modified_ns(&after)? {
        return Err(error("file_changed", "The source file changed while it was being read. Try again."));
    }
    Ok((after.len(), before_time, hash))
}
fn db_path(project: &Path) -> PathBuf { project.join("project.sqlite") }
fn create_analytics_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE representations (
            id TEXT PRIMARY KEY, dataset_id TEXT NOT NULL, source_fingerprint TEXT NOT NULL,
            table_name TEXT NOT NULL UNIQUE, duckdb_version TEXT NOT NULL,
            materializer_version TEXT NOT NULL, schema_json TEXT NOT NULL,
            created_at TEXT NOT NULL, status TEXT NOT NULL,
            UNIQUE(dataset_id, source_fingerprint, materializer_version, duckdb_version));
        CREATE TABLE executions (
            id TEXT PRIMARY KEY, project_id TEXT NOT NULL, dataset_id TEXT NOT NULL,
            representation_id TEXT, source_fingerprint TEXT NOT NULL,
            operation_type TEXT NOT NULL, parameters TEXT NOT NULL,
            started_at TEXT NOT NULL, completed_at TEXT, status TEXT NOT NULL,
            result_row_count INTEGER, error_summary TEXT, duckdb_version TEXT,
            schema_version INTEGER NOT NULL);")
        .map_err(|_| storage_error())
}
fn db(project: &Path) -> Result<Connection> {
    let path = db_path(project);
    if !path.is_file() { return Err(error("invalid_project", "This folder does not contain a DataForge project.")); }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|_| storage_error())?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| error("invalid_project", "Project metadata is damaged or unreadable."))?;
    if (1..SCHEMA_VERSION).contains(&version) {
        if version < 35 {
            conn.pragma_update(None,"foreign_keys",false).map_err(|_| storage_error())?;
        }
        conn.execute_batch("BEGIN IMMEDIATE").map_err(|_| storage_error())?;
        let current: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(|_| storage_error())?;
        if current == 1 { create_analytics_tables(&conn)?; }
        if current == 1 || current == 2 { notebook::create_tables(&conn)?; }
        else if current == 3 { notebook::migrate_v3_to_v4(&conn)?; }
        if current <= 4 { code_outputs::create_tables(&conn)?; }
        if current <= 5 { named_results::create_tables(&conn)?; }
        else if current == 6 { named_results::migrate_v6_to_v7(&conn)?; }
        if current <= 7 { investigation::create_tables(&conn)?; }
        if current <= 8 { investigation::migrate_v8_to_v9(&conn)?; }
        if current <= 9 { evidence::create_tables(&conn)?; }
        audit::create_tables(&conn)?;
        audit::context::create_tables(&conn)?;
        audit::validation::create_tables(&conn)?;
        audit::advisory::create_tables(&conn)?;
        if current < 16 { conversation::create_tables(&conn)?; }
        if current < 17 { conversation::provider::create_tables(&conn)?; }
        if current < 18 { conversation::context::create_tables(&conn)?; }
        if current < 19 { conversation::proposal::create_tables(&conn)?; }
        if current < 20 { conversation::proposal::create_decision_columns(&conn)?; }
        if current < 21 { conversation::proposal::create_execution_columns(&conn)?; }
        if current < 22 { conversation::proposal::create_delivery_columns(&conn)?; }
        if current < 23 { conversation::chart::create_tables(&conn)?; }
        if current < 24 { investigation::plan::create_tables(&conn)?; }
        if current == 24 { investigation::plan::migrate_v24_to_v25(&conn)?; }
        if current < 26 { conversation::proposal::create_planned_columns(&conn)?; }
        if current < 27 { investigation::plan::create_recommendations(&conn)?; }
        if (24..28).contains(&current) { investigation::plan::migrate_v27_to_v28(&conn)?; }
        if current < 29 { investigation::plan::create_request_binding_columns(&conn)?; }
        if current == 29 { investigation::plan::migrate_v29_to_v30(&conn)?; }
        if current < 30 { investigation::plan::create_syntheses(&conn)?; }
        if current < 31 { conversation::context::persistent::create_tables(&conn)?; }
        if current < 32 { conversation::grants::create_tables(&conn)?; }
        if current < 33 { conversation::create_lifecycle_columns(&conn)?; }
        if current < 34 { conversation::trace::create_column(&conn)?; }
        if current < 35 {
            notebook::migrate_v34_to_v35(&conn)?;
            notebook_chart::create_tables(&conn)?;
        }
        if current < 36 { notebook_ipynb::create_tables(&conn)?; }
        if current < 37 { conversation::create_provider_choice_columns(&conn)?; }
        if current < 38 { source_schema::create_tables(&conn)?; }
        if current < 39 { conversation::title::create_column(&conn)?; }
        if current < 40 { conversation::handoff::create_tables(&conn)?; }
        if current < 41 { conversation::provider::create_native_tables(&conn)?; }
        if current < 42 { conversation::provider::create_agent_tables(&conn)?; }
        if current < 43 { conversation::native_tools::create_tables(&conn)?; }
        if current < 46 { project_context::create_tables(&conn)?; }
        if current < 45 { conversation::preferences::create_columns(&conn)?; }
        if current < 44 { project_context::create_indexes(&conn)?; }
        if (24..28).contains(&current) || current == 34 {
            let damaged: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",[],|r|r.get(0))
                .map_err(|_| storage_error())?;
            if damaged { return Err(error("invalid_project", "The upgraded project has inconsistent references.")); }
        }
        conn.pragma_update(None, "user_version", SCHEMA_VERSION).map_err(|_| storage_error())?;
        conn.execute_batch("COMMIT").map_err(|_| storage_error())?;
        if version < 35 {
            conn.pragma_update(None,"foreign_keys",true).map_err(|_| storage_error())?;
        }
    } else if version != SCHEMA_VERSION {
        return Err(error("unsupported_project", "This project uses an unsupported metadata version."));
    }
    Ok(conn)
}

#[derive(Clone, Debug, Serialize)]
pub struct Project { id: String, name: String, path: String, created_at: String }
#[derive(Clone, Debug, Serialize)]
pub struct Dataset { id: String, name: String, path: String, size_bytes: u64, registered_at: String, fingerprint: String, status: String,
    project_relative_path: Option<Vec<String>> }
#[derive(Debug, Serialize)]
pub struct ProjectState {
    project: Project,
    datasets: Vec<Dataset>,
    #[serde(skip)]
    files: Arc<Result<project_files::Workspace>>,
}
#[derive(Debug, Serialize)]
pub struct ColumnProfile { #[serde(skip)] frequencies: analytics::context::PreviewFrequencies, name: String, data_type: String, null_count: u64, distinct_count: usize, distinct_exact: bool, min: Option<f64>, max: Option<f64>, mean: Option<f64>, median: Option<f64> }
#[derive(Debug, Serialize)]
pub struct Inspection { dataset: Dataset, columns: Vec<ColumnProfile>, rows: Vec<Vec<Option<String>>>, row_count: Option<u64>, row_count_exact: bool, preview_truncated: bool, scanned_rows: u64 }

fn project_record(conn: &Connection, path: &Path) -> Result<Project> {
    conn.query_row("SELECT id,name,created_at FROM project LIMIT 1", [], |r| Ok(Project {
        id: r.get(0)?, name: r.get(1)?, path: shown(path), created_at: r.get(2)?
    })).map_err(|_| error("invalid_project", "Project metadata is missing or damaged."))
}
fn create_project_inner(name: &str, location: &str) -> Result<ProjectState> {
    let name = name.trim();
    if name.is_empty() || name.len() > 80 || name == "." || name == ".." ||
        name.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)) || name.ends_with([' ', '.']) {
        return Err(error("invalid_name", "Use a project name of 1–80 characters without Windows path characters."));
    }
    let parent = fs::canonicalize(location).map_err(|_| error("invalid_path", "Choose an existing project location."))?;
    if !parent.is_dir() { return Err(error("invalid_path", "Choose a folder for the project location.")); }
    let path = parent.join(name);
    fs::create_dir(&path).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists {
        error("project_exists", "A folder with this project name already exists. Choose another name or open it.")
    } else { error("invalid_path", "Could not create the project folder at that location.") })?;
    let files_root = project_files::PinnedRoot::acquire(path.clone());
    let conn = Connection::open_with_flags(db_path(&path), OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)
        .map_err(|_| storage_error())?;
    conn.execute_batch("BEGIN;
        CREATE TABLE project (id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE TABLE datasets (id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL COLLATE NOCASE UNIQUE,
            size_bytes INTEGER NOT NULL, modified_ns TEXT NOT NULL, fingerprint TEXT NOT NULL,
            registered_at TEXT NOT NULL, status TEXT NOT NULL);").map_err(|_| storage_error())?;
    create_analytics_tables(&conn)?;
    source_schema::create_tables(&conn)?;
    notebook::create_tables(&conn)?;
    notebook::migrate_v34_to_v35(&conn)?;
    code_outputs::create_tables(&conn)?;
    notebook_chart::create_tables(&conn)?;
    notebook_ipynb::create_tables(&conn)?;
    named_results::create_tables(&conn)?;
    investigation::create_tables(&conn)?;
    investigation::migrate_v8_to_v9(&conn)?;
    evidence::create_tables(&conn)?;
    audit::create_tables(&conn)?;
    audit::context::create_tables(&conn)?;
    audit::validation::create_tables(&conn)?;
    audit::advisory::create_tables(&conn)?;
    conversation::create_tables(&conn)?;
    conversation::provider::create_tables(&conn)?;
    conversation::provider::create_native_tables(&conn)?;
    conversation::provider::create_agent_tables(&conn)?;
    conversation::native_tools::create_tables(&conn)?;
    conversation::context::create_tables(&conn)?;
    conversation::context::persistent::create_tables(&conn)?;
    conversation::proposal::create_tables(&conn)?;
    conversation::proposal::create_decision_columns(&conn)?;
    conversation::proposal::create_execution_columns(&conn)?;
    conversation::proposal::create_delivery_columns(&conn)?;
    conversation::proposal::create_planned_columns(&conn)?;
    conversation::chart::create_tables(&conn)?;
    investigation::plan::create_tables(&conn)?;
    investigation::plan::create_recommendations(&conn)?;
    investigation::plan::create_request_binding_columns(&conn)?;
    investigation::plan::create_syntheses(&conn)?;
    conversation::grants::create_tables(&conn)?;
    conversation::create_lifecycle_columns(&conn)?;
    conversation::create_provider_choice_columns(&conn)?;
    conversation::title::create_column(&conn)?;
    conversation::handoff::create_tables(&conn)?;
    conversation::trace::create_column(&conn)?;
    conversation::preferences::create_columns(&conn)?;
    project_context::create_indexes(&conn)?;
    project_context::create_tables(&conn)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION).map_err(|_| storage_error())?;
    conn.execute_batch("COMMIT").map_err(|_| storage_error())?;
    conn.execute("INSERT INTO project (id,name,created_at) VALUES (?1,?2,?3)",
        params![uuid::Uuid::new_v4().to_string(), name, now()]).map_err(|_| storage_error())?;
    let project = project_record(&conn, &path)?;
    let files = Arc::new(files_root.and_then(|root| root.workspace(&project.id)));
    Ok(ProjectState { project, datasets: Vec::new(), files })
}
fn open_project_inner(path: &str) -> Result<ProjectState> {
    let project_path = fs::canonicalize(path).map_err(|_| error("invalid_path", "The project folder does not exist."))?;
    if !project_path.is_dir() { return Err(error("invalid_path", "Choose a project folder.")); }
    let files_root = project_files::PinnedRoot::acquire(project_path.clone());
    let conn = db(&project_path)?;
    conn.execute("UPDATE executions SET status='interrupted', completed_at=?1 WHERE status='running'", [now()])
        .map_err(|_| storage_error())?;
    investigation::recover(&conn)?;
    conversation::proposal::recover(&conn, &project_path)?;
    audit::recover(&conn)?;
    audit::advisory::recover(&conn)?;
    conversation::provider::recover(&conn)?;
    conversation::grants::recover(&conn)?;
    let project = project_record(&conn, &project_path)?;
    let datasets = list_datasets_inner(&conn)?;
    let files = Arc::new(files_root.and_then(|root| root.workspace(&project.id)));
    Ok(ProjectState { project, datasets, files })
}
fn load_datasets(conn: &Connection, limit: i64) -> Result<Vec<(Dataset, String)>> {
    let project = conn.path().and_then(|path| Path::new(path).parent());
    let mut statement = conn.prepare("SELECT id,name,path,size_bytes,modified_ns,fingerprint,registered_at,status FROM datasets ORDER BY registered_at,id LIMIT ?1")
        .map_err(|_| storage_error())?;
    let mapped = statement.query_map([limit], |r| {
        let canonical: String = r.get(2)?;
        Ok((Dataset { id: r.get(0)?, name: r.get(1)?, path: shown(Path::new(&canonical)),
            project_relative_path: project.and_then(|root| project_files::relative_source_path(root, Path::new(&canonical))),
            size_bytes: r.get(3)?, fingerprint: r.get(5)?, registered_at: r.get(6)?, status: r.get(7)? }, canonical, r.get::<_, String>(4)?))
    }).map_err(|_| storage_error())?;
    let mut result = Vec::new();
    for entry in mapped {
        let (dataset, canonical, modified) = entry.map_err(|_| storage_error())?;
        result.push((dataset, format!("{canonical}\0{modified}")));
    }
    Ok(result)
}
fn source_metadata_status(path: &Path, size: u64, modified: &str) -> &'static str {
    let Ok(meta) = fs::metadata(path) else { return "missing"; };
    if !meta.is_file() { return "missing"; }
    if meta.len() != size || modified_ns(&meta).map(|n| n.to_string()).ok().as_deref() != Some(modified) { return "changed"; }
    "ready"
}
fn current_status(path: &Path, size: u64, modified: &str, fingerprint: &str) -> &'static str {
    let status = source_metadata_status(path, size, modified);
    if status != "ready" { return status; }
    match hash_file(path) { Ok(hash) if hash == fingerprint => "ready", Ok(_) => "changed", Err(_) => "missing" }
}
fn list_datasets_inner(conn: &Connection) -> Result<Vec<Dataset>> {
    let mut result = Vec::new();
    for (mut dataset, stored) in load_datasets(conn, -1)? {
        let (path, modified) = stored.split_once('\0').ok_or_else(storage_error)?;
        let status = current_status(Path::new(path), dataset.size_bytes, modified, &dataset.fingerprint);
        if dataset.status != status {
            conn.execute("UPDATE datasets SET status=?1 WHERE id=?2", params![status, dataset.id]).map_err(|_| storage_error())?;
            dataset.status = status.to_string();
        }
        result.push(dataset);
    }
    Ok(result)
}
#[cfg(test)]
fn register_csv_inner(project: &Path, path: &str) -> Result<Dataset> {
    register_selected_csv(project, path, || Ok(()))
}
fn register_selected_csv<G>(project: &Path, path: &str, claim: impl FnOnce() -> Result<G>) -> Result<Dataset> {
    let _registry = project_files::registry_write()?;
    let canonical = fs::canonicalize(path).map_err(|_| error("file_missing", "The selected CSV file does not exist."))?;
    register_csv_with(project, &canonical, || {
        let file = File::open(&canonical).map_err(|_| error("file_missing", "The selected CSV cannot be opened."))?;
        let info = file.metadata().map_err(|_| storage_error())?;
        if !info.is_file() {return Err(error("invalid_file","Select a regular CSV file."))}
        let (size,modified)=(info.len(),modified_ns(&info)?);
        let (fingerprint,scan)=registration_scan(file,size,||Ok(()))?;
        if source_metadata_status(&canonical,size,&modified.to_string())!="ready" {
            return Err(error("file_changed","The CSV changed during registration."));
        }
        let file = File::open(&canonical)
            .map_err(|_| error("file_missing", "The selected CSV file could not be opened."))?;
        let schema = source_schema::probe(file, size, &fingerprint, || Ok(()))?;
        Ok((size, modified, fingerprint, schema, scan))
    }, claim)
}
fn register_csv_with<G>(project: &Path, canonical: &Path,
    validate: impl FnOnce() -> Result<(u64, u128, String, Option<String>, Scan)>, claim: impl FnOnce() -> Result<G>) -> Result<Dataset> {
    if !canonical.extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("csv")) {
        return Err(error("unsupported_file", "Only CSV files are supported in this version."));
    }
    let mut conn = db(project)?;
    let canonical_text = canonical.to_string_lossy().to_string();
    if conn.query_row("SELECT 1 FROM datasets WHERE path=?1", [&canonical_text], |r| r.get::<_, i64>(0)).is_ok() {
        return Err(error("duplicate_dataset", "This CSV file is already registered in the project."));
    }
    let (size, modified, fingerprint, schema, scan) = validate()?;
    let name = canonical.file_name().map(|v| v.to_string_lossy().to_string()).unwrap_or_else(|| "Dataset.csv".into());
    let dataset = Dataset { id: uuid::Uuid::new_v4().to_string(), name, path: shown(&canonical),
        project_relative_path: project_files::relative_source_path(project, canonical),
        size_bytes: size, registered_at: now(), fingerprint, status: "ready".into() };
    let _scope = claim()?;
    let transaction = conn.transaction().map_err(|_| storage_error())?;
    let inserted = transaction.execute("INSERT INTO datasets (id,name,path,size_bytes,modified_ns,fingerprint,registered_at,status)
        VALUES (?1,?2,?3,?4,?5,?6,?7,'ready') ON CONFLICT(path) DO NOTHING", params![dataset.id, dataset.name, canonical_text,
        dataset.size_bytes, modified.to_string(), dataset.fingerprint, dataset.registered_at]).map_err(|_| storage_error())?;
    if inserted == 0 { return Err(error("duplicate_dataset", "This CSV file is already registered in the project.")); }
    source_schema::store(&transaction, &dataset.id, &dataset.fingerprint, schema.as_deref())?;
    project_context::registration_profile(&transaction, &dataset, &scan)?;
    transaction.commit().map_err(|_| storage_error())?;
    Ok(dataset)
}

fn unregister_source_inner(project: &Path, dataset_id: &str) -> Result<()> {
    let conn = db(project)?;
    let removed = conn.execute("DELETE FROM datasets WHERE id=?1", [dataset_id]).map_err(|_| storage_error())?;
    if removed == 0 { return Err(error("source_missing", "This source is no longer registered in the project.")); }
    Ok(())
}

struct ProfileWork { frequencies: analytics::context::PreviewFrequencies, name: String, nulls: u64, distinct: HashSet<String>, distinct_capped: bool,
    all_int: bool, all_number: bool, all_bool: bool, numeric_count: u64, sum: f64, min: f64, max: f64, numbers: Vec<f64> }
impl ProfileWork {
    fn new(name: String) -> Self { Self { frequencies: Default::default(), name, nulls: 0, distinct: HashSet::new(), distinct_capped: false,
        all_int: true, all_number: true, all_bool: true, numeric_count: 0, sum: 0.0, min: f64::INFINITY, max: f64::NEG_INFINITY, numbers: Vec::new() } }
    fn add(&mut self, value: &str) {
        self.frequencies.observe(value);
        let value = value.trim();
        if value.is_empty() { self.nulls += 1; return; }
        if self.distinct.len() < MAX_DISTINCT { self.distinct.insert(value.to_string()); }
        else if !self.distinct.contains(value) { self.distinct_capped = true; }
        self.all_int &= value.parse::<i64>().is_ok();
        self.all_bool &= value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false");
        match value.parse::<f64>() {
            Ok(number) if number.is_finite() => { self.numeric_count += 1; self.sum += number; self.numbers.push(number);
                self.min = self.min.min(number); self.max = self.max.max(number); }
            _ => self.all_number = false
        }
    }
    fn finish(mut self, complete: bool) -> ColumnProfile {
        let numeric = self.all_number && self.numeric_count > 0;
        let median = if numeric {
            self.numbers.sort_by(f64::total_cmp);
            let middle = self.numbers.len() / 2;
            let value = if self.numbers.len() % 2 == 0 { self.numbers[middle - 1] / 2.0 + self.numbers[middle] / 2.0 }
                else { self.numbers[middle] };
            value.is_finite().then_some(value)
        } else { None };
        let mean = if numeric {
            let value = self.sum / self.numeric_count as f64;
            value.is_finite().then_some(value)
        } else { None };
        ColumnProfile { frequencies:self.frequencies, name: self.name,
            data_type: if self.all_bool && !self.distinct.is_empty() { "boolean" }
                else if self.all_int && numeric { "integer" }
                else if numeric { "decimal" } else { "text" }.into(),
            null_count: self.nulls, distinct_count: self.distinct.len(), distinct_exact: complete && !self.distinct_capped,
            min: numeric.then_some(self.min), max: numeric.then_some(self.max),
            mean, median }
    }
}
#[derive(Debug)]
struct Scan { columns: Vec<ColumnProfile>, rows: Vec<Vec<Option<String>>>, row_count: Option<u64>, scanned_rows: u64, preview_truncated: bool }
// Bind the bounded preview to the exact stream hashed for registration. Drain
// only the unread suffix for the existing fingerprint, never rescan the prefix.
fn registration_scan(reader:impl Read,size:u64,check:impl Fn()->Result<()>) -> Result<(String,Scan)> {
    struct HashingReader<R>(R,Sha256);
    impl<R:Read> Read for HashingReader<R> {
        fn read(&mut self,buf:&mut [u8])->std::io::Result<usize> {
            let n=self.0.read(buf)?;
            self.1.update(&buf[..n]);
            Ok(n)
        }
    }
    check()?;
    let mut stream=HashingReader(BufReader::new(reader.take(size.saturating_add(1))),Sha256::new());
    let scan=scan_csv_reader(&mut stream,size,1)?;
    let mut chunk=[0u8;64*1024];
    loop {
        check()?;
        if stream.read(&mut chunk).map_err(|_|error("file_error","Could not fingerprint the CSV."))?==0 {break}
    }
    Ok((format!("{:x}",stream.1.finalize()),scan))
}
fn scan_csv(path: &Path, limit: usize) -> Result<Scan> {
    let size = fs::metadata(path).map_err(|_| error("file_missing", "The source file is missing."))?.len();
    let file = File::open(path).map_err(|_| error("file_error", "The source file could not be opened."))?;
    scan_csv_reader(file, size, limit)
}
fn scan_csv_reader(file: impl Read, size: u64, limit: usize) -> Result<Scan> {
    let mut csv = csv::ReaderBuilder::new().has_headers(true).flexible(false).from_reader(file.take(MAX_SCAN_BYTES));
    let headers = csv.headers().map_err(|_| error("malformed_csv", "Could not read CSV headers. Check the file encoding and quoting."))?.clone();
    if headers.is_empty() { return Err(error("malformed_csv", "The CSV is empty or has no header row.")); }
    if headers.len() > MAX_COLUMNS { return Err(error("csv_too_wide", "The CSV has more than 128 columns.")); }
    let mut profiles: Vec<_> = headers.iter().map(|name| ProfileWork::new(name.to_string())).collect();
    let mut rows = Vec::new();
    let mut preview_bytes = 0usize;
    let mut cell_truncated = false;
    let mut scanned = 0u64;
    let mut hit_row_cap = false;
    let mut record = csv::StringRecord::new();
    loop {
        match csv.read_record(&mut record) {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) if size > MAX_SCAN_BYTES && csv.get_ref().limit() == 0 => break,
            Err(_) => return Err(error("malformed_csv", "A CSV row is malformed or has a different column count."))
        }
        // A byte-limited reader can end halfway through a syntactically valid field.
        if size > MAX_SCAN_BYTES && csv.position().byte() >= MAX_SCAN_BYTES { break; }
        if record.len() != profiles.len() { return Err(error("malformed_csv", "A CSV row has a different column count.")); }
        for (work, value) in profiles.iter_mut().zip(record.iter()) { work.add(value); }
        scanned += 1;
        if rows.len() < limit && preview_bytes < MAX_PREVIEW_BYTES {
            let row: Vec<Option<String>> = record.iter().map(|v| if v.trim().is_empty() { None }
                else {
                    if v.chars().nth(4096).is_some() { cell_truncated = true; }
                    Some(v.chars().take(4096).collect())
                }).collect();
            preview_bytes += row.iter().flatten().map(String::len).sum::<usize>();
            if preview_bytes <= MAX_PREVIEW_BYTES { rows.push(row); }
        }
        if scanned as usize >= MAX_SCAN_ROWS { hit_row_cap = true; break; }
    }
    let complete = !hit_row_cap && size <= MAX_SCAN_BYTES;
    Ok(Scan { columns: profiles.into_iter().map(|p| p.finish(complete)).collect(),
        preview_truncated: cell_truncated || !complete || scanned as usize > rows.len(), rows,
        row_count: complete.then_some(scanned), scanned_rows: scanned })
}
fn inspect_csv_inner(project: &Path, dataset_id: &str, limit: usize) -> Result<Inspection> {
    if limit == 0 || limit > MAX_PREVIEW_ROWS { return Err(error("invalid_limit", "Preview must contain 1–200 rows.")); }
    let conn = db(project)?;
    let datasets = list_datasets_inner(&conn)?;
    let dataset = datasets.into_iter().find(|d| d.id == dataset_id)
        .ok_or_else(|| error("dataset_missing", "This dataset is not registered in the active project."))?;
    if dataset.status != "ready" {
        return Err(error(if dataset.status == "missing" { "file_missing" } else { "file_changed" },
            if dataset.status == "missing" { "The source file is missing. Its registration was kept." }
            else { "The source file changed. The registration was not refreshed." }));
    }
    let scan = scan_csv(Path::new(&dataset.path), limit)?;
    let refreshed = list_datasets_inner(&conn)?.into_iter().find(|d| d.id == dataset_id).ok_or_else(storage_error)?;
    if refreshed.status != "ready" { return Err(error("file_changed", "The source changed during inspection. Try again after reviewing it.")); }
    Ok(Inspection { dataset, columns: scan.columns, rows: scan.rows, row_count: scan.row_count,
        row_count_exact: scan.row_count.is_some(), preview_truncated: scan.preview_truncated, scanned_rows: scan.scanned_rows })
}

fn active(state: &State<'_, ActiveProject>) -> Result<PathBuf> {
    active_path(&state.0)
}
fn active_session(state: &State<'_, ActiveProject>) -> Result<conversation::grants::ProjectSession> {
    state.0.lock().map_err(|_| storage_error())?.clone()
        .ok_or_else(|| error("no_project", "Create or open a project first."))
}
fn active_path(project: &Mutex<Option<conversation::grants::ProjectSession>>) -> Result<PathBuf> {
    project.lock().map_err(|_| storage_error())?.as_ref().map(|session| session.path().to_path_buf())
        .ok_or_else(|| error("no_project", "Create or open a project first."))
}
fn attach_project_session(result: &ProjectState) -> conversation::grants::ProjectSession {
    conversation::grants::ProjectSession::new(PathBuf::from(&result.project.path), result.project.id.clone())
        .with_files(result.files.clone())
}
#[tauri::command]
async fn create_project(name: String, location: String, state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>, kernels: State<'_, python_kernel::PythonKernels>) -> Result<ProjectState> {
    if control.is_running() { return Err(error("analytics_busy", "Wait for the analytical operation to finish before switching projects.")); }
    if kernels.is_running() { return Err(error("python_busy", "Wait for the Python cell before switching projects.")); }
    let _review_slot = audit::advisory::switch_project()?;
    conversation::provider::clear_grant()?;
    if let Some(session) = state.0.lock().map_err(|_| storage_error())?.take() { session.close()?; }
    kernels.close();
    let result = tauri::async_runtime::spawn_blocking(move || create_project_inner(&name, &location)).await.map_err(|_| storage_error())??;
    *state.0.lock().map_err(|_| storage_error())? = Some(attach_project_session(&result));
    Ok(result)
}
#[tauri::command]
async fn open_project(path: String, state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>, kernels: State<'_, python_kernel::PythonKernels>) -> Result<ProjectState> {
    if control.is_running() { return Err(error("analytics_busy", "Wait for the analytical operation to finish before switching projects.")); }
    if kernels.is_running() { return Err(error("python_busy", "Wait for the Python cell before switching projects.")); }
    let _review_slot = audit::advisory::switch_project()?;
    conversation::provider::clear_grant()?;
    if let Some(session) = state.0.lock().map_err(|_| storage_error())?.take() { session.close()?; }
    kernels.close();
    let result = tauri::async_runtime::spawn_blocking(move || open_project_inner(&path)).await.map_err(|_| storage_error())??;
    *state.0.lock().map_err(|_| storage_error())? = Some(attach_project_session(&result));
    Ok(result)
}
#[tauri::command]
async fn register_csv(path: String, project_id: Option<String>, state: State<'_, ActiveProject>) -> Result<Dataset> {
    let session = active_session(&state)?;
    if project_id.as_deref().is_some_and(|id| session.project_id() != id) {
        return Err(error("project_changed", "Open the selected project again."));
    }
    tauri::async_runtime::spawn_blocking(move || register_selected_csv(session.path(), &path,
        || session.guard().map_err(|_| error("project_changed", "Open the selected project again."))
    )).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_datasets(state: State<'_, ActiveProject>) -> Result<Vec<Dataset>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || list_datasets_inner(&db(&project)?)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn sql_completion_catalog_v1(project_id: String, state: State<'_, ActiveProject>, work: State<'_, sql_completion::WorkLimit>) -> Result<sql_completion::Catalog> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    let permit = work.acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        sql_completion::catalog(&session)
    }).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn sql_completion_schema_v1(project_id: String, schema_key: String, state: State<'_, ActiveProject>, work: State<'_, sql_completion::WorkLimit>) -> Result<sql_completion::Schema> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    let permit = work.acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        sql_completion::schema(&session, &schema_key)
    }).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn unregister_source_v1(dataset_id: String, state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>, kernels: State<'_, python_kernel::PythonKernels>) -> Result<()> {
    if control.is_running() || kernels.is_running() { return Err(error("source_busy", "Wait for the active operation to finish before removing a source.")); }
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || unregister_source_inner(&project, &dataset_id)).await.map_err(|_| storage_error())?
}
// Desktop review is deliberately separate from the agent's metadata actions.
#[tauri::command]
async fn dataset_relationships_v1(project_id:String, dataset_id:String, offset:u32,
    action:String, relationship_id:Option<String>, state:State<'_,ActiveProject>,
    control:State<'_,analytics::AnalyticsControl>) -> Result<serde_json::Value> {
    let session=active_session(&state)?;
    if session.project_id()!=project_id {return Err(error("project_changed","Reopen the active project."))}
    let control=control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _scope=session.guard()?;
        let conn=db(session.path())?;
        use project_context::relationships;
        match action.as_str() {
            "list"=>{},
            "discover"=>relationships::discover(&conn,&dataset_id)?,
            "validate"|"user_confirmed"|"rejected"|"clear"=>{
                let id=relationship_id.as_deref().ok_or_else(storage_error)?;
                let related:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM context_relationships WHERE id=?1 AND (source_id=?2 OR target_id=?2))",
                    params![id,dataset_id],|row|row.get(0)).map_err(|_|storage_error())?;
                if !related {return Err(error("relationship_missing","Choose a relationship for this dataset."))}
                if action=="validate" {relationships::validate(&conn,session.path(),id,&control,&||false)?;}
                else {relationships::decide(&conn,id,&action)?;}
            }
            _=>return Err(error("invalid_relationship_action","Unknown relationship action.")),
        }
        relationships::page(&conn,Some(&dataset_id),None,offset)
    }).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn inspect_csv(dataset_id: String, limit: usize, state: State<'_, ActiveProject>) -> Result<Inspection> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || inspect_csv_inner(&project, &dataset_id, limit)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn run_analytics(dataset_id: String, request: analytics::AnalyticsRequest, execution_id: Option<String>,
    state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>) -> Result<analytics::AnalyticsResult> {
    let project = active(&state)?;
    let control = control.inner().clone();
    let execution_id = match execution_id {
        Some(id) => uuid::Uuid::parse_str(&id).ok()
            .filter(|uuid| uuid.get_version_num() == 4 && uuid.to_string() == id)
            .map(|_| id).ok_or_else(|| error("invalid_execution_id", "Expected a canonical version 4 execution ID."))?,
        None => uuid::Uuid::new_v4().to_string(),
    };
    tauri::async_runtime::spawn_blocking(move || analytics::run_analytics_with_id(&project, &dataset_id, request, &control, execution_id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn run_notebook_sql(dataset_id: String, block_id: String, sql: String, execution_id: String, result_name: Option<String>,
    state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>) -> Result<analytics::AnalyticsResult> {
    let project = active(&state)?;
    if uuid::Uuid::parse_str(&execution_id).ok().filter(|id| id.get_version_num() == 4 && id.to_string() == execution_id).is_none() {
        return Err(error("invalid_execution_id", "Expected a canonical version 4 execution ID."));
    }
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || analytics::run_notebook_sql_named_inner(&project, &dataset_id, &block_id, &sql, result_name.as_deref(), &control, execution_id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_named_results(state: State<'_, ActiveProject>) -> Result<Vec<named_results::NamedResult>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || named_results::list(&project)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn explore_named_results(state: State<'_, ActiveProject>) -> Result<Vec<named_results::ExplorerResult>> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || named_results::explore(&project)).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn release_named_result(id: String, state: State<'_, ActiveProject>) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || named_results::release(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn python_environments() -> Vec<python_kernel::PythonEnvironment> {
    tauri::async_runtime::spawn_blocking(python_kernel::discover).await.unwrap_or_default()
}
#[tauri::command]
async fn inspect_python_environment(path: String) -> Result<python_kernel::PythonEnvironment> {
    tauri::async_runtime::spawn_blocking(move || python_kernel::inspect(&path)).await.map_err(|_| storage_error())?
}
#[tauri::command]
fn notebook_python_status(notebook_id: String, kernels: State<'_, python_kernel::PythonKernels>) -> python_kernel::PythonRuntime {
    kernels.status(&notebook_id)
}
#[tauri::command]
async fn notebook_python_completion_v1(
    project_id: String, notebook_id: String, python: String, generation: String,
    mode: python_kernel::CompletionMode, target: Option<String>, prefix: Option<String>,
    state: State<'_, ActiveProject>, kernels: State<'_, python_kernel::PythonKernels>,
) -> Result<python_kernel::PythonCompletion> {
    let Ok(project) = active_session(&state) else { return Ok(Default::default()); };
    let Ok(generation) = uuid::Uuid::parse_str(&generation) else { return Ok(Default::default()); };
    if project.project_id() != project_id { return Ok(Default::default()); }
    let kernels = kernels.inner().clone();
    Ok(tauri::async_runtime::spawn_blocking(move || kernels.complete(
        &project, &notebook_id, &python, generation, mode, target.as_deref(), prefix.as_deref().unwrap_or_default(),
    )).await.unwrap_or_default())
}
#[tauri::command]
async fn notebook_python_symbol_v1(
    project_id: String, notebook_id: String, python: String, generation: String,
    target: Option<String>, name: String,
    state: State<'_, ActiveProject>, kernels: State<'_, python_kernel::PythonKernels>,
) -> Result<python_kernel::PythonSymbolResult> {
    let Ok(project) = active_session(&state) else { return Ok(Default::default()); };
    let Ok(generation) = uuid::Uuid::parse_str(&generation) else { return Ok(Default::default()); };
    if project.project_id() != project_id { return Ok(Default::default()); }
    let kernels = kernels.inner().clone();
    Ok(tauri::async_runtime::spawn_blocking(move || kernels.symbol(
        &project, &notebook_id, &python, generation, target.as_deref(), &name,
    )).await.unwrap_or_default())
}
#[tauri::command]
async fn notebook_python_variables_v1(
    project_id: String, notebook_id: String, python: String, generation: String,
    state: State<'_, ActiveProject>, kernels: State<'_, python_kernel::PythonKernels>,
) -> Result<python_kernel::PythonVariables> {
    let Ok(project) = active_session(&state) else { return Ok(Default::default()); };
    let Ok(generation) = uuid::Uuid::parse_str(&generation) else { return Ok(Default::default()); };
    if project.project_id() != project_id { return Ok(Default::default()); }
    let kernels = kernels.inner().clone();
    Ok(tauri::async_runtime::spawn_blocking(move || kernels.variables(&project, &notebook_id, &python, generation))
        .await.unwrap_or_default())
}
#[tauri::command]
async fn run_notebook_python(notebook_id: String, block_id: String, code: String, python: String, execution_id: String,
    dataset_id: Option<String>, sql_execution_id: Option<String>, state: State<'_, ActiveProject>,
    kernels: State<'_, python_kernel::PythonKernels>, analytics: State<'_, analytics::AnalyticsControl>) -> Result<python_kernel::PythonResult> {
    let project = active(&state)?;
    if uuid::Uuid::parse_str(&execution_id).ok().filter(|id| id.get_version_num() == 4 && id.to_string() == execution_id).is_none() {
        return Err(error("invalid_execution_id", "Expected a canonical version 4 execution ID."));
    }
    let kernels = kernels.inner().clone();
    let analytics=analytics.inner().clone();
    tauri::async_runtime::spawn_blocking(move || python_kernel::execute(&kernels,&project,&notebook_id,&block_id,&code,&python,&execution_id,
        dataset_id.as_deref(),sql_execution_id.as_deref(),&analytics))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn interrupt_notebook_python(notebook_id: String, kernels: State<'_, python_kernel::PythonKernels>) -> Result<()> {
    kernels.interrupt(&notebook_id)
}
#[tauri::command]
async fn restart_notebook_python(notebook_id: String, kernels: State<'_, python_kernel::PythonKernels>) -> Result<()> {
    let kernels = kernels.inner().clone();
    tauri::async_runtime::spawn_blocking(move || kernels.restart(&notebook_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn close_notebook_python(kernels: State<'_, python_kernel::PythonKernels>) -> Result<()> {
    let kernels = kernels.inner().clone();
    let _ = tauri::async_runtime::spawn_blocking(move || kernels.close()).await;
    Ok(())
}
#[tauri::command]
async fn list_executions(state: State<'_, ActiveProject>) -> Result<Vec<analytics::Execution>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || analytics::list_executions_inner(&project)).await.map_err(|_| storage_error())?
}
#[tauri::command]
fn cancel_execution(execution_id: String, control: State<'_, analytics::AnalyticsControl>) -> Result<()> {
    analytics::cancel_execution_inner(&control, &execution_id)
}
#[tauri::command]
fn active_execution(control: State<'_, analytics::AnalyticsControl>) -> Option<String> { control.running_id() }
#[tauri::command]
async fn export_result(path: String, columns: Vec<String>, rows: Vec<Vec<Option<String>>>) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || analytics::export_result_inner(&path, &columns, &rows))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn list_notebooks(state: State<'_, ActiveProject>) -> Result<Vec<notebook::NotebookSummary>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::list_notebooks_inner(&project)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_notebook(id: String, state: State<'_, ActiveProject>) -> Result<notebook::Notebook> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::get_notebook_inner(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_notebook_code_outputs(id: String, state: State<'_, ActiveProject>) -> Result<Vec<code_outputs::SavedOutput>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || code_outputs::load(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn clear_notebook_code_outputs(id: String, block_id: Option<String>, state: State<'_, ActiveProject>) -> Result<()> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || code_outputs::clear(&project,&id,block_id.as_deref())).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn notebook_output_usage(state: State<'_, ActiveProject>) -> Result<code_outputs::OutputUsage> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || code_outputs::usage(&project)).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn cleanup_notebook_outputs(state: State<'_, ActiveProject>) -> Result<code_outputs::OutputUsage> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || code_outputs::cleanup(&project)).await.map_err(|_|storage_error())?
}
fn notebook_file_session(state: &State<'_, ActiveProject>, project_id: &str) -> Result<conversation::grants::ProjectSession> {
    let session = active_session(state)?;
    if session.project_id() != project_id {
        return Err(error("project_changed", "Open the intended project before using Notebook interchange."));
    }
    Ok(session)
}

#[tauri::command]
async fn import_notebook_ipynb_v1(
    project_id: String, window: tauri::WebviewWindow, state: State<'_, ActiveProject>,
) -> Result<Option<notebook_ipynb::ImportReport>> {
    use tauri_plugin_dialog::DialogExt;
    let session = notebook_file_session(&state, &project_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = window.dialog().file().set_parent(&window).set_title("Import Jupyter Notebook")
            .add_filter("Jupyter Notebook", &["ipynb"]).blocking_pick_file() else { return Ok(None); };
        let path = file.into_path().map_err(|_| error("ipynb_read", "Choose a local .ipynb file."))?;
        let _scope = session.guard()?;
        notebook_ipynb::import(session.path(), &path).map(Some)
    }).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn export_notebook_ipynb_v1(
    project_id: String, notebook_id: String, window: tauri::WebviewWindow, state: State<'_, ActiveProject>,
) -> Result<Option<notebook_ipynb::ExportReport>> {
    use tauri_plugin_dialog::DialogExt;
    let session = notebook_file_session(&state, &project_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let export = {
            let _scope = session.guard()?;
            notebook_ipynb::prepare_export(session.path(), &notebook_id)?
        };
        let Some(file) = window.dialog().file().set_parent(&window).set_title("Export Jupyter Notebook")
            .set_file_name(&export.file_name).add_filter("Jupyter Notebook", &["ipynb"]).blocking_save_file()
            else { return Ok(None); };
        let path = file.into_path().map_err(|_| error("ipynb_write", "Choose a local .ipynb destination."))?;
        let _scope = session.guard()?;
        notebook_ipynb::write_export(&path, export).map(Some)
    }).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn create_notebook(title: String, state: State<'_, ActiveProject>) -> Result<notebook::Notebook> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::create_notebook_inner(&project, &title)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn rename_notebook(id: String, title: String, state: State<'_, ActiveProject>) -> Result<notebook::Notebook> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::rename_notebook_inner(&project, &id, &title)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn delete_notebook(id: String, state: State<'_, ActiveProject>) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::delete_notebook_inner(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn add_block(notebook_id: String, kind: String, content: String, execution_id: Option<String>, relative_to: Option<String>, placement: Option<String>, language: Option<String>, state: State<'_, ActiveProject>) -> Result<notebook::NotebookBlock> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::add_block_inner(&project, &notebook_id, &kind, &content, execution_id.as_deref(), relative_to.as_deref(), placement.as_deref(), language.as_deref())).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn update_block(id: String, content: String, language: Option<String>, state: State<'_, ActiveProject>) -> Result<notebook::NotebookBlock> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::update_block_inner(&project, &id, &content, language.as_deref())).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn update_result_block(id: String, execution_id: String, state: State<'_, ActiveProject>) -> Result<notebook::NotebookBlock> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::update_result_block_inner(&project, &id, &execution_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn delete_block(id: String, state: State<'_, ActiveProject>) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::delete_block_inner(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn move_block(id: String, direction: String, state: State<'_, ActiveProject>) -> Result<Vec<notebook::NotebookBlock>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook::move_block_inner(&project, &id, &direction)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn add_notebook_chart_v1(notebook_id: String, source_block_id: String, execution_id: String,
    state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>) -> Result<notebook::NotebookBlock> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || notebook_chart::add(&project, &notebook_id, &source_block_id, &execution_id, &control))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_notebook_chart_v1(notebook_id: String, block_id: String, state: State<'_, ActiveProject>) -> Result<notebook_chart::Chart> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook_chart::get(&project, &notebook_id, &block_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn save_notebook_chart_v1(notebook_id: String, block_id: String, config: notebook_chart::ChartConfig,
    state: State<'_, ActiveProject>) -> Result<notebook_chart::Chart> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || notebook_chart::save(&project, &notebook_id, &block_id, config))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_execution_result(execution_id: String, page: Option<analytics::ResultPage>, state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>) -> Result<analytics::AnalyticsResult> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || analytics::get_execution_result_inner(&project, &execution_id, page, &control)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn list_conversations_v1(project_id: String, state: State<'_, ActiveProject>) -> Result<Vec<conversation::ConversationSummary>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::list(&project, &project_id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn set_conversation_configuration_v1(project_id: String, id: Option<String>, configuration: conversation::preferences::Configuration, state: State<'_, ActiveProject>) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::preferences::set(&project, &project_id, id.as_deref(), configuration))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn create_conversation_v1(project_id: String, defaults: Option<conversation::preferences::Configuration>, state: State<'_, ActiveProject>) -> Result<conversation::ConversationDetail> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::create_with_defaults(&project, &project_id, defaults))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn open_conversation_v1(project_id: String, id: String, state: State<'_, ActiveProject>) -> Result<conversation::ConversationDetail> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::open(&project, &project_id, &id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_conversation_proposals_v1(project_id: String, id: String, state: State<'_, ActiveProject>) -> Result<Vec<conversation::proposal::Proposal>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::proposal::list(&project, &project_id, &id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_analytical_chart_v1(project_id: String, id: String, proposal_id: String,
    execution_id: String, evidence_id: String, state: State<'_, ActiveProject>) -> Result<Option<conversation::chart::ChartSpec>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::chart::get(&project, &project_id, &id,
        &proposal_id, &execution_id, &evidence_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn save_analytical_chart_v1(project_id: String, id: String, proposal_id: String,
    execution_id: String, evidence_id: String, config: conversation::chart::ChartSpec,
    state: State<'_, ActiveProject>) -> Result<conversation::chart::ChartSpec> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::chart::save(&project, &project_id, &id,
        &proposal_id, &execution_id, &evidence_id, config)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn pin_conversation_result_preview_v1(project_id: String, id: String, turn_id: String,
    proposal_id: String, state: State<'_, ActiveProject>,
    control: State<'_, analytics::AnalyticsControl>) -> Result<conversation::proposal::Proposal> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || conversation::proposal::pin_preview(&project,&project_id,
        &id,&turn_id,&proposal_id,&control)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn decide_conversation_proposal_v1(project_id: String, id: String, turn_id: String,
    proposal_id: String, binding: String, approve: bool, state: State<'_, ActiveProject>) -> Result<conversation::proposal::Proposal> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::proposal::decide(&project, &project_id,
        &id, &turn_id, &proposal_id, &binding, approve)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn approve_and_run_conversation_proposal_v1(project_id: String, id: String, turn_id: String,
    proposal_id: String, binding: String, state: State<'_, ActiveProject>,
    control: State<'_, analytics::AnalyticsControl>) -> Result<conversation::proposal::Proposal> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || conversation::proposal::approve_and_run(&session,
        &id, &turn_id, &proposal_id, &binding, &control)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn run_conversation_proposal_v1(project_id: String, id: String, turn_id: String,
    proposal_id: String, binding: String, state: State<'_, ActiveProject>,
    control: State<'_, analytics::AnalyticsControl>) -> Result<conversation::proposal::Proposal> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || conversation::proposal::run(&project,&project_id,
        &id,&turn_id,&proposal_id,&binding,&control)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn cancel_conversation_proposal_v1(project_id: String, id: String, turn_id: String,
    proposal_id: String, state: State<'_, ActiveProject>,
    control: State<'_, analytics::AnalyticsControl>) -> Result<conversation::proposal::Proposal> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || conversation::proposal::cancel(&project,&project_id,
        &id,&turn_id,&proposal_id,&control)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn rename_conversation_v1(project_id: String, id: String, title: String, state: State<'_, ActiveProject>) -> Result<conversation::ConversationSummary> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::rename(&project, &project_id, &id, &title))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn delete_conversation_v1(project_id: String, id: String, state: State<'_, ActiveProject>) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::delete(&project, &project_id, &id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn save_conversation_message_v1(
    project_id: String, id: String, message_id: String, text: String, state: State<'_, ActiveProject>,
) -> Result<conversation::ConversationDetail> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::save_message(&project, &project_id, &id, &message_id, &text))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn get_conversation_context_v1(project_id: String, id: String, state: State<'_, ActiveProject>) -> Result<Vec<conversation::context::Selection>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::get(&project, &project_id, &id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_conversation_context_options_v1(project_id: String, id: String, query: String, state: State<'_, ActiveProject>) -> Result<conversation::context::catalog::Options> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::catalog::list(&project, &project_id, &id, &query))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_conversation_context_state_v1(project_id: String, id: String, state: State<'_, ActiveProject>) -> Result<conversation::context::catalog::State> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::catalog::state(&project, &project_id, &id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn set_conversation_context_v1(project_id: String, id: String, selections: Vec<conversation::context::Selection>, state: State<'_, ActiveProject>) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::set(&project, &project_id, &id, selections))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_persistent_conversation_context_v1(project_id: String, id: String, state: State<'_, ActiveProject>) -> Result<conversation::context::persistent::PersistentState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::persistent::list(&project, &project_id, &id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn add_persistent_conversation_context_v1(project_id: String, id: String, selection: conversation::context::Selection,
    expected_revision: i64, state: State<'_, ActiveProject>) -> Result<conversation::context::persistent::PersistentState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::persistent::add(&project, &project_id, &id, selection, expected_revision))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn remove_persistent_conversation_context_v1(project_id: String, id: String, selection: conversation::context::Selection,
    expected_revision: i64, state: State<'_, ActiveProject>) -> Result<conversation::context::persistent::PersistentState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::persistent::remove(&project, &project_id, &id, selection, expected_revision))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn resolve_persistent_conversation_context_v1(project_id: String, id: String, selection: conversation::context::Selection,
    state: State<'_, ActiveProject>) -> Result<conversation::context::persistent::ResolvedResource> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::persistent::resolve(&project, &project_id, &id, selection))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_conversation_turn_evidence_v1(project_id: String, id: String, turn_id: String, state: State<'_, ActiveProject>) -> Result<Vec<conversation::context::EvidenceView>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::context::get_evidence_views(&project, &project_id, &id, &turn_id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn resolve_conversation_analysis_handoff_v1(project_id: String, id: String, turn_id: String,
    state: State<'_, ActiveProject>) -> Result<conversation::handoff::Preview> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::handoff::resolve(&project, &project_id, &id, &turn_id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn prepare_conversation_turn_v1(
    project_id: String, id: String, text: String, model: String, effort: String, replace_thread: bool,
    mode: conversation::provider::ReplyMode, target_step_id: Option<String>,
    request_origin: Option<conversation::RequestOrigin>, handoff_turn_id: Option<String>,
    state: State<'_, ActiveProject>,
) -> Result<conversation::provider::Preview> {
    let active_project = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || conversation::provider::prepare(
        || active_path(&active_project), &project_id, &id, text, model, effort, replace_thread, mode, target_step_id, request_origin.unwrap_or_default(), handoff_turn_id,
    )).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn prepare_conversation_turn_v2(
    project_id: String, id: String, investigation_id: String, text: String, model: String, effort: String,
    replace_thread: bool, mode: conversation::provider::ReplyMode, target_step_id: Option<String>,
    request_origin: Option<conversation::RequestOrigin>,
    state: State<'_, ActiveProject>,
) -> Result<conversation::provider::Preview> {
    let active_project = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || conversation::provider::prepare_for(
        || active_path(&active_project),&project_id,&id,investigation_id,text,model,effort,
        replace_thread,mode,target_step_id,request_origin.unwrap_or_default(),
    )).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn prepare_conversation_scope_v1(project_id: String, id: String, model: String, effort: String,
    investigation_id: Option<String>, state: State<'_, ActiveProject>) -> Result<conversation::grants::ScopePreview> {
    let session=active_session(&state)?;
    if session.project_id()!=project_id { return Err(error("project_changed","Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::grants::prepare_review(session,&id,&model,&effort,investigation_id))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn authorize_conversation_scope_v1(project_id: String, id: String, token: String,
    accepted: bool, automatic_reload_disabled: bool, state: State<'_, ActiveProject>) -> Result<conversation::grants::Status> {
    let session=active_session(&state)?;
    if session.project_id()!=project_id { return Err(error("project_changed","Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::grants::authorize_review(&session,&id,&token,accepted,automatic_reload_disabled))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn get_conversation_scope_v1(project_id: String, id: String,
    state: State<'_, ActiveProject>) -> Result<Option<conversation::grants::Status>> {
    let session=active_session(&state)?;
    if session.project_id()!=project_id { return Err(error("project_changed","Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::grants::status(&session,&id))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn revoke_conversation_scope_v1(project_id: String, id: String, grant_id: String,
    state: State<'_, ActiveProject>) -> Result<()> {
    let session=active_session(&state)?;
    if session.project_id()!=project_id { return Err(error("project_changed","Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || {
        conversation::grants::revoke(&session,&id,&grant_id,"explicit")?;
        conversation::provider::retire_native(session.path(), &id)
    })
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn prepare_scoped_conversation_turn_v1(project_id: String, id: String, grant_id: String,
    investigation_id: Option<String>, text: String, model: String, effort: String, replace_thread: bool,
    mode: conversation::provider::ReplyMode, target_step_id: Option<String>,
    request_origin: Option<conversation::RequestOrigin>, handoff_turn_id: Option<String>,
    state: State<'_, ActiveProject>) -> Result<conversation::provider::Preview> {
    let session=active_session(&state)?;
    if session.project_id()!=project_id { return Err(error("project_changed","Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::provider::prepare_scoped(session,grant_id,&id,
        text,model,effort,replace_thread,mode,target_step_id,investigation_id,request_origin.unwrap_or_default(),handoff_turn_id)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn start_conversation_turn_v1(
    project_id: String, id: String, token: String, acknowledged_disclosure: bool,
    automatic_reload_disabled: bool, events: tauri::ipc::Channel<conversation::provider::Progress>,
    state: State<'_, ActiveProject>,
) -> Result<conversation::ConversationDetail> {
    let active_project = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || conversation::provider::start(
        || active_path(&active_project), &project_id, &id, &token,
        acknowledged_disclosure, automatic_reload_disabled,
        |event| { let _ = events.send(event); },
    )).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn native_agent_chat_status_v1(project_id: String, state: State<'_, ActiveProject>)
    -> Result<conversation::provider::AgentStatus> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::provider::native_status(&session))
        .await.map_err(|_| storage_error())
}

#[tauri::command]
async fn start_native_conversation_turn_v1(project_id: String, id: String, token: String,
    text: String, model: String, effort: String, plan_mode: bool, disclosure_key: String,
    events: tauri::ipc::Channel<conversation::provider::Progress>, state: State<'_, ActiveProject>,
    control: State<'_, analytics::AnalyticsControl>)
    -> Result<conversation::ConversationDetail> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || conversation::provider::start_native(&session,&id,
        conversation::provider::AgentInput { token,text,model,effort,plan_mode,disclosure_key },
        &control,
        |event| { let _ = events.send(event); })).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn list_native_conversation_results_v1(project_id: String, id: String, state: State<'_, ActiveProject>)
    -> Result<Vec<conversation::native_tools::NativeResult>> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::native_tools::list(&session, &id))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn save_native_conversation_chart_v1(project_id: String, id: String, result_id: String,
    config: conversation::chart::ChartSpec, state: State<'_, ActiveProject>)
    -> Result<conversation::native_tools::NativeResult> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    tauri::async_runtime::spawn_blocking(move || conversation::native_tools::save_chart(&session, &id, &result_id, config))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn resolve_native_conversation_permission_v1(project_id: String, id: String, token: String,
    approval_id: String, decision: conversation::provider::Decision, state: State<'_, ActiveProject>) -> Result<()> {
    let session = active_session(&state)?;
    if session.project_id() != project_id { return Err(error("project_changed", "Open the selected project again.")); }
    conversation::provider::resolve_native(&session,&id,&token,&approval_id,decision)
}

#[tauri::command]
async fn stop_conversation_turn_v1(
    project_id: String, id: String, token: String, state: State<'_, ActiveProject>,
) -> Result<()> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || conversation::provider::stop(&project, &project_id, &id, &token))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn create_investigation_v1(title: String, objective: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::create(&project, &title, &objective)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn create_investigation_plan_v1(project_id: String, title: String, objective: String, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::create(&project, &project_id, &title, &objective)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn create_investigation_plan_v2(project_id: String, conversation_id: String, title: String,
    objective: String, message_id: Option<String>, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let message_id = message_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let investigation_id = investigation::plan::create_in_conversation_with_message(
            &project,&project_id,&conversation_id,&title,&objective,Some(&message_id))?;
        investigation::plan::get_for(&project,&project_id,&conversation_id,&investigation_id)
    }).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_investigation_plan_v2(project_id: String, conversation_id: String,
    investigation_id: String, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::get_for(
        &project,&project_id,&conversation_id,&investigation_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_investigation_plans_v2(project_id: String, conversation_id: String,
    state: State<'_, ActiveProject>) -> Result<Vec<investigation::plan::PlanHeader>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::list_for_conversation(
        &project,&project_id,&conversation_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn propose_investigation_plan_v2(project_id: String, conversation_id: String,
    investigation_id: String, input: investigation::plan::DraftInput,
    state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::propose_for(
        &project,&project_id,&conversation_id,&investigation_id,input)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn decide_investigation_plan_v2(project_id: String, conversation_id: String,
    investigation_id: String, draft_id: String, accept: bool,
    state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::decide_for(
        &project,&project_id,&conversation_id,&investigation_id,&draft_id,accept)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn decide_investigation_recommendation_v2(project_id: String, conversation_id: String,
    investigation_id: String, recommendation_id: String, accept: bool,
    state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::decide_recommendation_for(
        &project,&project_id,&conversation_id,&investigation_id,&recommendation_id,accept))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn complete_investigation_synthesis_v2(project_id: String, conversation_id: String,
    investigation_id: String, synthesis_id: String,
    state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::complete_synthesis_for(
        &project,&project_id,&conversation_id,&investigation_id,&synthesis_id))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn cancel_investigation_plan_draft_v2(project_id: String, conversation_id: String,
    investigation_id: String, draft_id: String,
    state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::cancel_draft_for(
        &project,&project_id,&conversation_id,&investigation_id,&draft_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn cancel_investigation_plan_v2(project_id: String, conversation_id: String,
    investigation_id: String, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::cancel_for(
        &project,&project_id,&conversation_id,&investigation_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_investigation_plan_v1(project_id: String, conversation_id: String, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::get(&project, &project_id, &conversation_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn propose_investigation_plan_v1(project_id: String, conversation_id: String, input: investigation::plan::DraftInput, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::propose(&project, &project_id, &conversation_id, input)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn decide_investigation_plan_v1(project_id: String, conversation_id: String, draft_id: String, accept: bool, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::decide(&project, &project_id, &conversation_id, &draft_id, accept)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn decide_investigation_recommendation_v1(project_id: String, conversation_id: String,
    recommendation_id: String, accept: bool, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::decide_recommendation(
        &project,&project_id,&conversation_id,&recommendation_id,accept)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn cancel_investigation_plan_draft_v1(project_id: String, conversation_id: String, draft_id: String, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::cancel_draft(&project, &project_id, &conversation_id, &draft_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn cancel_investigation_plan_v1(project_id: String, conversation_id: String, state: State<'_, ActiveProject>) -> Result<investigation::plan::PlanState> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::plan::cancel(&project, &project_id, &conversation_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_investigations_v1(state: State<'_, ActiveProject>) -> Result<Vec<investigation::InvestigationSummary>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::list(&project)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_investigation_v1(id: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::get(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn revise_investigation_objective_v1(id: String, objective: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::revise_objective(&project, &id, &objective)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn transition_investigation_v1(id: String, status: investigation::InvestigationStatus, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::transition(&project, &id, status)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn add_investigation_step_v1(investigation_id: String, title: String, description: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::add_step(&project, &investigation_id, &title, &description)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn update_investigation_step_v1(id: String, title: String, description: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::update_step(&project, &id, &title, &description)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn move_investigation_step_v1(id: String, direction: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::move_step(&project, &id, &direction)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn transition_investigation_step_v1(id: String, status: investigation::StepStatus, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::transition_step(&project, &id, status)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn record_investigation_intervention_v1(investigation_id: String, kind: investigation::InterventionKind, note: String, state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::record_intervention(&project, &investigation_id, kind, &note)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn authorize_investigation_step_v1(id: String, dataset_id: String, request: analytics::AnalyticsRequest,
    state: State<'_, ActiveProject>) -> Result<investigation::Investigation> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || investigation::authorize_step(&project, &id, &dataset_id, request))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn run_investigation_step_v1(id: String, execution_id: String, state: State<'_, ActiveProject>,
    control: State<'_, analytics::AnalyticsControl>) -> Result<analytics::AnalyticsResult> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || investigation::run_step(&project, &id, &execution_id, &control))
        .await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn cancel_investigation_execution_v1(step_id: String, execution_id: String,
    state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>) -> Result<()> {
    let project = active(&state)?;
    let control = control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || investigation::cancel_run(&project, &step_id, &execution_id, &control))
        .await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn record_investigation_evidence_v1(investigation_id: String, execution_id: String, result_id: Option<String>,
    state: State<'_, ActiveProject>) -> Result<evidence::Evidence> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::record(&project,&investigation_id,&execution_id,result_id.as_deref()))
        .await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn get_investigation_evidence_v1(id: String, state: State<'_, ActiveProject>) -> Result<evidence::Evidence> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::get(&project,&id)).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn list_investigation_evidence_v1(investigation_id: String, state: State<'_, ActiveProject>) -> Result<Vec<evidence::Evidence>> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::list(&project,&investigation_id)).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn attach_investigation_evidence_v1(evidence_id: String, notebook_id: Option<String>, new_notebook_title: Option<String>,
    state: State<'_, ActiveProject>) -> Result<evidence::Evidence> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::attach(&project,&evidence_id,notebook_id.as_deref(),new_notebook_title.as_deref()))
        .await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn publish_investigation_evidence_result_v1(evidence_id: String, name: String,
    state: State<'_, ActiveProject>, control: State<'_, analytics::AnalyticsControl>) -> Result<evidence::Evidence> {
    let project=active(&state)?;
    let control=control.inner().clone();
    tauri::async_runtime::spawn_blocking(move || evidence::publish_result(&project,&evidence_id,&name,&control))
        .await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn create_investigation_finding_v1(investigation_id: String, kind: evidence::FindingKind,
    title: String, statement: String, limitations: String, citations: Vec<evidence::CitationInput>,
    state: State<'_, ActiveProject>) -> Result<evidence::Finding> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::create_finding(&project,&investigation_id,kind,&title,&statement,&limitations,&citations))
        .await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn get_investigation_finding_v1(id: String, state: State<'_, ActiveProject>) -> Result<evidence::Finding> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::get_finding(&project,&id)).await.map_err(|_|storage_error())?
}
#[tauri::command]
async fn list_investigation_findings_v1(investigation_id: String, state: State<'_, ActiveProject>) -> Result<Vec<evidence::Finding>> {
    let project=active(&state)?;
    tauri::async_runtime::spawn_blocking(move || evidence::list_findings(&project,&investigation_id)).await.map_err(|_|storage_error())?
}

#[tauri::command]
async fn create_audit_v1(input: audit::DraftAuditInput, investigation_title: Option<String>, state: State<'_, ActiveProject>) -> Result<audit::AuditRun> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::create_with_investigation(&project, input, investigation_title.as_deref())).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_audit_context_v1(id: String, state: State<'_, ActiveProject>) -> Result<audit::context::ContextPackage> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::context::get(&project, &id)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn suggest_audit_context_v1(notebook_id: String, targets: Vec<String>, state: State<'_, ActiveProject>) -> Result<Vec<audit::context::Suggestion>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::context::suggest(&project, &notebook_id, &targets)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn update_audit_draft_v1(id: String, input: audit::AuditDraftEditInput, state: State<'_, ActiveProject>) -> Result<audit::AuditRun> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::update_draft(&project, &id, input)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn confirm_audit_scope_v1(id: String, excluded: Option<Vec<String>>, state: State<'_, ActiveProject>) -> Result<audit::AuditRun> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::confirm_with_exclusions(&project, &id, excluded.unwrap_or_default())).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn get_audit_v1(id: String, state: State<'_, ActiveProject>) -> Result<audit::AuditRun> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::get(&project, &id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_audits_v1(investigation_id: String, state: State<'_, ActiveProject>) -> Result<Vec<audit::AuditRun>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::list(&project, &investigation_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn list_audits_for_notebook_v1(notebook_id: String, state: State<'_, ActiveProject>) -> Result<Vec<audit::AuditRun>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::list_for_notebook(&project, &notebook_id)).await.map_err(|_| storage_error())?
}
#[tauri::command]
async fn run_audit_validation_v1(id: String, input: audit::validation::ValidationInput, state: State<'_, ActiveProject>) -> Result<audit::validation::RunStatus> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::validation::run(&project, &id, input)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn get_audit_validation_v1(id: String, state: State<'_, ActiveProject>) -> Result<Option<audit::validation::ValidationReport>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::validation::get(&project, &id)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn probe_audit_codex_v1(app: tauri::AppHandle) -> Result<audit::advisory::Diagnostic> {
    let config = review_config_directory(&app).ok();
    tauri::async_runtime::spawn_blocking(move || audit::advisory::probe_provider_settings(config.as_deref())).await.map_err(|_| storage_error())?
}

fn review_config_directory(app: &tauri::AppHandle) -> Result<PathBuf> {
    app.path().app_config_dir().map_err(|_| error("audit_review_override_storage", "The local Audit review preferences directory is unavailable."))
}

#[tauri::command]
async fn get_audit_review_override_v1(app: tauri::AppHandle) -> Result<bool> {
    let config = review_config_directory(&app)?;
    tauri::async_runtime::spawn_blocking(move || audit::advisory::review_override(&config)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn set_audit_review_override_v1(app: tauri::AppHandle, enabled: bool) -> Result<bool> {
    let config = review_config_directory(&app)?;
    tauri::async_runtime::spawn_blocking(move || audit::advisory::set_review_override(&config, enabled)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn prepare_audit_advisory_v1(id: String, selected_model: Option<String>, app: tauri::AppHandle,
    state: State<'_, ActiveProject>) -> Result<audit::advisory::ReviewPreview> {
    let project = active(&state)?;
    let config = review_config_directory(&app)?;
    tauri::async_runtime::spawn_blocking(move || audit::advisory::prepare_review(&project, &id, selected_model.as_deref(), &config)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn run_audit_advisory_v1(id: String, consent_id: String, automatic_reload_disabled_confirmed: bool,
    progress: tauri::ipc::Channel<audit::advisory::Progress>, app: tauri::AppHandle, state: State<'_, ActiveProject>) -> Result<audit::advisory::Attempt> {
    let project = Arc::clone(&state.0);
    let config = review_config_directory(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        audit::advisory::run(|| active_path(&project), &id, &consent_id,
            automatic_reload_disabled_confirmed, &config, |event| { let _ = progress.send(event); })
    }).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn get_audit_advisory_v1(id: String, state: State<'_, ActiveProject>) -> Result<Option<audit::advisory::Attempt>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::advisory::get(&project, &id)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn cancel_audit_advisory_v1(id: String, state: State<'_, ActiveProject>) -> Result<Option<audit::advisory::Attempt>> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::advisory::cancel(&project, &id)).await.map_err(|_| storage_error())?
}

#[tauri::command]
async fn cancel_audit_v1(id: String, state: State<'_, ActiveProject>) -> Result<audit::AuditRun> {
    let project = active(&state)?;
    tauri::async_runtime::spawn_blocking(move || audit::request_cancel(&project, &id)).await.map_err(|_| storage_error())?
}

pub fn run() {
    let mut draining_chat = false;
    tauri::Builder::default().plugin(tauri_plugin_dialog::init())
        .manage(ActiveProject::default())
        .manage(analytics::AnalyticsControl::default())
        .manage(python_kernel::PythonKernels::default())
        .manage(sql_completion::WorkLimit::default())
        .invoke_handler(tauri::generate_handler![create_project, open_project, project_files::files_workspace_v1, project_files::files_list_v1, project_files::files_metadata_v1, project_files::files_register_source_v1, project_files::mutations::files_prepare_delete_v1, project_files::mutations::files_mutate_v1, register_csv, list_datasets, sql_completion_catalog_v1, sql_completion_schema_v1, unregister_source_v1, dataset_relationships_v1, inspect_csv,
            run_analytics, run_notebook_sql, list_named_results, explore_named_results, release_named_result, python_environments, inspect_python_environment, notebook_python_status, notebook_python_completion_v1, notebook_python_symbol_v1, notebook_python_variables_v1, run_notebook_python,
            interrupt_notebook_python, restart_notebook_python, close_notebook_python,
            list_executions, cancel_execution, active_execution, export_result,
            list_notebooks, get_notebook, get_notebook_code_outputs, clear_notebook_code_outputs, notebook_output_usage, cleanup_notebook_outputs, create_notebook, rename_notebook, delete_notebook,
            add_block, update_block, update_result_block, delete_block, move_block, get_execution_result,
            add_notebook_chart_v1, get_notebook_chart_v1, save_notebook_chart_v1,
            import_notebook_ipynb_v1, export_notebook_ipynb_v1,
            list_conversations_v1, set_conversation_configuration_v1, create_conversation_v1, open_conversation_v1,
            list_conversation_proposals_v1, get_analytical_chart_v1, save_analytical_chart_v1,
            decide_conversation_proposal_v1,
            approve_and_run_conversation_proposal_v1, run_conversation_proposal_v1, cancel_conversation_proposal_v1,
            rename_conversation_v1, delete_conversation_v1, save_conversation_message_v1,
            prepare_conversation_turn_v1, prepare_conversation_turn_v2,
            prepare_conversation_scope_v1, authorize_conversation_scope_v1, get_conversation_scope_v1,
            revoke_conversation_scope_v1, prepare_scoped_conversation_turn_v1,
            start_conversation_turn_v1, stop_conversation_turn_v1, native_agent_chat_status_v1,
            start_native_conversation_turn_v1, resolve_native_conversation_permission_v1,
            list_native_conversation_results_v1, save_native_conversation_chart_v1,
            get_conversation_context_v1, set_conversation_context_v1, get_conversation_turn_evidence_v1, resolve_conversation_analysis_handoff_v1,
            list_persistent_conversation_context_v1, add_persistent_conversation_context_v1,
            remove_persistent_conversation_context_v1, resolve_persistent_conversation_context_v1,
            pin_conversation_result_preview_v1,
            list_conversation_context_options_v1, get_conversation_context_state_v1,
            create_investigation_v1, list_investigations_v1, get_investigation_v1, revise_investigation_objective_v1,
            create_investigation_plan_v1, get_investigation_plan_v1, propose_investigation_plan_v1,
            decide_investigation_plan_v1, decide_investigation_recommendation_v1,
            cancel_investigation_plan_draft_v1, cancel_investigation_plan_v1,
            create_investigation_plan_v2, get_investigation_plan_v2, list_investigation_plans_v2,
            propose_investigation_plan_v2,
            decide_investigation_plan_v2, decide_investigation_recommendation_v2,
            complete_investigation_synthesis_v2,
            cancel_investigation_plan_draft_v2, cancel_investigation_plan_v2,
            transition_investigation_v1, add_investigation_step_v1, update_investigation_step_v1, move_investigation_step_v1,
            transition_investigation_step_v1, record_investigation_intervention_v1,
            authorize_investigation_step_v1, run_investigation_step_v1, cancel_investigation_execution_v1,
            record_investigation_evidence_v1, get_investigation_evidence_v1, list_investigation_evidence_v1,
            attach_investigation_evidence_v1, publish_investigation_evidence_result_v1,
            create_investigation_finding_v1, get_investigation_finding_v1,
            list_investigation_findings_v1,
            create_audit_v1, get_audit_context_v1, suggest_audit_context_v1, update_audit_draft_v1, confirm_audit_scope_v1, get_audit_v1, list_audits_v1, list_audits_for_notebook_v1, run_audit_validation_v1, get_audit_validation_v1, cancel_audit_v1,
            probe_audit_codex_v1, get_audit_review_override_v1, set_audit_review_override_v1,
            prepare_audit_advisory_v1, run_audit_advisory_v1, get_audit_advisory_v1, cancel_audit_advisory_v1])
        .build(tauri::generate_context!()).expect("DataForge could not start")
        .run(move |app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                if draining_chat && code.is_none() {
                    api.prevent_exit();
                }
                if !draining_chat && conversation::provider::request_shutdown() {
                    api.prevent_exit();
                    draining_chat = true;
                    let app = app.clone();
                    std::thread::spawn(move || {
                        // Allow a pending protocol request and interrupt to settle before forced exit.
                        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
                        while conversation::provider::is_running() && std::time::Instant::now() < deadline {
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                        app.exit(code.unwrap_or(0));
                    });
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf { let p = std::env::temp_dir().join(format!("dataforge-test-{}", uuid::Uuid::new_v4())); fs::create_dir(&p).unwrap(); p }
    fn remove_investigation_v8(conn: &Connection) {
        investigation::plan::remove_owner_guards_for_legacy_fixture(conn);
        conn.execute_batch("DROP TABLE finding_citations; DROP TABLE investigation_findings;
            DROP TABLE evidence_notebooks; DROP TABLE investigation_evidence;
            DROP TABLE investigation_interventions; DROP TABLE plan_step_revisions;
            DROP TABLE plan_steps; DROP TABLE investigation_objectives; DROP TABLE investigations;
            DROP INDEX executions_plan_step; ALTER TABLE executions DROP COLUMN plan_step_id;
            ALTER TABLE executions DROP COLUMN investigation_id;").unwrap();
    }
    #[test]
    fn project_persists_and_refuses_overwrite() {
        let root = fixture(); let created = create_project_inner("Study", root.to_str().unwrap()).unwrap();
        assert_eq!(open_project_inner(&created.project.path).unwrap().project.id, created.project.id);
        assert_eq!(create_project_inner("Study", root.to_str().unwrap()).unwrap_err().code, "project_exists");
        let conn = db(Path::new(&created.project.path)).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        drop(conn);
        assert_eq!(open_project_inner(&created.project.path).unwrap_err().code, "unsupported_project");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn corrupted_project_is_rejected() {
        let root = fixture(); let project = root.join("Damaged"); fs::create_dir(&project).unwrap();
        fs::write(db_path(&project), b"not a SQLite database").unwrap();
        assert_eq!(open_project_inner(project.to_str().unwrap()).unwrap_err().code, "invalid_project");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn version_ten_project_gains_audit_tables_without_losing_investigations() {
        let root=fixture();
        let project=create_project_inner("AuditMigration",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let investigation=investigation::create(path,"Review","Check the analysis").unwrap();
        let conn=db(path).unwrap();
        conn.execute_batch("DROP TABLE audit_evidence; DROP TABLE audit_cells; DROP TABLE audit_runs; PRAGMA user_version=10;").unwrap();
        drop(conn);
        open_project_inner(&project.project.path).unwrap();
        let conn=db(path).unwrap();
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(), SCHEMA_VERSION);
        assert!(conn.prepare("SELECT id FROM audit_runs").is_ok());
        assert_eq!(conn.query_row::<String,_,_>("SELECT objective FROM investigations WHERE id=?1",[&investigation.summary.id],|r|r.get(0)).unwrap(),"Check the analysis");
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn version_five_project_gains_named_result_registry() {
        let root=fixture();
        let project=create_project_inner("Migration",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let conn=db(path).unwrap();
        remove_investigation_v8(&conn);
        conn.execute_batch("DROP TABLE named_results; PRAGMA user_version = 5;").unwrap();
        drop(conn);
        let reopened=open_project_inner(&project.project.path).unwrap();
        assert_eq!(reopened.project.id,project.project.id);
        let conn=db(path).unwrap();
        assert_eq!(conn.pragma_query_value(None,"user_version",|row|row.get::<_,i64>(0)).unwrap(), SCHEMA_VERSION);
        assert_eq!(crate::named_results::list(path).unwrap().len(),0);
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn version_six_named_results_gain_lightweight_explorer_metadata() {
        let root=fixture(); let project=create_project_inner("ResultMigration",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path); let conn=db(path).unwrap();
        let execution=uuid::Uuid::new_v4().to_string();
        conn.execute("INSERT INTO executions(id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES (?1,?2,'','','sql','{}',?3,'succeeded',3)",params![execution,project.project.id,now()]).unwrap();
        let table=named_results::Table{columns:vec![analytics::ResultColumn{name:"Value".into(),data_type:"integer".into()}],
            rows:vec![vec![Some("1".into())],vec![Some("2".into())]]};
        named_results::publish(&conn,"saved_values",&execution,&table,None).unwrap();
        remove_investigation_v8(&conn);
        conn.execute_batch("ALTER TABLE named_results DROP COLUMN row_count;
            ALTER TABLE named_results DROP COLUMN columns_json; PRAGMA user_version = 6;").unwrap();
        drop(conn);
        open_project_inner(&project.project.path).unwrap();
        let explored=named_results::explore(path).unwrap();
        assert_eq!(explored[0].row_count,Some(2));
        assert_eq!(explored[0].columns[0].data_type,"integer");
        assert_eq!(named_results::resolve(&db(path).unwrap(),"saved_values").unwrap().1.rows,table.rows);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn legacy_project_gains_analytics_tables() {
        let root = fixture(); let project = create_project_inner("Legacy", root.to_str().unwrap()).unwrap();
        let conn = db(Path::new(&project.project.path)).unwrap();
        remove_investigation_v8(&conn);
        conn.execute_batch("DROP TABLE notebook_ipynb_tags; DROP TABLE notebook_charts; DROP TABLE code_execution_outputs; DROP TABLE code_output_blobs; DROP TABLE notebook_blocks; DROP TABLE notebooks; DROP TABLE representations; DROP TABLE executions; PRAGMA user_version = 1;").unwrap();
        drop(conn);
        let reopened = open_project_inner(&project.project.path).unwrap();
        assert_eq!(reopened.project.id, project.project.id);
        let conn = db(Path::new(&project.project.path)).unwrap();
        assert_eq!(conn.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0)).unwrap(), SCHEMA_VERSION);
        assert!(conn.prepare("SELECT id FROM representations").is_ok());
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn version_two_project_gains_notebooks() {
        let root = fixture(); let project = create_project_inner("Legacy2", root.to_str().unwrap()).unwrap();
        let conn = db(Path::new(&project.project.path)).unwrap();
        remove_investigation_v8(&conn);
        conn.execute_batch("DROP TABLE notebook_ipynb_tags; DROP TABLE notebook_charts; DROP TABLE code_execution_outputs; DROP TABLE code_output_blobs; DROP TABLE notebook_blocks; DROP TABLE notebooks; PRAGMA user_version = 2;").unwrap();
        drop(conn);
        assert!(notebook::create_notebook_inner(Path::new(&project.project.path), "Notes").is_ok());
        let conn = db(Path::new(&project.project.path)).unwrap();
        assert_eq!(conn.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0)).unwrap(), SCHEMA_VERSION);
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn version_four_project_gains_code_output_storage() {
        let root=fixture(); let project=create_project_inner("Legacy4",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path); let conn=db(path).unwrap();
        remove_investigation_v8(&conn);
        conn.execute_batch("DROP TABLE notebook_ipynb_tags; DROP TABLE notebook_charts; DROP TABLE code_execution_outputs; DROP TABLE code_output_blobs; PRAGMA user_version=4;").unwrap();
        drop(conn);
        open_project_inner(&project.project.path).unwrap();
        let conn=db(path).unwrap();
        assert_eq!(conn.pragma_query_value::<i64,_>(None,"user_version",|r|r.get(0)).unwrap(), SCHEMA_VERSION);
        assert!(conn.prepare("SELECT payload_hash FROM code_execution_outputs").is_ok());
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn version_three_notebook_migrates_without_losing_cells() {
        let root = fixture(); let project = create_project_inner("Legacy3", root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let conn=db(path).unwrap();
        remove_investigation_v8(&conn);
        conn.execute_batch("DROP TABLE notebook_ipynb_tags; DROP TABLE notebook_charts; DROP TABLE code_execution_outputs; DROP TABLE code_output_blobs; DROP TABLE notebook_blocks;
            CREATE TABLE notebook_blocks (
                id TEXT PRIMARY KEY, notebook_id TEXT NOT NULL REFERENCES notebooks(id) ON DELETE CASCADE,
                position INTEGER NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('markdown','result')),
                content TEXT NOT NULL, execution_id TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
            CREATE INDEX notebook_blocks_order ON notebook_blocks(notebook_id,position,id);
            PRAGMA user_version = 3;").unwrap();
        let stamp=now();
        conn.execute("INSERT INTO notebooks(id,title,created_at,updated_at) VALUES('old-note','Research',?1,?1)",[&stamp]).unwrap();
        conn.execute("INSERT INTO notebook_blocks(id,notebook_id,position,kind,content,execution_id,created_at,updated_at)
            VALUES('old-text','old-note',0,'markdown','Existing text',NULL,?1,?1)",[&stamp]).unwrap();
        conn.execute("INSERT INTO notebook_blocks(id,notebook_id,position,kind,content,execution_id,created_at,updated_at)
            VALUES('old-result','old-note',1,'result','','saved-run',?1,?1)",[&stamp]).unwrap();
        drop(conn);
        notebook::get_notebook_inner(path,"old-note").unwrap();
        let conn=db(path).unwrap();
        assert_eq!(conn.pragma_query_value::<i64, _>(None,"user_version",|r|r.get(0)).unwrap(), SCHEMA_VERSION);
        let rows:Vec<(String,String,String,Option<String>,Option<String>)>=conn.prepare(
            "SELECT id,kind,content,execution_id,language FROM notebook_blocks WHERE notebook_id='old-note' ORDER BY position"
        ).unwrap().query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))
            .unwrap().map(|r|r.unwrap()).collect();
        assert_eq!(rows,vec![("old-text".into(),"markdown".into(),"Existing text".into(),None,None),
            ("old-result".into(),"result".into(),"".into(),Some("saved-run".into()),None)]);
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn reopening_marks_incomplete_execution_interrupted() {
        let root = fixture(); let project = create_project_inner("Recovery", root.to_str().unwrap()).unwrap();
        let conn = db(Path::new(&project.project.path)).unwrap();
        conn.execute("INSERT INTO executions (id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES ('run-1',?1,'source-1','hash','rows','{}',?2,'running',1)", params![project.project.id, now()]).unwrap();
        drop(conn);
        open_project_inner(&project.project.path).unwrap();
        let conn = db(Path::new(&project.project.path)).unwrap();
        let status: String = conn.query_row("SELECT status FROM executions WHERE id='run-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "interrupted");
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn register_detects_duplicate_change_and_missing() {
        let root = fixture(); let project = create_project_inner("Study", root.to_str().unwrap()).unwrap();
        let source = root.join("sample.csv"); fs::write(&source, "value\n1\n").unwrap();
        let dataset = register_csv_inner(Path::new(&project.project.path), source.to_str().unwrap()).unwrap();
        assert_eq!(inspect_csv_inner(Path::new(&project.project.path), &dataset.id, 0).unwrap_err().code, "invalid_limit");
        assert_eq!(inspect_csv_inner(Path::new(&project.project.path), &dataset.id, 201).unwrap_err().code, "invalid_limit");
        assert_eq!(fs::read_to_string(&source).unwrap(), "value\n1\n");
        assert_eq!(register_csv_inner(Path::new(&project.project.path), source.to_str().unwrap()).unwrap_err().code, "duplicate_dataset");
        fs::write(&source, "value\n2\n").unwrap();
        let conn = db(Path::new(&project.project.path)).unwrap();
        assert_eq!(list_datasets_inner(&conn).unwrap()[0].status, "changed");
        assert_eq!(inspect_csv_inner(Path::new(&project.project.path), &dataset.id, 10).unwrap_err().code, "file_changed");
        fs::remove_file(&source).unwrap();
        assert_eq!(list_datasets_inner(&conn).unwrap()[0].status, "missing");
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unregister_source_keeps_original_file_and_execution_history() {
        let root = fixture(); let project = create_project_inner("Study", root.to_str().unwrap()).unwrap();
        let source = root.join("sample.csv"); fs::write(&source, "value\n1\n").unwrap();
        let path = Path::new(&project.project.path);
        let dataset = register_csv_inner(path, source.to_str().unwrap()).unwrap();
        let conn = db(path).unwrap();
        conn.execute("INSERT INTO executions (id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version)
            VALUES ('run-1',?1,?2,?3,'rows','{}',?4,'succeeded',1)", params![project.project.id, dataset.id, dataset.fingerprint, now()]).unwrap();
        drop(conn);
        unregister_source_inner(path, &dataset.id).unwrap();
        assert!(list_datasets_inner(&db(path).unwrap()).unwrap().is_empty());
        assert_eq!(fs::read_to_string(&source).unwrap(), "value\n1\n");
        let conn = db(path).unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM executions WHERE id='run-1'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(unregister_source_inner(path, &dataset.id).unwrap_err().code, "source_missing");
        drop(conn); fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_and_bounded_preview() {
        let root = fixture(); let source = root.join("sample.csv");
        fs::write(&source, "").unwrap();
        assert_eq!(scan_csv(&source, 2).unwrap_err().code, "malformed_csv");
        fs::write(&source, "a,b\n1,2\n3\n").unwrap();
        assert_eq!(scan_csv(&source, 2).unwrap_err().code, "malformed_csv");
        fs::write(&source, "a,b\n1,2\n3,\n4,5\n").unwrap();
        let scan = scan_csv(&source, 2).unwrap();
        assert_eq!(scan.rows.len(), 2); assert_eq!(scan.row_count, Some(3)); assert!(scan.preview_truncated);
        assert_eq!(scan.columns[1].null_count, 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn clipped_cell_is_labeled_as_truncated_preview() {
        let root = fixture(); let source = root.join("long-cell.csv");
        fs::write(&source, format!("note\n{}\n", "x".repeat(5000))).unwrap();
        let scan = scan_csv(&source, 2).unwrap();
        assert_eq!(scan.rows[0][0].as_ref().unwrap().len(), 4096);
        assert!(scan.preview_truncated);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn large_file_does_not_hide_early_malformed_row() {
        let root = fixture(); let source = root.join("large.csv");
        let mut data = String::from("a,b\n1\n");
        data.push_str(&"2,3\n".repeat((MAX_SCAN_BYTES as usize / 4) + 1));
        fs::write(&source, data).unwrap();
        assert_eq!(scan_csv(&source, 2).unwrap_err().code, "malformed_csv");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn reopened_project_preserves_known_csv_profile_and_source() {
        let root = fixture(); let project = create_project_inner("Verification", root.to_str().unwrap()).unwrap();
        let source = root.join("known.csv");
        let original = b"age,city,active\n10,Paris,true\n20,,false\n,Paris,true\n";
        fs::write(&source, original).unwrap();
        let registered = register_csv_inner(Path::new(&project.project.path), source.to_str().unwrap()).unwrap();
        let reopened = open_project_inner(&project.project.path).unwrap();
        assert_eq!(reopened.project.id, project.project.id);
        assert_eq!(reopened.datasets.len(), 1);
        assert_eq!(reopened.datasets[0].id, registered.id);
        let inspection = inspect_csv_inner(Path::new(&project.project.path), &registered.id, 2).unwrap();
        assert_eq!(inspection.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["age", "city", "active"]);
        assert_eq!(inspection.columns.iter().map(|c| c.data_type.as_str()).collect::<Vec<_>>(), ["integer", "text", "boolean"]);
        assert_eq!(inspection.columns[0].null_count, 1);
        assert_eq!(inspection.columns[0].distinct_count, 2);
        assert_eq!(inspection.columns[0].min, Some(10.0));
        assert_eq!(inspection.columns[0].max, Some(20.0));
        assert_eq!(inspection.columns[0].mean, Some(15.0));
        assert_eq!(inspection.columns[0].median, Some(15.0));
        assert_eq!(inspection.columns[1].null_count, 1);
        assert_eq!(inspection.columns[1].distinct_count, 1);
        assert_eq!(inspection.columns[2].distinct_count, 2);
        assert_eq!(inspection.rows.len(), 2);
        assert_eq!(inspection.row_count, Some(3));
        assert!(inspection.row_count_exact && inspection.preview_truncated);
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn registration_rejects_bad_inputs_and_large_preview_is_partial() {
        let root = fixture(); let project = create_project_inner("Verification", root.to_str().unwrap()).unwrap();
        let path = Path::new(&project.project.path);
        assert_eq!(open_project_inner(root.to_str().unwrap()).unwrap_err().code, "invalid_project");
        let unsupported = root.join("notes.txt"); fs::write(&unsupported, "value\n1\n").unwrap();
        assert_eq!(register_csv_inner(path, unsupported.to_str().unwrap()).unwrap_err().code, "unsupported_file");
        let empty = root.join("empty.csv"); fs::write(&empty, "").unwrap();
        assert_eq!(register_csv_inner(path, empty.to_str().unwrap()).unwrap_err().code, "malformed_csv");
        let malformed = root.join("malformed.csv"); fs::write(&malformed, "a,b\n1\n").unwrap();
        assert_eq!(register_csv_inner(path, malformed.to_str().unwrap()).unwrap_err().code, "malformed_csv");
        let large = root.join("large.csv");
        let mut content = String::from("value\n");
        for index in 0..20_050 { content.push_str(&format!("{index}\n")); }
        fs::write(&large, content.as_bytes()).unwrap();
        let dataset = register_csv_inner(path, large.to_str().unwrap()).unwrap();
        let inspection = inspect_csv_inner(path, &dataset.id, 100).unwrap();
        assert_eq!(inspection.rows.len(), 100);
        assert_eq!(inspection.scanned_rows, 20_000);
        assert_eq!(inspection.row_count, None);
        assert!(!inspection.row_count_exact && inspection.preview_truncated);
        assert!(!inspection.columns[0].distinct_exact);
        assert_eq!(fs::read(&large).unwrap(), content.as_bytes());
        fs::remove_dir_all(root).unwrap();
    }
}
