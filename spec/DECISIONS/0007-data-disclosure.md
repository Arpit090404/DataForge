# ADR 0007: AI data disclosure

This remains the disclosure policy for the shipped guarded routes. [ADR 0018](0018-ai-native-analytics-workspace.md) defines workspace-level cloud disclosure and permission scope for future agent Chat.

Accepted-for-design [ADR 0015](0015-chat-experience-polish-authorization.md) defines scoped, revocable future conversation authorization. Its standing-grant path is **not active**; the exact single-use conversation disclosure below continues to apply until the new path is implemented and verified. Audit disclosure is unaffected.

- Status: Guarded audit disclosure is implemented under ADR 0012; the analyst reports manual acceptance. Conversation disclosure is proposed under ADR 0013. Earlier agent defaults below are historical and grant neither workflow access.
- Date: 2026-11-12

## Decision

### Audit and conversation amendment (2026-12-01)

An audit requires separate confirmations for review scope and provider-bound content. No part of a selected cell, code, schema, dataset name, output, error, or provenance is automatically approved for transmission. The Rust host prepares a bounded disclosure manifest with exact content, omissions/redactions, destination, and request scope, bound to the immutable review package and payload hash. Changes require fresh confirmation. Suggested supporting context is opt-in and subject to the same disclosure controls. Check ownership and the unexpired, unrevoked grant immediately before every send; do not expand payloads, switch providers, or retry silently. Local deterministic review needs no provider access.

Audit and conversational investigation grants are separate. Explicitly referencing a completed audit in chat does not disclose its package or renew its grant. Retention and credential handling depend on the eventual provider choice and require verification before implementation. Redaction is advisory and must not promise discovery of all secrets. The log minimization and revocation limits below continue to apply to all AI requests. ADR 0012 is the canonical audit lifecycle.

For proposed conversation turns, the Rust host previews exact outbound message/history/context bytes and checks a separate short-lived, single-use grant on each provider send. Each host tool result sent back to Codex requires its own bound disclosure check; approving an analytical execution does not approve its result for cloud transmission. Provider thread continuity is not standing permission for new project content. See [ADR 0013](0013-conversational-investigation.md).

### Historical agent defaults (not active audit grants)

The default agent context may contain investigation objective, user-authored messages, opaque dataset IDs, display names, format, column names/types, row-count estimate, and execution status. Paths, connection strings, credentials, row values, query-result cells, profiles containing examples, and artifact contents are excluded by default. Dataset names and column names can themselves be sensitive; users can hide them or disable agent access per dataset.

Sending row samples, result cells, or report excerpts to a configured provider requires a scoped user grant naming the dataset, fields, maximum rows/bytes, destination/provider, and duration. No blanket approval for an entire project. A grant is checked by Rust before tool output enters agent context. Sensitive columns marked by user or detected heuristically are excluded until explicitly included; heuristic classification is advisory and cannot guarantee discovery. Local no-agent workflows remain available. Show the provider disclosure in the UI before the first transmission and in each grant; never imply processing is entirely local when a remote model receives context.

Logs contain IDs, timing, status, sizes, policy decisions, and redacted error codes. They omit raw prompts, SQL/Python text, row values, credentials, paths outside diagnostic mode, and tool payloads by default. Diagnostic export requires preview/redaction. Revocation blocks future tool disclosures but cannot retract data already sent to a provider.

## Required proof

Test each tool response and event path for denied, granted, expired, and revoked disclosure; verify secret/PII fixtures do not enter logs or agent context without grant. Document provider retention as provider-specific information, not a DataForge guarantee.
