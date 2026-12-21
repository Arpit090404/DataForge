# Codex App Server feasibility pilot

The Windows fixture verifies the host lifecycle for one stdio child per project and one thread binding per conversation generation. It exercises persisted goal and tool preflight, interruption, child restart, durable project reopen, and exact-ID recovery without replay. Read-only probes on installed Codex CLI 0.177.3 establish effective startup settings and the current guarded subscription verdict. Production enablement requires native runtime evidence and a separate transport decision.

## Reproduce

Run these commands from the repository root on Windows.

```powershell
cargo test --offline --locked --manifest-path experiments/codex-app-server-pilot/Cargo.toml
cargo test --offline --locked --manifest-path experiments/codex-app-server-pilot/Cargo.toml --test lifecycle fixture_benchmark -- --ignored --nocapture
cargo fmt --check --manifest-path experiments/codex-app-server-pilot/Cargo.toml
node --check experiments/codex-app-server-pilot/diagnostics.cjs
node experiments/codex-app-server-pilot/diagnostics.cjs
node experiments/codex-app-server-pilot/diagnostics.cjs --restrictions
cargo test --offline --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --lib admission_pilot -- --nocapture
cargo test --offline --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --lib admission_pilot::installed_guarded_exec_admission_read_only -- --ignored --nocapture
```

Omit `--offline` if Cargo dependencies are absent from the local cache. The Rust crate uses Serde, serde_json, and the existing Windows Job Object implementation. It launches its own deterministic peer inside a disposable project directory with a cleared environment. The separate Node diagnostic uses the installed CLI and existing Codex-managed credentials and configuration. It sends only initialization and metadata requests, uses `refreshToken: false`, and prints already-classified status counts and timings. It sends no prompt and performs no login, logout, or credit operation. The installed child still runs with the user's privileges and inherited Codex configuration.

## Restrictions and admission on Windows

| Guarantee | Evidence | Remaining proof |
| --- | --- | --- |
| Goal and tool restrictions at startup and restart | Two real process starts in the same disposable Codex home reported goals and all 18 named restriction flags disabled. The synthetic user config enabled goals, shell tools, and unified execution. Both starts reported an empty MCP configuration, disabled web search, read-only sandbox, and approval policy `never`. Only initialization and configuration/feature reads ran. | Real thread creation, resume, interruption, managed-policy interaction, every built-in capability, and native sandbox enforcement. |
| Goal and tool restrictions at thread boundaries | Fixture initialization, thread start and resume require explicit restrictive attestations. Warm reuse and post-restart resume inspect the exact thread without loading it. Persisted goals, tool registrations, active state, missing fields, and unsolicited execution requests fail closed. Interruption retires the generation and closes the child after terminal handling. | A real thread can restore dynamic tools from its rollout, and resume can continue goals. Prove an owned native generation has a closed tool catalog and verify that the pinned runtime never schedules persisted work under the effective restriction profile before allowing resume. |
| Fresh subscription decision | A test-only contract calls the same guarded exec `chat_admission` function over a new diagnostic on each attempt. Fixtures verify negative route, binding, account, configuration, purchased-credit, quota, model and effort outcomes. Two installed read-only runs used the actual production probe and decision and returned `audit_provider_purchased_credits_available`. | Successful native admission, a user-authorized real account-switch test, and proof that the warm child uses the same identity, model, route, tier, and restrictions as the independent diagnostic. The allowance bit alone cannot establish admission. |
| Durable ownership and recovery | The fixture persists a versioned, bounded host ledger of project, conversation, grant, account/policy, thread, turn, claim order, and outcome. It commits a claim before writing the turn, records acknowledged IDs, and commits validated terminal status. Reopen requires a new grant and leaves pending claims unknown. Recovery is explicit, requires a fresh matching identity, and uses read-only exact-ID inspection. Cross-project and cross-conversation handles, contradictory records, and a mismatched provider storage marker fail closed. | Production SQLite schema, file lifecycle, tamper resistance, power-loss recovery and native paginated reconciliation. |

The fixture waits for a terminal event after an interruption acknowledgement. It exposes neither a host execution method nor a route for server tool or approval requests. A Windows Job Object governs child and descendant lifetime. The fixture's goal and tool attestations are synthetic fields. Native read-only inspection supports stored thread metadata and paginated turns, and does not establish an equivalent tool-free or goal-free runtime. [App Server threads, goals, and approvals](https://learn.chatgpt.com/docs/app-server) · [T3 Code resume call site](https://github.com/pingdotgg/t3code/blob/c1bd1337c1b031597380159fdb96c6e4080ffa1b/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L908-L927)

