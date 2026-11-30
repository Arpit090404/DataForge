# Data model

**Status:** Logical model with local investigation records and linked typed analytical executions. Evidence, agent, and full recovery contracts remain planned.

Project SQLite schema version 9 retains the Phase 1 investigation, objective-revision, ordered-plan, and intervention records. It adds an exact approved dataset/request and current execution reference to each step, plus nullable investigation and step IDs on existing execution records. The Rust host creates stable UUID identities and UTC timestamps, validates text and legal status transitions, and scopes reads and mutations to the active project. Investigation statuses are `draft`, `active`, `awaiting_review`, `completed`, and `archived`. A step progresses through `proposed` or `awaiting_review`, then `authorized`, `running`, and an execution-derived `succeeded`, `failed`, `cancelled`, or `interrupted` terminal status; `cancel_requested` records an in-flight cancellation request. A completed investigation is immutable and requires every step to have succeeded or been cancelled. Reopening preserves local records and reconciles incomplete linked executions as interrupted. Versioned Tauri commands use the `_v1` suffix. There is no investigation UI or agent access.

The host bounds each project to 200 investigations, each investigation to 200 steps, 100 objective revisions, 1,000 total plan revisions, and 200 interventions. Titles are limited to 120 bytes and objective, step-description, and intervention text to 4,000 bytes each. Limit errors leave the prior record intact.

The current analytics and Notebook slice also persists registered datasets, representations, executions, notebooks, Code outputs, and named results. It does not implement the full journal/artifact/recovery model below.

ADR 0009 proposes the physical directory and ownership model; `DATA_REGISTRATION.md` defines source identity and on-demand analytical representation versions. Both require review and proof.

## Principles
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
- **Finding:** id, investigation_id, title, statement, kind, importance, confidence label, status, timestamps.
- **Evidence:** id, finding_id, execution_id and/or artifact_id, role, description.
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
