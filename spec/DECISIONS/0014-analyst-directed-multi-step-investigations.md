# ADR 0014: Analyst-directed multi-step investigations

The existing workflow and records retain these semantics. [ADR 0018](0018-ai-native-analytics-workspace.md) adopts native planning and tool activity for new agent runs once accepted.

Accepted-for-design [ADR 0015](0015-chat-experience-polish-authorization.md) may reduce repeat disclosure dialogs only for an explicitly bounded conversation scope once implemented. It does not change this decision's investigation/revision/step ownership, separate operation approval and Run, request budgets, or historical provenance; current per-turn disclosure remains active until verified rollout.

- Status: Accepted for Phase 8; hybrid conversation amendment accepted on 2026-12-08. Phases 8.2–8.4.3 use the original dedicated-conversation interaction. Phases 8.5.1–8.5.2 implement hybrid persistence and authorization; Phase 8.5.3 connects inline Chat. Phase 8.5.4 adds the Plan tool. Phase 8.5.5 completes synthetic integration and security verification. Native and live acceptance remain open.
- Date: 2026-12-08

## Decision

### Hybrid conversation amendment (2026-12-08)

Investigate begins in the **current conversation**. Ask, Analyze, and Investigate are interchangeable composer modes; a mode change does not create or switch conversations, transfer an approval, or change the investigation attached to an earlier turn. A conversation may contain several **historical planned investigations**, but at most one **active planned investigation**. The active investigation is selected explicitly by the host for Investigate commands. Plans, recommendations, approvals, execution results, and eventual synthesis remain in the originating Chat timeline. A Plan tab joins Data Explorer and Audit in the existing right panel for persistent progress, step navigation, revision history, and management; it is a view of the same durable records, not a second plan store. The inline Plan and host activity Task/Trace patterns remain the contextual source of turn-level decisions and events. [The Phase 8 specification](../MULTI_STEP_INVESTIGATIONS.md) defines the migration and authorization gates.

The existing `conversations.investigation_id` stays as the legacy/default owner for ordinary Ask/Analyze and older project records. A new, explicit conversation-to-planned-investigation association owns planned investigation membership and active selection. Every planned turn, draft, proposal, recommendation, revision, approval, execution, and evidence reference must resolve to that exact investigation, conversation, originating turn where applicable, and accepted plan revision. Switching composer mode or choosing a historical plan cannot supply that authority. Only planned-purpose claimed model requests consume that investigation's eight-request budget; unrelated Ask/Analyze turns in the same conversation do not. Exact disclosure, single-use grants, source checks, and separate operation approval remain unchanged.

This amends the dedicated-conversation and whole-conversation budget choices below. They were appropriate while `conversation_id` was a unique plan owner, but would make inline Investigate navigation disruptive and charge unrelated Ask/Analyze against a plan's request limit. Existing dedicated conversations are **not merged or rewritten into other chats**. Migration registers their existing investigation as the conversation's active or historical planned investigation according to its durable status, preserves all IDs, turns, plan snapshots, proposals, results, and evidence, and fails closed on ambiguous or inconsistent ownership. The migration does not grant authority or resume work. Schema 28 persistence, schema 29 host authorization checks, and inline Chat routing and the shared Plan inspector are implemented.

### Original Phase 8.2 decision and implemented baseline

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
