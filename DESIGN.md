---
name: DataForge
description: A quiet, compact, technical desktop workbench for data investigation.
colors:
  app-bg: "#1e1e2e"
  sidebar: "#1e1e2e"
  surface: "#313244"
  surface-secondary: "#181825"
  surface-elevated: "#313244"
  hover: "#313244"
  selected: "#45475a"
  code-surface: "#181825"
  code-editor-background: "#1e1e2e"
  code-keyword: "#cba6f7"
  code-string: "#a6e3a1"
  code-literal: "#fab387"
  code-function: "#89b4fa"
  code-type: "#f9e2af"
  code-operator: "#94e2d5"
  code-comment: "#9c9baa"
  code-gutter: "#9c9baa"
  code-cursor: "#e8e7f0"
  code-bracket: "#b4befe"
  code-selection: "#45475a"
  code-selection-text: "#e8e7f0"
  text: "#e8e7f0"
  text-secondary: "#b6b5c4"
  text-muted: "#9c9baa"
  text-subtle: "#636270"
  border: "#45475a"
  input-border: "#585b70"
  focus-ring: "#b4befe"
  accent: "#89b4fa"
  action: "#ffffff"
  action-hover: "#cdd6f4"
  action-text: "#1e1e2e"
  destructive: "#f38ba8"
  success: "#a6e3a1"
  warning: "#f9e2af"
  error: "#f38ba8"
  error-surface: "#313244"
  warning-surface: "#313244"
  success-border: "#a6e3a1"
  warning-border: "#f9e2af"
  error-border: "#f38ba8"
  shadow: "#11111b99"
  backdrop: "#11111bcc"
typography:
  title:
    fontFamily: '"Inter Variable", Inter, "Segoe UI", Arial, sans-serif'
    fontSize: "30px"
    fontWeight: 650
  section:
    fontFamily: '"Inter Variable", Inter, "Segoe UI", Arial, sans-serif'
    fontSize: "20px"
    fontWeight: 650
  component:
    fontFamily: '"Inter Variable", Inter, "Segoe UI", Arial, sans-serif'
    fontSize: "13px"
    fontWeight: 600
  body:
    fontFamily: '"Inter Variable", Inter, "Segoe UI", Arial, sans-serif'
    fontSize: "12px"
    fontWeight: 400
  secondary:
    fontFamily: '"Inter Variable", Inter, "Segoe UI", Arial, sans-serif'
    fontSize: "11px"
    fontWeight: 400
  meta:
    fontFamily: '"Inter Variable", Inter, "Segoe UI", Arial, sans-serif'
    fontSize: "10px"
    fontWeight: 550
  code:
    fontFamily: '"Cascadia Code", Consolas, monospace'
    fontSize: "12px"
    fontWeight: 400
rounded:
  small: "6px"
  default: "8px"
  large: "12px"
  pill: "999px"
spacing:
  "1": "4px"
  "2": "8px"
  "3": "12px"
  "4": "16px"
  "5": "20px"
  "6": "24px"
  "7": "28px"
  "8": "32px"
  "9": "36px"
  "10": "40px"
  "11": "44px"
  "12": "48px"
components:
  button-primary:
    backgroundColor: "{colors.action}"
    textColor: "{colors.action-text}"
    typography: "{typography.body}"
    rounded: "{rounded.default}"
    height: "36px"
    padding: "0 12px"
  button-primary-hover:
    backgroundColor: "{colors.action-hover}"
  button-secondary:
    backgroundColor: "{colors.surface-elevated}"
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.default}"
    height: "36px"
    padding: "0 12px"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.text-secondary}"
    rounded: "{rounded.default}"
    height: "36px"
    padding: "0 12px"
  input:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.default}"
    height: "36px"
    padding: "0 12px"
  badge:
    backgroundColor: "transparent"
    typography: "{typography.meta}"
    rounded: "{rounded.small}"
    padding: "3px 7px"
---

# Design System: DataForge

## Overview

**Creative North Star: "The Analytical Workbench"**

DataForge's current interface is quiet, compact, and technical. It uses a stable desktop shell, clear work areas, dense controls, and restrained status cues so datasets and analytical work carry the attention. Its visual language is tactile but quiet: a hover, selection, or focus cue clarifies an action without shifting the layout.

