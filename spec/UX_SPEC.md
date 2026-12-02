# UX specification

**Status:** Draft baseline. The user-supplied dark three-panel mockup is the primary reference.

**Revised 2026-12-02:** The Notebook toolbar groups Run Cell, Run All, conditional Stop, and Restart, and separately groups Save, Add cell, and Notebook options, using the shared Base UI styled ButtonGroup. The centered workspace switcher uses Base UI Tabs with stable Chat, Notebook, and Dashboard panels; Notebook stays mounted while inactive and selecting a source activates Chat. The sidebar search Input Group uses the 28 px small control height. Workspace text keeps DataForge's Inter Variable and type tokens, and rendered Notebook prose adopts Typeset-style rhythm without applying prose rules to controls or tables.

**Revised 2026-12-02:** The shared sidebar fills the window below the custom title bar. Its header stacks DataForge, the project name, and a persistent search Input Group that filters Sources and Session Results. The title bar does not repeat project identity. Sources uses an ellipsis Base UI action menu for Add CSV source and Refresh source status. The Notebook editor path uses a semantic Breadcrumb with Notebooks as the back action and its editable title as the current page. Existing action menus share the repository-owned Base UI dropdown styling. This supersedes earlier sidebar search and Sources glyph placement below.

**Revised 2026-12-01:** The shared project sidebar places Session Results directly beneath Sources as an expandable menu row in Chat, Notebook, and Dashboard. It opens a downward inline list of project-backed named results. Without an open project, it shows a No project open state. This supersedes the earlier Notebook-only, bottom rail placement described below.

**Revised 2026-11-29:** Notebook SQL Code displays at most 200 preview rows while complete SQL and Python named results may be larger within explicit analytical byte and row budgets. The Code preview states its relationship to the complete table. Python dataset and result references may use variables. The sidebar layout and design tokens remain as revised below.

## Notebook Data Explorer amendment (2026-11-27)

**Revised 2026-11-28:** Notebook keeps the resizable left Sources rail and central canvas without a right inspector. Sources retains its refresh and register glyphs, while the duplicate Add CSV footer is removed. A compact search glyph opens an inline search field that filters source names and named results. One Session Results row above the rail footer expands an inline list upward, shrinking the scrollable Sources area rather than opening a floating popup. It contains all project-backed named results, including persisted historical and unavailable records, without a second section. Distinct table and spreadsheet glyphs identify Python DataFrames and SQL tables; names and metadata use muted colors. Result entries show known complete row counts, typed columns, status, copyable SQL/Python references, and provenance; release uses the shared destructive confirmation. The section refreshes on publication, release, source changes, and project switches, and is hidden in Chat and Dashboard. Display previews remain within Code cells and are never reusable results. This revision supersedes the earlier right-inspector and popup layouts in this section and older Notebook inspector wording below.

## Trusted Notebook dataset access amendment (2026-11-27)

SQL and Python Code cells run on explicit local-user action. They no longer show per-cell registered-dataset selectors. Each Code panel lists usable registered names or stable handles in compact, token-styled text beside the existing Run and output controls. SQL references quoted names and can join registered datasets; Python uses literal `dataforge.dataset("name")` calls and retains its existing optional saved SQL-result selector. An ambiguous display name shows its stable handle. A Python input that exceeds 200 rows or transfer bytes fails with a visible error rather than supplying a partial DataFrame. SQL output still labels its bounded display when more rows exist. The existing left Sources navigation and central Notebook layout remain; this phase adds no Data Explorer inspector. Earlier inert-Code and selected-source wording below is superseded for this trusted local-user execution slice.

## Analytical Audit direction (2026-12-01, planned)

Notebook is the analyst's authoring workspace. Provide an explicit, keyboard-accessible way to mark one or multiple cells as audit targets; this is distinct from ordinary edit selection. A manually opened review scope shows targets and suggested supporting context separately. Context suggestions identify recorded versus inferred relationships and unknown Python lineage; none is included automatically. Preserve the approved shell and shared design-system components; this decision does not add a permanent Notebook inspector or chat composer.

Before starting, show saved revisions, execution choices, available outputs/schema/provenance, missing or truncated material, and excluded unsaved edits. Confirm scope, then separately preview and confirm exactly what the named provider will receive. A changed package requires reconfirmation. Offer local deterministic review without provider disclosure. No edit or rerun automatically starts a review.

Review results distinguish deterministic observations, AI advisory findings, and analyst interpretations, with clickable stable evidence references, uncertainties, and suggested corrections. Corrections are inert advice for manual editing and normal Run actions. Display completion separately from current/outdated status and unavailable evidence, explaining changes since review; never display a correctness certificate. Cancel, failure, interrupted, empty, and missing-context states retain inspectable history.

