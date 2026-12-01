# Milestone 2 — Local Analytical Audit

**Status:** Planned, revised 2026-12-01. Replaces the former Codex integration milestone.

## Goal

Let analysts manually review one or multiple Notebook cells against an inspectable fixed package, using local deterministic validation. [ADR 0012](../spec/DECISIONS/0012-investigation-lifecycle.md) owns the lifecycle and domain design.

## Scope and dependencies

Reuse existing investigations, project SQLite, Notebook identities, execution provenance, evidence citations, named results, and retention. Add minimal audit-run and revision-reference persistence; do not assume the current schema already keeps every cell revision. No ACP dependency.

## Acceptance

1. Analysts mark Code, Result, or Text cells as targets; suggested supporting context is separately labeled, explained, and opt-in.
2. Host assembly uses saved revisions, selected execution history, saved outputs, schemas, and recorded provenance within explicit bounds. Unsaved drafts, missing executions, failed runs, partial outputs, and unknown lineage are visible. Assembly never runs code or replays analytics.
3. Scope confirmation pins material and exclusions. Concurrent changes require reconfirmation; cross-project and forged references are rejected.
4. Deterministic rules state versions, inspected material, observations, and unsupported checks. Findings cite valid review references; no pass label certifies correctness.
5. Edits, reruns, changed inputs, and included-context changes mark previous audits outdated with reasons. Unrelated edits do not. Deleted/released evidence is unavailable; historical citations never move to a new alias or execution.
6. Reopening preserves runs and references; unfinished work is interrupted. Duplicate start requests do not duplicate reviews. Cancelled runs cannot accept late publication.
7. The analyst applies corrections manually. Reviews neither modify cells nor execute arbitrary code, and never start automatically.

## Verification

Focused migration/reopening and host-interface tests; multi-cell and context scope; unexecuted/failed cells; dynamic Python lineage gaps; stale-at-confirmation rejection; edit/rerun during review; release/cleanup; cancellation and late responses; wrong-project citations; accessible target/context selection. Tests must distinguish implemented behavior from unknown coverage.

## Exclusions

Provider requests, conversational UI, autonomous planning, execution infrastructure changes, complete Python lineage, and correctness certification.