This file records the implemented visual system. [The repository design system](spec/DESIGN_SYSTEM.md) and its CSS/component sources remain the engineering authority if this portable record drifts. Product capabilities described elsewhere must not be inferred from a visible control or empty state.

**Key Characteristics:**

- Compact three-region desktop shell with a centered mode selector.
- Dark neutral surfaces separated by fine borders and modest tonal changes.
- Small, consistent controls with clear keyboard focus.
- Data tables and notebook content treated as working material, not decorative cards.

## Colors

The palette uses Catppuccin Mocha surfaces, light Mocha text, and blue accents. Shared controls keep their surface on keyboard focus and selection; text, glyphs, and existing checkmarks identify those states. Notebook cells retain lavender focus outlines and selection borders. The Chat message field keeps the same fill as focus moves in and out. The frontmatter mirrors the semantic color variables in `apps/desktop/src/styles.css`.

### Primary

- **White action:** `action` and `action-text` give primary buttons a white fill and dark text. `action-hover` supplies the light Mocha hover color.
- **Blue and lavender:** `accent` marks links and related cues. Notebook cells use `focus-ring` for the lavender keyboard outline.

### Neutral

- **Workbench surfaces:** `app-bg` and `sidebar` share Mocha Base. `surface` uses Surface 0, and `surface-secondary` uses Mantle.
- **Interactive surfaces:** `surface-elevated` and `hover` share Surface 0. `selected` uses Surface 1.
- **Tonal text:** `text` keeps working content crisp, `text-secondary` softens navigation and labels, and `text-muted` fades readable metadata and hints. `text-subtle` is reserved for nonessential decorative marks because its contrast is below the text threshold. Selected Surface 1 options promote text to `text` or `text-secondary`.
- **Working edges:** `border` and `input-border` define regions and editable fields. `code-surface` holds code content.

### Status

- `success` uses green, `warning` uses yellow, and `error` and `destructive` share red. Status appears with text or an icon. Matching borders and Surface 0 warning and error fills support these cues.

**The Semantic Color Rule.** Choose the existing role token for each new element; define a new role in `spec/DESIGN_SYSTEM.md` and the shared foundation before repeating it across screens.

## Typography

The interface bundles Inter Variable and uses it for controls, metadata, technical paths, inline code, and reports, with Segoe UI and Arial as fallbacks. Notebook Code cell source, editors, and code output use Cascadia Code or Consolas. The frontmatter records the seven implemented size roles. Foreground tone carries most of the hierarchy: primary for active content and values, secondary for interface labels and navigation, and muted for timestamps, types, sizes, provenance, completed activity, placeholders, and hints. Subtle is decorative only. Interface labels and controls use semibold 600; long-form reading, code, and analytical table values stay at 400.

- **Title** (30 px): page-level empty states and prominent workspace headings.
- **Section** (20 px): dialog and section headings.
- **Component** (13 px): compact headings and prominent control text.
- **Body** (12 px): working copy and standard controls.
- **Secondary** (11 px): supporting labels and table content.
- **Meta** (10 px): status, eyebrows, and dense metadata, sometimes with restrained tracking.
- **Code** (12 px): code source and technical values in the monospace stack.

**The Data First Rule.** Use the type roles to clarify data and actions; keep long technical values selectable and allow names to truncate only where the full value remains accessible.

## Layout

The custom Windows title bar places the project sidebar toggle immediately before the DataForge logo on the left, a centered Chat / Notebook / Dashboard selector, and project and contextual actions on the right. The shared left rail is dedicated to conversations. A compact project switcher opens the existing project actions. Conversation search, New chat, and a flat scrollable list fill the rail. Opening a conversation brings Chat into view. The active row uses a subtle semantic selection fill. Long titles truncate, and row actions appear on hover or keyboard focus. An empty conversation centers the opening question and composer together. Once messages exist, the composer docks below the scrollable transcript.

Data Explorer opens from the right inspector's shared tool picker, with a dialog at narrow widths. A compact searchable source list distinguishes project-local and external files, and only missing or changed sources carry status text. The row menu holds preview, refresh, and removal. Session Results has one disclosure control and keeps its preview, schema and provenance in place. The active tool label takes priority in a crowded tab strip. Every tab keeps its accessible name and icon.

