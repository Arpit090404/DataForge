# Codex App Server feasibility pilot

The Windows fixture verifies the host lifecycle for one stdio child per project and one native thread binding per conversation generation. It exercises early stream events, subsequent turns, interruption, explicit-ID resume after a child restart, and read-only reconciliation after ambiguous delivery. The installed Codex CLI 0.177.3 probe verifies the metadata surface required for a subscription admission check. Production enablement requires a separate transport decision and live synthetic acceptance.

## Reproduce

From the repository root on Windows:

```powershell
cargo test --offline --locked --manifest-path experiments/codex-app-server-pilot/Cargo.toml
cargo test --offline --locked --manifest-path experiments/codex-app-server-pilot/Cargo.toml --test lifecycle fixture_benchmark -- --ignored --nocapture
cargo fmt --check --manifest-path experiments/codex-app-server-pilot/Cargo.toml
node --check experiments/codex-app-server-pilot/diagnostics.cjs
node experiments/codex-app-server-pilot/diagnostics.cjs
```

Omit `--offline` if Cargo dependencies are absent from the local cache. The Rust crate uses Serde, serde_json, and the existing Windows Job Object implementation. It launches its own deterministic peer inside a disposable project directory with a cleared environment. The separate Node diagnostic uses the installed CLI and existing Codex-managed credentials and configuration. It sends only initialization and metadata requests, uses `refreshToken: false`, and prints already-classified status counts and timings. It sends no prompt and performs no login, logout, or credit operation. The installed child still runs with the user's privileges and inherited Codex configuration.

## Results on Windows

| Local fixture, 21 samples | Median | p95 |
| --- | ---: | ---: |
| Cold fixture App Server spawn and initialize | 55.375 ms | 62.589 ms |
| Warm fixture send through validated terminal event | 1.159 ms | 1.499 ms |
| Fresh exec-shaped fixture spawn, stdin replay, terminal frame | 56.850 ms | 60.576 ms |

The warm fixture accepted a 158-byte JSONL request. Fresh fixture stdin carried a 9,639-byte synthetic transcript and evidence projection, including its newline. Formats and validation costs differ. The warm path includes a zero-cost fake admission callback and neither path runs inference. These numbers measure local process and transport work. They give no estimate of upstream tokens, provider cache hits, billing, or live first-token latency.

| Installed Codex CLI 0.177.3, seven samples | Median | Range |
| --- | ---: | ---: |
| Fresh `exec --ephemeral --json --help` startup proxy | 42.0 ms | 38.8–50.3 ms |
| Cold App Server initialize | 321.2 ms | 275.9–336.1 ms |
| Cold initialize and five metadata calls | 2,156.5 ms | 1,938.3–4,325.9 ms |
| Same calls on an already initialized process | 446.1 ms | 409.0–518.7 ms |

Warm medians by method were 4.6 ms for account, 4.4 ms for effective configuration, 2.3 ms for configuration requirements, 433.7 ms for rate limits, and 2.9 ms for the model catalog. All 14 passes reported managed ChatGPT authentication, native-route metadata, an allowance snapshot with `ordinaryUsageAllowed: true`, and a catalog page. The real probe verifies metadata availability. Production admission also checks exact account and harness identity, effective restrictions, model and effort, credit state, and fresh quota windows. Warm reads can reflect internal caches, and model discovery cannot prove entitlement. A separate fresh diagnostic remains required per dispatch. The help command exits before live exec initialization. A same-prompt live comparison requires explicit authorization. [App Server protocol](https://learn.chatgpt.com/docs/app-server#authentication)

## Retained context and recovery

- An authorized follow-up sends the new question and newly authorized evidence projections. The active generation can retain only previously disclosed context covered by the current authorization. The fixture uses a conservative exact grant and expiry match, explicit history inclusion, and exact evidence ID, revision, and projection bytes. Tests show a reopened fixture thread recalls its own synthetic marker and evidence when the payload omits them. Other conversations and projects cannot recall that marker.
- An older grant, revocation, expiry, removed evidence, a source or projection revision change, history opt-out, or account and restriction changes block use of the old binding. A new review is required for a fresh generation. In a production host, compare effective history against the reviewed bounded transcript and all retained inputs and outputs. Treat an unknown provider history, automatic compaction, history edits, and context from previous one-turn grants conservatively. Compaction cannot narrow the authorization required. Revocation prevents future reuse and cannot retract an earlier disclosure or purge provider storage.
- The pilot consumes each fixture claim before dispatch and correlates the native thread and turn IDs. Early notifications are buffered until the start acknowledgement. Completion correlates the terminal input and answer to the dispatch and stream. Interrupt acknowledgement precedes final reconciliation. The pilot retires the affected generation after interruption, timeout, protocol failure, or ambiguous delivery. A read-only lookup by exact known IDs may establish provider terminal status. An unacknowledged turn with no proven ID stays unknown. Recovery never replays a prompt or publishes an answer. Bindings and dispatch records live in the test host's memory. Restart exercises child replacement within that host.
- The Job Object owns process lifetime. Production needs a separate proof for filesystem, tools, and network behavior under the same-user BYOH boundary. An empty dynamic-tool catalog, rejecting approval RPCs, and read-only sandbox settings provide no assurance about autonomous built-ins. Test resume and managed stop under effective restrictions, and disable autonomous goals before any live resume experiment. T3 Code's source explicitly documents goal continuation at resume. [Pinned T3 Code adapter](https://github.com/pingdotgg/t3code/blob/c1bd1337c1b031597380159fdb96c6e4080ffa1b/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L908-L927)

The fixture's intentionally small wire allowlist rejects unreviewed notifications. The real CLI can emit additional notifications and different terminal hydration, including moderation and tool items. Real native thread creation, live streaming, interrupt and resume semantics, Windows filesystem isolation, account replacement, and inference timing remain release gates.

The installed CLI's `app-server generate-json-schema --experimental` output confirmed the fixture fields for thread start, resume and read, turn start and interrupt, terminal notifications, and assistant deltas. This checks field availability, including the experimental `excludeTurns` response-hydration option. It leaves runtime compatibility and ordering open.

## Phased migration

1. Pin the Windows CLI/protocol and verify the effective profile, built-in capability restrictions, external account change detection, and exact event and moderation contracts. Use disposable storage and approve any inference separately. Measure the same synthetic question against fresh exec through terminal validation and persistence, including independent fresh admission on both paths.
2. If the proof passes, accept a separate ADR. Specify storage and deletion behavior and add project-owned durable bindings and a provenance ledger, including provider identity, protocol and policy, reviewed effective inputs, the native IDs, and terminal disposition. Resolve retained-context review and crash reconciliation before exposing any runtime choice.
3. Gate a Windows opt-in on native acceptance covering consent, source and project races, Stop, restart, and fault handling. Keep the operator-selected fresh exec route available. Never switch or retry after ambiguous dispatch. Typed analytical requests, approvals, execution, source identity, citation validation, and provenance remain DataForge host responsibilities.