The independent production probe checks the exact selected model and effort, account and harness identity, native subscription routing, effective settings, credit state, and current quota windows. The analyst's spending attestation and the host's exact claim still apply. A live App Server adapter would have to compare its own effective identity and restrictions with the fresh independent result before dispatch. An observed account or policy change retires bindings even when it happens during recovery. Read-only metadata cannot reproduce an external sign-out or account switch without changing real credentials.

## Initial timing baseline

| Local fixture, 21 samples | Median | p95 |
| --- | ---: | ---: |
| Cold fixture App Server spawn and initialize | 55.375 ms | 62.589 ms |
| Warm fixture send through validated terminal event | 1.159 ms | 1.499 ms |
| Fresh exec-shaped fixture spawn, stdin replay, terminal frame | 56.850 ms | 60.576 ms |

The warm fixture accepted a 158-byte JSONL request. Fresh fixture stdin carried a 9,639-byte synthetic transcript and evidence projection, including its newline. Formats and validation costs differ. The warm path includes a zero-cost fake admission callback and neither path runs inference. These numbers measure local process and transport work. They give no estimate of upstream tokens, provider cache hits, billing, or live first-token latency.

The security extension benchmark ran 21 new samples. With preflight and durable claim, acknowledgement and terminal commits, the warm fixture median was 14.009 ms and p95 was 19.647 ms. Cold fixture initialization was 150.036 ms median, and fresh exec-shaped fixture dispatch was 169.204 ms median. The payload sizes stayed at 158 and 9,639 bytes. Compare values within each run because machine load changed between the initial and extended runs.

| Installed Codex CLI 0.177.3, seven samples | Median | Range |
| --- | ---: | ---: |
| Fresh `exec --ephemeral --json --help` startup proxy | 42.0 ms | 38.8–50.3 ms |
| Cold App Server initialize | 321.2 ms | 275.9–336.1 ms |
| Cold initialize and five metadata calls | 2,156.5 ms | 1,938.3–4,325.9 ms |
| Same calls on an already initialized process | 446.1 ms | 409.0–518.7 ms |

