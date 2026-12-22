# DataForge product context

<!-- impeccable:product-schema 1 -->

## Platform

web

DataForge is a Windows-first desktop application built with Tauri and a web-based interface.

## Users

Analysts, students, and researchers who author analyses and need to inspect their methods, results, and supporting evidence.

## Product Purpose

DataForge is an AI-native analytics workspace. An analyst can ask a question in a project, let the agent inspect files and schemas, run permitted analysis, and follow an answer back to its source revisions, queries, and saved results. The target experience uses persistent Codex threads, native planning and permissions, streamed activity, and Stop. The analyst can continue in Notebook or use saved analytical results in dashboards.

## Positioning

The analyst directs the work and controls consequential actions. The agent handles routine exploration and analysis within the project's permissions. DataForge keeps Notebook, Files, DuckDB execution, results, and provenance connected in the project. Users can work directly with those features when AI is unavailable.

## Operating Context

An analyst opens a project, chooses the agent's permissions, and asks a question. The agent can plan, browse permitted files, query registered sources, and return a result while showing its activity. The analyst can steer or stop the turn and inspect the resulting work. Later releases let the agent propose or apply permitted Notebook and Dashboard edits through the same project APIs that validate edits in the workspace. Analytical Audit remains a separate review of selected work with recorded scope and freshness.

## Capabilities and Constraints

- Projects, sources, and analytical execution stay local. Cloud inference may receive conversation context, permitted file contents, schema metadata, and tool results. Disclose this before first cloud use and when the provider or access scope changes. Show provider-managed billing, usage, and account errors in the workspace.
- Use Codex permission controls for native actions. DataForge enforces project ownership and validates its own tool calls. Original source files are immutable by default. Destructive operations and access outside the approved project scope require explicit approval.
- Preserve the links between source versions, analytical executions, saved results, and authored artifacts. Audit findings identify reviewed revisions and become stale when their inputs change. An Audit is a review of recorded material.
- Today, Notebook SQL/Python, Files, DuckDB, named results, Analytical Audit, and guarded Chat are implemented. Windows Chat defaults to guarded exec and ships an explicit, restricted App Server route. Native agent tool access, provider-managed billing in Chat, and agent-authored project edits are planned. [Progress](progress.md) · [Architecture decision](spec/DECISIONS/0018-ai-native-analytics-workspace.md)

## Product Principles

1. Make agent plans, activity, permissions, and Stop available in the conversation.
2. Make results inspectable from the answer through the query and source revision.
3. Explain the cloud disclosure and let users control the agent's project access.
4. Keep manual Notebook, Files, and Audit workflows available.
5. Present only capabilities verified on the supported platform.

## Evidence on Hand

[The roadmap](tasks/ROADMAP.md#ai-native-migration) owns migration order. [The product specification](spec/PRODUCT.md) records the shipped workflows and success criteria. [ADR 0012](spec/DECISIONS/0012-investigation-lifecycle.md) governs the existing Audit lifecycle.

## Accessibility & Inclusion

Support keyboard access, visible focus, accessible names, and status cues beyond color as specified in the existing UX and design-system documents.
