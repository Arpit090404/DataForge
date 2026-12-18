use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{records, validate, Selection, MAX_SELECTIONS};
use crate::{conversation, error, storage_error, Result};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    selection: Selection,
    source_revision: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct PersistentItem {
    selection: Selection,
    source_revision: String,
    current_status: String,
    label: String,
    detail: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ResolvedResource {
    #[serde(flatten)]
    item: PersistentItem,
    snapshot: Value,
}

#[derive(Debug, Serialize)]
pub(crate) struct PersistentState {
    revision: i64,
    selected: Vec<PersistentItem>,
    limit: usize,
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS conversation_persistent_context (
        conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
        schema_version INTEGER NOT NULL CHECK(schema_version = 1),
        revision INTEGER NOT NULL CHECK(revision > 0),
        entries TEXT NOT NULL CHECK(length(CAST(entries AS BLOB)) <= 4096)
    );").map_err(|_| storage_error())
}

fn source_revision(selection: &Selection, snapshot: &Value) -> Result<String> {
    let identity = json!({
        "selection": selection,
        "source_fingerprint": snapshot["source_fingerprint"],
        "content_hash": snapshot["content_hash"],
        "output_hash": snapshot["output_hash"],
        "execution_id": snapshot["execution_id"],
        "source_provenance": snapshot["source_provenance"],
    });
    let bytes = serde_json::to_vec(&identity).map_err(|_| storage_error())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn read(conn: &Connection, id: &str) -> Result<(i64, Vec<Entry>)> {
    let row: Option<(i64, i64, String)> = conn.query_row(
        "SELECT schema_version,revision,entries FROM conversation_persistent_context WHERE conversation_id=?1",
        [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((version, revision, payload)) = row else { return Ok((0, Vec::new())); };
    if version != 1 || revision < 1 { return Err(storage_error()); }
    let entries: Vec<Entry> = serde_json::from_str(&payload).map_err(|_| storage_error())?;
    validate(&entries.iter().map(|entry| entry.selection.clone()).collect::<Vec<_>>())?;
    if entries.iter().any(|entry| entry.source_revision.len() != 64 ||
        !entry.source_revision.bytes().all(|ch| ch.is_ascii_hexdigit())) { return Err(storage_error()); }
    Ok((revision, entries))
}

fn status(snapshot: &Value, saved_revision: &str, current_revision: &str) -> String {
    let status = snapshot["status"].as_str().unwrap_or("unverifiable");
    if status != "current" { status.to_owned() }
    else if saved_revision != current_revision { "changed".into() }
    else { "current".into() }
}

fn resolve_entry(conn: &Connection, project_id: &str, entry: Entry) -> Result<ResolvedResource> {
    let snapshot = records::resolve(conn, project_id, &entry.selection)?;
    let revision = source_revision(&entry.selection, &snapshot)?;
    let (label, detail) = super::catalog::label_for(conn, project_id, &entry.selection)?;
    Ok(ResolvedResource {
        item: PersistentItem { selection: entry.selection, source_revision: entry.source_revision.clone(),
            current_status: status(&snapshot, &entry.source_revision, &revision), label, detail },
        snapshot,
    })
}

pub(super) fn selected(conn: &Connection, id: &str) -> Result<Vec<(Selection, String)>> {
    Ok(read(conn, id)?.1.into_iter().map(|entry| (entry.selection, entry.source_revision)).collect())
}

#[allow(dead_code)] // Used by the dormant schema 32 grant lifecycle.
pub(crate) fn grant_scope(conn: &Connection, project_id: &str, id: &str) -> Result<(i64, Vec<(Selection, String)>)> {
    let (revision, entries) = read(conn, id)?;
    let mut resources = Vec::with_capacity(entries.len());
    for entry in entries {
        let resolved = resolve_entry(conn, project_id, entry)?;
        if resolved.item.current_status != "current" {
            return Err(error("conversation_grant_source_changed", "Selected context changed. Review its sources before granting access."));
        }
        resources.push((resolved.item.selection, resolved.item.source_revision));
    }
    Ok((revision, resources))
}

pub(super) fn current_status(snapshot: &Value, selection: &Selection, saved_revision: &str) -> Result<String> {
    Ok(status(snapshot, saved_revision, &source_revision(selection, snapshot)?))
}

fn state(conn: &Connection, project_id: &str, id: &str) -> Result<PersistentState> {
    let (revision, entries) = read(conn, id)?;
    let mut selected = Vec::with_capacity(entries.len());
    for entry in entries { selected.push(resolve_entry(conn, project_id, entry)?.item); }
    Ok(PersistentState { revision, selected, limit: MAX_SELECTIONS })
}

pub(crate) fn list(project: &Path, project_id: &str, id: &str) -> Result<PersistentState> {
    let conn = conversation::connected(project, project_id)?;
    conversation::summary(&conn, project_id, id)?;
    state(&conn, project_id, id)
}

fn check_revision(actual: i64, expected: i64) -> Result<()> {
    if expected < 0 || actual != expected {
        return Err(error("persistent_context_changed", "Conversation context changed. Refresh it before editing."));
    }
    Ok(())
}

fn write(conn: &Connection, id: &str, revision: i64, entries: &[Entry]) -> Result<()> {
    let payload = serde_json::to_string(entries).map_err(|_| storage_error())?;
    conn.execute("INSERT INTO conversation_persistent_context VALUES (?1,1,?2,?3)
        ON CONFLICT(conversation_id) DO UPDATE SET revision=excluded.revision,entries=excluded.entries",
        params![id, revision + 1, payload]).map_err(|_| storage_error())?;
    Ok(())
}

pub(crate) fn add(project: &Path, project_id: &str, id: &str, selection: Selection,
    expected_revision: i64) -> Result<PersistentState> {
    validate(&[selection.clone()])?;
    let mut conn = conversation::connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    conversation::summary(&tx, project_id, id)?;
    let (revision, mut entries) = read(&tx, id)?;
    check_revision(revision, expected_revision)?;
    let snapshot = records::resolve(&tx, project_id, &selection)?;
    if !matches!(snapshot["status"].as_str(), Some("current" | "unverifiable")) {
        return Err(error("persistent_context_unavailable", "Choose a current project record before adding it to conversation context."));
    }
    let source_revision = source_revision(&selection, &snapshot)?;
    if let Some(existing) = entries.iter_mut().find(|item| item.selection == selection) {
        if existing.source_revision != source_revision { existing.source_revision = source_revision; write(&tx, id, revision, &entries)?; }
    } else {
        if entries.len() >= MAX_SELECTIONS {
            return Err(error("persistent_context_limit", "Choose up to eight persistent conversation records."));
        }
        entries.push(Entry { selection, source_revision });
        write(&tx, id, revision, &entries)?;
    }
    let saved = state(&tx, project_id, id)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(saved)
}

pub(crate) fn remove(project: &Path, project_id: &str, id: &str, selection: Selection,
    expected_revision: i64) -> Result<PersistentState> {
    validate(&[selection.clone()])?;
    let mut conn = conversation::connected(project, project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    conversation::summary(&tx, project_id, id)?;
    let (revision, mut entries) = read(&tx, id)?;
    check_revision(revision, expected_revision)?;
    let before = entries.len();
    entries.retain(|item| item.selection != selection);
    if entries.len() != before { write(&tx, id, revision, &entries)?; }
    let saved = state(&tx, project_id, id)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(saved)
}

pub(crate) fn resolve(project: &Path, project_id: &str, id: &str, selection: Selection) -> Result<ResolvedResource> {
    validate(&[selection.clone()])?;
    let conn = conversation::connected(project, project_id)?;
    conversation::summary(&conn, project_id, id)?;
    let (_, entries) = read(&conn, id)?;
    let entry = entries.into_iter().find(|item| item.selection == selection)
        .ok_or_else(|| error("persistent_context_missing", "This resource is not in the selected conversation context."))?;
    resolve_entry(&conn, project_id, entry)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    use super::*;

    struct Fixture { root: PathBuf, path: PathBuf, project_id: String, conversation_id: String }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("persistent-chat-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let project = crate::create_project_inner("Context", root.to_str().unwrap()).unwrap().project;
            let path = PathBuf::from(project.path);
            let conversation_id = conversation::create(&path, &project.id).unwrap().summary.id;
            Self { root, path, project_id: project.id, conversation_id }
        }

        fn dataset(&self) -> (Selection, PathBuf) {
            let csv = self.root.join("sales.csv");
            fs::write(&csv, "category,amount\nA,18\n").unwrap();
            let dataset = crate::register_csv_inner(&self.path, csv.to_str().unwrap()).unwrap();
            (Selection::Dataset { id: dataset.id }, csv)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.root); }
    }

    #[test]
    fn persistent_large_csv_recovers_without_repinning_and_fails_closed_on_file_changes() {
        use std::io::{Seek, SeekFrom, Write};

        let fixture = Fixture::new();
        let csv = fixture.root.join("large.csv");
        let mut file = fs::File::create(&csv).unwrap();
        file.write_all(b"category,amount\n").unwrap();
        let batch = b"A,18\n".repeat(20_000);
        for _ in 0..90 { file.write_all(&batch).unwrap(); }
        drop(file);
        let dataset = crate::register_csv_inner(&fixture.path, csv.to_str().unwrap()).unwrap();
        assert!(dataset.size_bytes > 8 * 1024 * 1024);
        let selection = Selection::Dataset { id: dataset.id.clone() };
        let saved = {
            let conn = crate::db(&fixture.path).unwrap();
            // Reproduce a selection persisted when the old resolver skipped the full hash.
            let snapshot = json!({"status":"unverifiable","source_fingerprint":dataset.fingerprint,
                "limitations":["source_fingerprint_not_reverified_size_limit"]});
            let revision = source_revision(&selection, &snapshot).unwrap();
            write(&conn, &fixture.conversation_id, 0,
                &[Entry { selection: selection.clone(), source_revision: revision.clone() }]).unwrap();
            revision
        };
        assert_eq!(crate::inspect_csv_inner(&fixture.path, &dataset.id, 1).unwrap().rows.len(), 1);
        let recovered = list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap();
        assert_eq!(recovered.revision, 1);
        assert_eq!(recovered.selected[0].source_revision, saved);
        assert_eq!(recovered.selected[0].selection, selection);
        assert_eq!(recovered.selected[0].current_status, "current");
        let resolved = resolve(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection.clone()).unwrap();
        assert_eq!(resolved.snapshot["source_fingerprint"], dataset.fingerprint);

        let conn = crate::db(&fixture.path).unwrap();
        conn.execute("UPDATE datasets SET fingerprint='' WHERE id=?1", [&dataset.id]).unwrap();
        let bad = resolve(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection.clone()).unwrap();
        assert_ne!(bad.item.current_status, "current", "a missing registration digest cannot establish provenance");
        conn.execute("UPDATE datasets SET fingerprint=?1 WHERE id=?2", params![dataset.fingerprint,dataset.id]).unwrap();
        drop(conn);

        let original = fs::metadata(&csv).unwrap();
        let mut file = fs::OpenOptions::new().write(true).open(&csv).unwrap();
        file.seek(SeekFrom::Start(original.len() - 5)).unwrap();
        file.write_all(b"B,22\n").unwrap();
        file.sync_all().unwrap();
        file.set_modified(original.modified().unwrap()).unwrap();
        drop(file);
        let changed = fs::metadata(&csv).unwrap();
        assert_eq!(changed.len(), original.len());
        assert_eq!(changed.modified().unwrap(), original.modified().unwrap());
        assert_eq!(resolve(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection.clone()).unwrap().item.current_status, "stale");
        fs::remove_file(&csv).unwrap();
        assert_eq!(resolve(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection).unwrap().item.current_status, "missing");
    }

    #[test]
    fn persistent_selection_survives_local_turn_reopen_and_source_changes_without_disclosure() {
        let fixture = Fixture::new();
        let (selection, csv) = fixture.dataset();
        let saved = add(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection.clone(), 0).unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.selected[0].current_status, "current");
        assert!(super::super::get(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().is_empty());
        let conn = crate::db(&fixture.path).unwrap();
        let outbound = super::super::assemble(&conn, &fixture.project_id, &fixture.conversation_id, 24 * 1024).unwrap();
        assert_eq!(outbound.pins.len(), 1);
        assert!(outbound.markdown.contains(&outbound.pins[0].evidence_id));

        super::super::set(&fixture.path, &fixture.project_id, &fixture.conversation_id, vec![selection.clone()]).unwrap();
        let deduplicated = super::super::assemble(&conn, &fixture.project_id, &fixture.conversation_id, 24 * 1024).unwrap();
        assert_eq!(deduplicated.pins.len(), 1);
        conversation::save_message(&fixture.path, &fixture.project_id, &fixture.conversation_id,
            &Uuid::new_v4().to_string(), "Keep this as a local note").unwrap();
        assert!(super::super::get(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().is_empty());
        let before = list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap();
        assert_eq!(before.revision, 1);
        assert_eq!(before.selected[0].current_status, "current");
        let conn = crate::db(&fixture.path).unwrap();
        let turn_id: String = conn.query_row("SELECT id FROM conversation_turns WHERE conversation_id=?1",
            [&fixture.conversation_id], |row| row.get(0)).unwrap();
        let historical = super::super::get_evidence_views(&fixture.path, &fixture.project_id,
            &fixture.conversation_id, &turn_id).unwrap();
        assert_eq!(historical.len(), 1);
        let pinned = historical[0].pin.snapshot.clone();

        fs::write(&csv, "category,amount\nA,19\n").unwrap();
        assert_eq!(list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().selected[0].current_status, "stale");
        let changed = super::super::assemble(&conn, &fixture.project_id, &fixture.conversation_id, 24 * 1024).unwrap();
        assert_eq!(changed.pins[0].snapshot["status"], "stale");
        let old = super::super::get_evidence_views(&fixture.path, &fixture.project_id,
            &fixture.conversation_id, &turn_id).unwrap();
        assert_eq!(old[0].pin.snapshot, pinned);
        assert_eq!(old[0].current_status, "stale");
        fs::remove_file(&csv).unwrap();
        assert_eq!(resolve(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection).unwrap().item.current_status, "missing");
        crate::open_project_inner(fixture.path.to_str().unwrap()).unwrap();
        assert_eq!(list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().selected.len(), 1);
    }

    #[test]
    fn conversation_and_project_isolation_revision_checks_and_changed_cells() {
        let fixture = Fixture::new();
        let foreign_project = Fixture::new();
        let foreign_selection = foreign_project.dataset().0;
        let other_conversation = conversation::create(&fixture.path, &fixture.project_id).unwrap().summary.id;
        assert_eq!(add(&fixture.path, &fixture.project_id, &fixture.conversation_id,
            foreign_selection, 0).unwrap_err().code, "persistent_context_unavailable");
        let conn = crate::db(&fixture.path).unwrap();
        let notebook = crate::notebook::create_in_connection(&conn, "Source").unwrap();
        let block = crate::notebook::add_block_inner(&fixture.path, &notebook, "markdown", "Original",
            None, None, None, None).unwrap();
        let cell = Selection::NotebookCell { id: serde_json::to_value(block).unwrap()["id"].as_str().unwrap().into() };
        let state = add(&fixture.path, &fixture.project_id, &fixture.conversation_id, cell.clone(), 0).unwrap();
        assert_eq!(state.selected[0].current_status, "current");
        assert!(list(&fixture.path, &fixture.project_id, &other_conversation).unwrap().selected.is_empty());
        assert_eq!(resolve(&fixture.path, &fixture.project_id, &other_conversation, cell.clone()).unwrap_err().code, "persistent_context_missing");
        assert_eq!(remove(&fixture.path, &fixture.project_id, &fixture.conversation_id, cell.clone(), 0).unwrap_err().code, "persistent_context_changed");
        conn.execute("UPDATE notebook_blocks SET content='Changed' WHERE id=?1", [cell.id()]).unwrap();
        assert_eq!(list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().selected[0].current_status, "changed");
        let disclosure = super::super::assemble(&conn, &fixture.project_id, &fixture.conversation_id, 24 * 1024).unwrap();
        assert_eq!(disclosure.pins[0].snapshot["status"], "changed");
        assert!(disclosure.pins[0].snapshot["limitations"].as_array().unwrap()
            .contains(&json!("persistent_source_revision_changed")));
        let refreshed = add(&fixture.path, &fixture.project_id, &fixture.conversation_id, cell.clone(), 1).unwrap();
        assert_eq!(refreshed.revision, 2);
        assert_eq!(refreshed.selected[0].current_status, "current");
        assert_eq!(list(&fixture.path, "foreign-project", &fixture.conversation_id).unwrap_err().code, "project_changed");
        let removed = remove(&fixture.path, &fixture.project_id, &fixture.conversation_id, cell, 2).unwrap();
        assert!(removed.selected.is_empty());
    }

    #[test]
    fn schema_30_migration_preserves_one_turn_selection_without_creating_persistent_context() {
        let fixture = Fixture::new();
        let (selection, _) = fixture.dataset();
        super::super::set(&fixture.path, &fixture.project_id, &fixture.conversation_id, vec![selection.clone()]).unwrap();
        let conn = crate::db(&fixture.path).unwrap();
        conn.execute_batch("DROP TABLE conversation_persistent_context; PRAGMA user_version=30;").unwrap();
        drop(conn);
        crate::open_project_inner(fixture.path.to_str().unwrap()).unwrap();
        assert!(list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().selected.is_empty());
        assert_eq!(super::super::get(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap(), vec![selection]);
    }

    #[test]
    fn local_note_does_not_pin_persistent_sources_without_temporary_attachment() {
        let fixture = Fixture::new();
        let (selection, _) = fixture.dataset();
        add(&fixture.path, &fixture.project_id, &fixture.conversation_id, selection, 0).unwrap();
        conversation::save_message(&fixture.path, &fixture.project_id, &fixture.conversation_id,
            &Uuid::new_v4().to_string(), "Local note without a message attachment").unwrap();
        let conn = crate::db(&fixture.path).unwrap();
        let turn_id: String = conn.query_row("SELECT id FROM conversation_turns WHERE conversation_id=?1",
            [&fixture.conversation_id], |row| row.get(0)).unwrap();
        assert!(super::super::get_pins(&fixture.path, &fixture.project_id, &fixture.conversation_id, &turn_id).unwrap().is_empty());
        assert_eq!(list(&fixture.path, &fixture.project_id, &fixture.conversation_id).unwrap().selected.len(), 1);
    }
}
