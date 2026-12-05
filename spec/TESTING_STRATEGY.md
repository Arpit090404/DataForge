# Testing strategy

**Status:** Draft baseline.

## Goals
Test user-visible behavior, domain invariants, process contracts, analytical correctness, and security claims. Unit tests alone do not prove desktop reliability.

## Frontend
Component and navigation tests; shared Chat/Notebook/Dashboard state; keyboard/accessibility checks; loading/empty/error/disconnected/approval states; end-to-end smoke tests.

## Rust host
Unit tests for state transitions, permissions, path validation, persistence; integration tests for process launch/shutdown/crash/timeout/cancel; SQLite migration tests; event ordering and duplicate/late message tests.

## Python worker
Tests for imports, schema inference, profiling, SQL, statistics, IPC envelopes, malformed/oversized inputs, timeout/cancel/crash, numerical correctness, source immutability, and artifact provenance. Adversarial SQL tests must exercise actual DuckDB settings and catalog binding on the pinned build. No arbitrary Python execution claim is made for the initial release.

## ACP

ACP feasibility and compatibility work is paused under ADR 0012. The suite described below is retained for a separately resumed task, not an audit dependency.
Mock ACP server for deterministic initialization, capability, session, stream, permission, cancellation, disconnect, and recovery tests. Smaller compatibility suite against supported real Codex/adapter versions. Ordinary unit tests must not require a live subscription.

## Conversational Data Investigation (planned)

Use a mock App Server to test project-owned session migration/reopen, exact per-turn disclosure and result grants, account/route changes, duplicate and out-of-order events, matching terminal publication, interruption, stop request versus terminal cancellation, resume uncertainty, and redacted logs. Host tool tests must deny forged project IDs, changed sources, unapproved typed requests, unknown capabilities, free-form SQL/Python, Notebook mutation, unsupported citations, and result disclosure without a grant. The supported Windows Codex version needs a separate synthetic compatibility run for effective configuration, subscription admission, thread/turn lifecycle, approval events, built-in tool limits, process exit, and trusted same-user access disclosure. Native acceptance must exercise composer, approval, result evidence, Notebook return, project reopen, and provider-unavailable states. See [the conversation specification](CONVERSATIONAL_INVESTIGATION.md); no conversation tests have run.

## Security

For the planned Analytical Audit, test the host interface with single/multiple targets, opt-in context, recorded versus inferred dependencies, unexecuted/failed cells, and incomplete Python lineage. Verify scope/payload hash binding, concurrent edits, reruns with identical output, included-context changes, unrelated edits, missing/released evidence, migration/reopen, cancellation and late response rejection. Mock-provider tests must reject fabricated citations, requests to edit or execute, revoked/expired grants, and hidden payload expansion. Measure deterministic observations separately from AI advice and unsupported claims; no test score certifies analysis correctness. Canonical acceptance lives in tasks/MILESTONE_02.md and tasks/MILESTONE_03.md.
Test path traversal, project boundary escapes, secret redaction, SQL write restrictions, network policy, process termination, resource limits, and permission enforcement on supported Windows configurations.

## Analytics evaluation
Maintain synthetic fixtures for nulls, duplicates, mixed types, dates, skew, imbalance, known relationships, anomalies, and counterexamples. Benchmark questions have expected calculations and evidence requirements. Score numerical correctness separately from narrative quality.

## Performance and reporting
Benchmark startup, project open, file registration, preview/query latency, memory, chart rendering, worker startup, and cancellation. Record hardware/dataset details. Report commands, results, skipped tests, environment, and untested areas.
