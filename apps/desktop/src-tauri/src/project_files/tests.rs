use super::*;
use std::{
    fs,
    os::windows::fs::{symlink_dir, OpenOptionsExt},
    process::Command,
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("dataforge-files-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn workspace(&self, id: &str) -> Workspace {
        PinnedRoot::acquire(fs::canonicalize(&self.0).unwrap())
            .unwrap()
            .workspace(id)
            .unwrap()
    }

    fn project(&self, id: &str) -> ProjectSession {
        ProjectSession::new(self.0.clone(), id.into())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fake(segments: &[&str]) -> EntryRef {
    EntryRef {
        relative_path: segments.iter().map(ToString::to_string).collect(),
        stamp: String::new(),
    }
}

#[test]
fn mutations_confine_create_rename_move_and_confirmed_delete() {
    use super::mutations::Mutation::*;
    let fixture = Fixture::new();
    let state = crate::create_project_inner("target", fixture.0.to_str().unwrap()).unwrap();
    let root = std::path::Path::new(&state.project.path);
    let project = crate::attach_project_session(&state);
    let workspace = project.files().unwrap().as_ref().unwrap();
    let info = workspace.info().unwrap();
    let mutate = |operation| workspace.mutate(&project, &info.scope, operation);
    let new_file = |parent: &EntryRef, name: &str| CreateFile {
        parent: parent.clone(),
        name: name.into(),
    };
    let new_dir = |parent: &EntryRef, name: &str| CreateDirectory {
        parent: parent.clone(),
        name: name.into(),
    };
    let relocate = |source: &EntryRef, parent: &EntryRef, name: &str| Move {
        source: source.clone(),
        parent: parent.clone(),
        name: name.into(),
    };
    let folder = mutate(new_dir(&info.root, "work")).unwrap().entry.unwrap();
    let subdir = mutate(new_dir(&folder, "child")).unwrap().entry.unwrap();
    let destination = mutate(new_dir(&info.root, "destination"))
        .unwrap()
        .entry
        .unwrap();
    let original = mutate(new_file(&subdir, "Résumé.csv"))
        .unwrap()
        .entry
        .unwrap();
    assert!(fs::read(root.join("work/child/Résumé.csv"))
        .unwrap()
        .is_empty());
    assert_eq!(
        mutate(new_file(&subdir, "Résumé.csv")).unwrap_err().code,
        "already_exists"
    );
    assert_eq!(
        mutate(new_file(&folder, "../escape.csv")).unwrap_err().code,
        "invalid_path"
    );
    assert_eq!(
        mutate(new_file(&info.root, "notebook_files"))
            .unwrap_err()
            .code,
        "protected_entry"
    );
    assert_eq!(
        mutate(new_file(&info.root, "project.sqlite"))
            .unwrap_err()
            .code,
        "protected_entry"
    );
    assert_eq!(
        mutate(relocate(&folder, &subdir, "bad")).unwrap_err().code,
        "invalid_destination"
    );
    assert_eq!(
        workspace
            .prepare_delete(&info.scope, folder.clone())
            .unwrap_err()
            .code,
        "directory_not_empty"
    );
    let renamed = mutate(relocate(&original, &subdir, "data.csv"))
        .unwrap()
        .entry
        .unwrap();
    assert!(root.join("work/child/data.csv").exists());
    assert!(!root.join("work/child/Résumé.csv").exists());
    mutate(new_file(&destination, "occupied.csv")).unwrap();
    assert_eq!(
        mutate(relocate(&renamed, &destination, "occupied.csv"))
            .unwrap_err()
            .code,
        "already_exists"
    );
    let moved = mutate(relocate(&renamed, &destination, "moving.csv"))
        .unwrap()
        .entry
        .unwrap();
    assert_eq!(moved.relative_path, ["destination", "moving.csv"]);
    assert!(!root.join("work/child/data.csv").exists());
    assert!(root.join("destination/moving.csv").exists());
    let reviewed = workspace.prepare_delete(&info.scope, moved).unwrap();
    mutate(Delete {
        review: reviewed.review.clone(),
    })
    .unwrap();
    assert!(!root.join("destination/moving.csv").exists());
    assert_eq!(
        mutate(Delete {
            review: reviewed.review
        })
        .unwrap_err()
        .code,
        "stale_review"
    );
    // Folder moves include nested user directories.
    let moved_folder = mutate(relocate(&folder, &destination, "relocated"))
        .unwrap()
        .entry
        .unwrap();
    assert!(root.join("destination/relocated/child").is_dir());
    let listing = workspace
        .list(&project, &info.scope, moved_folder, None)
        .unwrap();
    let child = entry(&listing, "child").entry.clone().unwrap();
    let review = workspace.prepare_delete(&info.scope, child).unwrap();
    mutate(Delete {
        review: review.review,
    })
    .unwrap();
    assert!(!root.join("destination/relocated/child").exists());
}

#[test]
fn mutations_reject_replaced_registry_even_with_same_project_id() {
    use super::mutations::Mutation;
    let fixture = Fixture::new();
    let state = crate::create_project_inner("target", fixture.0.to_str().unwrap()).unwrap();
    let root = std::path::Path::new(&state.project.path);
    let project = crate::attach_project_session(&state);
    let workspace = project.files().unwrap().as_ref().unwrap();
    let info = workspace.info().unwrap();
    let registry = root.join("project.sqlite");
    let original = root.join("registry-original.sqlite");
    fs::rename(&registry, &original).unwrap();
    fs::copy(&original, &registry).unwrap();
    assert_eq!(
        workspace
            .mutate(
                &project,
                &info.scope,
                Mutation::CreateFile {
                    parent: info.root,
                    name: "blocked.txt".into(),
                }
            )
            .unwrap_err()
            .code,
        "root_changed"
    );
    assert!(!root.join("blocked.txt").exists());
}

#[test]
fn mutations_preserve_sources_nested_projects_and_session_boundaries() {
    use super::mutations::Mutation::*;
    let fixture = Fixture::new();
    let state = crate::create_project_inner("target", fixture.0.to_str().unwrap()).unwrap();
    let root = std::path::Path::new(&state.project.path);
    let project = crate::attach_project_session(&state);
    let workspace = project.files().unwrap().as_ref().unwrap();
    let info = workspace.info().unwrap();
    let mutate = |operation| workspace.mutate(&project, &info.scope, operation);
    fs::create_dir_all(root.join("outer/inner")).unwrap();
    crate::create_project_inner("nested-project", root.join("outer/inner").to_str().unwrap())
        .unwrap();
    fs::create_dir(root.join("sources")).unwrap();
    let path = root.join("sources/source.csv");
    fs::write(&path, b"a\n123\n").unwrap();
    let registered = crate::register_csv_inner(root, path.to_str().unwrap()).unwrap();
    let outside = Fixture::new();
    let junction = root.join("junction");
    assert!(Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside.0)
        .output()
        .unwrap()
        .status
        .success());
    let root_page = workspace
        .list(&project, &info.scope, info.root.clone(), None)
        .unwrap();
    let get = |name| entry(&root_page, name).entry.clone().unwrap();
    let sources = get("sources");
    let children = workspace
        .list(&project, &info.scope, sources.clone(), None)
        .unwrap();
    let source = entry(&children, "source.csv").entry.clone().unwrap();
    let move_into_root = |source, name: &str| Move {
        source,
        parent: info.root.clone(),
        name: name.into(),
    };
    assert_eq!(
        workspace
            .prepare_delete(&info.scope, source.clone())
            .unwrap_err()
            .code,
        "source_registered"
    );
    assert_eq!(
        mutate(move_into_root(source, "source.csv"))
            .unwrap_err()
            .code,
        "source_registered"
    );
    assert_eq!(
        mutate(move_into_root(get("outer"), "relocated"))
            .unwrap_err()
            .code,
        "nested_project"
    );
    assert_eq!(
        mutate(CreateFile {
            parent: fake(&["junction"]),
            name: "outside.csv".into()
        })
        .unwrap_err()
        .code,
        "reparse_point"
    );
    assert!(!outside.0.join("outside.csv").exists());
    fs::remove_file(&path).unwrap();
    assert_eq!(
        mutate(move_into_root(sources.clone(), "relocated"))
            .unwrap_err()
            .code,
        "source_registered"
    );
    assert_eq!(
        mutate(CreateFile {
            parent: sources,
            name: "source.csv".into()
        })
        .unwrap_err()
        .code,
        "source_registered"
    );
    let persisted = crate::list_datasets_inner(&crate::db(root).unwrap())
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(persisted.id, registered.id);
    assert_eq!(persisted.fingerprint, registered.fingerprint);
    assert_eq!(persisted.status, "missing");
    let file = mutate(CreateFile {
        parent: info.root.clone(),
        name: "delete-reviewed.txt".into(),
    })
    .unwrap()
    .entry
    .unwrap();
    let review = workspace.prepare_delete(&info.scope, file).unwrap();
    project.close().unwrap();
    assert_eq!(
        mutate(Delete {
            review: review.review
        })
        .unwrap_err()
        .code,
        "project_closed"
    );
    assert!(root.join("delete-reviewed.txt").exists());
}

#[test]
fn mutations_reject_a_replaced_project_registry() {
    use super::mutations::Mutation;
    let fixture = Fixture::new();
    let state = crate::create_project_inner("target", fixture.0.to_str().unwrap()).unwrap();
    let foreign = crate::create_project_inner("foreign", fixture.0.to_str().unwrap()).unwrap();
    let root = std::path::Path::new(&state.project.path);
    let project = crate::attach_project_session(&state);
    let workspace = project.files().unwrap().as_ref().unwrap();
    let info = workspace.info().unwrap();
    fs::rename(root.join("project.sqlite"), root.join("backup.sqlite")).unwrap();
    fs::copy(
        std::path::Path::new(&foreign.project.path).join("project.sqlite"),
        root.join("project.sqlite"),
    )
    .unwrap();
    let result = workspace.mutate(
        &project,
        &info.scope,
        Mutation::CreateFile {
            parent: info.root,
            name: "untouched.txt".into(),
        },
    );
    assert_eq!(result.unwrap_err().code, "root_changed");
    assert!(!root.join("untouched.txt").exists());
}

fn entry<'a>(page: &'a DirectoryPage, name: &str) -> &'a Entry {
    page.entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap()
}