Warm medians by method were 4.6 ms for account, 4.4 ms for effective configuration, 2.3 ms for configuration requirements, 433.7 ms for rate limits, and 2.9 ms for the model catalog. All 14 passes reported managed ChatGPT authentication, native-route metadata, an allowance snapshot with `ordinaryUsageAllowed: true`, and a catalog page. The real probe verifies metadata availability. Production admission also checks exact account and harness identity, effective restrictions, model and effort, credit state, and fresh quota windows. Warm reads can reflect internal caches, and model discovery cannot prove entitlement. A separate fresh diagnostic remains required per dispatch. The help command exits before live exec initialization. A same-prompt live comparison requires explicit authorization. [App Server protocol](https://learn.chatgpt.com/docs/app-server#authentication)

## Retained context and recovery

- An authorized follow-up sends the new question and newly authorized evidence projections. The active generation can retain only previously disclosed context covered by the current authorization. The fixture uses a conservative exact grant and expiry match, explicit history inclusion, and exact evidence ID, revision, and projection bytes. Tests show a reopened fixture thread recalls its own synthetic marker and evidence when the payload omits them. Other conversations and projects cannot recall that marker.
- An older grant, revocation, expiry, removed evidence, a source or projection revision change, a changed host transcript revision, history opt-out, or account and restriction changes block use of the old binding. A new review is required for a fresh generation. In a production host, compare effective history against the reviewed bounded transcript and all retained inputs and outputs. A fixture-supplied transcript revision exercises the invalidation rule. It leaves native compaction, bound transcript equivalence, and history edits to production acceptance. Revocation prevents future reuse and cannot retract an earlier disclosure or purge provider storage.
- Early notifications are buffered until the start acknowledgement. Terminal input and answer must match the dispatch and stream. Interruption, timeout, protocol error, or ambiguous delivery retire the generation. An unacknowledged turn with no proven ID stays unknown. A child restart within the same host can resume a clean thread only on a new authorized send after preflight. A full host reopen never restores in-memory grants or runnable bindings. Explicit reconciliation may establish provider terminal status and cannot publish an answer or authorize reuse.
- The fixture keeps its ledger outside provider session storage and serializes access with an exclusive Windows file handle. It writes and syncs a staged snapshot before replacement. The ledger stores no prompts, evidence bytes, credentials, or answers. The proof assumes intact fixture storage. A same-user process can tamper with files, and power-loss durability is untested.
- The Job Object owns process lifetime. Production needs a separate proof for filesystem, tools, and network behavior under the same-user BYOH boundary. An empty dynamic-tool catalog, rejecting approval RPCs, and read-only sandbox settings provide no assurance about autonomous built-ins. Test resume and managed stop under effective restrictions, and disable autonomous goals before any live resume experiment. T3 Code's source explicitly documents goal continuation at resume. [Pinned T3 Code adapter](https://github.com/pingdotgg/t3code/blob/c1bd1337c1b031597380159fdb96c6e4080ffa1b/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L908-L927)

The real CLI can emit additional notifications and different terminal hydration, including moderation and tool items. Native thread creation, live streaming, interrupt and resume semantics, Windows filesystem isolation, genuine account replacement, and inference timing remain release gates. Recovery currently reads a bounded fixture response. Native recovery needs bounded pagination and conservative handling when the exact turn or its input cannot be proved.

The installed CLI's `app-server generate-json-schema --experimental` output confirmed the fixture fields for thread start, resume and read, turn start and interrupt, terminal notifications, and assistant deltas. This checks field availability, including the experimental `excludeTurns` response-hydration option. It leaves runtime compatibility and ordering open.

## Minimal live comparison protocol

1. Obtain separate explicit authorization for up to six synthetic turns. Use two disposable test projects with the same synthetic CSV, model, effort, standard service tier, account and deliberately equivalent reviewed inputs. Pin the binary and profiles. Require the exact fresh guarded admission and spending attestation for each turn and verify the warm child independently. A denial or unknown capability stops the trial. The current purchased-credit verdict blocks it.
2. Run three matched turns per transport. Use a CSV with `A,10`, `A,8`, and `B,2` and a reviewed source label `QUILL-17`. First ask which label and row count the evidence supports. Then ask which label the analyst should use in the next step, without repeating the label in the question. Confirm the native request suppresses unchanged authorized evidence and prior text. After a deliberate child restart while idle, explicitly authorize an Analyze turn for totals by category. Fresh exec uses its normally reviewed bounded transcript each time. Restart consumes no inference and submits no prompt. Resume is eligible only after separate native goal/tool proof.
3. Score the first two answers for the exact label and three-row count where asked, a citation to the correct pinned source, and no unsupported factual claims. The Analyze answer must produce a valid typed `group`/sum proposal for that source revision. Compare against the local expected totals of A = 18 and B = 2. Any DuckDB execution uses the existing separate analyst approval and host validation. Record native thread and turn IDs locally, and reject unexpected tools, moderation ambiguity, settings changes, duplicate dispatch, or a continuation without an explicit Send. Stop without retry on any uncertain outcome.
4. Record redacted monotonic durations for admission, prepare/claim, process initialization or thread attach, first validated turn event, first assistant delta when available, terminal validation, and commit. Report per-turn durations and the range. Count outbound bytes, reused evidence and history, and provider-reported tokens/cache only when available. Use separate fixtures or additional approvals for cancellation and external account switching. These six turns are a feasibility sample.

## Phased migration

1. Prove the pinned Windows runtime enforces the verified startup settings through thread lifecycle and denies autonomous goal/tool activity. Exercise account-switch detection and native event, moderation and bounded reconciliation behavior. Run the separately authorized comparison only when every admission and safety gate passes.
2. If the proof passes, accept a separate ADR. Specify storage and deletion behavior and add project-owned durable bindings and a provenance ledger, including provider identity, protocol and policy, reviewed effective inputs, the native IDs, and terminal disposition. Resolve retained-context review and crash reconciliation before exposing any runtime choice.
3. Gate a Windows opt-in on native acceptance covering consent, source and project races, Stop, restart, and fault handling. Keep the operator-selected fresh exec route available. Never switch or retry after ambiguous dispatch. Typed analytical requests, approvals, execution, source identity, citation validation, and provenance remain DataForge host responsibilities.
