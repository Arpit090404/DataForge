# DataForge roadmap

**Status:** Revised 2026-12-05. Local Analytical Audit and guarded Codex advisory review are implemented. Release acceptance is tracked in [progress.md](../progress.md). ACP feasibility is paused.

## Existing foundation

Projects, CSV inspection, typed DuckDB operations, trusted-user Notebook SQL/Python, named results, and ADR 0012 Phases 1–3 investigation/evidence records are implemented. See [progress.md](../progress.md) for exact verification. Existing Windows isolation, storage ownership, cross-store recovery, and worker proof gaps remain open; this product revision does not resolve them.

Milestone 1 retains its historical foundation criteria. Trusted Notebook execution is governed by ADR 0011; older exclusions in the foundation milestone do not remove that implemented capability.

## Milestone 2 — Local Analytical Audit

[MILESTONE_02.md](MILESTONE_02.md) defines acceptance. Build saved review scope for one or multiple cells, distinguish targets from supporting context, assemble bounded recorded material in the Rust host, pin revisions/executions, and implement deterministic validation and outdated/unavailable status. Reuse project SQLite and existing evidence/results; extend references only where code, failed executions, or validation observations cannot be represented today. No provider is required.

## Milestone 3 — Advisory audit review

[MILESTONE_03.md](MILESTONE_03.md) defines acceptance. The implementation uses exact scope and disclosure confirmations, the bounded Codex CLI transport, structured evidence-linked findings, cancellation, and failure and reopening behavior. Deterministic checks work independently of Codex. [ADR 0003](../spec/DECISIONS/0003-agent-integration.md) defines the trust, routing, and spending controls.

## Later — Conversational data investigation

Design a distinct user-directed conversation workflow after the audit foundation. Reuse project identities and explicit evidence links, but keep conversation history, initiation, disclosure grants, and answers separate from audit scope and findings. No automatic audits or autonomous analytical execution. Any future typed analytical action must reuse host authorization and execution infrastructure under a separately reviewed scope.

## Advancement gates

Only advance after each milestone's tests and acceptance pass. Audit freshness, provider payload binding, unsupported citation rejection, and denial of model-requested mutation/execution are required gates. Existing sandbox and recovery limitations remain visible. Historical ACP research stays in ADR 0012 and the disposable spike; do not resume it without a new task.
