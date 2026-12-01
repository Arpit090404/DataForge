# System architecture

**Status:** Revised 2026-12-01. Local Notebook/analytics and investigation Phases 1–3 are implemented. Analytical Audit is proposed; ACP feasibility is paused. Full worker, storage ownership, and recovery gates remain open.

## Goals

Support analyst-authored work, manually initiated audit, and a separate conversational investigation feature. Keep project state independent of provider history. Use small typed/versioned host interfaces, bounded data, cancellation, and visible failure.

## Modules and ownership

- **React/TypeScript frontend:** Notebook authoring, transient target/context selection, scope and disclosure confirmation, accessible review progress and findings. It supplies identities and choices, not authoritative evidence bodies.
- **Tauri/Rust host:** project SQLite, Notebook records, named results, evidence, investigations, existing analytical authorization and embedded typed DuckDB operations. The planned audit module assembles and pins review material, validates scope/disclosure, runs deterministic checks, validates citations, and derives freshness behind a small prepare/confirm/start/read/cancel interface.
- **Advisory provider adapter (planned):** sends only the confirmed bounded package and returns structured advice. No cell-edit, execution, shell, filesystem, SQL, Python, or arbitrary tool interface is exposed to the model. Transport remains undecided; ACP is not required.
- **Trusted Notebook execution (implemented):** explicit analyst Run actions use existing SQL child/Python kernel paths. Python retains ordinary user privileges; neither path is an autonomous-agent sandbox.
- **Persistence:** existing SQLite metadata, DuckDB representations, and content-addressed result/output storage. Audit snapshots/references require a future migration and reuse retention rules; there is no second evidence or execution store.
- **Conversational investigation (separate, planned):** user-directed dialogue with separate history and disclosure scope. Explicit evidence links may be shared; conversation cannot trigger audits or inherit their grants.

## Audit event flow

Analyst selects targets -> Rust assembles recorded revisions/history/outputs/schema/provenance and suggests context -> analyst confirms scope -> deterministic validation -> optional exact provider-payload confirmation and manual submission -> bounded advisory response -> host validates citations and commits review -> analyst inspects findings and manually decides corrections.

Context suggestions carry recorded or inferred reasons. Python lineage is explicitly incomplete. Assembly never runs cells or replays operations to obtain missing output. Changes to confirmed material before sending invalidate confirmation; changes during review mark the resulting pinned review outdated. No event automatically initiates another audit.

## Domain and interface decisions

[ADR 0012](DECISIONS/0012-investigation-lifecycle.md) owns audit lifecycle, evidence extensions, freshness, and reuse decisions. [DATA_MODEL.md](DATA_MODEL.md) distinguishes existing storage from proposed extensions. Existing successful-execution evidence cannot represent unexecuted code or failed work without an explicit extension. Do not weaken that invariant or invent executions.

Frontend-host contracts remain typed/versioned, with correlation IDs, bounds, errors and cancellation. The audit module owns package construction and grant validation so clients cannot assemble contradictory permission state. No generic agent framework, independent executor, or speculative provider abstraction is needed.

## Recovery and trust limits

Existing project reopen marks unfinished analytical executions interrupted and reconciles linked steps. Audit recovery must similarly retain completed reviews, mark unfinished requests interrupted, reject late responses, and require manual confirmation before retry. Provider history is supplementary; it cannot rewrite evidence. Completion and freshness are independent.

Exclusive project ownership, cross-store orphan reconciliation, full worker fencing, and tested Windows isolation remain unresolved under ADR 0009. Existing notebooks may contain untracked Python input or mutable kernel state; saved output does not prove reproducibility. Audit advice never certifies correctness.

## Deferred architecture

The Python analytics worker, IPC journal/recovery model, and agent process controls remain documented proposals. Their specifications do not authorize implementation in the audit milestone. ACP's partial proof and blockers remain in ADR 0012; revisiting it requires a separate task. Any future conversational analytical operation must reuse existing host authorization rather than access trusted Notebook execution.