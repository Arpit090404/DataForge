# ADR 0003: Trusted Bring Your Own Harness

The shipped guarded routes retain this policy. [ADR 0018](0018-ai-native-analytics-workspace.md) adopts provider-managed billing for new agent Chat at that route's cutover.

Accepted-for-design [ADR 0015](0015-chat-experience-polish-authorization.md) specifies per-grant spending attestation with an 8-hour/20-claim ceiling for future Chat authorization. It is not implemented. Fresh subscription admission and the current per-request attestation below remain required until verified rollout; Audit policy is unchanged.

- Status: Adopt the trusted, analyst-owned Codex harness and native ChatGPT subscription routing for standalone Analytical Audit and separately authorized Chat turns, with guarded, user-managed spending controls. Chat uses Codex exec; App Server conversation work is paused. Custom OAuth, ACP, and strict OS isolation are deferred.
- Date: 2026-11-12
- Revised: 2026-12-07

## Current decision

Use the analyst's trusted, installed Codex CLI through one `codex exec` invocation per standalone audit. Codex owns authentication and performs cloud inference. The analyst explicitly approves both the confirmed Markdown payload and the trusted local harness before either is used. The launch uses an isolated scratch directory and the most restrictive supported effective permissions. The prior read-only test showed that this setup cannot be assumed to hide all other files from the harness. The analyst must be told about possible same-user reads outside scratch. Strict OS isolation is deferred. DataForge exposes no execution tools or Notebook modification interface to the harness. [ADR 0007](0007-data-disclosure.md) · [Codex permission scope](https://learn.chatgpt.com/docs/permissions)

Keep the provider boundary small and host-owned. Send a bounded approved payload and schema through the chosen adapter. Receive progress, a terminal result, and cancellation acknowledgement where supported. The Rust host owns admission, evidence validation, publication, and records. A future local provider can satisfy this same interface without cloud billing. Conversation can evaluate App Server threads and history under separate permissions and grants. [ADR 0012](0012-investigation-lifecycle.md#trusted-codex-reviewer-2026-12-04)

## T3 Code reference

T3 Code supports a manually configured authenticated Codex installation and a distinct managed ChatGPT plan connection. Its provider probe checks the account and effective route before attributing quota. An authenticated account alone does not establish how a request is routed or charged. Its managed runtime passes an OAuth-backed Responses configuration to Codex. Its Codex adapter translates App Server thread and turn events, including deltas and interrupts, and injects MCP for its own workflow. DataForge adopts the distinction between account, route, and provider capability. Its single audit transport does not require T3 Code's managed runtime, OAuth broker, thread orchestration, or MCP. [T3 Code provider guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-codex.md) · [Provider probe](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/provider/CodexProvider.ts) · [Managed runtime](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/provider/CodexManagedRuntime.ts) · [Codex adapter](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts)

## Authentication and routing

Leave credential storage and refresh with Codex. Before any live run, verify official ChatGPT authentication and native subscription routing for the same binary and effective configuration as the invocation. Reject API-key auth, inherited key overrides, custom endpoints, and separately billed fallbacks. DataForge leaves credit purchases, automatic reload, and paid resets under the analyst's control. [Codex authentication](https://learn.chatgpt.com/docs/auth) · [Paid credits and reload](https://help.openai.com/en/articles/12642688)

The previous no-go applied to a package-only execution boundary. The trusted-harness decision revises that requirement and retains the prior read-isolation finding. The direct OAuth assessment remains historical and supplies no spending guarantee for `codex exec`.

## Subscription usage safeguards (2026-12-04)

Before each audit request, the Rust host checks a single-use consent grant for the exact Markdown, recipient, model, verified account, trusted harness, and local Audit override state. The analyst separately confirms that automatic credit reload is disabled. The host starts a fresh read-only Codex App Server diagnostic for the selected binary. It checks ChatGPT authentication, native subscription routing, restrictive effective configuration, and `account/rateLimits/read`. Admission requires `ordinaryUsageAllowed`, current unexhausted usage windows, and explicit metadata showing no purchased-credit balance or availability. By default, every reported applicable bucket must also have at least 15% remaining. An installation-local preference can waive that additional buffer for Audit only. Provider limits, stale or unavailable data, and purchased-credit checks still apply. One active advisory review is permitted. Submissions use the existing 48 KiB context limit, low reasoning effort, standard service tier, and no automatic retry. Provider settings and the disclosure show typed block reasons.

The pinned Codex 0.172 account protocol permits a credit balance string or `null`. A `null` balance is admissible only when `hasCredits` and `unlimited` are both explicitly false. Either true flag or a positive decimal balance blocks as purchased credits; a missing balance field, malformed decimal, or unsupported JSON type blocks as unavailable usage metadata. Apply this rule to the primary snapshot and every supplied limit bucket for both Audit and Chat.

These safeguards reduce spending risk and cannot guarantee zero additional charges. Account status and credit settings can change after the check, and Codex provides no request-level refusal of purchased credits. The disclosure explains the residual risk before the analyst authorizes the review. Production reviews are enabled only through the consent and fresh admission gates. Development and acceptance tests require separate authorization for any live inference. [Codex 0.172 account protocol](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/app-server-protocol/src/protocol/v2/account.rs)

## Conversational milestone relationship (2026-12-05)

Model discovery reads the installed CLI’s documented App Server catalog. Chat and Audit share that catalog and validate the exact selected model and effort at dispatch. Audit uses Low reasoning and the standard service tier. Subscription admission remains a fresh check of account, route, usage windows, and purchased credits. Codex’s catalog can contain bundled entries and provides no entitlement guarantee for a selected configuration. [Codex App Server protocol](https://learn.chatgpt.com/docs/app-server)

[ADR 0013](0013-conversational-investigation.md) adopts guarded one-shot `codex exec` for durable conversation turns; App Server integration is paused. This shares the audit transport without sharing audit grants. Each conversation send requires its own disclosure and fresh route/usage check; future provider-bound tool results require separate checks. Any resumed App Server work must prove thread support and effective restrictions on a pinned installed version before release. T3 Code's broader orchestration and managed OAuth are not DataForge requirements.

## Historical ACP decision

The original choice used Codex through ACP and proposed MCP for application-owned analytics. The pinned spike demonstrated streaming, turn cancellation, and same-process reload against a mock. Live subscription authentication, shell denial, project-file isolation, and process-tree cancellation remain unproved. ACP adds an adapter without removing Codex's local capabilities. The [feasibility record](0012-investigation-lifecycle.md#phase-4-feasibility-record-2026-12-01-paused-not-the-active-roadmap) remains historical. [Spike report](../../spikes/acp-feasibility/README.md)
