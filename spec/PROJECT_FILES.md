# Project Files explorer

**Status:** The Files foundation, global tool, CSV registration, and explicit file mutations are implemented. [ADR 0017](DECISIONS/0017-project-files-boundary.md) records the boundary decision. Remaining content-opening actions and watching are scheduled before Dashboard.

## Existing seams

- The Rust host creates a folder under a canonicalized location and opens existing projects through their metadata database. The Files host pins the native root while loading the project and retains its identity independently of the display path. Each project activation owns a fresh Files scope. The future renderer also checks its existing project generation before applying results. [Project host](../apps/desktop/src-tauri/src/lib.rs) · [Project session](../apps/desktop/src-tauri/src/conversation_grants.rs)
- CSV registration stores a UUID, canonical absolute location, size, modification time, and fingerprint. Explicit registration already accepts paths outside the project. The status refresh checks the existing record and reports changes without replacing the registration. Notebook documents are SQLite records. Source-only `.ipynb` import creates a separate Notebook. Scripts remains a future workspace. [Source registration](../apps/desktop/src-tauri/src/lib.rs) · [Notebook storage](../apps/desktop/src-tauri/src/notebook.rs) · [Notebook 2.0](NOTEBOOK_2_0.md)
- The shell owns Inspector tool IDs, open tabs, active tab, and resize/collapse state. Data Explorer already has a narrow-window dialog fallback. Reuse this shell and its tool lifecycle. [Inspector implementation](../apps/desktop/src/App.tsx)

## Workspace boundary

The **Files workspace** is the user-file portion of the active DataForge project directory. A project picker opens a DataForge project as it does today. There is no second root picker, multi-root view, extra trust grant, or migration that relocates user files.

| Entry | Files behavior |
| --- | --- |
| Regular user files and directories under the active root | Enumerate on demand. Enable only supported actions for the entry type. |
| `project.sqlite`, `analytics.duckdb` and their generated sidecars | Exclude from the tree and reject direct access or mutation. The host inventory covers SQLite journal/WAL/SHM, the DuckDB WAL, and any active storage-owned sibling or subtree discovered during implementation. |
| `notebook_files/` | Show user-created contents. Protect the scratch root from rename, move, and deletion. |
| User folders named `sources`, `artifacts`, `staging`, or `backups` | Treat as ordinary folders unless the host has actually reserved the exact location for application storage. ADR 0009's proposed layout creates no reservation for existing user directories. |
| Nested DataForge projects and indirections | Treat verified nested DataForge projects as opaque. A filename match is a candidate. Verification requires a SQLite schema version and the core DataForge project and dataset table definitions, including legacy registrations. Display symlinks, junctions, mount points, and other reparse entries as unavailable and leave their targets unread. |
| External registered sources | Keep their existing Data Explorer access and stable IDs. They lie outside Files even if a link inside the tree points to them. |

The host blocks the two root databases, SQLite journals, WAL and SHM files, the DuckDB WAL and spill directory, and exact UUID-shaped temporary names from Notebook and result exports. It checks normalized names and reserved object identities and marks reparse points, multiply linked files, and opaque nested projects unavailable. An unavailable row has a visible name and reason but no actionable entry reference. Storage ownership stays with the existing host modules. Files is an analyst-facing local tool and exposes no agent or provider filesystem capability. This boundary applies to Files commands and does not expand the guarantees of trusted Notebook Python or existing worker isolation.

The nested-project probe reads the candidate marker through a confined no-follow handle that excludes concurrent writers. It checks a read-only in-memory SQLite image of up to 16 MiB using fixed schema queries. Ordinary non-database entries and SQLite databases with unrelated schemas remain browsable. Unreadable, oversized, or otherwise ambiguous markers get a distinct unavailable status. The probe leaves sidecars and project rows alone.

## Rust interface and validation

Implement one host-owned Files module with a small Tauri command interface. Keep path resolution, policy, and per-session state behind that interface. Use existing Serde, Tauri blocking workers and channels, UUIDs and `windows-sys`. Enable only needed Windows features after the handle proof. Use the installed shell and shared components on the renderer side. No additional filesystem plugin or AI SDK is required.

Proposed Rust contract (types below are schematic; all commands and event messages use a versioned serialized contract):

