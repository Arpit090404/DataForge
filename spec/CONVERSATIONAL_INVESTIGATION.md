# Conversational Data Investigation

**Status:** Guarded Chat sends are enabled on Windows through the installed Codex exec transport after two-turn live acceptance. Phase 7.4.1 provides host-side analytical context assembly, and Phase 7.4.2 exposes it through Chat’s attachment picker. Phase 7.4.3 provides turn-scoped answer citations; analytical tools remain planned. App Server conversation work is paused. [ADR 0013](DECISIONS/0013-conversational-investigation.md) · [Roadmap](../tasks/ROADMAP.md)

## Purpose and scope

An analyst asks questions in a project-scoped conversation linked to an existing investigation. Messages, authorized analytical operations, results, and evidence links remain useful after Codex exits. Conversation does not start an Analytical Audit, inherit an audit disclosure grant, edit Notebook cells, or run Notebook SQL/Python. Local projects, sources, Notebook, typed analytics, evidence, and audit reports remain usable without Codex.

## Implemented offline slice

SQLite schema 16 stores a project-scoped conversation list and ordered messages and turns. All offline conversations link to one investigation created on demand in the project. Deleting a conversation removes its messages and turns after confirmation and preserves the investigation. The host accepts up to 200 conversations per project and 200 messages per conversation. Titles are limited to 120 UTF-8 bytes and messages to 16 KiB.

The composer saves a user message and its `local_only` turn in one transaction. A retry with the same message UUID and body returns the existing message. A `local_only` turn records a local save and carries no provider submission. The typed record also reserves statuses for subsequent provider lifecycle work. The app remembers the last selected conversation per project on this device. Saved messages survive restart and can be read after opening the project. Unsaved composer text stays in memory while switching views or conversations within the open project.

## Durable records for provider integration

Each turn starts a fresh ephemeral Codex exec process outside the project. The host previews up to 48 KiB of exact Markdown containing the new question, explicitly selected analytical evidence, and the recent saved messages that fit. The analyst can omit history. A five-minute single-use grant binds the outbound Markdown, selection revision, pinned projections, project, conversation, model, account, and harness. Chat and Audit share one provider slot. The host repeats the native subscription admission immediately before dispatch.

The host saves the question and then runs the managed subprocess. A successful CLI terminal event and exit permit one atomic assistant publication. Stop cancels the process tree and prevents a late answer from being published. Reopening preserves saved messages and records unfinished outcomes without resending them. Legacy App Server bindings remain unused.

- The Rust host owns a conversation ID, project and investigation IDs, title, created/updated times, archived state, and an optional provider binding. One investigation may have multiple conversations; a conversation belongs to exactly one investigation. The existing investigation record remains authoritative for objective, steps, executions, evidence, and audit links.
- Store ordered user messages, terminal assistant answers, explicit evidence links, and bounded operation/approval summaries in project SQLite. Every message and turn has a stable app ID, schema version, timestamps, status, and an ordering key. Persist the submitted user text before transmission. Chat shows a waiting state until a successful CLI terminal result and the durable commit. Avoid raw provider traces, hidden reasoning, credentials, and unbounded tool payloads in project records or logs.
- On reopen, mark unfinished turns interrupted or outcome-unknown and retain the last committed answer. A new send requires a fresh disclosure.

## Conversation and disclosure flow

1. The analyst selects a conversation and types a question. The host previews the exact bounded Markdown. By default it contains recent saved messages and the new question. When analytical records are selected through the host interface, it also contains their bounded projections and limitations.
2. Show the recipient, model, exact context, and trusted-harness and spending disclosures. Bind approval to the one payload and confirm automatic credit reload is off. Recheck the transcript and subscription before launch.
3. The host launches guarded Codex exec, waits for a verified terminal result, and publishes ordinary assistant Markdown. Cancellation uses the shared process manager. No project tools are exposed in this slice.
4. The host resolves bracketed `[EV-chat-<64 lowercase hex characters>]` references against the projections pinned for that exact turn before publishing the assistant message. The completed message returns only those turn-scoped classifications; unsupported IDs appear visibly unsupported in Chat. Verified citations use the Base UI Button and HoverCard pattern to show the historical pinned projection and separately report the source's current status. Missing or released material retains its historical preview and an unavailable label. A conversation answer is distinct from audit and analyst-authored findings.

## Phase 7.4.1 analytical context

The local-user `get_conversation_context_v1` and `set_conversation_context_v1` commands read and replace one conversation's ordered selection. Each selection contains a `kind` and a canonical UUID `id`. The supported selections are `dataset` (registration ID), `notebook_cell` (cell ID), `retained_output` (Notebook execution ID), and `analytical_result` (named result ID or recorded rows/group execution ID). A conversation starts with an empty selection. The host accepts up to eight distinct records and resolves only the selected records in the active project. Missing records produce explicit limitations. Dataset context uses registration metadata and matching cached schema. Cells contribute their saved revision. Retained outputs and named results supply bounded text or table previews where available. An execution with no retained rows contributes recorded provenance and limitations. Context preparation does not replay an operation or load a raw dataset for rows.

The new message takes priority. Evidence can use up to 24 KiB, divided evenly among selections. If a record exceeds its share, the preview carries its ID and a limitation announcing the omitted content. The remaining budget fits the newest contiguous suffix of saved messages, with an explicit notice when history is truncated. Omitting history leaves the selected records in the disclosure. Text and metadata from project records are quoted as data in the Markdown.

