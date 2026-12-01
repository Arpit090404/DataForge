# Milestone 1 — Desktop foundation

**Implementation status:** User-directed local CSV inspection and Rust-hosted DuckDB structured analytics slices are implemented. They do not claim completion of this milestone's worker/IPC, multi-format, storage-ownership, recovery, or full provenance acceptance criteria.

**Roadmap note (2026-12-01):** Historical foundation criteria below are retained for unresolved proof gates. Trusted-user Notebook SQL/Python was subsequently implemented under ADR 0011; the old exclusions do not remove that capability. The next active milestone is local Analytical Audit in MILESTONE_02.md, not ACP integration.

## Goal
A Windows desktop shell where users create projects, register local files, inspect datasets, and use bounded application-defined analytical operations without an agent.

## Scope
Initialize Tauri 2/React/TypeScript; implement approved layout and design tokens; project persistence; register CSV/XLSX/Parquet/JSON; bounded inspection and application-defined DuckDB query templates; explicit empty/loading/error states; logging/diagnostics. No SQL text entry point.

## Dependencies
Architecture approval of ADRs 0005–0009 including the host-owned storage amendment; template boundary, worker/IPC lifecycle, and storage-ownership/recovery proofs from `STORAGE_OWNERSHIP_SPIKE_PLAN.md`; supported Windows/filesystem compatibility decision; selected local toolchain/dependency versions; project storage layout and initial migration. The old-worker Job Object result alone does not clear this gate. General-SQL and ACP proofs are later gates, not Milestone 1 dependencies.

## Acceptance
1. App launches on supported Windows dev environment.
2. User creates and reopens project after restart.
3. User registers supported file without modifying original.
4. User inspects schema and bounded preview.
5. User selects a supported application-defined analytical operation over a registered, version-pinned representation and inspects bounded results. Typed template parameters are validated and bound as values; SQL text, identifiers, functions, and paths cannot be supplied by the caller. Tests show attempts to inject SQL or access an unregistered representation are denied. Materialization obeys a space quota; datasets exceeding it retain bounded inspection.
6. UI remains responsive during data work.
7. Chat/Notebook/Dashboard share one investigation state model, even if views are initially empty.
8. Inspector collapses and panels resize where supported.
9. Errors are actionable.
10. Restart preserves completed state, marks uncertain work interrupted, and never silently retries it.
11. IPC framing/chunk integrity, oversized input, cancellation, worker crash, host-owned recovery, surviving out-of-job worker write denial, exclusive concurrent-host ownership, and repeated reconciliation pass Windows integration tests on supported configurations. Recovery blocks if the worker's lack of authoritative write rights cannot be established.
12. Every analytical operation records its template/version, validated parameter values or protected references, representation/source fingerprint, engine/materializer versions, limits, status, timing, and output hashes. Row, byte, and execution limits are tested, and source hashes remain unchanged.

## Tests
Frontend navigation/components; Rust persistence/path validation; file parsing and DuckDB fixtures; Windows smoke test; basic memory/latency benchmark with hardware and dataset documented.

## Exclusions
General user- or agent-supplied SQL, ACP, agent-generated Python, remote DB connectors, multi-agent orchestration, final report generation.
