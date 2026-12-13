# Phase 9 — Chat Experience Polish

**Status:** Design proposal only. Phase 7 and 8 disclosure, admission, and operation approvals remain active. Complete Phase 8.7 acceptance before enabling the new authorization path. Notebook 2.0 follows this phase.

## Purpose

Make a long analytical conversation easier to continue while retaining project ownership, bounded provider input, turn-pinned evidence, and explicit control of inference and execution. ChatGPT's reusable project sources and file references are interaction references, not a permission model for DataForge. T3 Code's compact composer and expandable activity summaries are interaction references, not a provider architecture or authority source. [ChatGPT Projects](https://help.openai.com/en/articles/10169521-projects-in-chatgpt), [ChatGPT Library](https://help.openai.com/en/articles/20001052-using-library-to-manage-files-in-chatgpt), [T3 Code composer](https://github.com/pingdotgg/t3code/blob/main/docs/user/composer.md), [T3 Code activity log](https://github.com/pingdotgg/t3code/blob/main/docs/user/activity-log.md).

## Current contract and friction

- `set_conversation_context_v1` saves up to eight ordered selections in one conversation. A successful provider claim or local note pins their bounded projections and clears the selection. Repeatedly using the same dataset or result therefore requires attaching it again. The cleared selection and saved turn pins serve different purposes; neither grants future disclosure.
- `conversation_provider` keeps a five-minute, single-use grant in memory for the exact Markdown, model, account, conversation, and selected evidence. The host compares the payload and projections at claim. Each Chat turn opens exact disclosure and runs fresh subscription admission. Plans add exact investigation, revision, step, and purpose binding.
- Approval of a typed operation is a separate exact decision. Run is another analyst action and rechecks source and plan state. Result data is local until explicitly selected for a later provider turn. Audit scope and disclosure grants remain separate.

## Proposed interaction

### Persistent conversation context

The analyst explicitly adds, removes, pauses, or reorders project records in a persistent **Conversation context** list. It is visible from Chat and remains after a send, local note, restart, or mode switch. A transient **For this message** list can add records for one turn without changing the persistent list. Neither list automatically includes every project source. The composer shows compact context chips and a clear way to inspect the full list and source status. Removing an item affects future turns only.

Every provider request still resolves a bounded projection from the exact ordered selection, applies the existing count/byte limits, and pins that projection to the claimed turn. The host compares source fingerprint, selected record version, projection hash, and context revision at claim. Changed, released, missing, or newly enlarged content cannot silently enter a previously authorized scope. Retain the selection with a visible stale/blocked state and ask the analyst to renew data exposure or remove it. Old pins and citations remain immutable.

### Scoped conversation authorization

The analyst may explicitly create a revocable, short-lived conversation authorization for a named provider account, harness, model or approved model set, project, conversation, allowed request purposes, one active planned investigation where relevant, bounded selected source IDs and versions, history policy, data classes, maximum requests, and expiry. Present the scope, trusted same-user harness access, charging risk, and auto-reload attestation before saving it. A visible status/control lets the analyst inspect, pause, revoke, or renew it. A send click still initiates each model request; this grant never creates automatic inference.

For each send, the Rust host builds the exact payload and a per-turn manifest and checks it against the active authorization immediately before launch. The manifest remains inspectable from the turn, even when no modal is needed. A new source/result, changed source projection, broader history, different provider/account/model/harness, changed purpose or investigation, expired grant, or exhausted request cap requires a fresh explicit review. A prompt typed by the analyst is an intentional send, but automatic history and host-selected records must stay within the granted envelope. The grant cannot authorize Audit, another conversation, or another investigation. Revocation blocks future sends and cannot retract already transmitted bytes.

The current exact-payload dialog remains the fallback until the proposed authorization is formally accepted and proven. Any standing grant replaces repeated confirmation **only inside its displayed scope**. Its persisted consent record and each single-use per-turn claim are distinct; the latter binds the final payload hash and source snapshots. Do not infer consent from merely opening a conversation, selecting a mode, attaching a dataset, or having an active provider session.

### Exposure, execution, and spending

Adding an item to persistent context is local selection, not provider exposure permission. First disclosure of that item's data, or exposure of a changed or broader projection, needs its own explicit authorization expansion. A source change never silently inherits an older data grant. The analyst can approve a bounded schema without approving rows or result cells. The full typed analytical request remains in inline Chat for Reject/Approve. That exact approval still grants no execution; explicit Run, host claim, source/dependency checks, cancellation, and duplicate-run denial remain mandatory. Plan may reflect the decision but cannot turn conversation consent into operation approval.

Subscription admission runs silently **on every send** against the current account, native route, usage buckets, and purchased-credit rules in ADR 0003. No cached admission, hidden paid fallback, automatic retry, or automatic reload. A denied or unavailable check produces a specific visible block reason. A standing authorization records an explicit, time-limited auto-reload attestation; the security review must decide its renewal interval before implementation. This is a proposed change to the current per-turn attestation, not an already approved shortcut. Keep the one-active-review provider slot and existing request budgets.

### Stable references and message lifecycle

Reserve a typed, project-scoped resource reference for future `@` completion: resource kind, immutable ID, optional pinned version/execution ID, display label, and availability. Resolve IDs in the host; renaming changes the label, not identity. A mention token is a reference, never permission to read, disclose, run, or publish the resource. The composer must distinguish a mention from a selected disclosure projection and request authorization when a mention would add new data. No filesystem path or raw source content is embedded by autocomplete. Historical messages retain the referenced ID and display label at send time and report unavailable targets honestly.

Show one consistent lifecycle for local notes, queued/prepared sends, awaiting authorization/admission, running, completed, cancelled, failed, interrupted, and outcome-unknown turns. State changes come from durable host events; cancellation and reopening never fabricate completion or resend a turn. Keep in-progress provider text provisional until terminal publication. Trace may summarize genuine host checkpoints and an explicitly exposed, provider-supported reasoning **summary** if its provenance, terminal correlation, and privacy behavior are verified. Never reconstruct private chain of thought from deltas or generate a plausible-looking summary. If Codex exec does not expose such a safe summary, show only host activity.

### Plan and motion

Refine the existing Plan tab within the current tab system: compact step states and result popover, exact Chat approval link, actual Run/progress state, next eligible action, historical read-only revisions, and no duplicate action surfaces. Shared motion should use current tokens and reduced-motion preferences for Chat entry, Trace state transitions, disclosure, result popovers, and tool switching. Motion cannot imply that a request was sent, approved, or completed before the host records it. Avoid redesigning the shell.

## Persistence and migration design

ADR 0015 proposes a new schema migration rather than changing schema 18 turn pins or interpreting old draft selections as standing permission. Add versioned conversation-context membership and authorization records keyed by project and conversation, with explicit status, scope JSON validated by the host, revision, timestamps, expiration, revocation, request cap, and attestation. Store only necessary identity, scope, hashes, and audit metadata; no credentials, raw payload duplication, or secret-bearing logs. Per-turn records retain authorization ID/revision, exact payload hash, selected context revision, immutable pins, purpose/investigation/revision binding, and admission outcome. Host claim must check all of these transactionally and consume one request allowance once. Provider dispatch failure and uncertain outcomes must preserve the existing non-retry policy.

Existing conversations migrate with **no standing authorization**. Preserve schema 18 unsent selections as explicit pending, one-turn context until the analyst opts them into persistent context. Preserve every historical pin, citation, grant outcome, proposal, execution, plan, recommendation, and synthesis. Existing dedicated investigations retain their owners. Fail closed on ambiguous ownership, malformed scope, unsupported versions, or migration interruption; rollback leaves prior data readable under the old path.

## Acceptance gates

1. Accept or revise ADR 0015 and its change to ADRs 0003, 0007, 0013, and 0014 before enabling a standing grant. Define the attestation expiry, maximum request count, history policy, and allowed data classes explicitly.
2. Migration and reopen preserve existing selections, turns, pins, citations, dedicated investigations, and approval history, with no inferred authorization.
3. Host tests deny expired, revoked, foreign, stale, enlarged, changed-account/model/route, changed-investigation/revision, unsupported-purpose, cap-exhausted, forged, and duplicated claims. Revocation races with claim fail closed. New data exposure and exact operation approval remain separately testable.
4. Every provider request performs a fresh silent subscription admission. Credit or usage denial blocks dispatch and produces no consumed grant or automatic retry. Spending policy and investigation budgets remain independent.
5. Rendered and native WebView2 checks cover persistent context edits, disclosure expansion, grant inspect/revoke/renew, `@` identity resolution, message states, keyboard/reduced-motion behavior, Plan synchronization, cancellation/reopen, and historical provenance. Use synthetic responses before any separately authorized live acceptance.