Schema 18 stores conversation selections and per-turn evidence snapshots. Stable `EV-chat-` IDs identify the typed record and its exact bounded projection. The host reassembles and compares the context when claiming the grant. It stores the approved snapshots in the same transaction as the running turn and user message. `get_conversation_turn_evidence_v1` reads the saved projections for that conversation and turn even after an edit, source change, or local output cleanup. Deleting the conversation removes its selections and snapshots. If a dispatch has an uncertain outcome, the pins describe the approved material and the turn retains its existing outcome status. Phase 7.4.3 adds `current_status` and a current Notebook location where available to each scoped evidence read while retaining the pinned `evidence_id`, `selection`, and `snapshot` fields; citation links are classified from the saved answer and those turn pins without a new table.

The resolver rechecks file metadata and rehashes selected or referenced sources up to 8 MiB. Larger matching files have an explicit fingerprint verification limitation. Retained output reads are capped at 32 KiB per blob and table previews at 12 rows. Oversized, partial, or unsupported output is marked in the disclosure. The host excludes source paths from provenance and leaves image bytes and execution diagnostics out of retained-output projections.

## Phase 7.4.2 attachment picker

The composer’s plus menu opens **Attach context**. Search covers registered datasets, saved Notebook cells, retained outputs, and session results. `list_conversation_context_options_v1` searches labels and metadata without loading source content. It returns at most 100 matches and indicates when a narrower search is needed. `get_conversation_context_state_v1` restores saved selections and their current notices for the active conversation. The composer shows removable chips and the picker shows the host’s selection limit. Missing items remain removable.

The disclosure’s exact Markdown remains the authority for what Codex receives. Its source list uses notices from the projections assembled for that preview, including request-budget truncation. Attachment edits require a fresh disclosure. Choosing **Omit saved messages** keeps the explicitly selected analytical records.

## Phase 7.4.4 evidence-backed conversation acceptance

The host and UI citation implementation is complete through Phase 7.4.3; this phase is an open verification gate. Use a non-sensitive project fixture to check the complete flow: select each supported context kind, inspect exact disclosure and limitations, authorize a turn, receive an answer that uses the disclosed facts and valid turn-scoped citations, then reopen the project and inspect the verbatim answer and historical pins. A follow-up turn must use saved conversation context without silently inheriting a prior grant. Check that stale, missing, released, and truncated evidence remains labeled and that source navigation preserves Notebook state where applicable.

Exercise negative cases for changed selections or projections after preview, expired or forged grants, unsupported and cross-turn citation IDs, failed or cancelled turns, late publication, and provider attempts to request tools or mutations. Verify that unsupported references stay visible without becoming verified evidence. Complete native Windows WebView2 interaction and keyboard checks for the picker, disclosure, citation card, source navigation, and reopen flow. The existing synthetic tests and browser fixture cover portions of this gate; they do not establish a live evidence-backed provider answer or native interaction. Any live cloud fixture needs separate authorization and fresh subscription admission under ADR 0003.

## Analytical tools and approval

### Phase 7.5.1 typed analytical proposals

The Rust host accepts a bounded synthetic model response shaped as `{"schema_version":1,"dataset_id":"<registered UUID>","request":<existing AnalyticsRequest>}`. The request uses only the existing `rows` and `group` kinds and their typed filters, sort fields, grouping, aggregations, limit, and offset. Unknown fields, versions, operations, and invalid parameters are rejected. The selected dataset must have been pinned as evidence for the originating provider turn. The host rechecks the registered source fingerprint, scans its schema without creating a DuckDB representation, and uses the existing typed query compiler to validate columns and parameter types. Responses are capped at 16 KiB and eight distinct proposals per turn.

Project SQLite schema 19 stores the host-generated proposal ID, originating conversation and turn, linked investigation ID, dataset ID and fingerprint, exact typed request, and creation time. A proposal is inert: it creates no plan step, authorization, representation, execution, result, or evidence record. Investigation-step creation and authorization remain a separate analyst action in a later phase. This host-only proposal path is verified with synthetic responses; no provider tool catalog, Chat send behavior, or UI approval flow is enabled by Phase 7.5.1. Phase 7.4.4 live evidence-backed conversation acceptance remains open.

### Phase 7.5.2 analyst proposal decision

Chat lists persisted proposals under their originating assistant turn using the Base UI Confirmation composition (`Item` and `Button`). The analyst can review the dataset, source revision, typed filters, grouping, aggregations, sorting, and output bounds, then approve or reject one proposal. Project schema 20 persists `pending`, `approved`, `rejected`, or `invalidated` with the decision timestamp and a SHA-256 binding of proposal ID, conversation, turn, investigation, dataset, pinned source fingerprint, and exact stored request. The decision command requires the displayed binding and the selected conversation and turn. A second decision fails. Changed proposal bytes or an unavailable or changed source invalidate pending or approved proposals on read; an approval revalidates the typed request before persistence. Rejection remains a historical decision.

Approval is a record of analyst intent only. It does not call investigation-step authorization, create an executable step, run DuckDB, attach evidence, or resume a provider turn. The future execution phase must make a fresh, explicit step authorization and recheck the proposal binding and source revision at claim time. Phase 7.5.2 is verified with synthetic proposals; model-generated proposal transport remains disconnected.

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
