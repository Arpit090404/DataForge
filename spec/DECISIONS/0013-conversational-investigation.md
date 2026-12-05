# ADR 0013: Persistent conversational investigation through trusted Codex App Server

- Status: Phase 7.3 implements guarded App Server turns against the Codex CLI 0.172.0 protocol. Production Chat sends remain disabled pending installed Windows compatibility and a separately authorized live proof. Model-facing tools remain proposed.
- Date: 2026-12-05

## Decision

Use project-owned, durable conversations linked to existing investigations. The Rust host owns messages, turns, grants, approved analytical requests, evidence links, and publication. The installed Codex App Server is the initial provider candidate for stateful turns, streaming, resume, and interruption. Its thread is a replaceable provider binding, not the source of truth for project history. Keep standalone Analytical Audit on its existing `codex exec` path under ADRs 0003 and 0012.

Follow the trusted Bring Your Own Harness decision: Codex owns login and cloud inference, runs as the analyst's local user, and may read beyond the disclosed payload. Launch from scratch with the most restrictive supported effective configuration and a small environment, and disclose the remaining same-user access. Do not introduce a custom OAuth broker, embedded model runtime, ACP adapter, general agent orchestrator, or claim strict OS isolation. Reuse ADR 0003's native ChatGPT subscription preflight and per-request spending policy, but issue separate conversation grants and fresh admission for every provider turn and outbound tool result. The existing audit grant never authorizes a conversation.

Conversation may read host-supplied, bounded records and propose application-defined typed DuckDB operations. Host code validates every tool request and result against the active project, investigation, grant, source version, and explicit analyst approval. Store the exact authorized operation in the existing investigation-step path; claim and execute through the existing analytical engine. The provider has no DataForge interface for arbitrary SQL/Python, Notebook execution or edits, audit initiation, filesystem access, or result publication. This limits DataForge tools, not Codex's own same-user capabilities. Do not describe a Codex approval event or prompt instruction as host enforcement.

Publish answers and evidence links only after the matching terminal turn and host citation validation. Persist local status before provider effects, keep provisional stream text out of durable answers, reject duplicate/late events, and expose uncertain outcomes after process loss. `turn/interrupt` acknowledgement is a request; terminal status is separate. Reopening never silently resends a question, repeats an approved operation, or assumes Codex history is complete. The complete workflow and verification gates are in [CONVERSATIONAL_INVESTIGATION.md](../CONVERSATIONAL_INVESTIGATION.md).

## Why this choice

The audit's single-shot `codex exec` transport fits fixed review packages but does not provide the desired persistent conversational turn lifecycle. App Server has native thread and turn operations, progress events, and interruption. T3 Code's distinction between an app conversation and a provider thread, and its observed terminal-event semantics, are useful precedents; its multi-provider orchestration graph and managed OAuth runtime are unnecessary for DataForge's first conversation slice. A provider-owned transcript alone would lose the host's project ownership, evidence validity, and approval history. A model-controlled analytical executor would bypass the existing typed authorization path.

## Open proof before implementation or launch

Pin and probe the installed Codex/App Server protocol on supported Windows versions. Confirm effective subscription routing, restrictive configuration, tool catalog and built-in capability limits, streaming/terminal ordering, approval request behavior, cancellation and process cleanup, resume after restart, and account changes. In particular, an empty dynamic-tool list or read-only profile does not prove that Codex built-ins are absent. If the supported client cannot enforce a narrower provider capability set, the product must disclose the trusted-harness access and keep host tools independently guarded; if the risk exceeds the approved BYOH policy, block provider turns rather than claim isolation. Any live cloud probe needs separate authorization and non-sensitive fixtures.

## Consequences

Schema 17 adds a conversation-scoped provider binding. The binding records an opaque thread ID, harness and account digests, a model, and a digest of the accepted provider history. Before sending, the host matches the returned history and marks the binding unusable in the same transaction that saves the question. A validated terminal answer restores the binding and appends an assistant message atomically. Unfinished or unverified history requires an explicitly approved fresh thread. Grants expire in memory. Answer references require a future migration. Existing investigation evidence still identifies successful executions. Code revisions or audit observations will use separate stable references. Strict filesystem isolation, local AI, and broader provider support remain separate decisions.

## References

- [ADR 0003](0003-agent-integration.md), [ADR 0007](0007-data-disclosure.md), [ADR 0012](0012-investigation-lifecycle.md)
- [Codex App Server protocol](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md)
- [T3 Code orchestration model](https://github.com/pingdotgg/t3code/blob/main/docs/orchestration-v2/README.md)
