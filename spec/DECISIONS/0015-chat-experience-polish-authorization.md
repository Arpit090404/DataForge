# ADR 0015: Conversation context and scoped authorization

- Status: Proposed for Phase 9; **not active authorization policy**
- Date: 2026-12-13

## Context

ADR 0007 and ADR 0013 require an exact, short-lived, single-use conversation disclosure grant for every provider turn. ADR 0003 requires fresh subscription admission and a per-request auto-reload attestation. Schema 18 clears draft context after a successful claim. ADR 0014 binds planned turns and approvals to exact investigation, revision, and step identities. These controls are working safeguards, but repeated attachment and disclosure dialogs interrupt multi-turn analysis. A UI-only suppression of dialogs would violate the accepted decisions.

## Proposed decision

Introduce explicitly created, persistent conversation context and a bounded, revocable conversation authorization. The analyst reviews its scope before it can cover future sends. The scope binds project, conversation, provider account, harness, permitted model(s), request purposes, optional active planned investigation, selected source identities and allowed projections, history policy, request count, expiration, and spending attestation. No authorization is inferred from a prior turn, mode, attachment, or provider thread.

The host still prepares and validates an exact payload for every turn. It creates a single-use per-turn claim only when the payload, selected evidence versions, purpose, investigation/plan binding, and current scope fit the standing authorization. The claim pins the same immutable evidence and payload hash as today. New or changed data exposure, wider history, changed identity or scope, expiry, revocation, or any ambiguity opens a fresh explicit review or blocks dispatch. The current exact-dialog path remains valid as fallback. Revocation stops future claims, not already dispatched provider work or historical evidence.

Subscription routing and usage admission remain fresh and silent per request, with the existing no-purchased-credit and minimum-remaining-bucket rules. Denial remains visible. No automatic inference, retry, or execution follows authorization. The analyst's send action initiates a turn. Typed proposal approval and explicit Run stay separate, exact host decisions under ADRs 0013 and 0014. Audit grants remain entirely separate. The trusted same-user Codex limitation must remain in the authorization disclosure.

## Decision still required before acceptance

The current auto-reload attestation is per request. This proposal would use a visible, short-lived attestation within a bounded conversation grant while retaining every-request account admission. The expiry, request cap, renewal trigger, and handling of an unobservable mid-grant reload-setting change need explicit security and product acceptance. Until then, preserve the current per-turn confirmation. Likewise, accept the exact history and projection envelope before any grant can avoid an exact-payload dialog.

## Persistence consequences

Add a versioned migration for persistent context membership and scoped authorization records. Do not repurpose schema 18 draft selections or turn pins. Existing unsent selections remain pending one-turn selections and no old project gains a standing grant. Preserve all historical evidence and decisions. Each claimed turn records the standing authorization ID/revision, final payload hash, context revision, immutable pins, admission outcome, and any planned-purpose binding. Transactional claim/revocation and one-time allowance consumption need race tests. Never store credentials or unbounded/raw payload copies in the grant table.

## Alternatives rejected for the proposal

- Keeping dataset chips visually attached after send while silently expanding provider context would hide a new disclosure policy inside UI state.
- A blanket project or provider-session grant would allow unrelated conversations or investigations to inherit authority.
- Caching the subscription check would weaken ADR 0003's spending gate.
- Treating conversation consent as approval of a model-generated operation would bypass exact request and source validation.

## Proof before implementation or release

Use the acceptance gates in [the Phase 9 specification](../CHAT_EXPERIENCE_POLISH.md). Review the migration against existing dedicated investigations and sequential inline investigations. Prove stale/revoked/foreign data denial, exact per-turn pins, no duplicate execution, cancellation and recovery, fresh admission, historical provenance, rendered and native WebView2 behavior. No live inference is authorized by this ADR.