#[test]
fn unicode_folders_expand_lazily_and_metadata_rejects_replacements() {
    let fixture = Fixture::new();
    let folder = fixture.0.join("फ़ाइल 📁");
    fs::create_dir_all(folder.join("nested")).unwrap();
    fs::write(folder.join("résumé.csv"), b"header\nvalue\n").unwrap();
    fs::write(fixture.0.join("z.txt"), b"z").unwrap();
    fs::write(fixture.0.join("a.txt"), b"a").unwrap();
    let workspace = fixture.workspace("one");
    let info = workspace.info().unwrap();
    let project = fixture.project("one");
    let root = workspace
        .list(&project, &info.scope, info.root, None)
        .unwrap();
    assert_eq!(
        root.entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["फ़ाइल 📁", "a.txt", "z.txt"]
    );
    let folder_entry = entry(&root, "फ़ाइल 📁").entry.clone().unwrap();
    let inside = workspace
        .list(&project, &info.scope, folder_entry.clone(), None)
        .unwrap();
    assert!(matches!(inside.entries[0].kind, Kind::Directory));
    let nested = inside.entries[0].entry.clone().unwrap();
    assert!(workspace
        .list(&project, &info.scope, nested, None)
        .unwrap()
        .entries
        .is_empty());
    let csv = entry(&inside, "résumé.csv").entry.clone().unwrap();
    let row = workspace.metadata(&info.scope, csv.clone()).unwrap();
    assert_eq!(row.size_bytes.as_deref(), Some("13"));
    assert!(row.modified_windows_ticks.is_some());
    fs::rename(folder.join("résumé.csv"), folder.join("old.csv")).unwrap();
    fs::write(folder.join("résumé.csv"), b"replacement").unwrap();
    assert_eq!(
        workspace.metadata(&info.scope, csv).unwrap_err().code,
        "stale_entry"
    );
    assert_eq!(
        workspace
            .list(&project, &info.scope, folder_entry, None)
            .unwrap()
            .entries
            .len(),
        3
    );
}

