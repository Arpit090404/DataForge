# Execution security

**Status:** Requirements baseline. Typed analytics and explicit trusted-user Notebook SQL/Python are implemented; autonomous code and OS-confined execution remain unavailable.

## Local investigation approval (2026-11-30)

**Current milestone status (2026-12-05):** The Analytical Audit host scope/disclosure and guarded Codex advisory path described below are implemented. The earlier proposal wording is historical. Conversational execution remains unimplemented and is governed by [ADR 0013](DECISIONS/0013-conversational-investigation.md): a model may propose only a versioned typed operation; the analyst must approve the exact request, and the Rust host rechecks project, source fingerprint, grant, and limits before using the existing investigation-step execution path. No App Server approval event or prompt grants execution authority. Codex remains a trusted same-user process, without proven strict filesystem isolation.

**Audit direction amendment (2026-12-01, planned):** Reviews are manually initiated and operate on host-assembled recorded material. The AI has no cell mutation or arbitrary-code execution interface and cannot invoke trusted Notebook Run commands or the local-user investigation approval command. Scope selection and provider disclosure are separately confirmed and checked by the host; model responses cannot expand either. Suggested corrections are inert advice for analyst action. Context assembly never runs reviewed code or replays analytical results to fill gaps. ADR 0012 defines the audit lifecycle; ADRs 0006–0007 define permission/disclosure constraints. ACP feasibility is paused. These proposed controls are not implemented capabilities, and the trusted Notebook privileges described below remain unchanged.

Phase 3 evidence commands accept only successful project-owned executions with inspectable results. A result ID must belong to that execution and resolve in the existing registry. A typed execution can be attached to a Notebook Result block only when it has a replayable representation; creation of a new Notebook, Result block, and attachment share one SQLite transaction. Publishing uses the existing named-result validation and blob budget and rejects incomplete replay pages. Authored findings cite evidence IDs within the same investigation and require an inspectable supporting citation. Reads retain citations after alias retirement, source change, Notebook deletion, or named-result release and report those states. These local-user commands grant no ACP/provider access to trusted Notebook SQL or Python.

Phase 2 adds a trusted local-user Tauri approval for a specific active investigation step, registered dataset fingerprint, and typed rows/group operation. The host checks the active project, step state, exact approved parameters, current source, and existing analytics limits again when claiming the run; a forged or stale approval cannot create a linked execution. The step claim and execution insert share one SQLite transaction. Cancellation is a request until the existing analytics path records a terminal status. This is not an ACP or MCP permission grant, and it does not isolate the host process from other user files or the network.

## Larger trusted Notebook handoff (2026-11-29)

### Native Python file references

For explicit trusted Python, the host initializes the kernel working directory and updates it when registrations change only if the user has not moved away from the previous host directory. A user `os.chdir()` therefore persists across later cells until the user returns to the host directory or restarts the kernel. If all registered CSV paths have one parent directory and distinct case-insensitive filenames, that parent is the host directory, so standard calls such as `pd.read_csv("BigMart_Sales.csv")` read the original file with no copy or link. Otherwise the host uses the project-owned `notebook_files` directory; plain filenames do not alias ambiguous or cross-directory sources. `dataforge.file(name)` resolves a ready registered source name or stable `dataset_<id>` handle through the host and returns its original absolute path for use with standard file APIs. Missing/changed sources and ambiguous names fail explicitly. The host records file references as exposed source IDs and fingerprints in execution provenance without storing their paths. This records a reference request, not proof that the file was read. Plain relative reads cannot be attributed to individual sources by the host; use `dataforge.dataset(name)` for typed, bounded, provenance-aware transfers.

