# Requirements

**Status:** Revised 2026-12-01. P0 covers the analyst-controlled foundation and audit milestones in tasks/ROADMAP.md. P1 is later work; Deferred items are not release commitments. Proposed requirements do not imply implementation.

## Projects
- FR-001 (P0): Create, open, rename, and close local projects.
- FR-002 (P0): Persist project metadata across restarts.
- FR-003 (P0): Track project sources and artifacts.
- FR-004 (P1): Archive/delete projects with explicit confirmation.

## Data sources
- FR-010 (P0): Register supported local files.
- FR-011 (P0): Inspect schema, bounded preview, and profiling.
- FR-012 (P0): Preserve original source files by default.
- FR-013 (P1): Register a supported remote database.
- FR-014 (P1): Store credentials in an OS-appropriate secure store, not plain metadata.
- FR-015 (P0): Removing a registration does not silently delete the original file.

## Investigations
- FR-020 (P0): Create, rename, and reopen investigations.
- FR-021 (P0): Persist objective, plan, status, executions, findings, and artifacts.
- FR-022 (P0): Reuse project/investigation identities and evidence while keeping audit and conversational workflows and grants separate.
- FR-023 (P0): Surface manually initiated review progress and analytical execution status separately.
- FR-024 (P0): Cancel active reviews and analyst-started analytical executions; prevent late review publication.
- FR-025 (P0): Recover completed state and clearly mark interrupted or uncertain work after restart; do not silently retry non-idempotent work.

## Advisory provider
- FR-030 (P0, Milestone 3): Use a separately verified bounded advisory transport; ACP selection and feasibility are paused.
- FR-031 (P0): Diagnose unavailable or incompatible provider configuration without blocking local review.
- FR-032 (P0): Use supported provider authentication and verified secret handling.
- FR-033 (P0): Surface review progress, cancellation, and explicit scope/disclosure confirmation.
- FR-034 (P0): Keep provider-specific metadata separate from durable analytical records.
- FR-036 (P0): Expose no AI editing or arbitrary execution tools. Reject model action requests and invalid citations; no fallback to Notebook Run, shell, SQL, Python, or filesystem access.
- FR-035 (Deferred): Additional providers require their own compatibility/disclosure verification.

## Analytical Audit
- FR-060 (P0): Manually select one or multiple Notebook cells as audit targets, distinct from opt-in supporting context.
- FR-061 (P0): Rust assembles bounded saved revisions, execution history, outputs, schemas, and provenance without running code or replaying analytics.
- FR-062 (P0): Suggest upstream context with recorded/inferred reasons; expose missing context and incomplete Python lineage.
- FR-063 (P0): Confirm scope and provider-bound payload separately; bind consent to exact content and destination and reject changes or revoked/expired grants before sending.
- FR-064 (P0): Combine versioned deterministic checks with optional AI advice; distinguish origins, unsupported checks, and uncertainties.
- FR-065 (P0): Findings cite stable inspected material and may offer inert suggested corrections. Analysts alone edit and run Notebook cells.
- FR-066 (P0): Preserve prior audits and mark them outdated when reviewed revisions, executions, included context, or relevant inputs change; expose missing/released evidence.
- FR-067 (P0): Never present audit completion or current status as certification of correctness. Reviews and retries are manually initiated.
- FR-068 (P1): Provide separate conversational data investigation with explicit evidence links and independent history/grants; chat does not initiate audits or authorize execution.

## Analytics
- FR-040 (P0): Preview data without loading all rows into frontend.
- FR-041 (P0): Run bounded application-defined operations against registered, version-pinned representations with validated values. Trusted-user Notebook SQL follows ADR 0011; AI cannot invoke it.
- FR-042 (Implemented trusted-user scope): Explicit analyst Python Run follows ADR 0011 and retains ordinary user privileges. AI arbitrary Python execution is prohibited in the active product direction.
- FR-043 (P0): Record execution inputs, outputs, status, timing, and errors.
- FR-044 (P0): Enforce timeouts and cancellation.
- FR-045 (P0): Return bounded structured results.
- FR-046 (P0): Register generated outputs as artifacts.
- FR-047 (P0, staged): Provide bounded profiling and selected trusted statistical tools needed by the initial investigation workflow; additional routines are P1.

## Visualization and findings
- FR-050 (P1): Render validated chart specifications.
- FR-051 (P1): Inspect chart data and source artifact.
- FR-052 (P0): Link findings to execution/artifact evidence.
- FR-053 (P1): Edit supported chart configuration.
- FR-054 (P1): Export an HTML investigation report using available artifacts and evidence links without implying correctness certification.

## Non-functional
- NFR-001: Long-running work never blocks UI thread.
- NFR-002: Worker/agent failures are visible and do not corrupt metadata.
- NFR-003: Original data is read-only by default.
- NFR-004: Permissions enforced by host/runtime, not prompts alone.
- NFR-005: No provider transmission without explicit confirmation of the bounded content and destination.
- NFR-006: Previews and chart rendering are bounded.
- NFR-007: Record sufficient provenance to reproduce/understand outputs.
- NFR-008: Version and test cross-process contracts.
- NFR-009: Keyboard access, focus visibility, and accessible labels.
- NFR-010: Avoid machine-specific paths and assumptions.
- NFR-011: AI disclosure is scoped, visible, revocable for future calls, and host-enforced. No audit or conversation content is implicitly approved, including code and schema metadata.

Acceptance requires implementation and tests where feasible, not merely a visible UI control.
