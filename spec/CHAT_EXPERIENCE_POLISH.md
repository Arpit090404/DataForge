# Phase 9 — Chat Experience Polish

**Status:** ADR 0015's design defaults are accepted. H1's host-only persistent-context foundation is implemented in schema 31; scoped grants, provider use of persistent selections, and frontend management remain pending. Phase 7 and 8 disclosure, admission, and operation approvals remain active. Complete Phase 8.7 acceptance before enabling the new authorization path. Notebook 2.0 follows this phase.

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

The analyst may explicitly create a revocable conversation authorization for one project session and conversation, named provider account and native route, harness/binary/effective configuration, exact model/effort/tier, allowed request purposes, one active planned investigation where relevant, bounded selected source IDs and revisions, projection classes, and history policy. Its maximum lifetime is **8 hours** and its maximum allowance is **20 claimed model requests**; the analyst may choose lower values. Present the scope, trusted same-user harness access, charging risk, and auto-reload attestation before saving it. A visible status/control lets the analyst inspect, revoke, or renew it. A send click still initiates each model request; this grant never creates automatic inference. Renewal creates a new reviewed grant and does not reset investigation limits.

For each send, the Rust host builds the exact payload and a per-turn manifest and checks it against the active authorization immediately before launch. The manifest remains inspectable from the turn, even when no modal is needed. A new source/result, changed source projection, broader history, different provider/account/model/harness, changed purpose or investigation, expired grant, or exhausted request cap requires a fresh explicit review. A prompt typed by the analyst is an intentional send, but automatic history and host-selected records must stay within the granted envelope. The grant cannot authorize Audit, another conversation, or another investigation. Revocation blocks future sends and cannot retract already transmitted bytes.

The current exact-payload dialog remains active until the accepted authorization design is implemented and proven; afterward it remains the fallback for a one-turn exact disclosure. A standing grant replaces repeated confirmation **only inside its displayed scope**. Its persisted consent record and each single-use per-turn claim are distinct; the latter binds the final bounded payload snapshot and hash, source snapshots, and exact turn. Do not infer consent from merely opening a conversation, selecting a mode, attaching a dataset, or having an active provider session.

### Exposure, execution, and spending

Adding an item to persistent context is local selection, not provider exposure permission. First disclosure of that item's data, or exposure of a changed or broader projection, needs its own explicit authorization expansion. A source change never silently inherits an older data grant. The analyst can approve a bounded schema without approving rows or result cells. The full typed analytical request remains in inline Chat for Reject/Approve. That exact approval still grants no execution; explicit Run, host claim, source/dependency checks, cancellation, and duplicate-run denial remain mandatory. Plan may reflect the decision but cannot turn conversation consent into operation approval.

Subscription admission runs silently **before every dispatch** against the current account, native route, usage buckets, and purchased-credit rules in ADR 0003. No cached admission, hidden paid fallback, automatic retry, or automatic reload. A denied or unavailable check produces a specific visible block reason and no grant claim. The analyst renews the auto-reload attestation on each new grant and whenever its validity cannot be established. The host records the attestation but cannot verify an external setting that changes without notice; the residual spending risk remains disclosed. Keep the one-active-review provider slot. The 20-claim grant cap is additional to investigation-specific request limits, including the Phase 8 eight-request budget.

### Stable references and message lifecycle

Reserve a typed, project-scoped resource reference for future `@` completion: resource kind, immutable ID, optional pinned version/execution ID, display label, and availability. Resolve IDs in the host; renaming changes the label, not identity. A mention token is a reference, never permission to read, disclose, run, or publish the resource. The composer must distinguish a mention from a selected disclosure projection and request authorization when a mention would add new data. No filesystem path or raw source content is embedded by autocomplete. Historical messages retain the referenced ID and display label at send time and report unavailable targets honestly.

Show one consistent lifecycle for local notes, queued/prepared sends, awaiting authorization/admission, running, completed, cancelled, failed, interrupted, and outcome-unknown turns. State changes come from durable host events; cancellation and reopening never fabricate completion or resend a turn. Keep in-progress provider text provisional until terminal publication. Trace may summarize genuine host checkpoints and an explicitly exposed, provider-supported reasoning **summary** if its provenance, terminal correlation, and privacy behavior are verified. Never reconstruct private chain of thought from deltas or generate a plausible-looking summary. If Codex exec does not expose such a safe summary, show only host activity.

### Plan and motion

Refine the existing Plan tab within the current tab system: compact step states and result popover, exact Chat approval link, actual Run/progress state, next eligible action, historical read-only revisions, and no duplicate action surfaces. Shared motion should use current tokens and reduced-motion preferences for Chat entry, Trace state transitions, disclosure, result popovers, and tool switching. Motion cannot imply that a request was sent, approved, or completed before the host records it. Avoid redesigning the shell.

## Persistence and migration design

