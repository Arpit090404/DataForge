# ADR 0003: ACP agent integration boundary

- Status: Original accepted direction suspended by the 2026-12-01 product revision in ADR 0012. ACP feasibility is paused; no provider transport is selected for Analytical Audit.
- Date: 2026-11-12

## Context
Delegate to an existing installed agent without managing subscription or billing. Codex is first.

## Decision

**Revision:** The decision below is historical. Analyst-controlled audit is now the next milestone, and conversational data investigation is separate. A bounded advisory request without editing or execution tools does not require an ACP agent runtime. Select and verify its transport separately; preserve provider-neutral project records. The partial ACP proof and unresolved security gates remain recorded in ADR 0012, not cleared or scheduled by this revision.
Use ACP as the provider boundary and Codex as initial integration. Use MCP for application-owned analytics tools only after verifying support in the selected ACP client/adapter.

## Alternatives
Direct Codex API (provider coupling); ad-hoc CLI commands (weak structured lifecycle); proprietary runtime (duplicates agent infrastructure).

## Consequences
Authentication remains provider-owned. ACP does not bypass account/usage restrictions. Adapter compatibility must be tested. Provider-neutral application state remains DataForge-owned.
