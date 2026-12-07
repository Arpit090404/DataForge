# DataForge roadmap

**Status:** Local Analytical Audit and guarded Codex advisory review are implemented and manually accepted. Guarded text Chat is enabled on Windows after two-turn live acceptance. Analytical context attachments, turn-scoped citation links, and the synthetic-verified analyst-approved typed analysis path are implemented. Evidence-backed conversation and live model proposal acceptance remain open. App Server conversation work and ACP feasibility are paused.

## Existing foundation

Projects, CSV inspection, typed DuckDB operations, trusted-user Notebook SQL/Python, named results, and ADR 0012 Phases 1–3 investigation/evidence records are implemented. See [progress.md](../progress.md) for exact verification. Existing Windows isolation, storage ownership, cross-store recovery, and worker proof gaps remain open; this product revision does not resolve them.

Milestone 1 retains its historical foundation criteria. Trusted Notebook execution is governed by ADR 0011; older exclusions in the foundation milestone do not remove that implemented capability.

## Milestone 2 — Local Analytical Audit

[MILESTONE_02.md](MILESTONE_02.md) defines acceptance. Build saved review scope for one or multiple cells, distinguish targets from supporting context, assemble bounded recorded material in the Rust host, pin revisions/executions, and implement deterministic validation and outdated/unavailable status. Reuse project SQLite and existing evidence/results; extend references only where code, failed executions, or validation observations cannot be represented today. No provider is required.

## Milestone 3 — Advisory audit review

[MILESTONE_03.md](MILESTONE_03.md) defines acceptance. The implementation uses exact scope and disclosure confirmations, the bounded Codex CLI transport, structured evidence-linked findings, cancellation, and failure and reopening behavior. Deterministic checks work independently of Codex. [ADR 0003](../spec/DECISIONS/0003-agent-integration.md) defines the trust, routing, and spending controls.

## Milestone 4 — Conversational Data Investigation

[The conversation specification](../spec/CONVERSATIONAL_INVESTIGATION.md) and [ADR 0013](../spec/DECISIONS/0013-conversational-investigation.md) define a project-owned workflow using the installed Codex CLI. App Server conversation work is paused. Reuse investigations, typed DuckDB execution, stable evidence, and ADR 0003 subscription admission. Keep conversation turns, grants, and answers separate from audit scope, grants, and findings. No automatic audits, Notebook execution, or autonomous analytical execution.

1. **Phase 7.2 — Durable offline conversations (implemented):** project SQLite schema 16 stores conversations, ordered messages, and typed turns. The Chats rail supports create, open, rename, and confirmed deletion. The composer saves questions and notes locally and the timeline restores saved messages on project reopen. Evidence links and provider sends belong to the following phases. See [progress.md](../progress.md) for verification.
2. **Phase 7.3 — Guarded Codex exec turns (enabled on Windows):** exact disclosure and fresh subscription admission, bounded saved context in each subprocess, cancellation, atomic publication, and local recovery. Two separately authorized synthetic live turns passed semantic acceptance for the requested facts and continuity. See [progress.md](../progress.md) for measured usage and persistence checks.
3. **Read-only evidence (Phases 7.4.1–7.4.3 implemented):** The host assembles and pins bounded, explicitly selected project records; Chat has a searchable attachment picker and removable selections; turn-scoped assistant citations show pinned historical previews and source navigation. **Phase 7.4.4 — evidence-backed conversation acceptance (open):** verify the complete analyst flow, including accurate answers grounded in selected evidence, citation validity and unsupported claims, disclosure changes, stale or unavailable sources, multi-turn continuity, reopen behavior, and native Windows interaction. Inspector evidence remains subsequent work. Preserve Notebook navigation and state.
4. **Analyst-approved typed analysis:** Phase 7.5.1 stores validated, inert rows/group proposals linked to a conversation turn from synthetic responses. Phase 7.5.2 shows the typed operation in Chat and persists an analyst approval or rejection bound to the exact proposal and source revision. Phase 7.5.3 claims and executes an approved proposal only after the analyst selects Run analysis, using an authorized investigation step, the existing typed DuckDB engine, cancellation and recovery, and persisted execution/evidence IDs. Phase 7.5.4 saves a bounded historical preview, shows it in Chat, and connects explicit full-result, Notebook, Session Results, and Discuss Result actions through existing host paths. Phase 7.5.5 adds a synthetic-verified Codex exec response envelope for ordinary answers plus optional typed proposals; valid items enter the existing Confirmation path and remain inert. Discuss Result requires the normal fresh disclosure before any provider send. Live model proposal acceptance and automatic provider result delivery remain open. Keep free-form SQL/Python and Notebook mutation unavailable to the model; Phase 7.4.4 live acceptance remains open.

**Future optimization:** Profile disclosure preparation and provider admission. The two live fixtures took 21.66 s and 23.22 s through persistence, with 3.93 s and 4.99 s in Codex exec. Preserve fresh admission and consent checks when reducing latency.

Advance each phase only after migrations, negative permission tests, interruption/reopen behavior, and native UI acceptance for that phase. Do not import T3 Code's orchestration framework or build a custom harness.

## Advancement gates

Only advance after each milestone's tests and acceptance pass. Audit freshness, provider payload binding, unsupported citation rejection, and denial of model-requested mutation/execution are required gates. Existing sandbox and recovery limitations remain visible. Historical ACP research stays in ADR 0012 and the disposable spike; do not resume it without a new task.
