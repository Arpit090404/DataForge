# ADR 0013: Persistent conversational investigation through trusted Codex exec

- Status: Guarded Chat sends are enabled on Windows after the two-turn synthetic live acceptance passed. Chat uses the installed Codex CLI's single-shot exec transport. App Server conversation and notification compatibility work is paused. Phases 7.5.1–7.5.2 store and display validated, inert typed analytical proposals with persisted analyst decisions from synthetic responses; model-facing tools and execution remain planned. Phase 7.4.4 live evidence-backed acceptance remains open.
- Date: 2026-12-05

## Decision

Use project-owned, durable conversations linked to existing investigations. The Rust host owns messages, turns, grants, approved analytical requests, evidence links, and publication. An authorized Chat turn uses the same guarded `codex exec --json` launch and managed subprocess as Analytical Audit. Chat passes ordinary text through the shared terminal reader. Analytical Audit continues to require its advisory output schema and evidence validation under ADRs 0003 and 0012.

Follow the trusted Bring Your Own Harness decision: Codex owns login and cloud inference, runs as the analyst's local user, and may read beyond the disclosed payload. Launch from scratch with the most restrictive supported effective configuration and a small environment, and disclose the remaining same-user access. Do not introduce a custom OAuth broker, embedded model runtime, ACP adapter, general agent orchestrator, or claim strict OS isolation. Reuse ADR 0003's native ChatGPT subscription preflight and per-request spending policy, but issue separate conversation grants and fresh admission for every provider turn and outbound tool result. The existing audit grant never authorizes a conversation.

Conversation may read host-supplied, bounded records and propose application-defined typed DuckDB operations. Host code validates every tool request and result against the active project, investigation, grant, source version, and explicit analyst approval. Store the exact authorized operation in the existing investigation-step path; claim and execute through the existing analytical engine. The provider has no DataForge interface for arbitrary SQL/Python, Notebook execution or edits, audit initiation, filesystem access, or result publication. This limits DataForge tools, not Codex's own same-user capabilities. Do not describe a Codex approval event or prompt instruction as host enforcement.

Publish answers and evidence links only after the matching terminal turn and host citation validation. Phase 7.4.3 classifies bracketed evidence IDs against projections pinned for the same turn inside the answer publication transaction. Saved answer text and immutable pins determine links on reopen; unsupported IDs remain visible as unsupported claims. Chat reads historical pins through a conversation-scoped command and compares current source status without replacing the disclosed snapshot. Persist local status before provider effects, keep provisional stream text out of durable answers, reject duplicate/late events, and expose uncertain outcomes after process loss. `turn/interrupt` acknowledgement is a request; terminal status is separate. Reopening never silently resends a question, repeats an approved operation, or assumes Codex history is complete. The complete workflow and verification gates are in [CONVERSATIONAL_INVESTIGATION.md](../CONVERSATIONAL_INVESTIGATION.md).

## Chat exec policy

Each turn uses a fresh ephemeral subprocess. The host builds up to 48 KiB of Markdown containing the new message and a contiguous suffix of the most recent saved messages that fit. The analyst may omit history. The dialog presents the exact Markdown sent to Codex. The grant binds that payload, the model, and provider identity. Before dispatch, the host rechecks the subscription and verifies the disclosure against the current transcript inside the transaction that saves the question.

Phase 7.4.1 reserves space for the new question and up to 24 KiB for explicitly selected project records before filling the remainder with history. Selections belong to one conversation. The grant binds its selection revision and the bounded projections. The host verifies both at claim and pins the disclosed projections with the running turn. Evidence IDs identify the disclosed projection, so historical turns can be inspected after their backing records change or are removed. Context assembly reads existing records and retained outputs. It never replays an analytical operation.

Publish one assistant message only after the successful CLI terminal event and exit. Cancellation stops the process tree and prevents a late answer from being published. A missing or unverified result leaves the saved question and an uncertain turn. Chat provides no tool catalog. The reader rejects tool items or unsupported structured moderation if they appear. The CLI projects assistant items to text, so Chat does not receive the separate App Server moderation notification or claim equivalent metadata visibility.

Live acceptance for ordinary Chat answers checks the requested facts and use of saved context. Formatting that preserves the meaning is acceptable. For the synthetic follow-up, `QUILL-17: 36` establishes the expected label and numeric result. Persist the provider's reply verbatim. Analytical operations and audit replies retain their typed contracts, schema validation, and evidence checks.

