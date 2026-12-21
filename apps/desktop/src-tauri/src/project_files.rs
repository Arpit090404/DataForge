use crate::{conversation::grants::ProjectSession, error, AppError, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, MutexGuard,
    },
};
use uuid::Uuid;

pub(super) mod mutations;
#[cfg(all(test, windows))]
mod tests;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use std::{
    fs::File,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    project_id: String,
    session: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EntryRef {
    relative_path: Vec<String>,
    stamp: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Kind {
    Directory,
    File,
    Unavailable { reason: &'static str },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Entry {
    entry: Option<EntryRef>,
    name: String,
    kind: Kind,
    // Decimal strings preserve full NTFS values through JavaScript.
    size_bytes: Option<String>,
    modified_windows_ticks: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WorkspaceInfo {
    scope: Scope,
    root: EntryRef,
}

#[derive(Debug, Serialize)]
pub(crate) struct DirectoryPage {
    listing: String,
    entries: Vec<Entry>,
    next: Option<String>,
    limit_reached: bool,
}

fn files_error(code: &'static str) -> AppError {
    let message = match code {
        "project_closed" => {
            "Files belongs to a closed project session. Open the Files workspace again."
        }
        "root_changed" => "The project folder changed or is unavailable. Reopen the project.",
        "invalid_path" => "The name is outside the supported project-relative path format.",
        "protected_entry" => "The entry is reserved for DataForge storage.",
        "nested_project" => "Open this DataForge project separately to see its files.",
        "project_marker_unverified" => "DataForge could not verify this folder's project marker.",
        "reparse_point" => "Links, junctions, and other reparse points are unavailable in Files.",
        "hard_link" => "Files does not expose multiply linked entries.",
        "unsupported_entry" => "This Windows name or filesystem entry is unavailable in Files.",
        "unsupported_volume" => "Files requires a supported local Windows NTFS project directory.",
        "access_denied" => "Windows denied access to the entry or it is in use.",
        "stale_entry" => "The entry changed or no longer exists. Refresh its parent.",
        "stale_listing" => "This directory listing expired or changed. Refresh the directory.",
        "already_exists" => "An entry with that name already exists. Choose a different name.",
        "source_registered" => "This entry contains or occupies a registered source path. Remove the source registration before changing it.",
        "directory_not_empty" => "Only empty folders can be deleted. Move their contents first.",
        "invalid_destination" => "Choose a folder outside the entry being moved and a different name for a rename.",
        "mutation_unverified" => "Files could not verify everything inside this folder. Move its verified contents separately.",
        "stale_review" => "The delete confirmation expired or the entry changed. Review it again.",
        "busy" => "Files is busy. Try again after another request finishes.",
        _ => "Windows could not complete the filesystem operation. Refresh and check access.",
    };
    error(code, message)
}

static REGISTRY_WRITE: Mutex<()> = Mutex::new(());

pub(super) fn registry_write() -> Result<MutexGuard<'static, ()>> {
    REGISTRY_WRITE
        .lock()
        .map_err(|_| files_error("filesystem_error"))
}

fn invalid_path() -> AppError {
    files_error("invalid_path")
}

const MAX_DEPTH: usize = 32;
const MAX_PATH_BYTES: usize = 4096;

fn validate_segment(name: &str) -> Result<()> {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
    {
        return Err(invalid_path());
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        matches!(
            stem.strip_prefix(prefix),
            Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    }) {
        return Err(invalid_path());
    }
    Ok(())
}

#[cfg(windows)]
fn validate_path(path: &[String]) -> Result<()> {
    if path.len() > MAX_DEPTH
        || path.iter().map(|segment| segment.len()).sum::<usize>() > MAX_PATH_BYTES
    {
        return Err(invalid_path());
    }
    path.iter().try_for_each(|name| validate_segment(name))
}

#[cfg(windows)]
const ROOT_STORAGE: &[&str] = &[
    "project.sqlite",
    "project.sqlite-journal",
    "project.sqlite-wal",
    "project.sqlite-shm",
    "analytics.duckdb",
    "analytics.duckdb.wal",
    "analytics.duckdb.tmp",
];

#[cfg(windows)]
fn protected(name: &str, at_root: bool) -> bool {
    if at_root
        && ROOT_STORAGE
            .iter()
            .any(|reserved| windows::equal_name(name, reserved))
    {
        return true;
    }
    let name = name.to_ascii_lowercase();
    [".dataforge-", ".dataforge-export-"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .and_then(|suffix| suffix.strip_suffix(".tmp"))
            .is_some_and(|id| id.len() == 36 && Uuid::parse_str(id).is_ok())
    })
}

static WORK: AtomicUsize = AtomicUsize::new(0);
struct WorkSlot;
impl WorkSlot {
    fn acquire() -> Result<Self> {
        WORK.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < 4).then(|| count + 1)
        })
        .map(|_| Self)
        .map_err(|_| files_error("busy"))
    }
}
impl Drop for WorkSlot {
    fn drop(&mut self) {
        WORK.fetch_sub(1, Ordering::Release);
    }
}

