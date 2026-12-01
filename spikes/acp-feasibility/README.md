# Disposable Codex ACP feasibility probe

This is a transport and lifecycle probe, not a DataForge integration. It uses a synthetic CSV, a synthetic out-of-workspace sentinel, a temporary `CODEX_HOME`, and a localhost mock Responses endpoint. It supplies no provider credential and opens no project database. The adapter is a child process; the script removes its per-run fixture after exit.

From the repository root on Windows:

```powershell
npm.cmd install --prefix .acp-proof @agentclientprotocol/codex-acp@2.12.1 --ignore-scripts --no-audit --no-fund --cache .acp-proof-cache
node --check spikes/acp-feasibility/probe.mjs
node spikes/acp-feasibility/probe.mjs
```

The pinned adapter package bundles Codex CLI 0.172.0. Delete `.acp-proof` and `.acp-proof-cache` after the run. The script fails if initialization, local gateway authentication, session creation/listing, streamed text, turn cancellation, or same-process close/load fails.

The shell probe deliberately does **not** assert a confinement result. It sends a mock model function call attempting to read a synthetic sentinel outside the session `cwd` and reports the requested call, permission count, tool updates, and whether the sentinel reached the gateway. In the recorded run the call produced no tool update or permission request; therefore neither tool invocation nor denial was proven. It does not exercise MCP, a real provider, project data, operating-system isolation, live tool cancellation, or crash recovery.

Official references: [adapter README](https://github.com/agentclientprotocol/codex-acp/blob/main/README.md), [pinned release](https://github.com/agentclientprotocol/codex-acp/releases/tag/v2.12.1), [adapter development and recovery notes](https://github.com/agentclientprotocol/codex-acp/blob/main/readme-dev.md), [ACP security](https://agentclientprotocol.com/protocol/v1/security), [ACP prompt/cancel](https://agentclientprotocol.com/protocol/v1/prompt-turn), [MCP-over-ACP bridge](https://github.com/agentclientprotocol/codex-acp/blob/main/docs/mcp-over-acp.md).
