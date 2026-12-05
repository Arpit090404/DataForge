# DataForge roadmap

**Status:** Revised 2026-12-05. Local Analytical Audit and guarded Codex advisory review are implemented; the analyst reports completed manual acceptance. Conversational Data Investigation is the next planned milestone. ACP feasibility is paused.

## Existing foundation

Projects, CSV inspection, typed DuckDB operations, trusted-user Notebook SQL/Python, named results, and ADR 0012 Phases 1–3 investigation/evidence records are implemented. See [progress.md](../progress.md) for exact verification. Existing Windows isolation, storage ownership, cross-store recovery, and worker proof gaps remain open; this product revision does not resolve them.

Milestone 1 retains its historical foundation criteria. Trusted Notebook execution is governed by ADR 0011; older exclusions in the foundation milestone do not remove that implemented capability.

## Milestone 2 — Local Analytical Audit

[MILESTONE_02.md](MILESTONE_02.md) defines acceptance. Build saved review scope for one or multiple cells, distinguish targets from supporting context, assemble bounded recorded material in the Rust host, pin revisions/executions, and implement deterministic validation and outdated/unavailable status. Reuse project SQLite and existing evidence/results; extend references only where code, failed executions, or validation observations cannot be represented today. No provider is required.

## Milestone 3 — Advisory audit review

[MILESTONE_03.md](MILESTONE_03.md) defines acceptance. The implementation uses exact scope and disclosure confirmations, the bounded Codex CLI transport, structured evidence-linked findings, cancellation, and failure and reopening behavior. Deterministic checks work independently of Codex. [ADR 0003](../spec/DECISIONS/0003-agent-integration.md) defines the trust, routing, and spending controls.

## Milestone 4 — Conversational Data Investigation

[The conversation specification](../spec/CONVERSATIONAL_INVESTIGATION.md) and [ADR 0013](../spec/DECISIONS/0013-conversational-investigation.md) define a project-owned workflow with installed Codex App Server as the initial provider candidate. Reuse investigations, typed DuckDB execution, stable evidence, and ADR 0003 subscription admission. Keep conversation turns, grants, and answers separate from audit scope, grants, and findings. No automatic audits, Notebook execution, or autonomous analytical execution.

1. **Phase 7.2 — Durable offline conversations (implemented):** project SQLite schema 16 stores conversations, ordered messages, and typed turns. The Chats rail supports create, open, rename, and confirmed deletion. The composer saves questions and notes locally and the timeline restores saved messages on project reopen. Evidence links and provider sends belong to the following phases. See [progress.md](../progress.md) for verification.
2. **Phase 7.3 — Guarded App Server turns (implemented behind release gate):** exact disclosure and subscription admission, bounded Codex 0.172.0 stdio turns, verified thread resume, interruption, terminal publication, and local recovery. Synthetic fixtures cover the lifecycle. Production sends require installed Windows compatibility and a separately authorized live proof with non-sensitive data.
3. **Read-only evidence:** expose bounded, grant-checked project evidence/result reads; validate assistant citations and show links, limitations, and unavailable records in Chat and inspector. Preserve Notebook navigation and state.
4. **Approved typed analysis:** add one narrow model proposal for the existing rows/group request, explicit analyst approval, host claim/execution, bounded result delivery, cancellation, and evidence linkage. Keep free-form SQL/Python and Notebook mutation unavailable to the model.

Advance each phase only after migrations, negative permission tests, interruption/reopen behavior, and native UI acceptance for that phase. Do not import T3 Code's orchestration framework or build a custom harness.

## Advancement gates

Only advance after each milestone's tests and acceptance pass. Audit freshness, provider payload binding, unsupported citation rejection, and denial of model-requested mutation/execution are required gates. Existing sandbox and recovery limitations remain visible. Historical ACP research stays in ADR 0012 and the disposable spike; do not resume it without a new task.
