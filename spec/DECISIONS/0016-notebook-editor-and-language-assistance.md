# ADR 0016 — Notebook code editor and local language assistance

- Status: Accepted for Phase 10 on 2026-12-15.
- Date: 2026-12-15.
- Scope: Editor selection, data ownership and language assistance for [Notebook 2.0](../NOTEBOOK_2_0.md).

## Context

The Notebook previously used an active Textarea and a plain source preview. It needs language-aware editing within the existing cell layout. DuckDB and IPython already have distinct trusted execution paths. The editor needs local metadata from them without acquiring permission to execute.

## Editor options

| Option | Fit for DataForge | Cost and limitations |
| --- | --- | --- |
| Keep the Textarea | Native editing semantics and current integration. Static highlighting could improve previews. | Editable rich highlighting requires a synchronized overlay or a custom editing surface. Completion ranges, folding, diagnostics, undo and layout synchronization become DataForge maintenance. |
| CodeMirror 6 | Modular language, bracket, indentation, folding, completion and lint APIs. Lezer token spans can share the editor's highlighting in static previews. Opt into the features the Notebook uses. [Reference manual](https://codemirror.net/docs/ref/) · [Python module](https://github.com/codemirror/lang-python) · [SQL module](https://github.com/codemirror/lang-sql) | Integration must prove focus, selection, undo, wrapping, IME and native overlay positioning. SQL support offers schema completion and configurable dialects. DuckDB-specific syntax and folding need fixtures. Runtime accuracy still comes from the DataForge host. |
| Monaco | Models, rich interactions and provider APIs suit a desktop-style editor. Custom language providers could use the same host data. [Monaco README and FAQ](https://github.com/microsoft/monaco-editor#faq) | Larger integration surface for cells, including model disposal and worker setup for language services. The VS Code extension ecosystem does not carry over directly. DataForge would still supply DuckDB and active-kernel semantics. |

## Decisions

1. Use CodeMirror 6 for the active Code cell and shared static highlighting for previews and historical source. Keep Markdown native. Assign shared semantic token classes for SQL and Python syntax. Style editor chrome through application CSS variables, using Mocha as the current palette. Palette changes require no editor configuration transaction. Keep language and read-only changes in CodeMirror compartments and leave editor lifetime tied to the edited document. Preserve existing cell interactions. Record build overhead and rendering measurements in [progress.md](../../progress.md).
2. Use local syntax services and a bounded Rust-owned relation catalog projection for SQL. Reuse execution's naming and availability rules. Use the published SQL language module with narrowly tested DuckDB additions. The DuckDB CLI autocomplete extension is available upstream, but adding it to the embedded runtime would introduce a query/extension dependency for a job that can use existing metadata. [DuckDB autocomplete extension](https://duckdb.org/docs/current/core_extensions/autocomplete)
3. Reuse the active IPython session and existing Jupyter bridge for supported runtime metadata. Gate standard completion and inspection on measured compatibility and no draft evaluation. The IPython completer can consult custom matchers and use configurable evaluation, so a standard message by itself is insufficient evidence. Support a bounded fixed metadata reader where needed and always keep a renderer-local fallback. No LSP, AI, network service, or second kernel is required for standard completion. [Jupyter messaging](https://jupyter-client.readthedocs.io/en/stable/messaging.html#completion) · [IPython completer](https://ipython.readthedocs.io/en/stable/api/generated/IPython.core.completer.html)
4. Reuse the typed chart renderer and project-owned Execution records. A Notebook Chart owns a pinned bounded preview/configuration binding. History reads existing records. A read-only Notebook Summary popover reads ephemeral kernel metadata. The source-only `.ipynb` adapter uses native file dialogs and a documented nbformat v4 subset. It preserves approved source and metadata in a new Notebook transaction and reports omissions.
5. Keep Notebook policy outside the editor interface so a future Scripts workspace can reuse editing and highlighting with its own document lifecycle. Notebook owns cell commands, saves and Run. Rust continues to own execution scope, validation, provenance and artifact writes.

## Signature and documentation implementation

CodeMirror owns signature positioning, hover and completion details. Python runtime inspection extends the fixed comm with a versioned symbol lookup scoped to the current idle kernel generation. Supported functions expose bounded parameter names, kinds, optionality and plain-text documentation. Common DuckDB hints use a small documented local catalog. Static hints stay available when the runtime cannot answer, and the editor discards obsolete replies. Notebook injects its runtime lookup through the reusable editor interface.

## Consequences and gates

The editor becomes a dependency for Code authoring only. Shared app controls still follow [ADR 0010](0010-design-system-foundation.md). SQL and Python remain explicit trusted local actions under [ADR 0011](0011-notebook-execution.md) and the scope in [ADR 0005](0005-dataset-sql-boundary.md) and [ADR 0008](0008-python-execution.md). This decision grants no agent execution capability.

Accept the editor only after focused keyboard, preview, accessibility and native performance tests. Accept kernel enrichment only with real-environment tests for side effects, timeouts, busy/restart handling, and correct fallback. Accept persistence work after ownership, migration, missing-data, and reopen tests. Record proof and compatibility limits in progress before enabling the corresponding slice.
