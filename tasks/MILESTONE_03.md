# Milestone 3 — Advisory audit review

**Status:** Implemented with guarded Codex launch. See [progress.md](../progress.md) for release acceptance.

## Goal

Add optional AI advisory reasoning to a manually initiated audit while retaining deterministic validation and analyst control.

## Dependencies and scope

Milestone 2, the audit contract in [ADR 0012](../spec/DECISIONS/0012-investigation-lifecycle.md), and scoped disclosure in ADR 0007. [ADR 0003](../spec/DECISIONS/0003-agent-integration.md) selects the trusted Codex CLI with native ChatGPT subscription routing and user-managed spending controls. DataForge exposes no editing, analytics execution, or filesystem tools to the model. The trusted local harness may still read files under the analyst's account permissions.

## Acceptance

1. Confirm scope and provider-bound content separately. Show destination, exact included code/text/schema/output/provenance, omissions, redactions, and byte/row bounds.
2. Rust binds the grant to the fixed payload and checks it immediately before sending. Changed, expired, revoked, or foreign-project grants fail closed. No hidden payload expansion, automatic retry, or provider fallback.
3. Deterministic observations and AI advice retain distinct origins. Advisory findings include valid evidence references, uncertainties, and optional corrections; unknown citations are rejected and unsupported claims remain hypotheses.
4. Notebook cells and execution records cannot be mutated by a model response. Corrections remain inert text for manual use.
5. Cancellation, network/auth errors, malformed/oversized responses, provider exit, and reopening preserve local results; late responses cannot publish and uncertain requests are not silently resent.
6. In-flight edits yield an outdated review of the originally confirmed package. Retained history clearly separates completion from freshness.
7. UI says what was reviewed, what was unavailable, and what remains uncertain. It never labels AI output certified, proven correct, or fully reproducible.
8. Provider failure leaves local deterministic review available. Logs omit raw content and secrets; revocation blocks future sends but cannot retract earlier disclosure.

## Verification

Mock provider tests for payload binding, denial, cancellation, timeout, malformed citations, and model-requested mutation/execution. Test synthetic sensitive code/schema/output fixtures for accidental disclosure and logs. Evaluate known analytical mistakes and counterexamples for unsupported claims, citation validity, and uncertainty separately from deterministic-rule accuracy. Verify the selected real transport and authentication before enabling it.

## Exclusions

Chat UI, autonomous planning, AI cell editing or arbitrary execution, automatic reviews, and correctness certification.
