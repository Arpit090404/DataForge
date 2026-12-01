# DataForge

Windows-first, local-first analytical workspace controlled by the analyst.

**Next focus:** Analytical Audit of Notebook work. **Working name:** DataForge.

Analysts author and run analyses, then manually select Notebook cells for scoped deterministic validation and optional AI advice. Planned audits link findings to reviewed evidence, disclose uncertainty, and become outdated when reviewed work changes; they never certify correctness. AI cannot modify cells or execute arbitrary code. Conversational data investigation is a separate planned feature. ACP feasibility is paused.

## Repository map
- `AGENTS.md`: engineering rules.
- `.codex/`: Codex project configuration and subagents.
- `spec/`: product, UX, architecture, security, and testing specifications.
- `spec/DECISIONS/`: architecture decision records.
- `tasks/`: roadmap and milestone acceptance criteria.
- `progress.md`: current implementation status, verification, and next work.
- `apps/desktop/`: Tauri desktop app with local project, CSV inspection, and Rust-hosted DuckDB analytics.
- `services/analytics/`: planned Python worker; not part of the current slice.
- `contracts/`: versioned cross-process and tool contracts.

## Current status
The local desktop app supports SQLite-backed projects, CSV inspection, typed DuckDB analytics, Notebook authoring and explicit trusted-user SQL/Python execution, named results, and backend investigation/evidence records. Analytical Audit, conversational investigation, Dashboard, provider integration, and the planned analytics worker are not implemented. Trusted Python retains ordinary user privileges. Full storage-ownership and recovery gates remain open; see [progress.md](progress.md) for verification and limits.

## Run on Windows
Install Node.js, Rust with the MSVC toolchain, and the Windows prerequisites for Tauri 2 (including WebView2). From the repository root:

```powershell
cd apps/desktop
npm install
npm run tauri:dev
```

In the app, create a project by choosing its name and a parent folder, or open an existing DataForge project folder. Add a CSV from Sources, select it, and use Explore this dataset for bounded analytical operations. The original CSV is referenced and read, never rewritten. Previews show at most 100 rows by default; profiling scans at most 20,000 rows or 32 MiB and labels incomplete counts. Analytics materializes a registered CSV on first use, up to 64 MiB or 250,000 rows, and returns at most 200 rows per page and 1 MiB of values. A project stores `project.sqlite` and, after the first analytical operation, `analytics.duckdb`. Execution history persists, while result pages are transient. CSV export writes only the displayed page to a new file. Use `npm run build` for the frontend and `cargo test --manifest-path src-tauri/Cargo.toml` for Rust tests.

To build a standalone Windows executable from `apps/desktop`, run `npm run tauri:build`, then launch `src-tauri/target/release/dataforge.exe`. The `--debug` build loads the Vite development URL and needs `npm run dev` running; it is not standalone. Bundling is currently disabled, so neither command produces an installer.

Start with `spec/PRODUCT.md`, `spec/UX_SPEC.md`, `spec/ARCHITECTURE.md`, and `tasks/ROADMAP.md` for the planned product beyond this slice.