Kernel restart resets the working directory to the current host choice; project switching closes the old kernel. `notebook_files` is user scratch inside the project and is not automatically deleted. No symlinks, hard links, or source copies are created. [Windows hard links share source bytes and security settings](https://learn.microsoft.com/en-us/windows/win32/fileio/hard-links-and-junctions), so writes through an alias would modify the original; symbolic links likewise do not create a read-only execution boundary. Direct Python file reads retain normal user privileges, can modify source files, bypass DataForge's analytical transfer limits, and have a file-change race after host resolution. They are not a sandbox or a substitute for the managed dataset API.

Each complete table also has a 1,000,000-cell cap so small null values cannot bypass the memory budget.

SQL and Python analytical tables are complete only after the host validates the 8 MiB/100,000-row per-table budget. SQL worker requests containing named result rows are capped at 32 MiB; Python has a 16 MiB combined input and publication budget. Oversize tables fail without a reusable result. SQL display output remains a separately bounded 200-row preview with an exact complete row count; its `has_more` flag describes only that preview. The version-3 Python bridge resolves dynamic names through Jupyter stdin requests to the Rust host during execution. The host still checks active-project ownership, ready source status, aliases, stable IDs, and transfer size and records the resolved identities in execution provenance. Other interactive Python prompts are rejected by this bridge. Named results remain content-addressed project-owned blobs with explicit release and reference-aware cleanup; schema version 7 stores small row-count/schema metadata for listing. The managed `dataforge.dataset()` and `dataforge.result()` helpers supply typed rows without a project path or storage write handle; the trusted `dataforge.file()` helper intentionally supplies a registered source path. The Python kernel retains its normal user privileges, and neither it nor the SQL child has tested OS memory isolation.

## Named result handoff (2026-11-27)

This records the initial small-table handoff; the 2026-11-29 section supersedes its transfer and preview bounds.

Named results are host-owned project records backed by validated content-addressed blobs. A SQL query child receives only explicitly referenced complete table rows and query-local view names; it cannot publish directly to project storage. The trusted Python bridge may stage a bounded DataFrame, but the Rust host commits it only after a successful matching execution. Names and result IDs are resolved within the active project. A release tombstones the record and removes its blob reference; cleanup does not remove bytes still referenced by a saved Code output or another result. A preview with `has_more=true` cannot be published or transferred as complete input. These controls preserve the existing trusted local-user boundary; the Python kernel retains normal account privileges and the SQL child is not an OS sandbox.

## Named dataset handoff (2026-11-27)

This records the initial literal-name handoff; the 2026-11-29 section supersedes its Python request and size bounds.

The Rust host resolves project dataset names and stable IDs, checks ready status and source limits, and pins existing on-demand DuckDB representations before trusted local-user SQL or Python execution. SQL query children create temporary named views on a read-only DuckDB connection; the host records all exposed input identities and versions. The Python bridge requests only literal dataset names found during source preflight. The host returns bounded typed rows with provenance and rejects a dataset over 200 rows, a table over 1 MiB, or combined inputs over 3 MiB. It also rejects a truncated saved SQL result as a complete Python input. No dataset path, project database connection, or project write handle is passed through this API. The trusted Python kernel still has the user's normal OS privileges independently of the handoff; SQL's query-local views and name matching are not an authorization parser or an OS sandbox. Dynamic Python name expressions are unavailable in this phase.

## Trusted Notebook Python boundary

A saved Python Code cell runs only after the local user presses Run and selects an existing environment with `ipykernel` and `jupyter_client`. The Jupyter kernel persists for the active notebook, so variables and imports can affect later cells. The host records the submitted code, environment version, cell/notebook IDs, timing and status; bounded text, structured tables and PNG/JPEG images are saved with the execution and restored without rerunning code. The bridge discards executable and unsupported MIME data, parses Pandas-style table HTML into text cells, checks image base64 and signatures, and caps total output at 1 MiB with a 768 KiB per-image bound. Rust validates the versioned response and the WebView constructs only PNG/JPEG data URLs; raw HTML is never inserted into the DOM. Interrupt is cooperative Jupyter interruption, restart clears kernel state, and leaving the notebook requests kernel shutdown. The kernel has the user's normal filesystem, network and subprocess privileges. There is no OS sandbox, hard memory/CPU quota or guaranteed cleanup after a host crash. Agent-generated Python remains disabled.

## Trusted Notebook SQL boundary

The explicit Notebook Run action accepts saved SQL Code cells and executes their query in a short-lived child of the desktop executable. The Rust host owns registered-source resolution, materialization, SQLite execution history, and acceptance of bounded output. The query child opens the analytical DuckDB database read-only with external access and extension autoload disabled. It has the same Windows user privileges as the host. Direct-child termination handles cancellation, deadline and native crash without treating a subprocess as a sandbox. It does not confine filesystem/network access or descendants, and does not impose hard CPU, memory or scratch quotas. Only user-initiated trusted SQL uses this path; agent SQL and Python remain disabled.

Validated Python and SQL outputs are persisted as versioned, size-limited SQLite snapshots keyed to immutable executions. Large Python image payloads use content hashes for deduplication. Reopening a notebook reads snapshots without invoking DuckDB or a kernel; hash mismatch makes the output unavailable while the notebook remains editable. Saved output does not restore Python kernel state or make an execution reproducible.

Selected SQL–Python data inputs are resolved by the Rust host. The bridge receives a bounded JSON snapshot of values and provenance, not a DuckDB or SQLite path, connection or write handle. The host validates registered dataset status or a successful project-scoped SQL execution ID before transfer; a missing selection or later run without it cannot read the prior attached input through `dataforge`. This API grants no additional database write access. Trusted Python still has the local user's ordinary filesystem and network privileges, so this data handoff is not a sandbox or protection against deliberately privileged Python code.

## Current local analytics boundary

The typed analytics command accepts structured operations against a registered CSV ID, validates columns/operators, binds filter values, and constructs SQL only from application-owned expressions and generated physical names. DuckDB external access and extension autoload are disabled for these connections. The host limits source input to 64 MiB/250,000 rows, result pages to 200 rows/1 MiB, and one operation at a time, with best-effort 30-second interruption and user cancellation. These are application and DuckDB controls within the user's process identity, not filesystem/network isolation or a hard process resource boundary. The persistent DuckDB database is not subject to a proved disk quota; concurrent-host ownership and cross-store orphan recovery are not yet implemented. No Python worker or generated code runs in this slice.

Proposed ADRs 0005â€“0008 define the initial SQL, agent, disclosure, and Python boundaries. None is verified by implementation tests. Arbitrary generated Python is deferred from the initial release.

## Codex advisory stream

The disabled Codex adapter accepts the pinned 0.172.0 JSONL sequence for one thread and one turn. The host accepts completed warning items after the thread starts, including before the turn starts. The same item shape can signal a model reroute or dropped events. Both cause the host to stop the attempt and withhold publication. Unexpected tool items, fatal errors, invalid order, incomplete output, and nonzero exit also prevent publication.

For failed attempts the host can store one rejected-frame summary and stderr counts in project SQLite. The summary keeps only allowlisted protocol categories, parser phase, a rejection reason, and the frame's byte count. The stderr counter caps at 16 KiB and records whether more bytes were observed. The host does not store raw stream frames, stderr text, prompts, or credentials in these diagnostics.

## Threat model
Treat generated Python/SQL, imported files, tool arguments, and artifact metadata as untrusted. Protect credentials and project boundaries. Assume accidental over-approval is possible.

## Trusted worker boundary
The analytics worker runs application-owned, reviewed Python code for parsing, profiling, statistics, and result shaping. It does not run agent/user Python or own authoritative DuckDB/SQLite/artifact writes under the proposed ADR 0009 amendment. Input files remain untrusted; parsers and native libraries can crash, exhaust resources, or be vulnerable to compromise. The host brokers approved input and owns project mutations. A process with the same unrestricted user identity can still open project files by path, so IPC discipline, a minimal environment, and a Job Object do not enforce this boundary. AppContainer or restricted-token/ACL enforcement, including out-of-job descendants and inherited handles, remains unverified until the [storage-ownership spike](STORAGE_OWNERSHIP_SPIKE_PLAN.md) passes on supported configurations. Do not describe the worker as sandboxed.

## Objectives
Preserve source data; restrict execution to approved resources; prevent secret leakage; make network access explicit; bound CPU, memory, time, output, and disk; require approval for destructive operations; enforce permissions in host/runtime.

## Permission categories
Reading registered datasets/artifacts; writing derived artifacts; SQL execution; future arbitrary Python execution; remote DB access; network access; modifying/deleting source data; exporting reports. Default to read-only source access and project-scoped derived output.

## Isolation
A process boundary is not a security sandbox. ADR 0008 compares Windows restricted tokens, AppContainer, Job Objects, and Windows Sandbox and proposes deferring arbitrary Python. Job Objects help manage lifetime/resources but do not alone isolate filesystem or network. Document actual guarantees before adding executable code support.

## Filesystem
The host alone opens approved source/project paths and writes authoritative storage; broker input bytes to the worker and receive bounded output through IPC. Canonicalize paths and defend against traversal, reparse points, hard links, and swapped directory/file identities. Do not trust agent or worker path strings. Keep worker scratch outside the project authority tree; never promote a worker-writable file by rename. Do not expose home directories, browser profiles, SSH keys, or unrelated files. The OS must deny the worker and any escaped process project write access and writable-handle inheritance; this is a release gate, not an implemented guarantee.

## Network
Default analytics operations must not use network features. Remote database access is explicit and separate. Without tested OS controls, this is application policy, not a guarantee that a compromised trusted worker cannot reach the network or unrelated user files. The proposed AppContainer worker would receive no network capability, but actual Python/broker behavior must be tested. Arbitrary generated Python remains deferred. Disclose when provider/remote connections require data to leave the device.

## Secrets
Use OS secure storage. Separate credential references from metadata. Redact secrets from logs, prompts, artifacts, and crash reports. Do not pass all host environment variables to generated code or put secrets in command-line arguments.

## Resource controls
Set configurable wall-time, memory/CPU/process, output, temporary disk, query-row, and concurrency limits. Cancellation must terminate or safely interrupt relevant child processes.

## Approval UX
Show action, files/datasets/connections, read/write effects, network use, output location, and reversibility. Avoid vague approval prompts.

## Release gate
Do not advertise Python execution as sandboxed until filesystem, network, process, and resource boundaries are tested on supported Windows versions. Do not start storage reconciliation if exclusive host ownership or the worker's lack of authoritative write rights is unproved or fails; Job membership alone does not satisfy this condition.
