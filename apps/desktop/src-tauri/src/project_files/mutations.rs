use super::{active, files_error, run, EntryRef, Result, Scope};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Mutation {
    CreateFile {
        parent: EntryRef,
        name: String,
    },
    CreateDirectory {
        parent: EntryRef,
        name: String,
    },
    Move {
        source: EntryRef,
        parent: EntryRef,
        name: String,
    },
    Delete {
        review: String,
    },
}

#[derive(Debug, Serialize)]
pub(crate) struct MutationResult {
    pub(super) affected_parents: Vec<EntryRef>,
    pub(super) entry: Option<EntryRef>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DeleteReview {
    pub(super) review: String,
    entry: EntryRef,
}

#[cfg(windows)]
use super::{
    check_stamp, protected, reference, registry_write, validate_path, validate_segment, windows,
    File, Instant, ProjectSession, Uuid, Workspace, DIRECTORY_LIMIT, MAX_DEPTH,
};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
const REVIEW_TTL: Duration = Duration::from_secs(60);
#[cfg(windows)]
const MAX_MUTATION_DIRS: usize = 256;

#[cfg(windows)]
#[derive(Debug)]
pub(super) struct PreparedDelete {
    token: Uuid,
    entry: EntryRef,
    parent: EntryRef,
    directory_revision: (i64, i64),
    created: Instant,
}

#[cfg(windows)]
fn matches_ancestor(parent: &[String], path: &[String]) -> bool {
    parent.len() <= path.len()
        && parent
            .iter()
            .zip(path)
            .all(|(left, right)| windows::equal_name(left, right))
}

#[cfg(windows)]
fn parent_is_user_writable(path: &[String]) -> bool {
    !path
        .iter()
        .enumerate()
        .any(|(index, name)| protected(name, index == 0))
}

#[cfg(windows)]
impl Workspace {
    fn mutation_parent(&self, parent: &EntryRef) -> Result<Vec<File>> {
        let (handles, _) = self.handles(&parent.relative_path, false)?;
        let metadata = windows::metadata(handles.last().unwrap())?;
        if !metadata.directory {
            return Err(files_error("invalid_destination"));
        }
        check_stamp(parent, &metadata)?;
        Ok(handles)
    }

    fn target_path(&self, parent: &EntryRef, name: String) -> Result<Vec<String>> {
        validate_segment(&name)?;
        let mut target = parent.relative_path.clone();
        target.push(name);
        validate_path(&target)?;
        if !parent_is_user_writable(&target)
            || (target.len() == 1 && windows::equal_name(&target[0], "notebook_files"))
        {
            return Err(files_error("protected_entry"));
        }
        Ok(target)
    }

    fn mutation_source(&self, entry: &EntryRef) -> Result<(Vec<File>, File, windows::Metadata)> {
        let path = &entry.relative_path;
        validate_path(path)?;
        let (name, parent) = path
            .split_last()
            .ok_or_else(|| files_error("protected_entry"))?;
        if !parent_is_user_writable(path)
            || (parent.is_empty() && windows::equal_name(name, "notebook_files"))
        {
            return Err(files_error("protected_entry"));
        }
        let (handles, reserved) = self.handles(parent, false)?;
        let source = windows::mutation_child(handles.last().unwrap(), name)?;
        let metadata = windows::metadata(&source)?;
        if reserved.contains(&metadata.identity) {
            return Err(files_error("protected_entry"));
        }
        if metadata.identity.volume != self.identity.volume {
            return Err(files_error("unsupported_volume"));
        }
        check_stamp(entry, &metadata)?;
        if metadata.directory && windows::nested(&source)? {
            return Err(files_error("nested_project"));
        }
        Ok((handles, source, metadata))
    }

    fn check_registered(
        &self,
        parents: &[File],
        depth: usize,
        paths: &[&[String]],
    ) -> Result<File> {
        let root = parents.iter().rev().nth(depth).unwrap();
        let pin = windows::registry_pin(root).map_err(|_| files_error("root_changed"))?;
        if Some(&windows::metadata(&pin)?.identity) != self.registry_identity.as_ref() {
            return Err(files_error("root_changed"));
        }
        // SQLite opens the registry while its verified name and root are pinned.
        let conn = rusqlite::Connection::open_with_flags(
            crate::db_path(&self.path),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|_| crate::storage_error())?;
        let recorded_project: String = conn
            .query_row("SELECT id FROM project LIMIT 1", [], |row| row.get(0))
            .map_err(|_| files_error("root_changed"))?;
        if recorded_project != self.scope.project_id {
            return Err(files_error("root_changed"));
        }
        let mut statement = conn
            .prepare("SELECT path FROM datasets")
            .map_err(|_| crate::storage_error())?;
        let mut rows = statement.query([]).map_err(|_| crate::storage_error())?;
        while let Some(row) = rows.next().map_err(|_| crate::storage_error())? {
            let locator: String = row.get(0).map_err(|_| crate::storage_error())?;
            if let Some(relative) =
                super::relative_source_path(&self.path, std::path::Path::new(&locator))
            {
                if paths.iter().any(|path| {
                    matches_ancestor(path, &relative) || matches_ancestor(&relative, path)
                }) {
                    return Err(files_error("source_registered"));
                }
            }
        }
        Ok(pin)
    }

