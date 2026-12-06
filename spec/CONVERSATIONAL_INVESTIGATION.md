# Conversational Data Investigation

**Status:** Guarded Chat sends are enabled on Windows through the installed Codex exec transport after two-turn live acceptance. App Server conversation work is paused. Evidence linking and analytical tools remain planned under [ADR 0013](DECISIONS/0013-conversational-investigation.md) and the [roadmap](../tasks/ROADMAP.md).

## Purpose and scope

An analyst asks questions in a project-scoped conversation linked to an existing investigation. Messages, authorized analytical operations, results, and evidence links remain useful after Codex exits. Conversation does not start an Analytical Audit, inherit an audit disclosure grant, edit Notebook cells, or run Notebook SQL/Python. Local projects, sources, Notebook, typed analytics, evidence, and audit reports remain usable without Codex.

## Implemented offline slice

SQLite schema 16 stores a project-scoped conversation list and ordered messages and turns. All offline conversations link to one investigation created on demand in the project. Deleting a conversation removes its messages and turns after confirmation and preserves the investigation. The host accepts up to 200 conversations per project and 200 messages per conversation. Titles are limited to 120 UTF-8 bytes and messages to 16 KiB.

The composer saves a user message and its `local_only` turn in one transaction. A retry with the same message UUID and body returns the existing message. A `local_only` turn records a local save and carries no provider submission. The typed record also reserves statuses for subsequent provider lifecycle work. The app remembers the last selected conversation per project on this device. Saved messages survive restart and can be read after opening the project. Unsaved composer text stays in memory while switching views or conversations within the open project.

## Durable records for provider integration

Each turn starts a fresh ephemeral Codex exec process outside the project. The host previews the exact Markdown, including the new question and recent saved messages within 48 KiB. The analyst can omit history. A five-minute single-use grant binds the outbound Markdown, project, conversation, model, account, and harness. Chat and Audit share one provider slot. The host repeats the native subscription admission immediately before dispatch.

The host saves the question and then runs the managed subprocess. A successful CLI terminal event and exit permit one atomic assistant publication. Stop cancels the process tree and prevents a late answer from being published. Reopening preserves saved messages and records unfinished outcomes without resending them. Legacy App Server bindings remain unused.

- The Rust host owns a conversation ID, project and investigation IDs, title, created/updated times, archived state, and an optional provider binding. One investigation may have multiple conversations; a conversation belongs to exactly one investigation. The existing investigation record remains authoritative for objective, steps, executions, evidence, and audit links.
- Store ordered user messages, terminal assistant answers, explicit evidence links, and bounded operation/approval summaries in project SQLite. Every message and turn has a stable app ID, schema version, timestamps, status, and an ordering key. Persist the submitted user text before transmission. Chat shows a waiting state until a successful CLI terminal result and the durable commit. Avoid raw provider traces, hidden reasoning, credentials, and unbounded tool payloads in project records or logs.
- On reopen, mark unfinished turns interrupted or outcome-unknown and retain the last committed answer. A new send requires a fresh disclosure.

## Conversation and disclosure flow

1. The analyst selects a conversation and types a question. The host previews its bounded Markdown payload. The current payload includes saved conversation messages and the new question. Project evidence and tools remain planned.
2. Show the recipient, model, exact context, and trusted-harness and spending disclosures. Bind approval to the one payload and confirm automatic credit reload is off. Recheck the transcript and subscription before launch.
3. The host launches guarded Codex exec, waits for a verified terminal result, and publishes ordinary assistant Markdown. Cancellation uses the shared process manager. No project tools are exposed in this slice.
4. The host validates the final answer and cited references against the exact material disclosed or host tool results delivered in that turn. Unsupported references become visibly unsupported claims or are rejected; they never become evidence-backed findings. An answer can link to a saved cell revision, execution, stable named result, audit observation, or investigation evidence when the reference is project-owned and inspectable. Missing/released material stays linked with an unavailable label. A conversation answer is not an audit finding or an analyst-authored investigation finding.

## Analytical tools and approval

