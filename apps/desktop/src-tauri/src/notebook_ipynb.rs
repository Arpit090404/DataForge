//! Source-only Jupyter notebook interchange. Imported metadata is inert.
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::{db, error, notebook, now, storage_error, AppError, Result};

const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_TAGS: usize = 16;

#[derive(Deserialize)]
struct InputNotebook {
    nbformat: u32,
    nbformat_minor: u32,
    metadata: Map<String, Value>,
    cells: Vec<InputCell>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Text(String),
    Lines(Vec<String>),
}

impl Source {
    fn into_string(self) -> String {
        match self { Self::Text(text) => text, Self::Lines(lines) => lines.concat() }
    }
}

#[derive(Deserialize)]
struct InputCell {
    id: Option<String>,
    cell_type: String,
    source: Source,
    metadata: Map<String, Value>,
    outputs: Option<Vec<Map<String, Value>>>,
    #[serde(default, deserialize_with = "nullable_count")]
    execution_count: Option<Option<u64>>,
    #[serde(default)]
    attachments: Map<String, Value>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

fn nullable_count<'de, D: serde::Deserializer<'de>>(deserializer: D)
    -> std::result::Result<Option<Option<u64>>, D::Error> {
    Option::<u64>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct SqlMarker {
    schema_version: u8,
    language: String,
    source_format: String,
}

fn sql_marker() -> SqlMarker {
    SqlMarker { schema_version: 1, language: "sql".into(), source_format: "plain".into() }
}

fn notebook_error(code: &'static str, message: &'static str) -> AppError { error(code, message) }
fn malformed() -> AppError { notebook_error("invalid_ipynb", "The file is not a valid Jupyter Notebook.") }
fn too_large() -> AppError { notebook_error("ipynb_limit", "Jupyter files are limited to 8 MiB, 200 cells, and 20 KB per source cell.") }
fn read_failed() -> AppError { notebook_error("ipynb_read", "The Jupyter file could not be read.") }
fn write_failed() -> AppError { notebook_error("ipynb_write", "The Jupyter file could not be written. Check the destination and available disk space.") }
fn is_ipynb(path: &Path) -> bool { path.extension().and_then(|part| part.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("ipynb")) }

#[derive(Debug, Serialize)]
pub(super) struct ImportReport {
    notebook_id: String,
    imported_cells: usize,
    omissions: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct ExportReport {
    exported_cells: usize,
    omissions: Vec<String>,
}

struct ImportedCell {
    kind: &'static str,
    language: Option<&'static str>,
    source: String,
    tags: Vec<String>,
}

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS notebook_ipynb_tags (
        block_id TEXT PRIMARY KEY REFERENCES notebook_blocks(id) ON DELETE CASCADE,
        tags_json TEXT NOT NULL CHECK(length(CAST(tags_json AS BLOB)) <= 4096)
    );").map_err(|_| storage_error())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn valid_title(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && value.len() <= 120 && !value.chars().any(char::is_control)
}

fn valid_tags(tags: &[String]) -> bool {
    let mut seen = HashSet::new();
    tags.len() <= MAX_TAGS && tags.iter().all(|tag| !tag.is_empty() && tag.len() <= 64 &&
        !tag.contains(',') && !tag.chars().any(char::is_control) && seen.insert(tag))
}

fn source_language(metadata: &Map<String, Value>) -> Result<&str> {
    let language = |field: &str, key: &str| -> Result<Option<&str>> {
        let Some(value) = metadata.get(field) else { return Ok(None); };
        let record = value.as_object().ok_or_else(malformed)?;
        record.get(key).map(|value| value.as_str().filter(|s| !s.trim().is_empty()).ok_or_else(malformed)).transpose()
    };
    let kernel = language("kernelspec", "language")?;
    let info = language("language_info", "name")?;
    // A contradictory explicit declaration must not accidentally become a runnable Python cell.
    if let Some(language) = kernel.filter(|language| !language.eq_ignore_ascii_case("python")).or(info).or(kernel) {
        return Ok(language);
    }
    let name = language("kernelspec", "name")?;
    Ok(match name {
        None => "python",
        Some(name) if name.to_ascii_lowercase().strip_prefix("python")
            .is_some_and(|suffix| suffix.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_'))) => "python",
        Some(name) => name,
    })
}

fn parse(input: &[u8], fallback_title: &str) -> Result<(String, Vec<ImportedCell>, Vec<String>)> {
    if input.len() > MAX_FILE_BYTES { return Err(too_large()); }
    let input = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
    #[derive(Deserialize)]
    struct Version { nbformat: u32, nbformat_minor: u32 }
    let version: Version = serde_json::from_slice(input).map_err(|_| malformed())?;
    if version.nbformat != 4 || version.nbformat_minor > 5 {
        return Err(notebook_error("unsupported_ipynb", "Choose a Jupyter Notebook in nbformat 4.0 through 4.5."));
    }
    let document: InputNotebook = serde_json::from_slice(input).map_err(|_| malformed())?;
    debug_assert_eq!(document.nbformat, 4);
    if document.cells.len() > notebook::MAX_BLOCKS as usize { return Err(too_large()); }
    let is_python = source_language(&document.metadata)?.eq_ignore_ascii_case("python");
    let title = document.metadata.get("title").and_then(Value::as_str).filter(|title| valid_title(title));
    let mut omissions = Vec::new();
    if !document.other.is_empty() || document.metadata.keys().any(|key|
        !matches!(key.as_str(), "title" | "language_info" | "kernelspec") ||
        (key == "title" && title.is_none())) {
        omissions.push("Unsupported notebook metadata was not imported.".into());
    }
    if document.metadata.get("kernelspec").and_then(Value::as_object)
        .is_some_and(|kernel| kernel.keys().any(|key| key != "language")) ||
        document.metadata.get("language_info").and_then(Value::as_object)
        .is_some_and(|language| language.keys().any(|key| key != "name")) {
        omissions.push("The original kernel configuration was not imported.".into());
    }
    let title = title.unwrap_or(fallback_title).trim().to_owned();
    let mut ids = HashSet::new();
    let mut retained = Vec::new();
    for (index, cell) in document.cells.into_iter().enumerate() {
        if document.nbformat_minor >= 5 && cell.id.is_none() { return Err(malformed()); }
        if let Some(id) = cell.id {
            if !valid_id(&id) || !ids.insert(id) { return Err(malformed()); }
        }
        let position = index + 1;
        let source = cell.source.into_string();
        if source.len() > notebook::MAX_CONTENT_BYTES { return Err(too_large()); }
        if cell.cell_type == "code" && (cell.outputs.is_none() || cell.execution_count.is_none()) {
            return Err(malformed());
        }
        if cell.outputs.as_ref().is_some_and(|outputs| !outputs.is_empty()) || cell.execution_count.flatten().is_some() {
            omissions.push(format!("Cell {position}: saved outputs or execution count were omitted."));
        }
        if !cell.attachments.is_empty() {
            omissions.push(format!("Cell {position}: embedded attachments were omitted."));
        }
        let sql = cell.cell_type == "raw" && cell.metadata.get("dataforge")
            .and_then(|marker| serde_json::from_value::<SqlMarker>(marker.clone()).ok())
            .is_some_and(|marker| marker == sql_marker());
        let cell_language = cell.metadata.get("language").and_then(Value::as_str)
            .or_else(|| cell.metadata.get("vscode").and_then(|value| value.get("languageId")).and_then(Value::as_str));
        let (kind, language) = match cell.cell_type.as_str() {
            "markdown" => ("markdown", None),
            "code" if is_python && cell_language.is_none_or(|language| language.eq_ignore_ascii_case("python")) => ("code", Some("python")),
            "raw" if sql => ("code", Some("sql")),
            "code" => { omissions.push(format!("Cell {position}: non-Python code was skipped.")); continue; }
            "raw" => { omissions.push(format!("Cell {position}: unsupported raw content was skipped.")); continue; }
            _ => { omissions.push(format!("Cell {position}: an unsupported cell type was skipped.")); continue; }
        };
        let tags = cell.metadata.get("tags")
            .and_then(|tags| serde_json::from_value::<Vec<String>>(tags.clone()).ok()).filter(|tags| valid_tags(tags));
        if !cell.other.is_empty() || cell.metadata.keys().any(|key| match key.as_str() {
            "tags" => tags.is_none(),
            "dataforge" => !sql,
            _ => true,
        }) {
            omissions.push(format!("Cell {position}: unsupported metadata was not imported."));
        }
        retained.push(ImportedCell { kind, language, source, tags: tags.unwrap_or_default() });
    }
    Ok((title, retained, omissions))
}

fn fallback_title(path: &Path) -> String {
    let name = path.file_stem().and_then(|part| part.to_str()).unwrap_or("").trim();
    if valid_title(name) { name.to_owned() } else { "Imported notebook".into() }
}

pub(super) fn import(project: &Path, path: &Path) -> Result<ImportReport> {
    if !is_ipynb(path) { return Err(notebook_error("invalid_ipynb", "Choose an .ipynb file.")); }
    let metadata = fs::metadata(path).map_err(|_| read_failed())?;
    if !metadata.is_file() { return Err(read_failed()); }
    if metadata.len() > MAX_FILE_BYTES as u64 { return Err(too_large()); }
    let mut bytes = Vec::new();
    File::open(path).map_err(|_| read_failed())?.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes).map_err(|_| read_failed())?;
    let (title, cells, omissions) = parse(&bytes, &fallback_title(path))?;
    let mut conn = db(project)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let notebook_id = notebook::create_in_connection(&tx, &title)?;
    let timestamp = now();
    for (position, cell) in cells.iter().enumerate() {
        let id = Uuid::new_v4().to_string();
        tx.execute("INSERT INTO notebook_blocks(id,notebook_id,position,kind,content,language,created_at,updated_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?7)", params![id, notebook_id, position, cell.kind, cell.source, cell.language, timestamp])
            .map_err(|_| storage_error())?;
        if !cell.tags.is_empty() {
            let tags = serde_json::to_string(&cell.tags).map_err(|_| storage_error())?;
            tx.execute("INSERT INTO notebook_ipynb_tags(block_id,tags_json) VALUES(?1,?2)", params![id, tags])
                .map_err(|_| storage_error())?;
        }
    }
    tx.commit().map_err(|_| storage_error())?;
    Ok(ImportReport { notebook_id, imported_cells: cells.len(), omissions })
}

pub(super) struct Export {
    pub(super) file_name: String,
    bytes: Vec<u8>,
    report: ExportReport,
}

pub(super) fn prepare_export(project: &Path, notebook_id: &str) -> Result<Export> {
    let mut conn = db(project)?;
    let tx = conn.transaction().map_err(|_| storage_error())?;
    let notebook = notebook::get_in_connection(&tx, notebook_id)?;
    let mut omissions = Vec::new();
    let mut cells = Vec::new();
    for (index, block) in notebook.blocks.iter().enumerate() {
        let position = index + 1;
        let kind = match (block.kind.as_str(), block.language.as_deref()) {
            ("markdown", _) => "markdown",
            ("code", Some("python")) => "code",
            ("code", Some("sql")) => "raw",
            ("result", _) => { omissions.push(format!("Cell {position}: DataForge Result was omitted.")); continue; }
            ("chart", _) => { omissions.push(format!("Cell {position}: DataForge Chart was omitted.")); continue; }
            _ => { omissions.push(format!("Cell {position}: an unsupported cell was omitted.")); continue; }
        };
        let mut metadata = Map::new();
        let tags: Option<String> = tx.query_row("SELECT tags_json FROM notebook_ipynb_tags WHERE block_id=?1", [&block.id], |row| row.get(0))
            .optional().map_err(|_| storage_error())?;
        if let Some(tags) = tags {
            let tags = serde_json::from_str::<Vec<String>>(&tags).map_err(|_| storage_error())?;
            if !valid_tags(&tags) { return Err(storage_error()); }
            metadata.insert("tags".into(), json!(tags));
        }
        if kind == "raw" { metadata.insert("dataforge".into(), json!(sql_marker())); }
        let mut cell = json!({"id":Uuid::new_v4().to_string(), "cell_type":kind, "metadata":metadata, "source":block.content});
        if kind == "code" {
            cell["outputs"] = json!([]);
            cell["execution_count"] = Value::Null;
        }
        cells.push(cell);
    }
    let has_outputs: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM code_execution_outputs o JOIN notebook_blocks b ON b.id=o.block_id WHERE b.notebook_id=?1)",
        [notebook_id], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if has_outputs { omissions.push("Saved execution outputs were omitted from the source-only export.".into()); }
    let exported_cells = cells.len();
    let bytes = serde_json::to_vec_pretty(&json!({
        "nbformat":4, "nbformat_minor":5, "cells":cells,
        "metadata":{
            "title":notebook.title,
            "kernelspec":{"display_name":"Python 3","language":"python","name":"python3"},
            "language_info":{"name":"python"}
        }
    })).map_err(|_| write_failed())?;
    if bytes.len() > MAX_FILE_BYTES { return Err(too_large()); }
    let stem: String = notebook.title.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let stem = stem.trim_matches([' ', '.']);
    let base = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
    let names_device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") ||
        base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT"))
            .is_some_and(|suffix| matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    let file_name = if stem.is_empty() || names_device { "Notebook.ipynb".into() } else { format!("{stem}.ipynb") };
    Ok(Export { file_name, bytes, report: ExportReport { exported_cells, omissions } })
}

struct PendingExport(PathBuf);
impl Drop for PendingExport {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

pub(super) fn write_export(path: &Path, export: Export) -> Result<ExportReport> {
    if !is_ipynb(path) { return Err(notebook_error("invalid_ipynb", "Use the .ipynb extension for Jupyter export.")); }
    let folder = path.parent().ok_or_else(write_failed)?;
    let temporary = folder.join(format!(".dataforge-{}.tmp", Uuid::new_v4()));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary).map_err(|_| write_failed())?;
    let pending = PendingExport(temporary);
    file.write_all(&export.bytes).and_then(|()| file.sync_all()).map_err(|_| write_failed())?;
    drop(file);
    fs::rename(&pending.0, path).map_err(|_| write_failed())?;
    Ok(export.report)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("dataforge-ipynb-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Jupyter", root.to_str().unwrap()).unwrap();
        (root, PathBuf::from(state.project.path))
    }

    #[test]
    fn round_trips_unicode_multiline_sql_and_tags_without_restoring_outputs() {
        let (root, project) = fixture();
        let old = notebook::create_notebook_inner(&project, "Existing notebook").unwrap();
        let input = root.join("incoming.ipynb");
        let markdown = "# résumé 📒\r\n\n";
        let python = "msg = 'अध्ययन 🐍'\nprint(msg)\n";
        let query = "-- 東京\nSELECT 1;\n";
        fs::write(&input, serde_json::to_vec(&json!({
            "nbformat":4,"nbformat_minor":5,"metadata":{"title":"Source fidelity"},
            "cells":[
              {"cell_type":"markdown","id":"md","metadata":{"tags":["context","文"]},"source":["# résumé 📒\r\n","\n"]},
              {"cell_type":"code","id":"py","metadata":{},"source":python,
               "execution_count":8,"outputs":[{"output_type":"display_data","data":{"text/html":"<script>untrusted</script>"}}]},
              {"cell_type":"raw","id":"query","metadata":{"dataforge":sql_marker()},"source":query},
              {"cell_type":"raw","id":"raw","metadata":{},"source":"foreign raw content"}
            ]
        })).unwrap()).unwrap();
        let report = import(&project, &input).unwrap();
        assert_eq!(report.imported_cells, 3);
        assert_eq!(report.omissions.len(), 2);
        let stored = notebook::get_notebook_inner(&project, &report.notebook_id).unwrap();
        assert_eq!(stored.title, "Source fidelity");
        assert_eq!(stored.blocks.iter().map(|b| b.content.as_str()).collect::<Vec<_>>(), [markdown, python, query]);
        assert_eq!(stored.blocks.iter().map(|b| b.language.as_deref()).collect::<Vec<_>>(), [None, Some("python"), Some("sql")]);
        assert_ne!(stored.blocks[0].id, "md");
        assert_eq!(old.title, "Existing notebook");
        let conn = db(&project).unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM executions",[], |row| row.get::<_, u32>(0)).unwrap(), 0);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM code_execution_outputs",[], |row| row.get::<_, u32>(0)).unwrap(), 0);
        for (position, kind) in [(10, "result"), (11, "chart")] {
            conn.execute("INSERT INTO notebook_blocks (id,notebook_id,position,kind,content,created_at,updated_at)
                VALUES (?1,?2,?3,?4,'',?5,?5)", params![Uuid::new_v4().to_string(), report.notebook_id, position, kind, now()]).unwrap();
        }
        drop(conn);
        let output = root.join("out.ipynb");
        fs::write(&output, b"old contents").unwrap();
        let written = write_export(&output, prepare_export(&project, &report.notebook_id).unwrap()).unwrap();
        assert_eq!(written.exported_cells, 3);
        assert!(written.omissions.iter().any(|item| item.contains("Chart")));
        assert!(written.omissions.iter().any(|item| item.contains("Result")));
        let content: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(content["nbformat_minor"], 5);
        assert_eq!(content["cells"][0]["metadata"]["tags"], json!(["context","文"]));
        assert_eq!(content["cells"][1]["outputs"], json!([]));
        assert_eq!(content["cells"][1]["execution_count"], Value::Null);
        let restored = import(&project, &output).unwrap();
        assert_ne!(restored.notebook_id, report.notebook_id);
        let reopened = notebook::get_notebook_inner(&project, &restored.notebook_id).unwrap();
        assert_eq!(reopened.blocks.iter().map(|b| b.content.as_str()).collect::<Vec<_>>(), [markdown, python, query]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validates_schema_and_bounds_before_creating_a_notebook() {
        let (root, project) = fixture();
        let file = root.join("invalid.ipynb");
        for (doc, code) in [
            (json!({"nbformat":3,"nbformat_minor":0,"metadata":{},"cells":[]}), "unsupported_ipynb"),
            (json!({"nbformat":4,"nbformat_minor":4,"metadata":{},"cells":[{"cell_type":"markdown","metadata":{},"source":42}]}), "invalid_ipynb"),
            (json!({"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"markdown","metadata":{},"source":"no id"}]}), "invalid_ipynb"),
            (json!({"nbformat":4,"nbformat_minor":4,"metadata":{},"cells":[{"cell_type":"code","metadata":{},"source":"no output fields"}]}), "invalid_ipynb"),
            (json!({"nbformat":4,"nbformat_minor":4,"metadata":{},"cells":[{"cell_type":"markdown","metadata":{},"source":"a".repeat(20_001)}]}), "ipynb_limit"),
        ] {
            fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
            assert_eq!(import(&project, &file).unwrap_err().code, code);
        }
        fs::write(&file, vec![b' '; MAX_FILE_BYTES + 1]).unwrap();
        assert_eq!(import(&project, &file).unwrap_err().code, "ipynb_limit");
        assert!(notebook::list_notebooks_inner(&project).unwrap().is_empty());
        let foreign = json!({"nbformat":4,"nbformat_minor":4,"metadata":{"kernelspec":{"name":"julia-1.10"}},"cells":[
            {"cell_type":"code","metadata":{},"source":"println(1)","outputs":[],"execution_count":null},
            {"cell_type":"markdown","metadata":{},"source":"# still imported"}
        ]});
        fs::write(&file, serde_json::to_vec(&foreign).unwrap()).unwrap();
        let imported = import(&project, &file).unwrap();
        assert_eq!(imported.imported_cells, 1);
        assert!(imported.omissions.iter().any(|item| item.contains("non-Python")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migrates_existing_project_and_cleans_up_failed_export() {
        let (root, project) = fixture();
        let file = root.join("simple.ipynb");
        fs::write(&file, br#"{"nbformat":4,"nbformat_minor":2,"metadata":{},"cells":[{"cell_type":"markdown","source":"kept","metadata":{"tags":["keep"]}}]}"#).unwrap();
        let conn = db(&project).unwrap();
        conn.execute_batch("DROP TABLE notebook_ipynb_tags; PRAGMA user_version=35;").unwrap();
        drop(conn);
        let imported = import(&project, &file).unwrap();
        let occupied = root.join("occupied.ipynb");
        fs::create_dir(&occupied).unwrap();
        let export = prepare_export(&project, &imported.notebook_id).unwrap();
        assert_eq!(write_export(&occupied, export).unwrap_err().code, "ipynb_write");
        assert!(occupied.is_dir());
        assert!(fs::read_dir(&root).unwrap().all(|entry| !entry.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        fs::remove_dir_all(root).unwrap();
    }
}