    fn check_parents(&self, handles: &[File], depth: usize) -> Result<()> {
        let mut ancestry = handles.iter().rev();
        for folder in ancestry.by_ref().take(depth) {
            windows::metadata(folder)?;
            if windows::nested(folder)? {
                return Err(files_error("nested_project"));
            }
        }
        if windows::metadata(ancestry.next().unwrap())?.identity != self.identity {
            return Err(files_error("root_changed"));
        }
        Ok(())
    }

    pub(super) fn prepare_delete(&self, scope: &Scope, entry: EntryRef) -> Result<DeleteReview> {
        self.verify_scope(scope)?;
        let _registry = registry_write()?;
        let (parents, source, metadata) = self.mutation_source(&entry)?;
        let parent = parent_ref(&entry.relative_path, &parents)?;
        let _pin = self.check_registered(
            &parents,
            parent.relative_path.len(),
            &[&entry.relative_path],
        )?;
        ensure_empty(&source, &metadata)?;
        let now = Instant::now();
        let mut reviews = self
            .delete_reviews
            .lock()
            .map_err(|_| files_error("filesystem_error"))?;
        reviews.retain(|review| now.duration_since(review.created) < REVIEW_TTL);
        if reviews.len() >= 32 {
            return Err(files_error("busy"));
        }
        let token = Uuid::new_v4();
        reviews.push(PreparedDelete {
            token,
            entry: entry.clone(),
            parent,
            directory_revision: (metadata.changed, metadata.written),
            created: now,
        });
        Ok(DeleteReview {
            review: token.to_string(),
            entry,
        })
    }

    pub(super) fn mutate(
        &self,
        project: &ProjectSession,
        scope: &Scope,
        mutation: Mutation,
    ) -> Result<MutationResult> {
        self.verify_scope(scope)?;
        let _registry = registry_write()?;
        let _session = project.guard().map_err(|_| files_error("project_closed"))?;
        let result = match mutation {
            Mutation::CreateFile { parent, name } => self.create(&parent, name, false)?,
            Mutation::CreateDirectory { parent, name } => self.create(&parent, name, true)?,
            Mutation::Move {
                source,
                parent,
                name,
            } => self.move_entry(&source, &parent, name)?,
            Mutation::Delete { review } => self.commit_delete(&review)?,
        };
        if let Ok(mut listings) = self.listings.lock() {
            listings.retain(|listing| !result.affected_parents.contains(&listing.directory));
        }
        Ok(result)
    }

    fn create(&self, parent: &EntryRef, name: String, directory: bool) -> Result<MutationResult> {
        let target = self.target_path(parent, name)?;
        let parents = self.mutation_parent(parent)?;
        let _pin = self.check_registered(&parents, parent.relative_path.len(), &[&target])?;
        self.check_parents(&parents, parent.relative_path.len())?;
        let created = windows::create(parents.last().unwrap(), target.last().unwrap(), directory)?;
        Ok(MutationResult {
            affected_parents: vec![parent.clone()],
            entry: windows::metadata(&created)
                .ok()
                .map(|metadata| reference(target, &metadata)),
        })
    }

    fn move_entry(
        &self,
        source: &EntryRef,
        parent: &EntryRef,
        name: String,
    ) -> Result<MutationResult> {
        let target = self.target_path(parent, name)?;
        let path = &source.relative_path;
        if !path.is_empty()
            && (matches_ancestor(path, &parent.relative_path) || matches_ancestor(path, &target))
        {
            return Err(files_error("invalid_destination"));
        }
        let (source_parents, file, metadata) = self.mutation_source(source)?;
        let destination = self.mutation_parent(parent)?;
        let _pin =
            self.check_registered(&destination, parent.relative_path.len(), &[path, &target])?;
        let mut descendants = Vec::new();
        let mut root_revision = None;
        if metadata.directory {
            let mut remaining = DIRECTORY_LIMIT;
            let mut target = target.clone();
            root_revision = Some(verify_subtree(
                &file,
                &mut target,
                path.len(),
                &mut remaining,
                &self.reserved,
                &mut descendants,
            )?);
        }
        let old_parent = parent_ref(path, &source_parents)?;
        let same_parent = old_parent == *parent;
        self.check_parents(&source_parents, old_parent.relative_path.len())?;
        self.check_parents(&destination, parent.relative_path.len())?;
        let current = windows::metadata(&file)?;
        check_stamp(source, &current)?;
        if root_revision.is_some_and(|revision| revision != (current.changed, current.written)) {
            return Err(files_error("stale_entry"));
        }
        for (dir, prior) in &descendants {
            let current = windows::metadata(dir)?;
            if (current.changed, current.written) != *prior {
                return Err(files_error("stale_entry"));
            }
        }
        // NTFS rejects directory rename with open descendant handles. The source and
        // both parent chains stay pinned through the kernel operation.
        drop(descendants);
        windows::rename(&file, destination.last().unwrap(), target.last().unwrap())?;
        Ok(MutationResult {
            affected_parents: if same_parent {
                vec![old_parent]
            } else {
                vec![old_parent, parent.clone()]
            },
            entry: windows::metadata(&file)
                .ok()
                .map(|metadata| reference(target, &metadata)),
        })
    }