The accepted live turns took 21.66 s and 23.22 s through persistence. Profiling preparation and admission is a future optimization. Keep the fresh admission and exact disclosure checks. [Live acceptance measurements](../../progress.md#guarded-codex-exec-chat)

## Paused App Server notification policy

Classify the incoming JSON-RPC envelope before dispatch. Frames with a method and request ID are server requests. DataForge's text-only adapter rejects them without approving or executing work. Replies match the outstanding request. Notifications are handled separately according to their documented effect and scope.

- Subscribe selectively. Request opt-out for read-state, name, and section notifications and tolerate their display payloads when they still arrive for the attached thread. Consume account and turn usage in their respective scopes. Display notices grant no authority.
- Correlate the accepted turn ID and validate its terminal status. Deltas indicate progress. Codex's terminal assistant item supplies the answer and must agree with any observed final-item or moderation target ID. For an empty unloaded terminal view, read one full turn through `thread/turns/list` and verify the same completed turn and submitted input. Resume retains the existing history digest, scopes startup notices to the requested thread, and accepts usage for the last validated turn. Tool items, unexpected queue or settings changes, account changes, and unrecognized methods fail closed.
- The pinned Codex runtime uses `turn/moderationMetadata` for first-party presentation and also reads its nested `final_answer_moderation` decision. Accept the documented inline hint and explicit no-action decisions for the validated final item. Hold publication for unknown, malformed, blocked, replaced, or annotated content. Validate structured item moderation on observed assistant items, the authoritative result, and resume history. Chat displays a waiting state while deltas arrive. Answer text reaches the display after matching terminal validation and its durable commit.

T3 Code separates request handlers from notification handlers, continues after unsupported notifications, and opts out of unused diff notifications. DataForge adopts the envelope separation and redacted diagnostics. Its guarded text-only session accepts harmless additions to reviewed informational payloads and rejects unreviewed methods. Known failure diagnostics contain a fixed method label and category. Unknown method names produce a bounded fingerprint. Provider payloads and request IDs stay out of these diagnostics. [T3 Code client](https://github.com/pingdotgg/t3code/blob/main/packages/effect-codex-app-server/src/client.ts) · [T3 Code provider notes](https://github.com/pingdotgg/t3code/blob/main/docs/internals/providers.md)

## Why this choice

Codex exec gives Chat a bounded, previewable request and a terminal response through an established subscription path. DataForge supplies continuity from its own transcript. App Server supports native provider threads, but the live moderation notification remained incompatible with the guarded adapter. Its prototype and stored bindings are retained while conversation launches use exec.

## Verification for any future App Server work

Pin and probe the installed Codex/App Server protocol on supported Windows versions. Confirm effective subscription routing, restrictive configuration, tool catalog and built-in capability limits, streaming/terminal ordering, approval request behavior, cancellation and process cleanup, resume after restart, and account changes. In particular, an empty dynamic-tool list or read-only profile does not prove that Codex built-ins are absent. If the supported client cannot enforce a narrower provider capability set, the product must disclose the trusted-harness access and keep host tools independently guarded; if the risk exceeds the approved BYOH policy, block provider turns rather than claim isolation. Any live cloud probe needs separate authorization and non-sensitive fixtures.

## Consequences

Schema 17's App Server binding table remains for existing projects. Chat exec does not read or update those bindings. Existing messages and past outcomes remain local. Grants expire in memory. Phase 7.4.3 derives citation links from saved answer text and schema 18 turn pins, so it requires no new migration. Existing investigation evidence still identifies successful executions. Code revisions or audit observations will use separate stable references. Strict filesystem isolation, local AI, and broader provider support remain separate decisions.

## References

- [ADR 0003](0003-agent-integration.md), [ADR 0007](0007-data-disclosure.md), [ADR 0012](0012-investigation-lifecycle.md)
- [Codex App Server 0.172.0 protocol](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/app-server/README.md), [runtime notification definitions](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/app-server-protocol/src/protocol/common.rs), [Responses moderation mapping](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/core/src/session/turn.rs)
- [T3 Code orchestration model](https://github.com/pingdotgg/t3code/blob/main/docs/orchestration-v2/README.md)