Files is a closable inspector tool across Chat, Notebook, and Dashboard. The project name, New File, New Folder, Refresh, and Collapse all stay above the independently scrollable tree. Shared file-type icons, a subtle selection fill, an inset keyboard focus ring, and truncated labels keep deep folders usable in a compact panel. The narrow tool picker opens the same tree in a dialog. Directory expansion and selection belong to the active project session and survive tool and workspace mode changes.

Use the Files row context menu for Rename, Move, and Delete. Add files and folders through a compact name dialog. Move uses an in-project folder picker, and permanent deletion uses a separate confirmation with the project's relative path. Show operation feedback close to the tree or form.

The left sidebar defaults to 248 px and resizes between 210 and 340 px. The application uses a 4 px spacing scale from 4 to 48 px, with 12 px horizontal control padding, 16 px panel insets, 24 px section spacing, and 32 px page margins. The right inspector starts closed. At narrower widths it collapses first, and workspace container rules adapt content to the available center track. The Tauri window minimum is 900 × 600 px.

**The Shared Workspace Rule.** Keep navigation, center work, contextual inspection, and the composer in their established relationships; give Notebook its dedicated document workspace.

## Elevation & Depth

The system has restrained floating surfaces. Panels, tables, and source rows are mostly flat, differentiated by neutral tone and 1 px borders. Shadows appear on dialogs, popovers, and tooltips to separate them from the work surface, not on ordinary content at rest.

- **Dialog:** `0 20px 60px var(--color-shadow)` over the backdrop.
- **Popover and tooltip:** `0 6px 18px var(--color-shadow)`.

`shadow` and `backdrop` use the same Mocha Crust color at 60% and 80% opacity respectively.

**The Restrained Float Rule.** Reserve shadow for a surface that actually floats above the workspace.

## Shapes

Small 6 px corners belong to badges and menu items, 8 px corners to standard controls, fields, and menu popups, and 12 px corners to dialogs and larger contained surfaces. The Chat prompt input uses its Base Rhea component shape with 16 px corners and round icon buttons. Fine 1 px edges define structure. Notebook cells form a continuous document, with an inset keyboard outline and a subtle left edge for selection.

## Components

### Chat composer and context

Request synthesis uses the active plan menu and the existing disclosure dialog. Chat renders the saved advisory reply with Markdown headings and inline citations. It separates observed findings from AI interpretations and identifies incomplete plans and insufficient evidence beside the draft. An eligible draft offers a separate completion confirmation. Plan links to each saved reply, including historical versions.

The Plan inspector shows saved recommendations from the same host-backed state as Chat. Each compact row names Continue, Revise, or Conclude, its pending, accepted, rejected, or invalidated status, and the owning revision. Pending recommendations for the active revision can be accepted or rejected in Plan through the same host decision path; the Chat artifact retains its controls and cited rationale.

Investigate joins Ask and Analyze in the existing compact composer. The current implementation starts a local investigation within the open conversation from an objective; afterward its composer can request a guarded plan suggestion. The plan appears at its creation point as a flat, collapsible Trace with ordered steps, earlier-step dependencies, actual host status, completed-step progress, and muted limit counts. Step hierarchy uses spacing, typography, and semantic foreground colors without decorative step borders. Draft review actions appear only for an active proposed draft. The overflow menu holds plan and objective editing, saved revisions and drafts, and cancellation. Saved historical drafts remain inspectable without decisions. Completed analytical steps link to their existing persisted result when available. The editor uses the shared dialog fields and compact controls. Plan acceptance is visibly separate from operation approval and never sends a model request or runs analysis.

Plan shares the existing closable inspector tabs and resize handle. It opens once after the first saved draft or revision and respects manual closure. The objective, compact revision selector, and Plan actions menu sit above a thin completion bar and a borderless task list. Step rows use concise display titles, semantic status icons, and accessible state labels. Accordion rows open in place, keep their selection during refresh, and reveal the next eligible step after success. Step details preserve the full title, intended outcome, dependencies, and typed operation parameters. A pending proposal has a compact operation summary with Approve operation and Reject. Run and Stop stay beside the relevant step. Contextual activity reports request, execution, and failure states. A saved result exposes a ghost View Result action with chart and outward arrow icons, plus a compact action to add evidence to context. The footer shows remaining model requests. Progress evaluation and synthesis use the existing consent flow. Saved synthesis can be opened in Chat and an eligible draft can be explicitly accepted from Plan to complete the investigation. Historical investigations and revisions remain read-only. Keyboard focus stays visible.