Chat is a separate conversational investigation feature. It does not select audit targets, start audits, inherit disclosures, or apply corrections. Explicit links may connect views without merging their workflows. This amendment supersedes agent-led activity and shared-active-investigation assumptions below; detailed lifecycle belongs to ADR 0012, avoiding a separate audit UI specification until implementation.

## Intent

A quiet, compact, technical desktop workbench. Avoid generic chatbot layouts, conventional BI home pages, and overloaded IDE toolbars.

## Global layout
- In Chat, a full-height left project sidebar with one unlabeled group containing expandable Chats, Sources, and Session Results rows in that order. Chats has a disabled plus action; Sources has an ellipsis action menu. The header stacks the app name, project name, and search field; there is no footer.
- Large central workspace.
- In Chat, a contextual right inspector, collapsible, and a bottom composer anchored in the central workspace.
- Compact top-center segmented switcher: Chat / Notebook / Dashboard.
- Subtle separators; resizable panels where practical.
- Notebook takes the central workspace for both Home and Editor. It keeps the project sidebar shell with Chats and Sources. The sidebar remains optionally collapsible and resizable. Inspector and chat composer do not occupy notebook space. The global title bar and project identity remain visible, with a clear way back to Chat.

## Threads
The Chats row is the future entry point for project conversations. Until conversation persistence and selection exist, its submenu shows an empty state and its new-chat action is disabled. Planned conversation management includes new, select, rename, archive, and delete.

## Sources
List local files and database connections. Add-source action; import/connection status; expandable datasets/tables. Removing a registration must be distinct from deleting an original file.

## Central workspace
**Chat:** conversation, plan, agent activity, tool/execution summaries, approval requests.  
**Notebook:** Notebook mode opens a project-scoped Home browser with a Notebooks heading, project name, a small primary New Notebook action aligned with the title, adjacent 28 px title-search and sort controls, and a compact list with notebook title, modification time, cell count, and row actions. Search is at most 280 px wide; the 120 px sort Select has Last modified and Name choices, with an accessible label and no redundant visible prefix. Rename and confirmed deletion are available from each row. While the initial list loads, Home shows a loading status rather than an empty-project claim. A failed initial load shows an error with Retry; retry stays visibly busy and may be repeated after failure. A later refresh failure keeps an already loaded list visible with separate error feedback. An empty project explains that notebooks hold text, code, and analytical results and offers creation only after a successful zero-item response. Creating a notebook opens its editor immediately. Home rename drafts participate in project-switch discard protection and are saved before opening, creating, or deleting another notebook. Returning Home saves current editor drafts and title first; a failed save keeps the editor open with its content intact. There is no cross-project notebook list.

The Notebook editor fills the available workspace height and scrolls independently. The sticky Notebook toolbar groups the Notebooks breadcrumb and editable title on the left, with live save status, Save, Add cell, and More notebook options on the right. Add cell appends Code or Text. Save uses the existing save handler and is disabled while busy or clean. More notebook options opens the shortcut reference and execution availability note. Content is centered at a readable width, while wide results can use the available space. Cells form a continuous document without visible type/number labels; accessible section names retain identity. Floating actions appear on hover, selection, keyboard focus or while actual unsaved/deletion feedback is shown. Selection changes a neutral border without recoloring the cell. Text cells display safe Markdown as document content and transition into editing. Code cells show monospaced source, Python or SQL metadata, a non-numeric execution prompt outside the bordered source/output frame, and a factual initially empty output area; code editing has sensible height and indentation without a resize handle. Analytical Result cells reference an existing successful application-defined execution and show its output with subdued provenance. Saved-execution choices and Result headers identify the current registered source, operation, concise saved inputs, and time; exact IDs, source fingerprint, and full parameters remain in details. A missing registration is labeled unavailable, rather than assigned an inferred name. Result replay stays bounded and on demand, with an unavailable state; it does not create a snapshot or new execution, and unsorted row order may vary. Markdown renders headings, paragraphs, emphasis, lists, links, inline code, and fenced code without executable HTML. Code cells must not imply that source has run. General SQL and arbitrary Python execution remain deferred.

Below the cells, Built-in analysis configures typed row viewing with filters/sorting or grouping with count, sum, average, minimum, maximum, and distinct count. It reads the selected ready source's columns, keeps filters/sort/page size in a compact disclosure, and sends a structured request to the existing Rust/DuckDB executor. Success records a new execution and adds its bounded result as a Result cell. Edit analysis on a Result cell loads its supported saved parameters; rerunning retargets that cell to the new execution without changing its identity or position. Earlier executions remain in project history. After reopening, Load result replays the pinned representation. Cancel becomes available when the backend reports the submitted execution active. Failed or cancelled operations leave the existing cell reference intact. Nested saved filter groups remain readable in provenance but cannot yet be edited in the Notebook builder. Python and SQL Code cells stay inert.