```rust
struct FilesScope { project_id: ProjectId, session: FilesSessionToken }
struct ProjectRelativePath(Vec<Segment>); // [] identifies only the root
struct EntryRef { relative_path: ProjectRelativePath, stamp: EntryStamp }
enum EntryKind { File, Directory, Unavailable { reason: FilesErrorCode } }
struct Entry { entry: Option<EntryRef>, name: String, kind: EntryKind, size_bytes: Option<DecimalString>, modified_windows_ticks: Option<DecimalString> }
struct DirectoryPage { listing: ListingId, entries: Vec<Entry>, next: Option<Cursor>, limit_reached: bool }
enum FileIntent { Preview, InspectSource, RegisterCsv, ImportNotebook }
enum OpenOutcome { PlainText(Preview), RegisteredSource(DatasetId), ImportedNotebook(NotebookId), Details(FileDetails) }
enum Mutation {
    CreateFile { parent: EntryRef, name: Segment },
    CreateDirectory { parent: EntryRef, name: Segment },
    Move { source: EntryRef, parent: EntryRef, name: Segment }, // same-parent move is rename
    Delete { review: DeleteReviewToken },
}
```

| Command | Request and response |
| --- | --- |
| `files_workspace_v1` | Implemented. Takes the active project ID and returns the current scope and verified root reference. The root is host-owned. |
| `files_list_v1` | Implemented. Takes a scope, directory reference, and optional cursor. Returns one sorted directory page. |
| `files_metadata_v1` | Implemented. Takes a scope and current entry reference. Returns verified entry type, file size, and last-write time. Uses decimal strings for lossless IPC and reads only metadata. |
| `files_register_source_v1` | Implemented. Takes a scope and current eligible CSV entry reference. Returns the new source from the existing registry. The command validates and fingerprints the same pinned handle, then checks the live session and entry before inserting. |
| `files_open_v1` | Takes a scope, current file reference, and explicit intent. Returns a bounded preview, existing workflow ID, or typed details. |
| `files_prepare_delete_v1` | Takes a scope and current entry. Returns the entry and a short-lived, single-use review tied to its verified parent and current eligibility. |
| `files_mutate_v1` | Takes a scope and a snake-case tagged mutation. Returns `affected_parents` and a new `entry` reference for create, rename, or move. Delete returns a null entry. |
| `files_watch_v1` / `files_unwatch_v1` | Watch takes a scope, verified expanded-directory references, and a Tauri channel. It returns a subscription ID. Unwatch cancels that subscription. Replacing watch coverage first releases the old subscription. |

Every request checks the active project ID, exact per-open session, and liveness. Tokens, stamps, cursors, and path segments are untrusted. An entry stamp binds the listed object identity and observed revision for stale-action detection. It grants no additional permission. Mutations and import/registration commits recheck the session at the action boundary and serialize that boundary with project closure. Finish or cancel an already-claimed operation under its original project; reopening even the same project rejects its old tokens. Do not hold the active-project lock during directory walks. Cancel queued work on close, discard late responses in the renderer, and use bounded work slots for host requests and event delivery.

Validate individual segments. Reject empty segments, dot entries, parent traversal, separators, absolute/drive-relative/UNC/device paths, colons and alternate data streams, reserved DOS names, invalid Windows characters, controls, and trailing dots or spaces. Bound input bytes, segment lengths and path depth before filesystem work. Use Windows filesystem comparison when matching paths, collisions, and reserved names. Never treat hand-written case folding, a string prefix, or a display path as authority. Unsupported name encodings and alias ambiguities fail closed. Resolve the canonical native root once as part of the active project and verify its identity before issuing capabilities. The first release targets local Windows NTFS. Unproved volumes and path forms return an explicit unavailable state.

