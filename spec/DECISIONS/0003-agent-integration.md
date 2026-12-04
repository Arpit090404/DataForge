# ADR 0003: ACP agent integration boundary

- Status: Standalone Analytical Audit prefers the installed, ChatGPT-authenticated Codex CLI via `codex exec`. The candidate is blocked for real audit use on paid-usage and read-isolation verification. App Server is reserved for future evaluation in conversation. ACP remains suspended.
- Date: 2026-11-12
- Revised: 2026-12-04

## Current decision

DataForge would use the analyst's existing ChatGPT sign-in through the official Codex CLI. Require an included-usage route that cannot fall through to billable API usage, paid credits, or automatic purchases. A missing or unverified entitlement leaves the audit local-only. DataForge invokes no billing, purchase, or reset operation. The analyst authorizes project-data disclosure separately under [ADR 0007](0007-data-disclosure.md).

Keep the provider boundary small and host-owned. For an audit, the transport receives the approved payload and reports progress and an advisory result. The host owns the audit lifecycle, cancellation, citation validation, and records. Future providers must offer an official subscription route and independently meet the audit requirements. A conversational adapter may use App Server sessions and history under separate permissions and disclosure grants. [ADR 0012](0012-investigation-lifecycle.md#existing-codex-reviewer-2026-12-04)

## T3 Code reference

T3 Code supports a manually configured authenticated Codex installation and a distinct managed ChatGPT plan connection. Its provider probe checks the account and effective route before attributing quota. An authenticated account alone does not establish how a request is routed or charged. Its managed runtime passes an OAuth-backed Responses configuration to Codex. Its Codex adapter translates App Server thread and turn events, including deltas and interrupts, and injects MCP for its own workflow. DataForge adopts the distinction between account, route, and provider capability. Its single audit transport does not require T3 Code's managed runtime, OAuth broker, thread orchestration, or MCP. [T3 Code provider guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-codex.md) · [Provider probe](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/provider/CodexProvider.ts) · [Managed runtime](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/provider/CodexManagedRuntime.ts) · [Codex adapter](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts)

## Authentication and routing

Leave login, storage, and refresh with Codex. Use official account and effective-configuration responses to check the same binary, profile, environment, destination, and model intended for the audit. Reject API-key authentication, custom routing, inherited API-key variables, and unknown or mismatched account state. The CLI has an official auth status command, but sign-in and reported rate limits do not verify an included-usage-only restriction. OpenAI documents paid-credit use and automatic reload on eligible accounts. Production requires a demonstrable provider or account policy that prevents paid fallback even when included usage is exhausted during a run. [App Server auth and account limits](https://learn.chatgpt.com/docs/app-server#auth-endpoints) · [Codex authentication](https://learn.chatgpt.com/docs/auth) · [Paid credits and automatic reload](https://help.openai.com/en/articles/12642688)

The earlier direct OAuth recommendation is superseded for this milestone. DataForge does not implement an OAuth client, handle Codex credentials directly, or access undocumented endpoints. Verify provider-supported deployment eligibility before distributing the integration. [OpenAI guidance for existing App Server clients](https://learn.chatgpt.com/docs/app-server#auth-endpoints)

## Historical ACP decision

The original choice used Codex through ACP and proposed MCP for application-owned analytics. The pinned spike demonstrated streaming, turn cancellation, and same-process reload against a mock. Live subscription authentication, shell denial, project-file isolation, and process-tree cancellation remain unproved. ACP adds an adapter without removing Codex's local capabilities. The [feasibility record](0012-investigation-lifecycle.md#phase-4-feasibility-record-2026-12-01-paused-not-the-active-roadmap) remains historical. [Spike report](../../spikes/acp-feasibility/README.md)