    fn commit_delete(&self, review: &str) -> Result<MutationResult> {
        let token = Uuid::parse_str(review).map_err(|_| files_error("stale_review"))?;
        let prepared = {
            let mut reviews = self
                .delete_reviews
                .lock()
                .map_err(|_| files_error("filesystem_error"))?;
            let index = reviews
                .iter()
                .position(|review| review.token == token)
                .ok_or_else(|| files_error("stale_review"))?;
            reviews.swap_remove(index)
        };
        if prepared.created.elapsed() >= REVIEW_TTL {
            return Err(files_error("stale_review"));
        }
        let (parents, source, metadata) = self.mutation_source(&prepared.entry)?;
        let _pin = self.check_registered(
            &parents,
            prepared.parent.relative_path.len(),
            &[&prepared.entry.relative_path],
        )?;
        if (metadata.changed, metadata.written) != prepared.directory_revision {
            return Err(files_error("stale_review"));
        }
        ensure_empty(&source, &metadata)?;
        let old_parent = parent_ref(&prepared.entry.relative_path, &parents)?;
        if old_parent != prepared.parent {
            return Err(files_error("stale_review"));
        }
        self.check_parents(&parents, old_parent.relative_path.len())?;
        windows::delete(&source)?;
        drop(source);
        Ok(MutationResult {
            affected_parents: vec![old_parent],
            entry: None,
        })
    }
}

#[cfg(windows)]
fn parent_ref(path: &[String], handles: &[File]) -> Result<EntryRef> {
    let metadata = windows::metadata(handles.last().unwrap())?;
    Ok(reference(path[..path.len() - 1].to_vec(), &metadata))
}

#[cfg(windows)]
fn ensure_empty(source: &File, metadata: &windows::Metadata) -> Result<()> {
    if metadata.directory {
        windows::enumerate(source, |_, _| Err(files_error("directory_not_empty")))?;
    }
    Ok(())
}

#[cfg(windows)]
fn verify_subtree(
    directory: &File,
    path: &mut Vec<String>,
    depth: usize,
    remaining: &mut usize,
    reserved: &[windows::Identity],
    descendants: &mut Vec<(File, (i64, i64))>,
) -> Result<(i64, i64)> {
    if windows::nested(directory)? {
        return Err(files_error("nested_project"));
    }
    let before = windows::metadata(directory)?;
    windows::enumerate(directory, |raw, _| {
        if *remaining == 0 || depth >= MAX_DEPTH {
            return Err(files_error("mutation_unverified"));
        }
        *remaining -= 1;
        let name = String::from_utf16(raw).map_err(|_| files_error("mutation_unverified"))?;
        validate_segment(&name)?;
        if protected(&name, false) {
            return Err(files_error("protected_entry"));
        }
        let child = windows::child(directory, &name, false)?;
        let metadata = windows::metadata(&child)?;
        if reserved.contains(&metadata.identity) {
            return Err(files_error("protected_entry"));
        }
        path.push(name);
        validate_path(path)?;
        if metadata.directory {
            if descendants.len() >= MAX_MUTATION_DIRS - MAX_DEPTH {
                return Err(files_error("mutation_unverified"));
            }
            let scan = windows::child(directory, path.last().unwrap(), true)?;
            if windows::metadata(&scan)?.identity != metadata.identity {
                return Err(files_error("stale_entry"));
            }
            let revision =
                verify_subtree(&scan, path, depth + 1, remaining, reserved, descendants)?;
            descendants.push((child, revision));
        }
        path.pop();
        Ok(true)
    })?;
    let after = windows::metadata(directory)?;
    if (before.changed, before.written) != (after.changed, after.written) {
        return Err(files_error("stale_entry"));
    }
    if windows::nested(directory)? {
        return Err(files_error("nested_project"));
    }
    Ok((after.changed, after.written))
}

#[tauri::command]
pub(crate) async fn files_prepare_delete_v1(
    scope: Scope,
    entry: EntryRef,
    state: tauri::State<'_, crate::ActiveProject>,
) -> Result<DeleteReview> {
    run(active(&state, &scope.project_id)?, move |_, workspace| {
        #[cfg(windows)]
        return workspace.prepare_delete(&scope, entry);
        #[cfg(not(windows))]
        {
            let _ = (workspace, scope, entry);
            Err(files_error("unsupported_volume"))
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn files_mutate_v1(
    scope: Scope,
    mutation: Mutation,
    state: tauri::State<'_, crate::ActiveProject>,
) -> Result<MutationResult> {
    run(
        active(&state, &scope.project_id)?,
        move |project, workspace| {
            #[cfg(windows)]
            return workspace.mutate(project, &scope, mutation);
            #[cfg(not(windows))]
            {
                let _ = (project, workspace, scope, mutation);
                Err(files_error("unsupported_volume"))
            }
        },
    )
    .await
}