The opening question uses the 20 px section heading. The Base Rhea prompt input and timeline share one 72-character reading column. The composer uses the secondary surface with a subtle border. Focus shifts the border toward the focus color while preserving the fill. The textarea grows with the draft up to 30% of the window height and keeps its native caret, selection, and mention highlighting.

The plus button opens the shared Combobox for Attach context and Save locally. Its compact two-action popup has no search field. Attach context opens a searchable dialog grouped by datasets, Notebook cells, retained outputs, and session results. The dialog shows the selection count and limit. Selected records appear above the message field as compact horizontal shadcn Attachment chips, with a type icon, name, context status, and remove action. The chip context menu also offers removal. These represent context records, with no file preview.

The composer keeps its controls in one row where space permits. The circular plus button offers one-turn attachments and local save. The outlined Sources pill includes the saved count and opens a compact shadcn Base Popover above the left edge of the composer. A saved count and inset search field sit above Datasets, Notebook, and Results groups. One-line source rows show a type icon, a check for saved items, and a short status when a source needs attention. Ask, Analyze, and Investigate use a filled semantic pill. Independent model and effort radio menus share one outlined pill with a subtle divider. The circular authorization and Send or Stop controls stay next to the model and effort pill as the row wraps.

The model and effort menus use the installed Codex catalog and share the saved Chat preference with AI Providers. They keep the provider’s ordering and defaults. Efforts outside the guarded launch policy are visible as unavailable. A retired model or incompatible saved effort requires an explicit choice before sending. A pair outside the authorized scope requires explicit review on the next send.

The shield beside the model and effort pill opens a 312 px, scrollable authorization popover. A status label and shield icon distinguish required, authorized, changed, expired, and blocked states. The popover identifies Codex and the known account route, summarizes mandatory exposure and spending information, and expands the full details on demand. The scope radio group, host-reviewed context, exposure consent and credit-reload checkboxes, and single confirmation appear together. Exact review exposes the outbound Markdown. Conversation review shows the approved projections and can authorize a conversation before a draft exists. A valid conversation grant is used on Send, including when a one-turn attachment duplicates a saved source. New one-turn evidence or mentions outside the saved scope require exact review and show the reason. An active grant shows scope, expiry, remaining requests, and Revoke. A Plan action from another workspace uses the same review in a dialog while the Chat shield is out of view. Drafts and attachments remain available after dismissal or failure.

New chats show “New conversation” until the first successful assistant reply saves a short title or the analyst renames the chat. The header and sidebar update together when the saved title arrives. A later turn leaves the title alone.

Accepted Ask, Analyze, and Investigate submissions clear the composer and immediately show the exact analyst text in the existing muted Bubble. Starting a local investigation saves its objective and attachment snapshot before the plan appears. Optimistic and saved messages share a stable turn identity. Attachments above the Bubble distinguish selected context, locally saved context, and sent snapshots. A failure before the host claims a turn restores the draft and its mention identities. A claimed failed or stopped turn stays visible with its snapshot.

A compact Trace beside the turn shows Sending, Processing, Stopping, or the recorded outcome. Plan tool requests use the same Trace with an action label and leave the composer draft in place. The Send and Stop controls occupy the same slot. Message footers reserve space for timestamps and keyboard accessible actions. Edit restores the original text and Regenerate opens fresh disclosure for a new turn. MessageScroller follows the latest activity while the reader is near the bottom and preserves the reading position on manual scroll. The Latest pill centers above the composer, with bottom clearance for message actions. As messages scroll beneath the chat title, the top edge fades in place of a static divider. New responses settle into place over 300 ms. Reduced motion removes the entrance and makes bottom movement immediate.

Assistant citations to disclosed context appear as compact inline controls. Their hover cards show the historical pinned projection and current source status separately, with a navigation action when the source is available. Unsupported references remain visibly labeled. Native WebView2 interaction for these controls is still awaiting acceptance.

