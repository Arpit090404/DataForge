# DataForge roadmap

**Status:** Local Analytical Audit and guarded Codex advisory review are implemented and manually accepted. Guarded text Chat is enabled on Windows. Phase 7.6 passed the two-turn live host-path test for evidence-grounded model proposal, analyst-approved DuckDB execution, result delivery, and cited follow-up. Negative cases have synthetic coverage; native WebView2 inspection remains the release gate. App Server conversation work and ACP feasibility are paused.

The 2026-12-08 focused Chat stabilization pass reconfirmed the Ask/Analyze, proposal, approval, execution, result, chart, message-action, attachment, scrolling, citation, Trace, and reopening fixtures without finding a reproducible integration defect. The release executable was rebuilt for manual native inspection. See [progress.md](../progress.md) for exact commands and artifact hash. This pass did not replace the native WebView2 acceptance gate or authorize another live request.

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
3. **Read-only evidence (Phases 7.4.1–7.4.3 implemented):** The host assembles and pins bounded, explicitly selected project records; Chat has a searchable attachment picker and removable selections; turn-scoped assistant citations show pinned historical previews and source navigation. **Phase 7.4.4 — evidence-backed conversation acceptance (live core verified, native UI open):** Phase 7.6 verified accurate cited answers, selected result evidence, multi-turn continuity, and reopening through two authorized live turns. Disclosure changes, stale or unavailable sources, unsupported claims, and conversation separation retain synthetic regression coverage. Complete native Windows interaction remains an analyst gate. Inspector evidence remains subsequent work. Preserve Notebook navigation and state.
4. **Analyst-approved typed analysis:** Phase 7.5.1 stores validated, inert rows/group proposals linked to a conversation turn. Phase 7.5.2 shows the typed operation in Chat and persists an analyst approval or rejection bound to the exact proposal and source revision. Phase 7.5.3 claims and executes an approved proposal only after the analyst selects Run analysis, using an authorized investigation step, the existing typed DuckDB engine, cancellation and recovery, and persisted execution/evidence IDs. Phase 7.5.4 saves a bounded historical preview, shows it in Chat, and connects explicit full-result, Notebook, Session Results, and Discuss Result actions through existing host paths. Phase 7.5.5 adds a Codex exec response envelope for ordinary answers plus optional typed proposals; valid items enter the existing Confirmation path and remain inert. Phase 7.6 verified one live model-generated grouped proposal and separately approved local execution. Discuss Result requires the normal fresh disclosure before any provider send. Automatic provider result delivery remains open. Keep free-form SQL/Python and Notebook mutation unavailable to the model; native Chat acceptance remains open.
5. **Phase 7.6 — end-to-end acceptance (live host path verified, native UI open):** The three-row fixture passed two separately authorized live Codex turns with fresh subscription admission. Turn 1 answered A = 18 and B = 2 with verified evidence citations and generated one validated, inert grouped-sum proposal. After explicit analyst approval, DuckDB produced A = 18.0 and B = 2.0; the result entered Notebook and Session Results. Turn 2 used separately disclosed saved result evidence and conversation history to answer the 16-point difference and combined total of 20 with a verified result citation. Reopening preserved both turns, proposal, and result. Existing synthetic tests cover rejection, cancellation, stale evidence, duplicate execution, and foreign authorization. This satisfies the live evidence/reasoning portion of Phase 7.4.4; native WebView2 inspection and the complete analyst interaction flow remain open before release acceptance.

**Future optimization:** Profile disclosure preparation and provider admission. The two live fixtures took 21.66 s and 23.22 s through persistence, with 3.93 s and 4.99 s in Codex exec. Preserve fresh admission and consent checks when reducing latency.

Advance each phase only after migrations, negative permission tests, interruption/reopen behavior, and native UI acceptance for that phase. Do not import T3 Code's orchestration framework or build a custom harness.

## Analytical visualization foundation

Chat now offers Table/Chart switching for actual saved analytical previews. The shared typed renderer supports bar, line, area, and donut with schema-based recommendations, compact column/axis/legend controls, and partial-data notices. Project schema 23 stores validated configuration against conversation-scoped evidence, execution, source fingerprint, and preview hash. Notebook and Dashboard use of the renderer remains future work. Native WebView2 inspection remains open.

## Phase 8 — analyst-directed multi-step investigations

Phase 8.2 durable plan persistence, Phase 8.3 local planning UI, and Phase 8.4.1 guarded model plan drafts are implemented. A planned investigation gets a dedicated conversation and investigation, inert drafts, accepted immutable revisions, checked earlier-step dependencies, and Rust-enforced limits. Investigate mode creates the objective locally, then can request a disclosed Codex plan suggestion. Ordinary Ask/Analyze remains on the existing path. Planned-step execution and autonomous progression are not implemented.

[The Phase 8 specification](../spec/MULTI_STEP_INVESTIGATIONS.md) and [ADR 0014](../spec/DECISIONS/0014-analyst-directed-multi-step-investigations.md) define analyst authority over an objective and ordered plan. Later phases may add typed planned operations, evidence-driven continuation, and final synthesis. Each model request needs fresh exact disclosure and subscription admission; each operation needs individual approval and explicit Run.

1. **8.1 — design:** Define authority, contracts, lifecycle, bounds, and gates. Complete.
2. **8.2 — durable plan records:** Host-only objectives, inert draft proposal/acceptance/rejection/cancellation, ordered immutable snapshots, dependency checks, recovery, conversation scope, and transactional budgets. Acceptance grants no operation authority. Implemented; focused host lifecycle tests are the gate.
3. **8.3 — planning interface:** Add Investigate alongside Ask/Analyze, with local objective creation, ordered plan editing, draft decisions, historical revisions, cancellation, progress, limits, and actual result navigation. Implemented with synthetic rendered checks; plans remain inert.
4. **8.4.1 — model plan suggestion:** Strict plan envelope, selected evidence/schema context, objective and revision binding, Rust capability and dependency validation, and inert draft persistence with originating turn. Implemented with synthetic response tests; live inference remains unverified.
5. **8.4 — planned operations:** Bind an existing typed proposal and its exact approval to an accepted plan step; claim through the current DuckDB path. Gate on dependencies, source changes, duplicates, cancellation, failure, and recovery.
6. **8.5 — continuation:** Stage pinned result evidence for a fresh disclosed follow-up and accept or reject evidence-driven plan revisions. Gate on citation scope, stale/released evidence, and no automatic inference.
7. **8.6 — synthesis:** Store an evidence-cited advisory draft; require analyst review before completion. Gate on numerical accuracy, provenance, unresolved gaps, and reopening.
8. **8.7 — acceptance:** Verify a multi-step synthetic investigation end to end, then complete manual native inspection and separately authorized live turns if necessary. No autonomous retry or execution.

Phase 8.4.1 provider planning is synthetically verified; live acceptance remains after the outstanding native Phase 7 Chat gate. The host enforces 12 lifetime steps, 16 accepted plan revisions, and 8 claimed provider requests for each dedicated planned investigation; ordinary conversations retain their existing behavior.

## Advancement gates

Only advance after each milestone's tests and acceptance pass. Audit freshness, provider payload binding, unsupported citation rejection, and denial of model-requested mutation/execution are required gates. Existing sandbox and recovery limitations remain visible. Historical ACP research stays in ADR 0012 and the disposable spike; do not resume it without a new task.