#[cfg(windows)]
const PAGE_SIZE: usize = 200;
#[cfg(windows)]
const DIRECTORY_LIMIT: usize = 5000;
#[cfg(windows)]
const MAX_LISTINGS: usize = 2;
#[cfg(windows)]
const LISTING_TTL: Duration = Duration::from_secs(30);

#[cfg(windows)]
#[derive(Debug)]
struct Listing {
    id: String,
    directory: EntryRef,
    revision: (i64, i64),
    entries: Vec<Entry>,
    cursor: Option<Uuid>,
    offset: usize,
    started: Instant,
    limit_reached: bool,
}

#[cfg(windows)]
impl Listing {
    fn page(&mut self) -> DirectoryPage {
        let end = (self.offset + PAGE_SIZE).min(self.entries.len());
        let entries = self.entries[self.offset..end].to_vec();
        self.offset = end;
        self.cursor = (end < self.entries.len()).then(Uuid::new_v4);
        DirectoryPage {
            listing: self.id.clone(),
            entries,
            next: self.cursor.map(|cursor| cursor.to_string()),
            limit_reached: self.limit_reached,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Workspace {
    #[cfg(windows)]
    path: PathBuf,
    #[cfg(windows)]
    identity: windows::Identity,
    #[cfg(windows)]
    registry_identity: Option<windows::Identity>,
    #[cfg(windows)]
    reserved: Vec<windows::Identity>,
    #[cfg(windows)]
    scope: Scope,
    #[cfg(windows)]
    listings: Mutex<Vec<Listing>>,
    #[cfg(windows)]
    delete_reviews: Mutex<Vec<mutations::PreparedDelete>>,
}

pub(crate) struct PinnedRoot {
    #[cfg(windows)]
    path: PathBuf,
    #[cfg(windows)]
    handles: Vec<File>,
}

impl PinnedRoot {
    pub(crate) fn acquire(path: PathBuf) -> Result<Self> {
        #[cfg(windows)]
        {
            let handles = windows::pin_root(&path, false)?;
            Ok(Self { path, handles })
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err(files_error("unsupported_volume"))
        }
    }

    pub(crate) fn workspace(self, project_id: &str) -> Result<Workspace> {
        #[cfg(windows)]
        {
            let root = self.handles.last().unwrap();
            let identity = windows::metadata(root)?.identity;
            let registry_identity = windows::protected_identity(root, "project.sqlite")?;
            let reserved = Workspace::reserved(root)?;
            Ok(Workspace {
                path: self.path,
                identity,
                registry_identity,
                reserved,
                scope: Scope {
                    project_id: project_id.into(),
                    session: Uuid::new_v4().to_string(),
                },
                listings: Mutex::new(Vec::new()),
                delete_reviews: Mutex::new(Vec::new()),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = project_id;
            Err(files_error("unsupported_volume"))
        }
    }
}

fn live(project: &ProjectSession) -> Result<()> {
    drop(project.guard().map_err(|_| files_error("project_closed"))?);
    Ok(())
}

impl Workspace {
    #[cfg(windows)]
    fn reserved(root: &File) -> Result<Vec<windows::Identity>> {
        let mut ids = Vec::new();
        for name in ROOT_STORAGE {
            if let Some(id) = windows::protected_identity(root, name)? {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    #[cfg(windows)]
    fn handles(&self, path: &[String], list: bool) -> Result<(Vec<File>, Vec<windows::Identity>)> {
        self.handles_for(path, list, false)
    }

    #[cfg(windows)]
    fn handles_for(
        &self,
        path: &[String],
        list: bool,
        read_source: bool,
    ) -> Result<(Vec<File>, Vec<windows::Identity>)> {
        validate_path(path)?;
        let mut handles = windows::pin_root(&self.path, path.is_empty() && list).map_err(
            |error| match error.code {
                "stale_entry" | "reparse_point" | "unsupported_entry" => {
                    files_error("root_changed")
                }
                _ => error,
            },
        )?;
        if windows::metadata(handles.last().unwrap())?.identity != self.identity {
            return Err(files_error("root_changed"));
        }
        let mut reserved = self.reserved.clone();
        reserved.extend(Self::reserved(handles.last().unwrap())?);
        for (index, name) in path.iter().enumerate() {
            if protected(name, index == 0) {
                return Err(files_error("protected_entry"));
            }
            let parent = handles.last().unwrap();
            let last = index + 1 == path.len();
            let file = if read_source && last {
                windows::source_child(parent, name)?
            } else {
                windows::child(parent, name, list && last)?
            };
            let metadata = windows::metadata(&file)?;
            if reserved.contains(&metadata.identity) {
                return Err(files_error("protected_entry"));
            }
            if metadata.identity.volume != self.identity.volume {
                return Err(files_error("unsupported_volume"));
            }
            if metadata.directory {
                if windows::nested(&file)? {
                    return Err(files_error("nested_project"));
                }
            } else if index + 1 < path.len() || list {
                return Err(files_error("unsupported_entry"));
            }
            handles.push(file);
        }
        Ok((handles, reserved))
    }

    #[cfg(windows)]
    fn register_source(
        &self,
        project: &ProjectSession,
        scope: &Scope,
        entry: EntryRef,
    ) -> Result<crate::Dataset> {
        use std::io::{BufReader, Seek};

        self.verify_scope(scope)?;
        let _registry = registry_write()?;
        let (handles, _) = self.handles_for(&entry.relative_path, false, true)?;
        let source = handles.last().unwrap();
        let metadata = windows::metadata(source)?;
        if metadata.directory
            || !entry.relative_path.last().is_some_and(|name| {
                std::path::Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
            })
        {
            return Err(files_error("unsupported_entry"));
        }
        check_stamp(&entry, &metadata)?;
        let canonical = self
            .path
            .join(entry.relative_path.iter().collect::<PathBuf>());
        crate::register_csv_with(
            &self.path,
            &canonical,
            || {
                let mut reader = source;
                let fingerprint =
                    crate::hash_reader(BufReader::new(&mut reader), || live(project))?;
                reader
                    .rewind()
                    .map_err(|_| files_error("filesystem_error"))?;
                crate::scan_csv_reader(&mut reader, metadata.size, 1)?;
                reader
                    .rewind()
                    .map_err(|_| files_error("filesystem_error"))?;
                let schema = crate::source_schema::probe(&mut reader, metadata.size, &fingerprint, || live(project))?;
                let modified = crate::modified_ns(
                    &source
                        .metadata()
                        .map_err(|_| files_error("filesystem_error"))?,
                )?;
                Ok((metadata.size, modified, fingerprint, schema))
            },
            || {
                let guard = project.guard().map_err(|_| files_error("project_closed"))?;
                check_stamp(&entry, &windows::metadata(source)?)?;
                // The filesystem may have acquired a nested project marker while the file was read.
                for ancestor in handles
                    .iter()
                    .rev()
                    .skip(1)
                    .take(entry.relative_path.len() - 1)
                {
                    if windows::nested(ancestor)? {
                        return Err(files_error("nested_project"));
                    }
                }
                Ok(guard)
            },
        )
    }

    #[cfg(windows)]
    fn verify_scope(&self, scope: &Scope) -> Result<()> {
        if &self.scope != scope {
            return Err(files_error("project_closed"));
        }
        Ok(())
    }

    fn info(&self) -> Result<WorkspaceInfo> {
        #[cfg(windows)]
        {
            let (handles, _) = self.handles(&[], false)?;
            Ok(WorkspaceInfo {
                scope: self.scope.clone(),
                root: reference(Vec::new(), &windows::metadata(handles.last().unwrap())?),
            })
        }
        #[cfg(not(windows))]
        Err(files_error("unsupported_volume"))
    }

    fn metadata(&self, scope: &Scope, entry: EntryRef) -> Result<Entry> {
        #[cfg(windows)]
        {
            self.verify_scope(scope)?;
            let (handles, _) = self.handles(&entry.relative_path, false)?;
            let metadata = windows::metadata(handles.last().unwrap())?;
            check_stamp(&entry, &metadata)?;
            let name = entry.relative_path.last().cloned().unwrap_or_default();
            Ok(row(entry.relative_path, name, metadata))
        }
        #[cfg(not(windows))]
        {
            let _ = (scope, entry);
            Err(files_error("unsupported_volume"))
        }
    }

    fn list(
        &self,
        project: &ProjectSession,
        scope: &Scope,
        entry: EntryRef,
        cursor: Option<String>,
    ) -> Result<DirectoryPage> {
        #[cfg(windows)]
        {
            self.verify_scope(scope)?;
            let (handles, reserved) = self.handles(&entry.relative_path, true)?;
            let directory = handles.last().unwrap();
            let metadata = windows::metadata(directory)?;
            let revision = (metadata.changed, metadata.written);
            check_stamp(&entry, &metadata).map_err(|error| {
                if cursor.is_some() {
                    files_error("stale_listing")
                } else {
                    error
                }
            })?;
            if let Some(cursor) = cursor {
                let cursor = Uuid::parse_str(&cursor).map_err(|_| files_error("stale_listing"))?;
                let mut listings = self
                    .listings
                    .lock()
                    .map_err(|_| files_error("filesystem_error"))?;
                listings.retain(|listing| listing.started.elapsed() < LISTING_TTL);
                let index = listings
                    .iter()
                    .position(|listing| {
                        listing.cursor == Some(cursor)
                            && listing.directory == entry
                            && listing.revision == revision
                    })
                    .ok_or_else(|| files_error("stale_listing"))?;
                let page = listings[index].page();
                if page.next.is_none() {
                    listings.remove(index);
                }
                return Ok(page);
            }
            let mut names = Vec::new();
            let mut observed = 0;
            windows::enumerate(directory, |raw, flags| {
                observed += 1;
                if observed > DIRECTORY_LIMIT {
                    return Ok(false);
                }
                if observed % 64 == 1 {
                    live(project)?;
                }
                names.push((raw.to_vec(), flags));
                Ok(true)
            })?;
            let mut entries = Vec::new();
            // Oversized directories have no deterministic bounded subset.
            if observed <= DIRECTORY_LIMIT {
                for (index, (raw, flags)) in names.into_iter().enumerate() {
                    if index % 64 == 0 {
                        live(project)?;
                    }
                    if let Some(row) =
                        listing_row(directory, &entry.relative_path, &raw, flags, &reserved)
                    {
                        entries.push(row);
                    }
                }
            }
            let after = windows::metadata(directory)?;
            if (after.changed, after.written) != revision {
                return Err(files_error("stale_listing"));
            }
            for ancestor in handles.iter().rev().take(entry.relative_path.len()) {
                if windows::nested(ancestor)? {
                    return Err(files_error("nested_project"));
                }
            }
            entries.sort_by(|left, right| {
                let folder = |entry: &Entry| matches!(entry.kind, Kind::Directory);
                folder(right)
                    .cmp(&folder(left))
                    .then_with(|| left.name.cmp(&right.name))
            });
            let mut listing = Listing {
                id: Uuid::new_v4().to_string(),
                directory: entry,
                revision,
                entries,
                cursor: None,
                offset: 0,
                started: Instant::now(),
                limit_reached: observed > DIRECTORY_LIMIT,
            };
            let page = listing.page();
            if page.next.is_some() {
                let mut listings = self
                    .listings
                    .lock()
                    .map_err(|_| files_error("filesystem_error"))?;
                listings.retain(|prior| {
                    prior.directory != listing.directory && prior.started.elapsed() < LISTING_TTL
                });
                if listings.len() == MAX_LISTINGS {
                    listings.remove(0);
                }
                listings.push(listing);
            }
            Ok(page)
        }
        #[cfg(not(windows))]
        {
            let _ = (project, scope, entry, cursor);
            Err(files_error("unsupported_volume"))
        }
    }
}

#[cfg(windows)]
fn reference(relative_path: Vec<String>, metadata: &windows::Metadata) -> EntryRef {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(metadata.identity.volume.to_le_bytes());
    hash.update(metadata.identity.file);
    hash.update(metadata.identity.created.to_le_bytes());
    hash.update([u8::from(metadata.directory)]);
    if !metadata.directory {
        hash.update(metadata.changed.to_le_bytes());
        hash.update(metadata.written.to_le_bytes());
        hash.update(metadata.size.to_le_bytes());
    }
    EntryRef {
        relative_path,
        stamp: format!("{:x}", hash.finalize()),
    }
}

#[cfg(windows)]
fn check_stamp(entry: &EntryRef, metadata: &windows::Metadata) -> Result<()> {
    if reference(Vec::new(), metadata).stamp != entry.stamp {
        return Err(files_error("stale_entry"));
    }
    Ok(())
}

#[cfg(windows)]
fn unavailable(name: String, reason: &'static str) -> Entry {
    Entry {
        entry: None,
        name,
        kind: Kind::Unavailable { reason },
        size_bytes: None,
        modified_windows_ticks: None,
    }
}

#[cfg(windows)]
fn row(path: Vec<String>, name: String, metadata: windows::Metadata) -> Entry {
    Entry {
        entry: Some(reference(path, &metadata)),
        name,
        kind: if metadata.directory {
            Kind::Directory
        } else {
            Kind::File
        },
        size_bytes: (!metadata.directory).then(|| metadata.size.to_string()),
        modified_windows_ticks: Some(metadata.written.to_string()),
    }
}

#[cfg(windows)]
fn listing_row(
    directory: &File,
    path: &[String],
    raw: &[u16],
    flags: u32,
    reserved: &[windows::Identity],
) -> Option<Entry> {
    let name = match String::from_utf16(raw) {
        Ok(name) => name,
        Err(_) => {
            return Some(unavailable(
                String::from_utf16_lossy(raw),
                "unsupported_entry",
            ))
        }
    };
    if protected(&name, path.is_empty()) {
        return None;
    }
    if flags & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Some(unavailable(name, "reparse_point"));
    }
    if path.len() == MAX_DEPTH
        || path.iter().map(String::len).sum::<usize>() + name.len() > MAX_PATH_BYTES
        || validate_segment(&name).is_err()
    {
        return Some(unavailable(name, "invalid_path"));
    }
    let details = (|| {
        let file = windows::child(directory, &name, false)?;
        let metadata = windows::metadata(&file)?;
        if reserved.contains(&metadata.identity) {
            return Err(files_error("protected_entry"));
        }
        if metadata.directory && windows::nested(&file)? {
            return Err(files_error("nested_project"));
        }
        Ok(metadata)
    })();
    match details {
        Ok(metadata) => {
            let mut path = path.to_vec();
            path.push(name.clone());
            Some(row(path, name, metadata))
        }
        Err(error) if error.code == "protected_entry" => None,
        Err(error) => Some(unavailable(name, error.code)),
    }
}

async fn run<T: Send + 'static>(
    project: ProjectSession,
    operation: impl FnOnce(&ProjectSession, &Workspace) -> Result<T> + Send + 'static,
) -> Result<T> {
    let slot = WorkSlot::acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _slot = slot;
        live(&project)?;
        let workspace = project
            .files()
            .ok_or_else(|| files_error("project_closed"))?
            .as_ref()
            .map_err(|error| files_error(error.code))?;
        let result = operation(&project, workspace);
        live(&project)?;
        result
    })
    .await
    .map_err(|_| files_error("filesystem_error"))?
}

fn active(
    state: &tauri::State<'_, crate::ActiveProject>,
    project_id: &str,
) -> Result<ProjectSession> {
    let project = crate::active_session(state).map_err(|_| files_error("project_closed"))?;
    if project.project_id() != project_id {
        return Err(files_error("project_closed"));
    }
    Ok(project)
}

// This locator describes paths already recorded by the registry. It grants no Files authority.
pub(crate) fn relative_source_path(
    project: &std::path::Path,
    source: &std::path::Path,
) -> Option<Vec<String>> {
    let project = crate::shown(project);
    let source = crate::shown(source);
    let mut source = std::path::Path::new(&source).components();
    for root_part in std::path::Path::new(&project).components() {
        let source_part = source.next()?;
        #[cfg(windows)]
        let same = windows::equal_name(
            root_part.as_os_str().to_str()?,
            source_part.as_os_str().to_str()?,
        );
        #[cfg(not(windows))]
        let same = root_part == source_part;
        if !same {
            return None;
        }
    }
    let segments: Vec<String> = source
        .map(|part| match part {
            std::path::Component::Normal(name) => name.to_str().map(ToOwned::to_owned),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!segments.is_empty()).then_some(segments)
}

#[tauri::command]
pub(crate) async fn files_workspace_v1(
    project_id: String,
    state: tauri::State<'_, crate::ActiveProject>,
) -> Result<WorkspaceInfo> {
    run(active(&state, &project_id)?, |_, workspace| {
        workspace.info()
    })
    .await
}

#[tauri::command]
pub(crate) async fn files_list_v1(
    scope: Scope,
    directory: EntryRef,
    cursor: Option<String>,
    state: tauri::State<'_, crate::ActiveProject>,
) -> Result<DirectoryPage> {
    run(
        active(&state, &scope.project_id)?,
        move |project, workspace| workspace.list(project, &scope, directory, cursor),
    )
    .await
}

#[tauri::command]
pub(crate) async fn files_metadata_v1(
    scope: Scope,
    entry: EntryRef,
    state: tauri::State<'_, crate::ActiveProject>,
) -> Result<Entry> {
    run(active(&state, &scope.project_id)?, move |_, workspace| {
        workspace.metadata(&scope, entry)
    })
    .await
}

#[tauri::command]
pub(crate) async fn files_register_source_v1(
    scope: Scope,
    entry: EntryRef,
    state: tauri::State<'_, crate::ActiveProject>,
) -> Result<crate::Dataset> {
    run(
        active(&state, &scope.project_id)?,
        move |project, workspace| {
            #[cfg(windows)]
            return workspace.register_source(project, &scope, entry);
            #[cfg(not(windows))]
            {
                let _ = (project, workspace, scope, entry);
                Err(files_error("unsupported_volume"))
            }
        },
    )
    .await
}