Expanded analytical Trace shows pinned context, observed Codex milestones, and the artifacts the host validated. Routine admission checks stay in the sending state. Actionable failures appear in the affected Trace or at the composer when the request was never claimed. The shared Trace implements the shadcn Task and Reasoning patterns. A published Codex summary or saved plan rationale opens in a separate text disclosure within the Trace. In-progress traces open by default. Terminal and reopened traces start collapsed.

### AI Providers settings

The title bar opens a compact AI Providers dialog. A narrow selected Codex row echoes the reference provider navigation, while divided detail rows show live diagnostic state, model catalog choices, usage windows, admission reasons, and the subscription confirmation. It uses existing shared controls and design tokens. The disclosure states that cloud inference uses the trusted local Codex harness, whose filesystem reads may extend beyond the audit package. Provider settings explains the safeguards and directs review authorization to the selected audit's disclosure.

### Analytical Audit report

The executive report keeps its existing title, history, and reading column. When a saved AI review contains findings, its count leads the summary and a bordered panel groups the deterministic observations. Advisory interpretations follow in flat rows separated by thin rules. Each row presents an explanation, a recommendation when available, and quiet actions for cell navigation and supporting evidence. The Audit sidebar uses one short review status and finding count. Older findings remain visible with an outdated label. Technical details start collapsed and show only recorded provider, model, duration, and usage data.

After completed local checks, Run AI review opens a consent dialog for the selected audit. Show the model, recipient, and exact outbound Markdown in a scrollable preview. Keep the cloud and harness disclosure, credit reload confirmation, and explanation that the safeguards cannot guarantee zero additional charges next to the authorization controls. Render provider blockers in the dialog while the local report remains available. Announce progress and cancellation within the existing AI review section and sidebar.

### Buttons

The shared Button and IconButton are compact and tactile but quiet. Primary, secondary, ghost, destructive, and icon variants use semantic colors. Heights are 28, 36, and 44 px. Standard icon buttons are 28 px square. Hover changes color, active darkens, keyboard focus emphasizes text or glyphs without a fill, and disabled and loading states remain distinct. Icon-only controls have accessible names and a tooltip.

### Inputs and fields

Shared Input, Select, and Textarea use the same field colors, 8 px radius, hover border, stable focus fill, disabled state, and error border. Standard fields are 36 px high with 12 px horizontal padding. Native Select and Textarea preserve their platform and editing behavior. Specialized Notebook editors keep their contextual layout.

Typing @ opens a Sources list across the width of the composer. The panel shows matching dataset names, their type, and a short ID when filenames collide. A quiet fill identifies the active row and a footer shows the keyboard shortcuts. Up and Down change the active row while the caret stays in the message. Enter or Tab selects it, Escape dismisses the list, and deleting @ closes it. Inserted sources remain colored inline references.

### Navigation

The mode selector uses the shadcn Base Tabs `line` variant with Lucide icons before Chat, Notebook, and Dashboard labels, centered in the title bar. Its active underline identifies the mode without a filled selection or enclosing border. The sidebar resize separator is keyboard accessible and retains its width as a shell preference.

### Badges, menus, and overlays

Source badges use ready, changed, and missing tones with text labels. Menus, popovers, and tooltips use elevated neutral surfaces, fine borders, rounded corners, and viewport-aware placement. Dialogs use a 12 px corner, 24 px padding, a bounded scroll area, explicit actions, and a backdrop; destructive confirmations state consequences and focus Cancel first.

### Tables and notebook

Shared native table primitives support CSV previews, analytical results, and notebook result replay. Headers stick within bounded scroll regions; wide data scrolls horizontally. Notebook Home uses a compact list, a small New Notebook action aligned to its title, and adjacent 28 px search/sort controls. Editor cells make a continuous, readable document. Selection uses a quiet left edge and exposes a contextual Edit action for preview Code and Text cells. Code/Text insertion controls at cell boundaries appear on hover or keyboard focus; selecting a cell alone does not keep them visible.

The active Code cell uses CodeMirror 6 inside the existing frame. SQL and Python use shared semantic highlighting in the editor and selectable read-only previews. The existing code font, soft wrapping, source alignment and run gutter carry across both states. The fold gutter uses the existing leading inset. Text cells retain the native textarea and Markdown preview. Live editor colors inherit application CSS variables, including the caret, selection and gutter. The current values follow Mocha. Changing the variables leaves the editor session intact.

