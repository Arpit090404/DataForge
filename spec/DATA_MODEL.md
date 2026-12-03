# Data model

**Status:** Logical model with local investigation records, linked typed analytical executions, and Notebook-linked evidence/findings. Agent and full recovery contracts remain planned.

Project SQLite schema version 13 retains the Phase 1 investigation, objective-revision, ordered-plan, and intervention records and Phase 2 linked execution records. It adds `investigation_evidence`, `evidence_notebooks`, `investigation_findings`, and `finding_citations`. Evidence identifies a successful execution in the active project and optionally one stable named-result ID. Notebook attachments retain the Notebook and Result block IDs even if the block is later deleted; reads mark missing links. Findings are authored text with `hypothesis` or `finding` kind and citation roles `supports`, `qualifies`, or `contradicts`. A finding requires a currently inspectable supporting citation. Finding reads derive `current`, `stale`, or `unavailable` support status from their supporting citations without changing authored text or kind. Evidence reads derive source status from recorded fingerprints, output status from replayability or stored blobs, and alias-retired/released status from the existing named-result registry. A released result remains a tombstone, and citation IDs survive cleanup. The Rust host creates stable UUID identities and UTC timestamps, validates text and legal status transitions, and scopes reads and mutations to the active project. Investigation statuses are `draft`, `active`, `awaiting_review`, `completed`, and `archived`. A step progresses through `proposed` or `awaiting_review`, then `authorized`, `running`, and an execution-derived `succeeded`, `failed`, `cancelled`, or `interrupted` terminal status; `cancel_requested` records an in-flight cancellation request. A completed investigation is immutable and requires every step to have succeeded or been cancelled. Reopening preserves local records and reconciles incomplete linked executions as interrupted. Versioned Tauri commands use the `_v1` suffix. There is no investigation UI or agent access.

The host bounds each project to 200 investigations, each investigation to 200 steps, 100 objective revisions, 1,000 total plan revisions, 200 interventions, 200 evidence records, and 200 findings. A finding has at most 20 citations. Titles are limited to 120 bytes and objective, step-description, intervention, finding statement, and limitation text to 4,000 bytes each. Limit errors leave the prior record intact.

Schema 11 adds up to 200 audit runs per investigation, with at most 40 selected cells and 40 existing evidence references per run. Audit cells store the saved content, language, content hash, selected Result execution ID, and latest observed Code execution ID; reads derive freshness against current project records. Confirmation moves an unchanged draft to ready. Cancellation can close a draft or ready run. No review runner enters running/completed states yet.

The current analytics and Notebook slice also persists registered datasets, representations, executions, notebooks, Code outputs, and named results. It does not implement the full journal/artifact/recovery model below.

ADR 0009 proposes the physical directory and ownership model; `DATA_REGISTRATION.md` defines source identity and on-demand analytical representation versions. Both require review and proof.

## Principles

**Planned audit extension (2026-12-01):** ADR 0012 owns the proposed audit run, scope, immutable revision references, disclosure confirmation, finding origin, and freshness model. Phase 1 audit scope, saved cell snapshots, execution references, evidence links, lifecycle, and derived freshness are present in schema version 11. Schema 12 stores a version 1 context package when scope is confirmed. Schema 13 adds persisted deterministic validation reports. Disclosure and provider review remain planned. Reuse the existing investigation and evidence relationships and extend citations for reviewed revisions and failed/unexecuted material without weakening successful-execution evidence rules. An audit run is not an analytical execution; a provider answer is not a named result. Keep completion status separate from outdated/unavailable status. Conversation records and grants remain distinct. Do not introduce a parallel analytical or result store.
Use UUIDs, UTC timestamps, schema versions, stable references, and provenance. Keep large data outside SQLite. Do not assume transactions span SQLite, DuckDB, and filesystem.

## Entities
- **Project:** id, name, root_path, timestamps, schema_version, settings.
- **Dataset:** id, project_id, name, source_mode (external reference or managed import), source identity/path, format, schema, row estimate, size, status, file identity, content fingerprint.
- **AnalyticalRepresentation:** id, dataset_id, verified source version/fingerprint, DuckDB relation reference, status, size, created_at, retention references, DuckDB version, materializer version, output schema version/fingerprint, canonical transformation configuration/hash, representation content/manifest hash.
- **Connection:** id, project_id, name, connector_type, non-secret config, secure credential reference, status.
- **Investigation:** id, project_id, title, objective, status, timestamps; objective revisions are retained. An active session reference is future scope.
- **AgentSession:** id, investigation_id, provider_id, provider session reference, capabilities, status, timestamps.
- **PlanStep:** id, investigation_id, ordered position, title, description, status, revision history, approved typed operation and current execution ID. General dependencies are future scope.
- **Execution:** id, investigation_id, plan_step_id, kind, engine/language, status, input/output refs, code/query ref and hash, timestamps, duration, exit code, error, runtime metadata.
- **OperationJournal:** operation_id, request_id, idempotency_key, host_session_id, worker_generation, kind, input/version hashes, intended output IDs, phase, timestamps, reconciliation result. Host-owned candidate outputs remain unpublished until final metadata commit.
- **Artifact:** id, project_id, investigation_id, kind, relative path, MIME type, size, hash, schema version, provenance.
- **Finding:** implemented local fields are id, investigation_id, kind (`hypothesis` or `finding`), title, statement, limitations, created_at; importance/confidence are unimplemented proposals.
- **Evidence:** implemented local fields are id, investigation_id, execution_id, optional named result ID, created_at. Citations are separate finding/evidence/role rows. Artifact evidence remains proposed.
- **Report:** id, investigation_id, artifact_id, format, created_at, status, metadata.