ADR 0015 requires a new schema migration rather than changing schema 18 turn pins or interpreting old draft selections as standing permission. Add versioned conversation-context membership and authorization records keyed by project and conversation. Context persists independently of a grant. A grant stores reviewed scope/digest, session identity, status, creation/expiry, at-most-20 claim count, attestation, revocation reason/time, and optional superseding ID. Per-turn records retain authorization ID/revision, exact bounded outbound payload snapshot/hash, selected context revision, immutable pins, purpose/investigation/revision/step binding, and admission outcome. Store no credentials, unbounded payloads, or secret-bearing logs. Host claim transactionally rechecks scope, session, source versions, and the applicable grant and investigation budgets. A committed claim consumes one allowance even if dispatch later fails or is uncertain; no automatic refund or replay.

Existing conversations migrate with **no standing authorization**. Preserve schema 18 unsent selections as explicit pending, one-turn context until the analyst opts them into persistent context. Preserve every historical pin, citation, grant outcome, proposal, execution, plan, recommendation, and synthesis. Existing dedicated investigations retain their owners. Grant records persist for audit, but grant usability ends on project closure, app restart, explicit revocation, relevant provider/configuration changes, expiry, or cap exhaustion. A new app session rejects old session identities even if a crash prevented a revocation write; startup reconciliation records the reason. Project close invalidates the in-memory session before optional persistence. Fail closed on ambiguous ownership, malformed scope, unsupported versions, or migration interruption; rollback leaves prior data readable under the old path.

## Implementation slices

| Slice | Owner | Small deliverable and proof |
| --- | --- | --- |
| H1 — host foundation implemented | Rust host | Schema 31 keeps persistent selections separate from schema 18 one-turn attachments and pins. Host list/add/remove/resolve commands use stable typed IDs, revision checks, and current/missing/changed/stale status. Focused migration, reopen, isolation, and disclosure-separation tests pass. Frontend use and provider inclusion remain pending. |
| H2 | Rust host | Grant table, exact validated scope, 8-hour/20-claim ceilings, attestation and session identity. Test forged/foreign scope, expiry, cap, and no migrated authority. |
| H3 | Rust host | Project-close, restart reconciliation, explicit, superseding, and provider/config-change revocation. Test claim/revoke races and crash before the revocation write. |
| H4 | Rust host | Exact payload snapshot and single-use claim with context/source/purpose/plan checks; consume grant and investigation budgets atomically. Test expanded exposure, changed revisions, duplicate/failed/uncertain claims, and immutable pins. |
| H5 | Rust host | Silent fresh subscription admission immediately before dispatch; verify native route, usage, purchased credits and attestation. Test denial without claim, changed provider/configuration, no retry, and existing provider-slot enforcement. |
| F1 | React frontend | Persistent context manager and separate one-turn additions using host state; show stale/blocked items and keep chips across sends/reopen. Rendered keyboard and narrow-layout fixtures. |
| F2 | React frontend | Explicit grant creation, scope review, status, revoke and renew controls; exact one-turn disclosure fallback and a visible per-turn payload record. Fixtures for expanded exposure, attestation loss, expiry, and denial. |
| F3 | React frontend | Unified message states and Plan/Trace presentation from genuine host events only; preserve inline proposal approval and separate Run. Rendered and reduced-motion fixtures. |
| A1 | Integration | Migration, authorization, concurrency, cancellation/recovery, and native WebView2 acceptance with synthetic data. Live inference requires separate authorization. |

The future combined **Approve & Run analysis** option is outside these slices. Evaluate it against a distinct host contract that persists exact approval and separately claims execution after all existing rechecks. Keep Approve-only and Reject available; if Run cannot start, leave a visible approved/unrun proposal and never retry automatically.

## Acceptance gates

1. Implement and verify accepted ADR 0015 before enabling a standing grant. Enforce the 8-hour and 20-claim ceilings, grant-scoped spending attestation, session revocation, exact history/data envelope, and source revisions in the Rust host. Until then, current per-turn disclosure and attestation remain active.
2. Migration and reopen preserve existing selections, turns, pins, citations, dedicated investigations, and approval history, with no inferred authorization.
3. Host tests deny expired, revoked, foreign, stale, enlarged, changed-account/model/route, changed-investigation/revision, unsupported-purpose, cap-exhausted, forged, and duplicated claims. Revocation races with claim fail closed. New data exposure and exact operation approval remain separately testable.
4. Every provider request performs a fresh silent subscription admission. Credit or usage denial blocks dispatch and produces no consumed grant or automatic retry. Spending policy and investigation budgets remain independent.
5. Rendered and native WebView2 checks cover persistent context edits, disclosure expansion, grant inspect/revoke/renew, `@` identity resolution, message states, keyboard/reduced-motion behavior, Plan synchronization, cancellation/reopen, and historical provenance. Use synthetic responses before any separately authorized live acceptance.