For browsing, reads, and writes, resolve one component at a time against verified directory handles with no reparse traversal. Check entry type, protected identity, resolved name and object identity before using a handle. Keep the root and needed ancestry pinned against replacement or relocation through the authoritative operation, including both parents of a move. Verify that the operation remains confined even when a component is renamed or swapped concurrently. Use handle-based operations wherever they are required to keep validation and use bound to the same object. A later path-based reopen discards that guarantee. Prove the exact Windows APIs and share modes in the target environment before enabling each feature. A path check followed by `std::fs` mutation is inadequate for this contract. [Windows reparse handling](https://learn.microsoft.com/en-us/windows/win32/fileio/reparse-point-operations) · [Relative directory handles](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntcreatefile) · [Handle-based rename](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info)

Return bounded error codes such as `project_closed`, `stale_entry`, `invalid_path`, `protected_entry`, `unsupported_entry`, `source_registered`, `already_exists`, `directory_not_empty`, `access_denied`, `busy`, `limit_exceeded`, and `unsupported_volume`. Include actionable text without exposing external targets or raw host errors. Files authority stays separate from Tauri's existing permission to use native file dialogs.

## Listing, refresh, and external changes

- List the root when Files opens. Fetch only expanded directories, with folders first and names in case-sensitive lexical order. Pages contain up to 200 rows. Enumeration inspects at most 5,001 entries, including entries later filtered out. A directory over 5,000 entries returns a limit state and an empty page to avoid presenting an arbitrary subset. The host permits four concurrent requests and retains two paginated snapshots per scope for up to 30 seconds. Single-use cursors bind the session, directory identity, and directory revision. A directory reference survives changes to its contents. A file reference is invalidated by changes to its identity or observed metadata. Rerun the listing when a cursor goes stale. Tree rows use filesystem metadata and never hash source contents.
- Watch the verified root and visible expanded directories only, non-recursively, while Files is visible. Bound active handles and buffer size. Try the existing Windows dependency with `ReadDirectoryChangesW` and asynchronous cancellation. Coalesce notifications and send only session-scoped directory invalidations and a full-refresh signal for overflow, watch loss, or ambiguous changes. On root loss, invalidate the Files session and require reopening the project. A watcher event never authorizes an action, remaps a selected path to a different file, or proves a source move.
- Re-list affected expanded branches and preserve valid expansion and selection. A replaced selected entry needs a new selection. Mark pre-existing previews stale until refreshed. Refresh on focus and allow manual Refresh. If monitoring is unavailable or capped, say so and keep those refresh paths available. Cancel the watcher when closing Files or switching projects. [Windows directory notifications](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readdirectorychangesw)

## File actions

| Action | Contract |
| --- | --- |
| New File / New Folder | Create an empty named file or directory inside a verified parent. Exclusive create, with collisions reported. No content templates. |
| Rename / Move | One no-overwrite host operation under the open root. Same-parent rename and a move to a verified directory share the mutation command. Reject cross-volume movement, existing destinations, and moving a directory into itself or a descendant. Defer ambiguous case-only renames until verified. Use an explicit destination picker over the same listings. Drag and drop can follow the same contract later. |
| Delete | One regular file or empty directory after a shared AlertDialog states the exact name, relative location, and permanent effect. Review expires after 60 seconds. Revalidate identity, emptiness, source protection, and session at commit, before disposing of the exact verified object. Reject non-empty directories and mixed selections. No recursive deletion, overwrite, or silent fallback to another deletion method. |

Block mutation of a registered source and moving, renaming, or deleting any directory containing a registered path, including a presently missing source. Protect a registered destination too, even when its file is currently missing. Compare against authoritative source records and serialize mutation with both registration routes. Leave source records untouched. Before moving or renaming a directory, inspect a bounded subtree and refuse the action if it contains a nested project, an indirection, or an entry that cannot be verified. Handle permission failures and sharing violations directly. Refresh when an external operation may have changed the visible tree. Do not retry a mutation automatically after an ambiguous outcome.

After a mutation, refresh the returned parent listings with fresh cursors. Keep unrelated branches expanded and selected entries tied to their stamps. For a rename or move within Files, an entry returned by the host identifies the new tree location. Closed folders remain lazy.

The registry database is pinned while checking protected paths and committing a mutation. Reopen the project if its registry file was replaced.

NTFS rejects renaming a directory while its descendants are open. The host holds verified descendant handles through its final subtree check and releases them before rename. An external process can still change descendants in that interval. The source object, source ancestry, and destination ancestry remain pinned throughout the native operation.

## Opening files

| Entry | Default and explicit behavior |
| --- | --- |
| Already registered CSV | Show a registered indicator. **View registered source** opens Data Explorer by the existing Dataset ID and applies existing freshness and preview checks. |
| Unregistered CSV | **Register as source** in the Files context menu invokes the existing registry validation and fingerprinting, then opens Data Explorer. Right-click or Shift+F10 opens the menu. Discovery and selection create no registration. |
| `.ipynb` | Offer **Import into Notebook**. Use the existing bounded source-only reader, create a separate SQLite Notebook, and leave source file and outputs inert. Built-in Notebooks stay in the Notebook workspace. |
| `.py` or `.sql` | Open a read-only UTF-8 preview with the shared Notebook highlighting. Cap the read at 256 KiB and report oversize, binary or invalid encoding, and changed-file states. Keep execution and writing for an explicit future Scripts workflow. |
| Other file types | Show safe metadata and an unsupported-preview state. No automatic OS application launch, executable handling, browser HTML rendering, or archive traversal. |

For the CSV and `.ipynb` bridges, consume verified handles or bounded data from those handles through the existing parsing/storage logic. Existing broad dialog commands keep their explicit user-picked semantics. The Files route must never send a renderer-derived pathname to a broad existing command, hand it off for an unchecked reopen, or expose a filesystem URL. Defer bridge actions that cannot keep the checked object bound to the operation.

## Source identity, revisions, and recovery

The registry remains the sole owner of each registered dataset identity. A Files path or operating-system file ID is never a Dataset ID. After an external rename or delete, keep the original record and show missing at its registered location. After external edits or unverified replacement, allow the existing resolver to report changed or unverifiable; preserve the stored fingerprint and identity. Recheck with the current source verification logic before analysis or provider admission. File notifications may mark displayed source status for refresh, but neither select a replacement nor renew any approval. Existing Notebook references, saved results, pinned evidence, audit snapshots, fingerprints, and historical consent stay bound to recorded revisions. This policy also applies when the new location has an identical filename or seemingly identical bytes.

The existing source catalog includes display-only project-relative path segments when a registered locator is inside the active root. Files uses those segments for its registered indicator, and Data Explorer uses them for source origin. Both registration routes use the existing canonical path uniqueness constraint. The Files host derives its own path and pins the source and parent handles until the registration commits.

A follow-on explicit **Locate moved source** action belongs in Data Explorer. Design it as a registry action rather than a Files mutation. It must verify the full retained fingerprint and matching source format, reject a conflicting registered path, keep the UUID, and record the previous locator. Files-in-root candidates use the confined opener. A new location requires fresh current-source and consent review even if bytes match; prove invalidation of any pending approvals or grants that could reuse the old location. Different bytes require a separately reviewed source revision workflow. Neither recovery path rewrites prior evidence. This follow-on is independent of the first Files release and its Dashboard handoff.

## UI and delivery

Files uses the global Inspector picker and closable tab strip across Chat, Notebook and the Dashboard shell. The inspector starts closed. At narrow widths a title-bar tool picker opens the same Files view in a dialog. Tool and workspace changes preserve the active project's expansion and selection. Changing project sessions resets both and discards outstanding replies from the old session. Refresh reloads the previously viewed pages of the root and expanded branches with fresh cursors. Collapsed branches stay lazy. Toggling an ancestor preserves a descendant's selection, which remains tied to its entry stamp.

The tree follows the [shadcn AI Elements Base UI File Tree](https://ui.shadcn.com/docs/ai-elements/base/file-tree) Collapsible and Button composition. The section has single selection, file-type icons, and full-name tooltips. Arrow keys navigate and expand or collapse folders. Enter and Space toggle folders, select files, and activate pagination and recovery rows. The tool shows loading, empty, unavailable, stale-list, and limit states using the shared Scroll Area, Spinner, Tooltip, and semantic tokens. Use the shared Context Menu for row actions and the shared AlertDialog for delete confirmation.

| Task | Independently testable outcome |
| --- | --- |
| F1. Native boundary proof | Verify root, ancestry protection, alias and reparse denial, handle-relative list/read and mutation candidates, and project-switch races on local NTFS. Keep unproved actions unavailable. |
| F2. Typed lazy browsing | Implement scope and list contracts, protected-path inventory, bounded sorted pagination, errors, and concurrency limits. Test empty/large/unreadable directories, invalid or stale cursors, boundaries, and cancellation. |
| F3. Files tool | Integrate the read-only tree with shared Inspector tabs and narrow fallback. Verify keyboard use, accessible names, switching, focus, all states, theme, and old Data Explorer flows. |
| F4. Open actions | Add bounded script previews and safe handoffs for registered CSVs, explicit registration, and source-only Notebook import. Test malformed, replaced, foreign and unsupported files with no execution or automatic registration. |
| F5. File mutations | Add exclusive creation, no-overwrite rename/move, and reviewed deletion with source protection. Test collisions, moves into descendants, sharing violations, stale confirmations, race resistance, and registered ancestor protection. |
| F6. External changes and release acceptance | Add bounded watch coverage and refresh recovery. Verify overflow, root loss, repeated open/close, project switch, source freshness and evidence preservation. Exercise the packaged WebView2 build at normal and minimum width. |

Test on disposable Windows projects, including actual symlinks, junctions and hard links, nested projects, app sidecars and aliases, concurrent replacement of path components, and two sessions for the same project ID. Run focused Rust and renderer regressions, TypeScript and the Windows release build. Verify that normal Chat source/result links, Notebook import, and Data Explorer still use the same IDs and that Files cannot read or mutate protected or external entries. File watching cannot substitute for these checks. Schedule Dashboard after F1–F6 acceptance.
