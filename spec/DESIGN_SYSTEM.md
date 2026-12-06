# DataForge design system

**Status:** Active desktop UI contract. Semantic tokens and contextual screen styles live in `apps/desktop/src/styles.css`; Tailwind theme mappings live in `apps/desktop/src/tailwind.css`; React primitives live in `apps/desktop/src/components/ui/`. See ADR 0010.

## Principles and foundation

Use the Catppuccin Mocha palette for a quiet, compact dark desktop language: Base for the shell, Mantle and Surface 0 for content, Surface 1 for selection, and Blue or Lavender for accents and focus. Keep primary actions white. Use clear hierarchy, thin separators, predictable focus, and subtle hover changes. Avoid gradients, glow, oversized cards, and controls that imply unavailable functionality. Chat and Notebook keep their distinct layouts in `UX_SPEC.md` while sharing control rules.

The implemented stack is React, TypeScript, Tailwind CSS v4, custom CSS, shadcn/ui project configuration with Base UI, and Lucide. Existing CSS variables are the source of truth; Tailwind maps semantic roles to them without copying color values. The shared Button and IconButton use the Base UI Button primitive. Input uses the Base UI Input primitive. Textarea and simple form selects retain native semantics. The shared Base UI Select handles the Notebook language, audit context, and Codex model pickers. Audit history uses the shared Base UI Combobox. Audit report disclosures use the shared Base UI Accordion. Notebook action menus use the shared Base UI dropdown primitive. Project creation uses the shared Base UI dialog, and destructive or unsaved-change prompts use the shared Base UI alert dialog. Data tables use shared token-styled native elements and retain their bounded rendering and scroll containers. Source status pills use a shared Badge. Informational disclosures and application layouts retain their existing CSS and behavior. Tailwind Preflight is omitted to protect those screens. Add a new primitive only for repeated current behavior, and do not create parallel control systems.

Review shadcn CLI output before adding a component. Do not overwrite adapted shared controls with registry defaults; each new component must use this token contract and the selected Base UI foundation where an interaction primitive is needed.

## Semantic color tokens

Use these `:root` variables by role. Do not introduce a nearly matching local hex value.

| Role | Token | Dark value |
| --- | --- | --- |
| Application background | `--color-app-bg` | `#1e1e2e` |
| Sidebar background | `--color-sidebar` | `#1e1e2e` |
| Primary surface | `--color-surface` | `#313244` |
| Secondary surface | `--color-surface-secondary` | `#181825` |
| Elevated surface | `--color-surface-elevated` | `#313244` |
| Hover surface | `--color-hover` | `#313244` |
| Selected surface | `--color-selected` | `#45475a` |
| Code surface | `--color-code-surface` | `#181825` |
| Primary text | `--color-text` | `#cdd6f4` |
| Secondary text | `--color-text-secondary` | `#bac2de` |
| Muted metadata | `--color-text-muted` | `#bac2de` |
| Subtle/inactive text | `--color-text-subtle` | `#a6adc8` |
| Divider/border | `--color-border` | `#45475a` |
| Input border | `--color-input-border` | `#585b70` |
| Focus ring | `--color-focus-ring` | `#b4befe` |
| Primary action surface | `--color-action` | `#ffffff` |
| Primary action hover | `--color-action-hover` | `#cdd6f4` |
| Primary action text | `--color-action-text` | `#1e1e2e` |
| Destructive action | `--color-destructive` | `#f38ba8` |
| Success | `--color-success` | `#a6e3a1` |
| Warning | `--color-warning` | `#f9e2af` |
| Error | `--color-error` | `#f38ba8` |
| Error surface | `--color-error-surface` | `#313244` |
| Warning surface | `--color-warning-surface` | `#313244` |
| Warning border | `--color-warning-border` | `#f9e2af` |
| Success border | `--color-success-border` | `#a6e3a1` |
| Error border | `--color-error-border` | `#f38ba8` |
| Link/accent | `--color-accent` | `#89b4fa` |
| Floating surface shadow | `--color-shadow` | `#11111b99` |
| Modal backdrop | `--color-backdrop` | `#11111bcc` |

