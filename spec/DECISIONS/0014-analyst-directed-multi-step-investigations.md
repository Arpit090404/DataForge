# ADR 0014: Analyst-directed multi-step investigations

- Status: Proposed for Phase 8; not implemented.
- Date: 2026-12-08

## Decision

Extend the existing project-owned investigation and its linked conversation with versioned, analyst-accepted plans and checked earlier-step dependencies. Codex exec may suggest a plan, a typed `rows`/`group` operation, a revision, or a final interpretation, but it cannot accept a plan, approve or run an operation, request the next model turn, or complete an investigation. Every provider turn receives its own exact disclosure and fresh ADR 0003 admission; every operation retains the separate Phase 7.5 approval and Run path. The Rust host owns revisions, limits, transitions, citations, and recovery. [Phase 8 specification](../MULTI_STEP_INVESTIGATIONS.md) defines the contract and gates.

This deliberately makes the investigation's durable plan and evidence authoritative rather than provider chat history or an autonomous loop. Existing `plan_steps`, objective revisions, typed DuckDB executions, stable evidence, and saved result views supply the operational record. A migration adds immutable whole-plan revision identity and dependency checks, and extends proposal claim to an existing plan step; ordinary Ask/Analyze keeps its current create-on-Run path. In an investigation explicitly opted into Phase 8, step and provider-request budgets apply across all linked entry paths, including ordinary Chat turns. Opt-in is denied if existing steps exceed the Phase 8 budget; other investigations retain current limits and behavior.

## Considered options

- A new agent framework or provider-managed task graph would split authority from the Rust investigation record and could make replay, approval, and recovery ambiguous.
- Automatic next-turn inference or result delivery would bypass per-request disclosure and spending checks.
- Treating plan acceptance as authorization for all operations would weaken exact source, parameter, and conversation binding.
- Representing every interpretive thought as a plan step would require a second completion model and imply access to provider-private reasoning. Phase 8 steps remain bounded analytical intents; synthesis is separate.

## Consequences

The workflow advances through explicit analyst decisions and can stop at any step. A model suggestion can remain inert indefinitely. Revised plans and stale sources invalidate unused grants and approvals without altering historical answers, executions, or evidence. The UI may show progress using the existing Trace foundation, but only from recorded host events. Phase 7 Ask/Analyze and the current Chat design remain available. App Server, ACP, arbitrary SQL/Python, autonomous operation execution, automatic provider retries, and provider result push remain outside this decision.
