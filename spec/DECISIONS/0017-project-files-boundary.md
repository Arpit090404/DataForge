# ADR 0017: Give Files a project-scoped filesystem boundary

- Status: Accepted
- Date: 2026-12-20

## Context

DataForge opens a folder containing its SQLite metadata and DuckDB analytical store. User files can also live in that folder. Registered sources may point to independently selected files outside it. Native Notebooks are records in the project database. Files needs a predictable VS Code-style tree without exposing backing stores or conflating a filesystem location with an analytical identity. Keep Files before Dashboard on the roadmap.

## Decision

Use the canonical native root of the active project as Files' only root. The Rust host owns a per-open session and a single confined path resolver. Reserve actual application-owned locations and block aliases, reparse points, and nested projects. Existing user folders need no relocation. Use a bounded directory interface and verify Windows handle-based confinement before enabling any operation that depends on it. Refuse unsupported filesystems or unproved operations.

Keep register, import, and run distinct from opening a file. Data Explorer remains authoritative for registered source records and saved results. Files uses existing source registration and source-only Notebook import through a confined handoff. Initial Files mutations protect registered paths and their ancestors. An external change leaves the source ID and historical provenance intact, with freshness and consent reassessed through existing checks. An explicit source-relocation workflow belongs to the registry.

Reuse the global closable right-inspector tab system and prefer the shadcn AI Elements Base UI File Tree. Use the narrow-window dialog pattern already established by Data Explorer. [Implementation specification](../PROJECT_FILES.md) · [File Tree foundation](https://ui.shadcn.com/docs/ai-elements/base/file-tree)

## Alternatives considered

- **Use the analytical registry as the tree.** Stable Dataset IDs are useful for evidence, but the registry cannot represent ordinary files and directories without changing what registration means.
- **Require a new user-files subdirectory or a separate folder picker.** A distinct physical directory simplifies some filtering, but would hide files already stored in existing project folders or create another root to manage. An explicit reserved-path policy fits the current project lifecycle.
- **Add a broad Tauri filesystem permission and verify path strings in the renderer.** This loses the existing host authority checks. A Windows path can resolve to another object between string validation and use.
- **Update dataset paths automatically on file moves.** Filesystem notifications do not prove a move or content equivalence. An automatic registry adjustment would bind filesystem effects to SQLite and evidence state across a failure boundary.

## Consequences

Read-only browsing, opening typed files, mutations, and watching have separate implementation gates. Existing storage ownership and external dataset access stay under ADRs [0004](0004-project-storage.md) and [0009](0009-storage-ipc-recovery.md). Files requires neither a second analytical registry nor a storage migration. Some local files remain unavailable until the chosen Windows operation and volume are verified. The existing project and worker isolation limitations remain separately tracked.

Windows NTFS tests verify handle-relative, no-follow reads and writes with pinned ancestry. Creation is exclusive, rename and move use verified handles, and deletion requires a one-use review for a regular file or empty directory. File mutations share the same host lock as CSV registration. Folder moves verify descendants immediately before rename. Windows requires releasing descendant scan handles before rename, so an external process can still change contents in that interval. The source object and both parent chains remain pinned through the native operation. Content-opening and watching have separate gates.