Loaded Result cells show a compact row range, page size, and Previous/Next controls for row and grouped results. Changing page size starts at offset zero. Empty and final pages disable unavailable navigation; a page load keeps the prior page visible, and a failed page offers Retry for that requested offset. The header and details continue to describe the original saved execution while page controls request transient replay pages.

Contextual insertion controls appear on hover or keyboard focus at cell boundaries, including above the first and below the last cell. They offer shared secondary/small rectangular + Code and + Text Buttons that straddle a 12 px gap between cells. Their hover area is stable across pointer movement, does not cover content, and their actions persist a cell at the indicated position, select it, and focus its editor. A selected Text or Code cell in preview mode shows a contextual Edit action. The cell menu gives a keyboard-accessible editing, insertion, and movement alternative. In command mode, clicking selects a cell; Up/Down changes selection, Enter edits selected Text or Code, A/B insert Text above/below, and D twice within a short visible confirmation window deletes the selected cell. Escape returns to command mode. Normal editor typing, text selection, and cursor navigation stay in the editor; Tab inserts two spaces in a Code editor and Shift+Tab moves focus. Shift+Enter saves the current source cell and selects the next without executing or replaying; Ctrl+Enter saves without moving; Ctrl+S saves title and source drafts. Title, source and language drafts also save after 1200 ms idle; a failed save keeps the draft and shows an error until another edit or explicit retry. Drafts survive view switching; project switching retains its discard protection. Reopening restores persisted content and order from the existing project store and a sensible selection.

The cell menu presents available Edit/Preview first, then Code/Text insertion above or below, movement, and destructive Delete. The Shortcuts popover groups command-mode, editing, and saving keys; save descriptions must not imply code execution.

**Dashboard:** generated charts, tables, metrics, and findings.

These are views over one investigation model, not separate apps or duplicated state.

## Inspector
Contextual and collapsible where shown. Chat: objective, plan, data context, agent status. Dashboard: selected chart configuration, filters, and source artifact. Finding: explanation and evidence. Notebook cell metadata and execution details belong in the notebook content or an explicitly opened view; Notebook does not reserve inspector width. It is not a second chat panel.

## Composer
Multiline input, send/stop states, dataset/artifact references, clear provider connectivity and approval state. Do not imply DataForge manages subscriptions or billing. Never silently upload local data.

## Interaction and states
Selecting an investigation loads shared state across modes. Artifacts selected anywhere open in inspector. Approval prompts identify action, scope, inputs, and consequences. Cancellation is available for active work. Each data-driven panel defines empty, loading, populated, error, stale/disconnected, and permission-required states.

With no project open, the central welcome state offers Create project and Open project using the existing project actions. In a project with no registered sources, the central workspace offers Add CSV source using the existing registration action and explains that the selected file opens a preview, column profile, and analysis controls. After a source is registered, the first-source prompt disappears and the selected source workspace takes its place. Toolbar and sidebar actions remain available.

An analytical result displays the exact operation configuration used for its successful execution. Editing query settings, starting another run, or failing validation/execution leaves the prior result visible but clearly stale. Export is unavailable until a successful result matches the current settings; pagination retains the original result configuration.

Execution history presents the saved operation, available filters, grouping, measures, sort, page settings, status, and elapsed time in readable text. Optional settings absent from an older record are omitted. Selecting an entry reveals its full summary and any recorded error; a native Technical details disclosure retains the exact saved parameter string and execution provenance. History does not store result pages.

The analysis builder presents operation choice and Run as the main path. Group by and aggregations appear when the grouping operation is selected. A native disclosure holds optional filters (including nested AND/OR groups), multi-column sorting, and page size. A short live summary beside Run states the current operation, filter and sort presence, grouping/measure counts when applicable, and rows per page. A validation failure opens the disclosure when its control is inside and displays the message beside that section. Results remain directly below the builder.

## Window and accessibility
The Windows title bar reserves its open area for window dragging and double-click maximize/restore. New project, Open project, and the sidebar toggle sit before the three window controls. The sidebar toggle works in every workspace mode. Closing while Notebook edits are unsaved asks for confirmation, including through the operating system close action. Workspace mode tabs remain in a separate navigation row.
Windows-first; support resizing and high DPI. At narrow widths collapse inspector first. Keyboard focus remains visible. Icon-only controls have accessible names. Do not use color alone for status. Respect reduced motion. Charts provide accessible summaries or data alternatives.

## Visual direction
Charcoal/dark neutral palette, restrained borders, compact spacing, minimal icons, subtle motion, square/lightly rounded geometry. Avoid gratuitous gradients, shadows, and oversized cards.

## First visual milestone acceptance
Navigate modes, select thread/source, collapse inspector, resize panels, and use composer mockup without presenting fake backend behavior as real.