In SQL and Python cells, typing or pressing Ctrl+Space opens a compact completion list at the caret. Each row pairs a symbol icon with a name and a type or kind. Python uses distinct icons for variables, modules, methods, properties, and DataFrame columns. Static Python suggestions remain available when the kernel cannot answer. The menu uses the shared elevated surface, border, and editor selection tokens. Arrow keys browse and Enter accepts the selected item. The list closes after five idle seconds. Typing or changing the selected suggestion resets the timer. Draft autosave waits for completion to settle, then resumes. Escape dismisses the list before returning to command mode. Tab remains an indentation shortcut.

The Notebook kernel control uses the Python mark, the available version, a 16 px state icon, and the Restart action. A tooltip and accessible label describe the state, and assistive technology receives status updates. Ready uses a success check. Running uses a warning spinner. Starting and restarting use the accent spinner. Stopped uses a muted stop icon, and errors use a destructive alert. Spinner rotation respects reduced motion.

The Notebook toolbar groups Run all and Add cell at the start, then Audit and Summary. Run all pairs the run action with a split menu for running the selected cell or a range. Add cell has its own dropdown. Audit displays a count when cells are marked. The save status sits beside an independent overflow menu with manual Save notebook, Audit history, and the existing shortcuts and settings popover. Groups wrap at narrow widths and share 28 px control heights, 16 px icons, and 12 px labels.

Notebook Home keeps New Notebook as the main action and places Import Jupyter notebook under its split menu. The editor overflow also offers import when current edits are saved. Export Jupyter source lives in the existing Notebook menus. Export from the editor saves its pending edits before opening the destination picker. Native file dialogs own file selection and destination confirmation. A compact status report shows cell counts and omitted material after transfer.

The Notebook toolbar includes a compact Summary action. It opens a scrollable, anchored overlay that leaves the editor and inspector widths intact. Notebook statistics, Python kernel, Results, and Variables collapse independently. Variable rows show a name and type with a short scalar value, collection length, or shape where available. The popover uses semantic surfaces and a short entrance and exit transition that respects reduced motion.

An eligible Result or SQL cell offers Add chart through its existing cell actions. The resulting Chart cell keeps the continuous Notebook layout. It displays a compact title with Chart, Table, and settings controls. Settings open inline and expose chart type, axes, series, legend and title. The cell labels pinned results and displays source status and provenance. The table shows the same saved rows as the chart.

A compact tooltip near the current call shows the supported signature and highlights the active argument, including inside nested calls. Ctrl+Shift+Space requests help at the caret. Alt+I or pointer hover inspects a supported symbol. The selected completion can show a short documentation excerpt alongside its list. Escape dismisses visible language assistance before leaving the editor. These surfaces share the completion palette and leave cell layout and run shortcuts intact.

The Notebook code cell language control uses a compact shared Combobox for Python and SQL without a search field. Empty project, Chat, Dashboard, and Notebook screens compose shadcn Empty. Conversation rows, selected context tiles, sources, notebooks, cells, and session results use the shared Context Menu for their available actions.


### Analytical visualization

The shared shadcn Chart wrapper and Recharts render typed bar, line, area, and donut views from actual persisted analytical previews. Chat uses underline-style Table/Chart tabs with chart settings in a right-aligned Popover. Muted axes, subtle gridlines, semantic series colors, tooltips, and legends keep the data readable within the existing Chat width. Completed operation parameters collapse while pending approval details stay visible. The compact result footer has a subdued Discuss action, borderless Open Result action, three-dot menu for Notebook and Session Results, and a Result Details Popover for provenance IDs. Partial-data notices remain visible in both views. The renderer is reusable for future Notebook and Dashboard integration; neither surface has chart placement yet.

## Do's and Don'ts

### Do:

- **Do** reuse the shared components, semantic color roles, 4 px spacing scale, and documented control heights.
- **Do** keep keyboard focus visible and include text or an icon with status color.
- **Do** review both normal and narrow desktop layouts when changing a screen.

### Don't:

- **Don't** introduce gradients, glow, oversized cards, or a second icon language into this workbench.
- **Don't** create local near-match colors, ad hoc field heights, or parallel button and input systems.
- **Don't** use a control's appearance to imply an agent, execution runtime, or report capability that is not implemented.