These values follow the [official Catppuccin Mocha palette](https://catppuccin.com/palette/) and its [usage guide](https://github.com/catppuccin/catppuccin/blob/main/docs/style-guide.md). White remains the primary action fill as requested; light Mocha text keeps content legible. Status includes text or an icon as well as color. Small text tokens maintain at least 4.5:1 contrast on the lightest shared hover surface. Use the same roles in Notebook, Chat, Sources, Inspector, dialogs, and analytical tables.

## Typography, spacing, and shape

The app keeps its bundled Inter Variable font and semantic type sizes for controls. Use a 1.5 line height for general workspace text. Rendered Notebook Markdown follows the Typeset rhythm approach with local size, leading, and flow variables mapped to DataForge tokens; it does not apply prose element rules to interactive controls, tables, or editors.

`--font-family-ui` starts with the locally bundled Inter Variable font, then Inter, Segoe UI, Arial, and sans-serif fallbacks. Apply it across the interface, including controls, metadata, technical paths, inline code, and reports. `--font-family-code` is Cascadia Code, Consolas, monospace and is reserved for Notebook Code cell source, editors, and code output. Use font roles, not one-off sizes. Normal text is weight 400, controls and labels 500–600, headings 600–650. In the left rail, source and result names and the Search and Session Results controls use the 13 px component role at medium weight; supporting source and result metadata uses the 11 px secondary role. Use the existing secondary, muted, and subtle text colors for this hierarchy. Keep the existing rail dimensions and interaction patterns.

| Role | Token | Size |
| --- | --- | --- |
| Page title | `--font-size-title` | 30 px |
| Section heading | `--font-size-section` | 20 px |
| Component heading | `--font-size-component` | 13 px |
| Body/control text | `--font-size-body` | 12 px |
| Secondary text | `--font-size-secondary` | 11 px |
| Metadata/eyebrow | `--font-size-meta` | 10 px |
| Code text | `--font-size-code` | 12 px |

The base scale is `--space-1` through `--space-12` in 4 px steps (4–48 px). Prefer `--space-control-x` 12 px for control padding, `--space-panel` 16 px inside panels, `--space-section` 24 px between sections, `--space-cell` 12 px inside cells, and `--space-page` 32 px for page margins. Responsive layouts may reduce page margins with the same steps. Optical 1–2 px alignment and border widths are allowed where a full scale step misaligns content.

Use `--radius-small` 3 px for menus/badges, `--radius-default` 4 px for controls, `--radius-large` 8 px for dialogs, and `--radius-pill` 999 px only for pills. Borders are 1 px. Focus-visible uses a 2 px `--color-focus-ring` outline with 2 px offset; an inset outline is acceptable where a container clips it. Never remove focus without moving it to the containing interactive surface.

## Components, dimensions, and variants

The Windows desktop window uses a 44 px custom title bar with the existing app background and bottom divider. DataForge and the sidebar toggle occupy the top row of the full-height left rail; the line-variant Chat, Notebook, and Dashboard tabs sit in the title bar. Flexible space around the tabs is draggable. New Project, Open Project, the left-sidebar toggle, and the inspector toggle appear in that order before the window controls. Window controls use the shared icon, focus, hover, and error color roles, with hover filling their full title-bar height.

`Button`, `Input`, `Select`, `Textarea`, and dialog primitives belong in `components/ui/`; use them for standard controls. Application layouts compose them. Keep native `details` and table semantics where they work; equivalent menus and tables share token-driven styles. Shared controls use semantic token styles; screen-specific editor and layout rules remain in CSS. Add a new primitive only for repeated current behavior, including future popovers, tooltips, tabs, checkboxes, or switches. Do not add unused wrappers.

| Control | Contract |
| --- | --- |
| Button | Extra small (`xs`) 24 px, small 28 px, default 36 px, large 44 px tall. Use the 11 px secondary type role for regular button labels; explicit large buttons keep the component role. Default horizontal padding is 12 px; extra-small and small buttons use 8 px. Variants: primary, secondary, ghost/text, destructive, icon-only. Center action labels and icon-and-label groups. Selection rows, disclosure headers, and menu items use start alignment for scanability. Primary actions use a white fill with black text. Loading keeps size and announces progress. |
| Button group | Group related Notebook editing actions with the shared ButtonGroup. It retains each Button's handler and disabled state, joins adjacent borders, and exposes a group label. |
| Toggle group | The Notebook run controls use a connected Base UI Toggle Group with 28 px icon items. Run actions are momentary: controlled empty selection prevents a persistent pressed state. A matching dropdown trigger attaches to Run All for selected-and-above/below ranges. |
| Icon button | Square `--control-height-icon` 28 px, with visible focus and an accessible name. |
| Input and select | `--control-height-default` 36 px; same border, radius, 12 px horizontal padding, focus, disabled, and invalid rules. Width follows context. Select stays native for simple option lists and native keyboard/popup behavior. |
| Textarea | Same input border/radius and 12 px padding; height and resizing follow content or its editing context. Long content stays within the available width. |
| Menu and context menu | Elevated surface, border, small radius, 4 px popup padding, 28 px minimum item height, 8 px item horizontal padding. Dropdowns, context menus, comboboxes, and styled select pickers use the selected surface and primary text on highlight. Keyboard focus has a visible ring. Disabled items are muted, and highlighted destructive items use the error text token. Portalled popups avoid viewport collisions and clear clipped scroll containers. Native selects keep their keyboard and change behavior, use the shared picker treatment where supported, and fall back to a dark native picker. Styled native pickers scroll after half the viewport height. |
| Dialog | Elevated surface, large radius, 24 px padding, title hierarchy, labeled fields, explicit actions. Body and footer use 16 px and 24 px separation; footer actions align right and wrap in narrow windows. Portals center above workspace content with a backdrop, viewport padding, and bounded vertical scrolling. Project creation does not dismiss on backdrop press; Escape and explicit close work unless a create operation is busy. Alert dialogs use explicit Cancel and confirm buttons, focus Cancel first, and do not dismiss on outside press. Destructive consequences are stated in text. |
| Popover | Elevated, bordered, token-styled surface for short interactive disclosures. Portals to the body, aligns to its trigger, avoids viewport edges, dismisses on outside press or Escape, and remains below dialogs. Notebook Shortcuts uses this pattern. |
| Tooltip | Compact elevated, bordered hint for shared icon buttons. Opens on hover or keyboard focus after the Base UI default delay, dismisses on pointer exit, press, or Escape, and avoids viewport edges. A tooltip can appear above its own dialog control but never accepts pointer input. Disabled icon buttons use a non-button hover target; their nearby text must also convey unavailable functionality. |
| Table | Shared native Table, Header, Body, Footer, Row, Head, Cell, and Empty primitives. Sticky headers stay in the existing 360 px maximum-height scroll container; wide output scrolls horizontally. Head and cell padding is 8 px vertically and 12 px horizontally. CSV row numbers stay right-aligned and tabular. Pagination and result limits stay with callers. |
| Badge/status | The shared shadcn Badge uses the outline, active, ready, changed, and missing tones. Audit badges pair a small colored dot with a visible status. Sidebar source dots remain contextual indicators with visible text for changed and missing sources. |

Use `--control-height-xs/small/default/large/icon` for those heights. Lucide is the only icon set. Use `--icon-size-small` 14 px for dense metadata, `--icon-size-default` 16 px for controls, `--icon-size-large` 20 px for prominent icons, and `--icon-size-hero` 28 px for empty-state illustrations. Use `--icon-stroke` 1.75 where supported. Center icons and label icon-only controls with `aria-label`.

The custom title bar occupies the top row beside the sidebar, which spans the full app height. The sidebar, central workspace, and title bar share the darker `--color-app-bg` surface; inner cards and controls retain their own surface tokens. The sidebar header shows DataForge above the active project name and a 28 px shared Base UI Input Group search field. When the sidebar is closed, DataForge appears at the title bar left edge and the sidebar toggle stays beside Open Project. Chat, Notebook, and Dashboard each have a stable panel; Notebook stays mounted while inactive to preserve editing state. Project identity is shown in the sidebar only. All three workspace modes show the inspector toggle beside the project actions in the title bar. The search Input Group changes surface on focus without adding a focus border.

Notebook boundary Code and Text insertion buttons are 28 px squares with glyphs only; their accessible names identify the insertion position. The first-source welcome action, New Notebook, and the Notebook audit configuration trigger use the 28 px small Button size. The audit trigger uses the white primary variant and matches Run All in height. New Notebook uses the secondary variant, like Open project. The Create project and Open project welcome actions use the same 24 px extra-small secondary Button. Project and audit configuration dialog footers use the 24 px extra-small Button size. Audit history, cell navigation, and run or cancel actions also use the extra-small size.

### Notebook Data Explorer

Notebook uses the resizable left Sources rail and central canvas. The optional right inspector switches between Data Explorer and Audit. The shared Sources row has an ellipsis action menu containing Register CSV and Refresh source status. The duplicate Add CSV footer is removed. The search Input Group beneath the project name filters source names and Session Results across modes; Escape clears it. One Session Results row sits directly below Sources in the shared sidebar group across modes. Activating it expands an inline list below the row. Three collapsed result rows fit before this list scrolls. This is not a floating popup. It lists project-backed named results, including historical and unavailable records, in one section. Without a project, the row opens a No project open state without querying the host. Each collapsed item has two text lines: result name and recorded input source. Outlined Lucide Database and Braces glyphs use the accent blue for SQL and warning yellow for Python DataFrames. Selecting an item reveals its status, complete row count, schema, copy-reference actions, and provenance; selecting it again closes those details. Notebook source names, result names, and metadata use muted text tokens that brighten on hover. Disable copy actions for unavailable results; release uses the shared destructive confirmation. Keep Code output in the central canvas; a truncated display preview never becomes a reusable result.

## Interaction and usage rules

### AI Providers settings

Open AI Providers from a labeled title-bar icon. Use a bounded shared Dialog with a compact provider rail and one divided detail column, following the existing settings and shadcn/Base UI control foundation. The single Codex row is selected; do not show unsupported provider controls. Reuse shared Button, IconButton, Select, and Badge, native labeled checkbox behavior, semantic status colors, and the documented type and spacing tokens. Rows show installation, authentication, route, model choice, and usage windows without dashboard cards. At narrow widths the rail becomes a heading above the details.

The model picker contains only models returned by the Codex diagnostic that report low reasoning support. Label this as a catalog, not an entitlement check. Show unavailable or stale account data explicitly and translate typed admission reasons into plain actions. The confirmation for automatic credit reload is local to the open settings visit; each future advisory request requires its own confirmation. Explain cloud inference, same-user filesystem access by the trusted harness, and the disabled live gate in the dialog. Store only the chosen model in local browser storage; do not persist credentials, account metadata, usage snapshots, or the reload confirmation.

The project sidebar uses the shadcn Sidebar composition adapted to the repository-owned Base UI and token foundation: header, scrollable content, one unlabeled group, menu rows, and nested lists. The header displays DataForge above the active project name (or "No project open") and search; there is no footer. Chats and Sources use matching expandable menu rows. Chats has a disabled plus action before the chevron until conversation persistence exists. Sources has an ellipsis action menu before the chevron; its two actions register a CSV and refresh source status. Session Results is the next expandable row beneath Sources. The Sources submenu lists registered sources and retains status indicators. All action menus use the shared Base UI DropdownMenu. The Notebook editor breadcrumb uses the shared semantic Breadcrumb composition, with the editable title as the current page.

Chat uses the shadcn Prompt Input example's Base Rhea primitives and dimensions within DataForge's palette. The bottom addon contains the round plus and send buttons and disabled Model and Effort controls. Choose the model in disclosure. Chat uses low effort. Enter opens disclosure, Shift+Enter adds a newline, and Ctrl+Enter or Save locally in the plus menu saves to the project. During a turn the send button becomes Stop. An empty conversation centers the opening question and composer together. Once the first turn starts or a message is saved, the same composer docks below the transcript. The transcript uses Message Scroller, Message, and Bubble. User messages are trailing bubbles and saved assistant replies use the shared Markdown renderer. The disclosure dialog uses the Item-based Confirmation pattern and preserves both required acknowledgements. Trace shows host-observed turn activity. In the disclosure, the Sources pattern groups the message inputs included in the preview. Verified answer citations require the evidence-linking workflow.

The left navigation sidebar is a shell-owned layout preference shared by Chat, Notebook, and Dashboard. Its default width is 248 px, bounded to 210–340 px; the CSS grid reads the same live `--sidebar-width` value. The inner edge has an 8 px full-height resize hit area with a 1 px divider, hover cue, and visible focus ring. Its vertical separator exposes current/min/max width. Arrow Left/Right adjust by 10 px, Shift+Arrow by 20 px, Home/End reach the bounds, and double-click restores 248 px. Persist the width in local browser storage, not project metadata; ignore invalid stored values and clamp valid values. The sidebar header toggle collapses the sidebar in every mode and removes its grid track without changing the saved width.

Every interactive control needs default, hover, active, focus-visible, disabled, and, where relevant, selected, loading, and destructive states. Buttons and clickable rail rows keep their surface on hover and brighten text or glyphs; filled primary and destructive buttons may underline their labels instead. Selected surfaces stay visible. Focus works by keyboard. Disabled controls remain identifiable. Honor `prefers-reduced-motion`; transitions are short and purposeful. Scroll containers use thin transparent tracks and token-colored thumbs that appear on hover or keyboard focus and hide again when idle.

Form controls retain native `required` and disabled semantics. Mark validation failures with `aria-invalid="true"` to use the error-border token, associate labels through `htmlFor`/`id` or an enclosing label, and connect field-level helper or error text with `aria-describedby` when present. A read-only field remains focusable and selectable unless a specific workflow requires otherwise.

Notebook Home uses the same 28 px search Input Group as the Sources sidebar, with one surrounding frame. Its adjacent Base UI sort Select is 28 px high and 120 px wide, with a centered value and an accessible name. The search container is at most 280 px wide and shrinks first when workspace width is limited. These are contextual sizes of existing controls, not new shared variants. The Notebook title, compact cell-language selector, and code/text editors retain contextual padding and focus treatments. A selected preview Code or Text cell shows a small contextual Edit action. Boundary Code/Text insertion controls reveal on hover or keyboard focus, not selection alone; their accessible names identify the insertion position. Standard project, analytics, rename, and execution controls use the shared 12 px horizontal padding.

Examples: `<Button variant="primary">Create project</Button>`, `<Button variant="ghost" size="small">Back</Button>`, `<Button variant="icon" aria-label="Hide sidebar">…</Button>`, and `<Input aria-label="Search notebooks" />`. Use the shared `Select` for standard choices. A notebook cell may have a specialized editor surface; its controls still use shared tokens and states.

The Notebook editor places its breadcrumb and editable title in the first row, with a thin execution and runtime row below. The breadcrumb is a normal-weight text link at the title's component font size; hover underlines the text without adding a rectangular surface. Glyph-only Run Cell and Run All actions use the connected Toggle Group appearance; an attached dropdown offers Run selected and below or above, inclusive of the selected Code cell and skipping non-Code cells. Conditional Stop stays beside these controls. Save, Add cell, and Notebook options retain their ButtonGroup. The kernel name, status icon and text, and Restart glyph sit at the execution row's right edge. Code cells reserve a fixed gutter slot for a square Run button and a status icon beneath it. The button becomes Stop while that cell runs; queued, running, completed, failed, and cancelled status icons have accessible names and tooltips. The running icon rotates when reduced motion is not requested. Status changes do not alter the gutter width or cell layout. Run All retains its Stop control in the execution row; individual Python interruption is available at the running cell. Automatic Python discovery and the manual environment override live in Notebook options. Plain-text output uses the same code font size and line height as the input editor, with the same output and error treatment in selected and unselected cells.

Code editors keep the existing textarea. Enter carries line indentation and adds one level after a Python colon or SQL opening expression. Tab and Shift+Tab indent or dedent selected lines with two-space levels; the selection and caret remain in the edited text. Notebook execution shortcuts retain priority over indentation.

Code cell guidance sits in a collapsed native `details` disclosure labeled by language; its local-execution and trust warning remains keyboard accessible. The Python panel uses the gutter Run/Stop control, with no second Run/Interrupt buttons or per-cell SQL result selector. Named results are accessed in code through `dataforge.result(name)`. The existing SQL panel retains its result-name field and Run SQL/Cancel buttons. Execution metadata uses readable separators and status text, not encoded character fragments.

For new or modified UI, first reuse a shared component and semantic token. If a role is genuinely new and recurring, add its rule here and implement it in the shared foundation before using it across screens. Avoid local hex colors, ad hoc control heights, one-off radii, duplicated buttons/inputs, and second icon libraries. Review the native Windows app at normal and narrow sizes; a build alone does not establish visual consistency.

CSV preview, analytical results, and Notebook result replay use the same table primitives. Notebook Home rows and the column profile stay custom grid layouts for their content and actions. Empty table and history messages use TableEmpty; other empty screens and the existing one-off loading messages keep their contextual layouts. There is no skeleton state or repeated loading pattern to share yet.

### Audit results

The right inspector is shared by Chat, Notebook, and Dashboard and opens with a tool picker. Drag the inspector left edge to resize it from 250 to 480 px. Arrow keys move the edge by 10 px, Shift increases the step to 20 px, Home and End set the bounds, and double click restores 270 px. Tool selection and width survive mode changes. The width is stored locally. Data Explorer and Audit become tabs when opened. A plus menu adds or selects a tool, and closing the active tab selects an adjacent tab or returns to the picker. Use the shared Tabs, DropdownMenu, Select, Button, and IconButton controls. Audit history opens the Audit tool directly. At narrow widths it opens the central report. Data Explorer shows a registered source and its details in the current mode. Audit follows the open Notebook. Opening a full report or jumping to a cell brings that Notebook into view.

In an audit with saved AI findings, use one bordered deterministic summary panel and flat advisory rows with dividers. Capitalize the first letter of the displayed objective and preserve its remaining spelling. Use Lucide glyphs on the major sections, labeled status badges for the local audit and AI review, and semantic color on nonzero check counts. Use the shared ghost Button for compact navigation and the shared Accordion for evidence and technical details. Keep advice text inert, preserve the distinction between a pinned revision and navigation to the current cell, and disclose unreliable or unavailable evidence in text. Use one status line in the sidebar with the finding count when available. Keep reported provider, model, duration, and token counters within the collapsed technical report. Local-only reports retain their deterministic summary and coverage sections.

The Notebook toolbar spans the full editor width. The cell viewport below it keeps the balanced scrollbar gutters and centered reading column.

Run AI review is a secondary action in the audit report and sidebar for a current, completed local audit with no recorded AI attempt. The shared Dialog makes the outbound Markdown available before consent. Use a labeled model Select, a keyboard-scrollable preview, separate labeled disclosure and reload confirmations, and a primary Authorize and run button. After launching, show the host's progress and a single Cancel AI review action once the attempt is claimed. Keep the deterministic summary readable through every AI review state.

AI review progress uses the shadcn Base UI Trace. The sidebar shows the current stage. The full report shows the stages reached so far and highlights the current stage. After successful publication, the full report starts with a collapsed, muted Worked for summary based on the saved execution duration. Expanding it shows the completed workflow above the advisory findings. Older results without a recorded duration show Review completed.

The expanded Audit is a document with an objective and muted review metadata, an executive summary, Requires attention, Audit coverage and limitations, and a collapsed Technical report. Use an 880 px reading measure, 30 px title, 24 px executive headline, 20 px section headings, 16 px finding headings, 14 px body, and 12 px metadata. Report body line height is 1.55. Use whitespace between sections and a quiet border only around actionable findings and at the technical boundary. The compact summary counts analytical concern groups, inconclusive checks, and passed checks. Check counts do not imply correctness.

Group repeated analytical findings by rule and cite their recorded measurements and cells. Give each concern an Inspect cell action where available and an expandable evidence section. Use conditional language for potential effects, and offer a review step only when the rule supports it. Summarize evidence restrictions separately, with one disclosure for detailed limitations. The Technical report retains every recorded check and its original outcome, plus reviewed scope, provenance, parameters, observations, and evidence. Passed checks remain collapsed even when the Technical report is opened.

The sidebar shares the same summary and grouping, shows up to three concern groups with cell links, and summarizes evidence limitations. Open full report hides the Audit inspector. Back restores the inspector, the mounted editor, and its scroll position.

Audit history uses a shared Combobox with a compact 240 px popup, constrained to available viewport space. Focus enters the shared search Input Group with its borderless variant. The popup supplies the only surrounding border. Focus uses the same surface highlight as the Sources search. The list scrolls independently and selecting a run closes the popup. The active audit has a checkmark. Entries separate the objective and timestamp with visible row dividers and include outdated status when applicable. The compact Notebook code-language control uses the shared Base UI Select with Python and SQL. App surfaces use the shared shadcn Base Context Menu, with specific actions on source rows, notebooks, cells, and session results. Native editing controls retain their editing menu. Ellipsis buttons use the shared DropdownMenu. Action buttons use the shared shadcn Base Button, including compatible tab, toggle, and select triggers. Outdated, audit lifecycle, and source and result status tags use shared Badge variants with visible text and semantic colors. Audit, provider, and source status markers share a dot treatment.
