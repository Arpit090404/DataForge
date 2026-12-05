# System architecture

**Status:** Revised 2026-12-05. Notebook, investigation Phases 1–3, Analytical Audit, and guarded Codex advisory review are implemented. Conversation is planned under ADR 0013; ACP feasibility is paused. Full worker, storage ownership, and recovery gates remain open.

## Goals

Support analyst-authored work, manually initiated audit, and a separate conversational investigation feature. Keep project state independent of provider history. Use small typed/versioned host interfaces, bounded data, cancellation, and visible failure.

## Modules and ownership

- **React/TypeScript frontend:** Notebook authoring, transient target/context selection, scope and disclosure confirmation, accessible review progress and findings. It supplies identities and choices, not authoritative evidence bodies.
- **Tauri/Rust host:** project SQLite, Notebook records, named results, evidence, investigations, analytical authorization, embedded typed DuckDB operations, and the implemented audit module. Audit assembles pinned material, validates scope/disclosure and citations, runs deterministic checks, and derives freshness.
- **Audit provider adapter (implemented):** sends one approved bounded package through trusted installed `codex exec` and publishes validated advisory findings after guarded subscription admission. It offers no DataForge edit or execution tools.
- **Trusted Notebook execution (implemented):** explicit analyst Run actions use existing SQL child/Python kernel paths. Python retains ordinary user privileges; neither path is an autonomous-agent sandbox.
- **Persistence:** existing SQLite schema 15 metadata, DuckDB representations, content-addressed result/output storage, and audit records. Conversation needs a future schema migration; it must not create a second evidence, result, or execution store.
- **Conversational investigation (separate, planned):** durable project-owned turns, grants, and answers with installed Codex App Server as initial candidate. A replaceable provider thread supplies continuity; Rust owns records, disclosure, citations, authorization, and publication. See [ADR 0013](DECISIONS/0013-conversational-investigation.md).

## Audit event flow

Analyst selects targets -> Rust assembles recorded revisions/history/outputs/schema/provenance and suggests context -> analyst confirms scope -> deterministic validation -> optional exact provider-payload confirmation and manual submission -> bounded advisory response -> host validates citations and commits review -> analyst inspects findings and manually decides corrections.

Context suggestions carry recorded or inferred reasons. Python lineage is explicitly incomplete. Assembly never runs cells or replays operations to obtain missing output. Changes to confirmed material before sending invalidate confirmation; changes during review mark the resulting pinned review outdated. No event automatically initiates another audit.

## Domain and interface decisions

[ADR 0012](DECISIONS/0012-investigation-lifecycle.md) owns audit lifecycle, evidence extensions, freshness, and reuse decisions. [DATA_MODEL.md](DATA_MODEL.md) distinguishes existing storage from proposed extensions. Existing successful-execution evidence cannot represent unexecuted code or failed work without an explicit extension. Do not weaken that invariant or invent executions.

Frontend-host contracts remain typed/versioned, with correlation IDs, bounds, errors and cancellation. The audit module owns package construction and grant validation so clients cannot assemble contradictory permission state. No generic agent framework, independent executor, or speculative provider abstraction is needed.

## Recovery and trust limits

Existing project reopen marks unfinished analytical executions interrupted and reconciles linked steps. Audit recovery retains completed reviews, marks unfinished requests interrupted, rejects late responses, and requires manual confirmation before retry. Conversation must persist app turns before provider effects, mark uncertain interrupted work, and require reconciliation or a fresh authorized turn; provider history is supplementary and cannot rewrite evidence. Completion and freshness are independent.

Exclusive project ownership, cross-store orphan reconciliation, full worker fencing, and tested Windows isolation remain unresolved under ADR 0009. Existing notebooks may contain untracked Python input or mutable kernel state; saved output does not prove reproducibility. Audit advice never certifies correctness.

## Deferred architecture

The Python analytics worker, IPC journal/recovery model, and agent process controls remain documented proposals. Their specifications do not authorize implementation in the audit milestone. ACP's partial proof and blockers remain in ADR 0012; revisiting it requires a separate task. Any future conversational analytical operation must reuse existing host authorization rather than access trusted Notebook execution.