#[test]
fn rejects_traversal_and_protects_app_storage_nested_projects_and_links() {
    let fixture = Fixture::new();
    let outside = Fixture::new();
    fs::write(outside.0.join("outside.txt"), b"private").unwrap();
    fs::write(fixture.0.join("project.sqlite"), b"app storage").unwrap();
    fs::write(fixture.0.join("analytics.duckdb.wal"), b"sidecar").unwrap();
    fs::write(
        fixture.0.join(format!(".dataforge-{}.tmp", Uuid::new_v4())),
        b"temp",
    )
    .unwrap();
    fs::create_dir(fixture.0.join("analytics.duckdb.tmp")).unwrap();
    fs::create_dir(fixture.0.join("notebook_files")).unwrap();
    fs::create_dir(fixture.0.join("sources")).unwrap();
    crate::create_project_inner("nested", fixture.0.to_str().unwrap()).unwrap();
    fs::write(fixture.0.join("nested/secret.txt"), b"private").unwrap();
    fs::hard_link(
        fixture.0.join("project.sqlite"),
        fixture.0.join("db-copy.txt"),
    )
    .unwrap();
    let junction = fixture.0.join("junction");
    let status = Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside.0)
        .output()
        .unwrap();
    assert!(status.status.success(), "junction fixture: {:?}", status);
    let symlink_created = match symlink_dir(&outside.0, fixture.0.join("symlink")) {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(1314) => {
            let users = std::env::var_os("SystemDrive")
                .map(PathBuf::from)
                .unwrap()
                .join(r"\Users");
            let existing = users.join("All Users");
            if fs::symlink_metadata(existing).is_ok_and(|meta| meta.file_type().is_symlink()) {
                let ancestors =
                    windows::pin_root(&fs::canonicalize(users).unwrap(), false).unwrap();
                let error =
                    windows::child(ancestors.last().unwrap(), "All Users", false).unwrap_err();
                assert_eq!(error.code, "reparse_point");
                eprintln!("Verified no-follow against an existing Windows symlink.");
            } else {
                eprintln!(
                    "No Windows symbolic-link creation privilege or existing symlink fixture."
                );
            }
            false
        }
        Err(error) => panic!("symlink fixture: {error}"),
    };

    let workspace = fixture.workspace("one");
    let info = workspace.info().unwrap();
    let project = fixture.project("one");
    let page = workspace
        .list(&project, &info.scope, info.root.clone(), None)
        .unwrap();
    assert!(page.entries.iter().all(|row| !protected(&row.name, true)));
    assert!(entry(&page, "notebook_files").entry.is_some());
    assert!(entry(&page, "sources").entry.is_some());
    let mut blocked = vec![
        ("nested", "nested_project"),
        ("junction", "reparse_point"),
        ("db-copy.txt", "hard_link"),
    ];
    if symlink_created {
        blocked.push(("symlink", "reparse_point"));
    }
    for (name, expected) in blocked {
        let row = entry(&page, name);
        assert!(row.entry.is_none());
        assert!(matches!(row.kind, Kind::Unavailable { reason } if reason == expected));
        assert_eq!(
            workspace
                .metadata(&info.scope, fake(&[name]))
                .unwrap_err()
                .code,
            expected
        );
    }
    for segments in [
        vec!["..", "outside.txt"],
        vec!["."],
        vec![""],
        vec![r"C:\Windows"],
        vec![r"\\server\share"],
        vec!["db-copy.txt:stream"],
        vec!["COM¹.txt"],
        vec!["LPT2 .txt"],
        vec!["user."],
        vec!["user "],
        vec![r"nested\secret.txt"],
        vec!["a/b"],
    ] {
        assert_eq!(
            workspace
                .metadata(&info.scope, fake(&segments))
                .unwrap_err()
                .code,
            "invalid_path"
        );
    }
    assert_eq!(
        workspace
            .metadata(&info.scope, fake(&["PrOjEcT.sQlItE"]))
            .unwrap_err()
            .code,
        "protected_entry"
    );
    assert_eq!(
        workspace
            .metadata(&info.scope, fake(&["NESTED"]))
            .unwrap_err()
            .code,
        "unsupported_entry"
    );
    assert_eq!(
        workspace
            .metadata(&info.scope, fake(&["junction", "outside.txt"]))
            .unwrap_err()
            .code,
        "reparse_point"
    );
    assert_eq!(
        workspace
            .metadata(&info.scope, fake(&["nested", "secret.txt"]))
            .unwrap_err()
            .code,
        "nested_project"
    );

    fs::remove_file(fixture.0.join("db-copy.txt")).unwrap();
    fs::rename(
        fixture.0.join("project.sqlite"),
        fixture.0.join("renamed-db"),
    )
    .unwrap();
    let page = workspace
        .list(&project, &info.scope, info.root, None)
        .unwrap();
    assert!(page.entries.iter().all(|row| row.name != "renamed-db"));
    assert_eq!(
        workspace
            .metadata(&info.scope, fake(&["renamed-db"]))
            .unwrap_err()
            .code,
        "protected_entry"
    );
}

