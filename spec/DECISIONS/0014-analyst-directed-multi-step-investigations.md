# ADR 0014: Analyst-directed multi-step investigations

- Status: Accepted for Phase 8; Phases 8.2–8.4.3 implemented with synthetic verification. Native and live Phase 8 acceptance remain open.
- Date: 2026-12-08

## Decision

Phase 8.2 creates a dedicated investigation and conversation together. Ordinary Chat conversations currently share a project investigation, so silently opting one of those into Phase 8 would leak plan authority and budgets across unrelated conversations. Conversion of an existing shared investigation is deferred.

Extend the existing project-owned investigation and its linked conversation with versioned, analyst-accepted plans and checked earlier-step dependencies. Codex exec may suggest a plan, a typed `rows`/`group` operation, a revision, or a final interpretation, but it cannot accept a plan, approve or run an operation, request the next model turn, or complete an investigation. Every provider turn receives its own exact disclosure and fresh ADR 0003 admission; every operation retains the separate Phase 7.5 approval and Run path. The Rust host owns revisions, limits, transitions, citations, and recovery. [Phase 8 specification](../MULTI_STEP_INVESTIGATIONS.md) defines the contract and gates.

This makes the investigation's durable plan and evidence authoritative rather than provider chat history or an autonomous loop. Existing `plan_steps`, objective revisions, typed DuckDB executions, stable evidence, and saved result views supply the operational record. Schema 24 adds immutable whole-plan revision identity and checked dependencies; binding proposal claim to an existing plan step remains for a later Phase 8 operation milestone. Ordinary Ask/Analyze keeps its current create-on-Run path. Step and provider-request budgets apply to the dedicated planned investigation and its conversation; other investigations retain their current limits and behavior.

Phase 8.4.1 adds schema 25 draft provenance (`source` and originating turn) and a strict `plan` provider response. The provider can suggest only inert draft steps; the host validates selected current dataset capabilities, ordered dependencies, objective and plan identity, and lifetime limits before saving. Plan acceptance remains separate and grants no operation authority.

Phase 8.4.2 binds typed proposals to existing accepted plan steps and reuses individual approval, Run, DuckDB, evidence, result, cancellation, and recovery. Phase 8.4.3 adds schema 27 durable progress recommendations linked to a single disclosed turn and accepted plan revision. A recommendation can continue an eligible step, suggest an inert revision, or advise conclusion. It must cite a selected current result from a completed step. An optional next typed proposal travels in the same authorized response to avoid another model request. Recommendation acceptance remains inert; linked plan and operation approvals stay separate, and the host rechecks cited evidence before those approvals and execution.

## Considered options

- A new agent framework or provider-managed task graph would split authority from the Rust investigation record and could make replay, approval, and recovery ambiguous.
- Automatic next-turn inference or result delivery would bypass per-request disclosure and spending checks.
- Treating plan acceptance as authorization for all operations would weaken exact source, parameter, and conversation binding.
- Representing every interpretive thought as a plan step would require a second completion model and imply access to provider-private reasoning. Phase 8 steps remain bounded analytical intents; synthesis is separate.

## Consequences

The workflow advances through explicit analyst decisions and can stop at any step. A model suggestion can remain inert indefinitely. Revised plans and stale sources invalidate unused grants and approvals without altering historical answers, executions, or evidence. The UI may show progress using the existing Trace foundation, but only from recorded host events. Phase 7 Ask/Analyze and the current Chat design remain available. App Server, ACP, arbitrary SQL/Python, autonomous operation execution, automatic provider retries, and provider result push remain outside this decision.