Secrets must never be stored in plain metadata JSON. Confidence must be evidence/methodology based; do not let an LLM invent numeric confidence.

## Relationships
Project has datasets, connections, investigations. A dataset can have multiple immutable analytical representations. Investigation has plan steps, sessions, executions, findings, artifacts. Executions pin representation IDs and engine/configuration versions and may produce multiple artifacts. Findings cite evidence. Reports reference investigation artifacts. Agent sessions are replaceable links, not the source of investigation truth.

## Suggested statuses
Execution: queued, awaiting_approval, running, succeeded, failed, cancel_requested, cancelled, interrupted.  
Investigation: draft, active, awaiting_review, completed, failed, archived.

Define and test legal state transitions.

## Storage and recovery
The host is the sole writer of SQLite metadata/journal, DuckDB analytical tables/views, managed imports, and large artifacts. Worker scratch and IPC output are untrusted and have no authoritative identity. Write artifacts to host-private temporary paths, verify complete content, and promote without overwrite where the filesystem supports it; publish references and terminal execution state together in SQLite only after verification. A rename and SQLite/DuckDB commit are not one transaction. Reconcile orphaned host-owned DuckDB/file candidates and uncertain operations after acquiring exclusive project ownership and proving old workers cannot write authority; preserve committed evidence and quarantine unreferenced outputs before cleanup. If ownership or access exclusion is uncertain, block recovery. Use forward migrations and never silently discard user data. See ADR 0009 and `STORAGE_OWNERSHIP_DESIGN.md`.

### Audit context package v1

Scope confirmation stores a project-owned package in the same SQLite transaction as the transition to ready. The package holds selected target and context IDs, analyst reasons, saved revisions and hashes, pinned execution metadata, saved output, recorded source and representation schema, evidence references, and excluded suggestion IDs. Current freshness is reported separately on retrieval through get_audit_context_v1. Earlier confirmed audits have no stored package. Retain their original scope records and use a newly confirmed audit to build a package.

Suggestions use stored execution records from the same notebook. Recorded input producers rank ahead of earlier cells that used a shared source. Shared sources are a clue and Python kernel state, imports, and unrecorded reads cannot be reconstructed. Analysts explicitly include suggestions as supporting context. Excluded and undecided suggestions are omitted from material and listed by ID. Reopening a draft recomputes suggestions and restores saved inclusions.

The host uses up to 40 selected cells and 40 evidence links. Each cell includes at most eight input schemas, 16 KiB per revision or metadata record, and a saved output of at most 32 KiB. Larger items are omitted and flagged. The serialized payload is limited to 12 MiB. Missing or partial outputs, stale revisions and sources, and incomplete lineage are reported per cell. Source access stays within existing provenance checks and context assembly uses saved records without replaying executions. A first Notebook audit creates its investigation and draft atomically.
### Deterministic audit validation v1

The local host command run_audit_validation_v1 takes a ready audit ID and an optional list of cell expectations inside its input object. Each entry can supply an expected total row count and a candidate key of up to eight named columns. With no explicit key, the runner checks up to eight individual columns named id or ending in _id. Keys must be nonnull and unique. Duplicate records and keys compare exact saved values. Missing values count explicit nulls. Rules check output columns, row shapes, supported scalar representations, recorded source schemas, execution status, row counts, truncation, source freshness at confirmation, and provenance and evidence gaps.

The runner reads only the pinned package. Unsupported types, Python display tables, incomplete lineage, and absent snapshots carry inconclusive outcomes where they prevent evaluation. A defect can be established from a partial snapshot, while table-wide passes require verified completeness. An explicit expected total can be compared against a pinned recorded count even when the saved row preview is incomplete. Rules never infer what an output schema should be from its input schema.

Project schema 13 stores one immutable report per completed audit in audit_validation_reports. Each finding includes a rule version, parameters, typed outcome, observations, references within the pinned package, and limitations. The report also records a package digest and the supplied expectations. Findings are separate from authored investigation findings. get_audit_validation_v1 returns the persisted report, and get_audit_v1 continues to report current freshness separately.

One ready audit per project can claim the runner at a time. Findings and completion commit together. A failed write rolls both back and leaves a failed audit. Cancellation is observed between bounded cells and again before publication. Reopening interrupts unfinished runs, and cancelled or interrupted runs cannot publish findings. A completed run may contain failed checks because completion describes the runner, while outcomes describe the inspected material.