#[test]
fn checks_real_legacy_markers_without_confusing_ordinary_entries() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    for name in [
        "Text",
        "Ordinary SQLite",
        "Directory Marker",
        "Legacy",
        "Unverified",
    ] {
        fs::create_dir_all(root.join(name).join("child")).unwrap();
    }
    fs::write(root.join("Text/project.sqlite"), b"ordinary notes").unwrap();
    fs::create_dir(root.join("Directory Marker/project.sqlite")).unwrap();
    let unrelated =
        rusqlite::Connection::open(root.join("Ordinary SQLite/project.sqlite")).unwrap();
    unrelated
        .execute_batch(
            "PRAGMA user_version=37;
        CREATE TABLE project(id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE TABLE datasets(id TEXT PRIMARY KEY, label TEXT);",
        )
        .unwrap();
    drop(unrelated);
    let legacy = rusqlite::Connection::open(root.join("Legacy/project.sqlite")).unwrap();
    legacy.execute_batch("PRAGMA user_version=1;
        CREATE TABLE project(id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE TABLE datasets(id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL COLLATE NOCASE UNIQUE,
            size_bytes INTEGER NOT NULL, modified_ns TEXT NOT NULL, fingerprint TEXT NOT NULL,
            registered_at TEXT NOT NULL, status TEXT NOT NULL);").unwrap();
    drop(legacy);
    fs::write(root.join("Unverified/project.sqlite"), b"SQLite format 3\0").unwrap();

    let workspace = fixture.workspace("one");
    let info = workspace.info().unwrap();
    let project = fixture.project("one");
    let listing = workspace
        .list(&project, &info.scope, info.root, None)
        .unwrap();
    for name in ["Text", "Ordinary SQLite", "Directory Marker"] {
        let parent = entry(&listing, name).entry.clone().unwrap();
        let children = workspace.list(&project, &info.scope, parent, None).unwrap();
        assert!(matches!(entry(&children, "child").kind, Kind::Directory));
        assert!(entry(&children, "project.sqlite").entry.is_some());
    }
    for (name, expected) in [
        ("Legacy", "nested_project"),
        ("Unverified", "project_marker_unverified"),
    ] {
        assert!(
            matches!(entry(&listing, name).kind, Kind::Unavailable { reason } if reason == expected)
        );
        assert_eq!(
            workspace
                .metadata(&info.scope, fake(&[name, "child"]))
                .unwrap_err()
                .code,
            expected
        );
    }
}

#[test]
fn paging_is_bounded_deterministic_and_invalidated_on_directory_change() {
    let fixture = Fixture::new();
    let large = fixture.0.join("large");
    fs::create_dir(&large).unwrap();
    for index in (0..421).rev() {
        fs::File::create(large.join(format!("{index:04}.txt"))).unwrap();
    }
    let workspace = fixture.workspace("one");
    let info = workspace.info().unwrap();
    let project = fixture.project("one");
    let root = workspace
        .list(&project, &info.scope, info.root, None)
        .unwrap();
    let directory = entry(&root, "large").entry.clone().unwrap();
    let mut names = Vec::new();
    let mut page = workspace
        .list(&project, &info.scope, directory.clone(), None)
        .unwrap();
    let listing = page.listing.clone();
    loop {
        assert!(page.entries.len() <= PAGE_SIZE);
        assert_eq!(page.listing, listing);
        names.extend(page.entries.into_iter().map(|entry| entry.name));
        let Some(cursor) = page.next else { break };
        page = workspace
            .list(
                &project,
                &info.scope,
                directory.clone(),
                Some(cursor.clone()),
            )
            .unwrap();
        assert_eq!(
            workspace
                .list(&project, &info.scope, directory.clone(), Some(cursor))
                .unwrap_err()
                .code,
            "stale_listing"
        );
    }
    assert_eq!(
        names,
        (0..421).map(|i| format!("{i:04}.txt")).collect::<Vec<_>>()
    );
    let first = workspace
        .list(&project, &info.scope, directory.clone(), None)
        .unwrap();
    fs::File::create(large.join("change.txt")).unwrap();
    assert_eq!(
        workspace
            .list(&project, &info.scope, directory.clone(), first.next)
            .unwrap_err()
            .code,
        "stale_listing"
    );

    for index in 421..DIRECTORY_LIMIT {
        fs::File::create(large.join(format!("{index:04}.txt"))).unwrap();
    }
    let overflow = workspace
        .list(&project, &info.scope, directory, None)
        .unwrap();
    assert!(overflow.limit_reached && overflow.entries.is_empty() && overflow.next.is_none());
}

#[test]
fn pins_ancestry_and_handles_sharing_violations_and_replaced_roots() {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
    };
    let fixture = Fixture::new();
    let child = fixture.0.join("child");
    fs::create_dir(&child).unwrap();
    let workspace = fixture.workspace("one");
    let info = workspace.info().unwrap();
    let project = fixture.project("one");
    let first = workspace
        .list(&project, &info.scope, info.root, None)
        .unwrap();
    let child_ref = entry(&first, "child").entry.clone().unwrap();
    let (handles, _) = workspace.handles(&child_ref.relative_path, true).unwrap();
    assert!(fs::rename(&child, fixture.0.join("moved")).is_err());
    assert!(fs::rename(&fixture.0, fixture.0.with_extension("moved")).is_err());
    drop(handles);
    let lock = fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&child)
        .unwrap();
    assert_eq!(
        workspace
            .list(&project, &info.scope, child_ref, None)
            .unwrap_err()
            .code,
        "access_denied"
    );
    drop(lock);
    let destination = Fixture::new();
    fs::rename(&fixture.0, destination.0.join("old-root")).unwrap();
    fs::create_dir(&fixture.0).unwrap();
    assert_eq!(workspace.info().unwrap_err().code, "root_changed");
}