The first useful model-facing tool catalog is narrow: read a bounded project record already permitted for this turn; propose a versioned typed rows/group operation; and retrieve a bounded result by stable execution ID. Use the existing Rust host and typed DuckDB request contract. Do not expose free-form SQL, Python, filesystem paths, shell commands, Notebook Run, result publication, audit initiation, or cell mutation as DataForge tools. A small App Server dynamic-tool or local MCP adapter may relay requests to Rust after a pinned-version feasibility check; it must not own project permissions, storage, or execution. Do not build T3 Code's general orchestration graph or a custom Codex harness.

For a proposed operation, Rust validates the versioned request, active project and investigation, dataset identity/fingerprint, limits, and currently available source. The UI shows the exact operation, inputs, expected output bounds, and disclosure implication. The analyst explicitly approves one operation. The host then creates or selects an investigation step through its ordinary local-user interface, stores the exact approved request and source fingerprint through the existing step authorization path, rechecks them at claim time, and executes through the existing Rust/DuckDB path with a fresh execution ID. The pending provider tool call receives a bounded result or a typed denial; it cannot decide its own approval. Denial, expiry, changed input, duplicate request, or cancellation produces no execution. Model text, provider approval prompts, and a prior conversation grant are never execution authority. The first phase can keep the proposal/read tools disabled until this approval path is verified end to end.

Deliver a bounded result page and provenance to the conversation, with a stable execution/evidence ID and explicit `has_more` or unavailable status. For a complete reusable table, use existing named-result publication and retention rules with a separate analyst action; never treat a preview as a complete table. Every result sent back to Codex requires a fresh disclosure check against the current turn grant and exact bytes. A local result remains available if the provider fails.

## Cancellation, trust, and failure

Stop records `cancel_requested` for a dispatched turn and signals the managed Codex process tree. Timeout or provider loss prevents publication and leaves a recoverable uncertain state. Cancellation cannot undo provider processing or usage. Cancellation of an analytical operation uses the existing analytics control separately.

DataForge trusts the analyst's installed Codex as a same-user local process. Scratch launch, restrictive effective configuration, disabled optional integrations where supported, and minimal environment reduce exposure but do not provide strict filesystem or network isolation. Codex built-in tools may remain available even when DataForge exposes no tools; a prompt or denied approval is not a process boundary. The analyst must approve use of the trusted harness with that limitation. If a pinned App Server build cannot meet the chosen launch, account, routing, event, and host-tool constraints, keep conversation unavailable while local features work. Never claim zero extra charges, provider retention control, or provider-enforced access only to the disclosed projection.

## Notebook and workspace integration

The existing Chats rail becomes the project conversation list; Chat center shows durable messages, status, evidence links, and bounded results; the bottom composer sends or stops; the right inspector shows selected evidence and provenance. Selecting a cited cell opens its Notebook and cell without rewriting the source. An analyst may explicitly attach a conversation result or evidence link to a Notebook Result/Text cell through existing trusted local actions, after checking the execution/result identity and retention. An answer is not inserted as executable code. Returning to Chat restores the conversation and Notebook state. Dashboard remains a future view over the same project records.

Use Impeccable for the interaction design and shadcn/Base UI shared controls and tokens for composition under [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md). Provide keyboard and screen-reader access to streamed status, approval, cancellation, citations, and unavailable material. Do not show a send affordance as active until the host flow exists.

## Acceptance evidence required before release

Test migration and reopen, account and project switching, exact payload and grant binding, expired and forged grants, late publication, subprocess cancellation, context bounds, redacted logs, and multi-turn continuity with synthetic CLI output. The Windows live proof uses synthetic content and separately authorized turns to verify the subscription route and persisted reply across fresh exec processes. Future analytical tools also need their own approval, evidence, and source-integrity tests.

Accept ordinary Chat replies when the requested facts are correct and the follow-up uses the saved context. Whitespace that preserves meaning is immaterial. Verify terminal completion and that reopening the project returns the verbatim reply. Keep strict structured-output validation for analytical operations and audits.

## References

- [Codex App Server protocol](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md)
- [T3 Code orchestration lifecycle and Codex probes](https://github.com/pingdotgg/t3code/blob/main/docs/orchestration-v2/README.md)
- [T3 Code Codex provider guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-codex.md)