#[test]
fn switching_projects_rejects_old_scopes_without_changing_registered_sources() {
    let fixture = Fixture::new();
    let external = Fixture::new();
    let csv = external.0.join("data.csv");
    fs::write(&csv, b"item\none\n").unwrap();
    let state = crate::create_project_inner("project", fixture.0.to_str().unwrap()).unwrap();
    let original = crate::register_csv_inner(
        std::path::Path::new(&state.project.path),
        csv.to_str().unwrap(),
    )
    .unwrap();
    let before = crate::attach_project_session(&state);
    let before_workspace = before.files().unwrap().as_ref().unwrap();
    let old = before_workspace.info().unwrap();
    let before_page = before_workspace
        .list(&before, &old.scope, old.root.clone(), None)
        .unwrap();
    assert!(before_page.entries.is_empty());
    before.close().unwrap();
    assert_eq!(live(&before).unwrap_err().code, "project_closed");

    let reopened = crate::open_project_inner(&state.project.path).unwrap();
    let current = crate::attach_project_session(&reopened);
    let current_workspace = current.files().unwrap().as_ref().unwrap();
    assert_eq!(
        current_workspace
            .list(&current, &old.scope, old.root.clone(), None)
            .unwrap_err()
            .code,
        "project_closed"
    );
    let other = external.workspace("other");
    assert_eq!(
        other.metadata(&old.scope, old.root).unwrap_err().code,
        "project_closed"
    );
    assert_eq!(
        serde_json::to_value(&reopened.datasets[0]).unwrap(),
        serde_json::to_value(original).unwrap()
    );
    let late = tauri::async_runtime::block_on(run(current, |session, workspace| {
        let info = workspace.info()?;
        session.close()?;
        Ok(info)
    }));
    assert_eq!(late.unwrap_err().code, "project_closed");
}

#[test]
fn registers_only_current_confined_csv_handles_in_the_existing_registry() {
    let parent = Fixture::new();
    let state = crate::create_project_inner("scope", parent.0.to_str().unwrap()).unwrap();
    let root = std::path::Path::new(&state.project.path);
    let directory = root.join("Sources");
    fs::create_dir(&directory).unwrap();
    let csv = directory.join("données.csv");
    fs::write(&csv, b"item,value\none,2\n").unwrap();
    fs::write(directory.join("malformed.csv"), b"one,two\none\n").unwrap();
    fs::write(directory.join("replace.csv"), b"a\n1\n").unwrap();
    fs::write(directory.join("unsupported.txt"), b"ordinary").unwrap();
    let session = crate::attach_project_session(&state);
    let workspace = session.files().unwrap().as_ref().unwrap();
    let info = workspace.info().unwrap();
    let root_page = workspace
        .list(&session, &info.scope, info.root, None)
        .unwrap();
    let folder = entry(&root_page, "Sources").entry.clone().unwrap();
    let children = workspace.list(&session, &info.scope, folder, None).unwrap();
    let file = |name| entry(&children, name).entry.clone().unwrap();
    let valid = file("données.csv");
    let (pins, _) = workspace
        .handles_for(&valid.relative_path, false, true)
        .unwrap();
    assert!(fs::OpenOptions::new().write(true).open(&csv).is_err());
    assert!(fs::rename(&csv, directory.join("renamed.csv")).is_err());
    assert!(fs::rename(&directory, root.join("renamed")).is_err());
    drop(pins);

    let registered = workspace
        .register_source(&session, &info.scope, valid.clone())
        .unwrap();
    assert_eq!(
        registered.project_relative_path.as_ref().unwrap(),
        &["Sources", "données.csv"]
    );
    assert_eq!(registered.fingerprint, crate::hash_file(&csv).unwrap());
    let conn = crate::db(root).unwrap();
    let columns = crate::source_schema::cached(&conn, &registered.id, &registered.fingerprint)
        .unwrap().unwrap().unwrap();
    assert!(!columns.is_empty());
    drop(conn);
    assert_eq!(
        crate::inspect_csv_inner(root, &registered.id, 1)
            .unwrap()
            .dataset
            .id,
        registered.id
    );
    assert_eq!(
        workspace
            .register_source(&session, &info.scope, valid.clone())
            .unwrap_err()
            .code,
        "duplicate_dataset"
    );
    assert_eq!(
        crate::register_csv_inner(root, csv.to_str().unwrap())
            .unwrap_err()
            .code,
        "duplicate_dataset"
    );
    assert_eq!(
        workspace
            .register_source(&session, &info.scope, file("malformed.csv"))
            .unwrap_err()
            .code,
        "malformed_csv"
    );
    assert_eq!(
        workspace
            .register_source(&session, &info.scope, file("unsupported.txt"))
            .unwrap_err()
            .code,
        "unsupported_entry"
    );
    fs::rename(directory.join("replace.csv"), directory.join("old.csv")).unwrap();
    fs::write(directory.join("replace.csv"), b"a\n2\n").unwrap();
    assert_eq!(
        workspace
            .register_source(&session, &info.scope, file("replace.csv"))
            .unwrap_err()
            .code,
        "stale_entry"
    );
    assert_eq!(
        workspace
            .register_source(&session, &info.scope, fake(&["..", "outside.csv"]))
            .unwrap_err()
            .code,
        "invalid_path"
    );

    fs::write(&csv, b"item,value\nnew,3\n").unwrap();
    let reopened = crate::open_project_inner(&state.project.path).unwrap();
    assert_eq!(reopened.datasets.len(), 1);
    assert_eq!(reopened.datasets[0].id, registered.id);
    assert_eq!(reopened.datasets[0].fingerprint, registered.fingerprint);
    assert_eq!(
        reopened.datasets[0].project_relative_path,
        registered.project_relative_path
    );
    assert_eq!(reopened.datasets[0].status, "changed");
    let reopened_session = crate::attach_project_session(&reopened);
    let reopened_workspace = reopened_session.files().unwrap().as_ref().unwrap();
    assert_eq!(
        reopened_workspace
            .register_source(&reopened_session, &info.scope, valid)
            .unwrap_err()
            .code,
        "project_closed"
    );
}
