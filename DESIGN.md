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

The custom Windows title bar holds identity and project context on the left, a centered Chat / Notebook / Dashboard selector, and project and contextual actions on the right. In Chat, the left sidebar holds Chats above Sources, the center holds the conversation and composer, and a contextual 270 px inspector can occupy the right. Notebook keeps the same left sidebar: Chats collapses during the mode switch and Sources rises to fill its space. The composer and right inspector leave the Notebook workspace. A compact search row sits above Sources, and one Session Results row expands an inline list upward from the bottom of that rail. The Chats list opens saved conversations. An empty conversation centers the opening question and composer together. Once messages exist, the composer docks below the scrollable transcript.

The left sidebar defaults to 248 px and resizes between 210 and 340 px. The application uses a 4 px spacing scale from 4 to 48 px, with 12 px horizontal control padding, 16 px panel insets, 24 px section spacing, and 32 px page margins. At narrower widths the inspector collapses first; workspace container rules adapt content to the available center track. The Tauri window minimum is 900 × 600 px.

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

Ask, Analyze, and Investigate remain interchangeable. Plan uses ListChecks in Open a tool and the plus menu alongside Data Explorer and Audit. It shares the closable line tabs, resize handle and narrow collapse behavior. The first saved draft or revision opens Plan once per investigation. Refreshes and later revisions respect manual closure. The tab shows the objective, progress, ordered steps, dependencies, remaining limits and read-only history. The Base Select chooses revisions; status and date remain in its options. Borderless Accordion headings open step detail in place without hover or selection fill. Before an operation is proposed, the step shows its intended outcome and blockers. Once proposed, Plan omits the long typed request. A spinner and Waiting for approval link to the exact inline Chat proposal, where Reject and Approve remain. After approval, Plan shows a tick and Approved, then the separate Run control and actual host execution status. A successful step shows Done with a tick. Its Results popover holds Add result to context and View Result, keeping the sidebar compact. The same sidebar can review a draft, accept a recommendation, evaluate progress, and request synthesis. Request controls use the scoped conversation grant when valid and offer exact Chat disclosure when required; Run uses the shared host-backed Chat action hook. Keeping only selected results for synthesis is an explicit context action. Only View Result or View in Chat navigates to the exact investigation, revision, step, and proposal artifact. Charts, findings, and full results remain in Chat. Pointer selection has no decorative focus outline; keyboard focus retains the shared visible ring. Historical investigations and revisions are read-only.

The opening question uses the 20 px section heading. The Base Rhea prompt input and timeline share one 72-character reading column, with 32 px round action buttons and legible, disabled Model and Effort controls. The textarea grows with the draft up to 30% of the window height. The message caret indicates editing focus. The prompt surface keeps its fill and shows no focus border or ring.

The plus button opens the shared Combobox for Attach context and Save locally. Its compact two-action popup has no search field. Attach context opens a searchable dialog grouped by datasets, Notebook cells, retained outputs, and session results. The dialog shows the selection count and limit. Selected records appear above the message field as compact horizontal shadcn Attachment chips, with a type icon, name, context status, and remove action. The chip context menu also offers removal. These represent context records, with no file preview.

The compact Sources control beside the composer actions opens a Base Popover with a searchable multi-select Combobox. It manages up to eight conversation-owned source references through the host and survives mode changes, conversation switching, and project reopening. One-turn attachments remain separate chips above the message. The popover names changed, stale, missing, and unverifiable saved sources with text as well as a restrained count cue. Both lists share one eight-record request limit after deduplication. At narrow widths the composer controls wrap within the existing prompt surface. Saved source membership is context, not consent. Local notes pin only explicit one-turn attachments.

The compact authorization indicator beside Sources opens a Popover showing the current conversation grant, model, covered modes and sources, remaining requests, expiry, and Revocation. It also offers exact disclosure for the next turn even while the grant is valid. A Dialog reviews the same bounded scope and asks for explicit exposure consent and a fresh credit-reload attestation before issuing an eight-hour, 20-request maximum grant. Ask, Analyze, and Plan actions then use the same host-backed grant path; a valid grant sends only after the analyst presses the request action. Changed source revisions, expanded scope, expiry, or revocation require fresh review. Temporary attachments and the retained exact-turn option use the Codex disclosure dialog, which shows the exact outbound Markdown and context status. Failed authorization leaves the draft and attachments in place. Scope never approves an analytical proposal or runs an operation; those separate inline decisions remain. Saving locally adds the message to the transcript directly.

After authorization, disclosed context chips appear above the right-aligned muted question Bubble. Reserved Message footers show muted timestamps without role labels. Copy and Edit sit below analyst messages on the right; Copy and Regenerate sit below assistant answers on the left. Ghost icon actions reveal on hover or keyboard focus, remain visible on touch devices, and use tooltips. Copy briefly shows a checkmark. Edit restores the saved question to an empty composer. Regenerate opens a fresh exact disclosure for the earlier question and creates a guarded turn, preserving the original answer and analytical artifacts without rerunning operations. Host checkpoint events update one left-aligned Trace above the assistant reply; while no reply exists, the Trace remains below the submitted question on the left. It reads Working with elapsed time while active and Worked for with duration after completion, opens while processing, and collapses after completion. The assistant answer sits directly on the workspace surface. Recorded failed, stopped, and uncertain turns retain their question and a collapsed status Trace. MessageScroller owns bottom anchoring, preserves earlier reading position, and provides a jump-to-latest control. Arrival and resize motion is short and disabled for reduced-motion users. Subscription checks and disclosure remain unchanged.

Assistant citations to disclosed context appear as compact inline controls. Their hover cards show the historical pinned projection and current source status separately, with a navigation action when the source is available. Unsupported references remain visibly labeled. Native WebView2 interaction for these controls is still awaiting acceptance.

### AI Providers settings

The title bar opens a compact AI Providers dialog. A narrow selected Codex row echoes the reference provider navigation, while divided detail rows show live diagnostic state, model catalog choices, usage windows, admission reasons, and the subscription confirmation. It uses existing shared controls and design tokens. The disclosure states that cloud inference uses the trusted local Codex harness, whose filesystem reads may extend beyond the audit package. Provider settings explains the safeguards and directs review authorization to the selected audit's disclosure.

### Analytical Audit report

The executive report keeps its existing title, history, and reading column. When a saved AI review contains findings, its count leads the summary and a bordered panel groups the deterministic observations. Advisory interpretations follow in flat rows separated by thin rules. Each row presents an explanation, a recommendation when available, and quiet actions for cell navigation and supporting evidence. The Audit sidebar uses one short review status and finding count. Older findings remain visible with an outdated label. Technical details start collapsed and show only recorded provider, model, duration, and usage data.

After completed local checks, Run AI review opens a consent dialog for the selected audit. Show the model, recipient, and exact outbound Markdown in a scrollable preview. Keep the cloud and harness disclosure, credit reload confirmation, and explanation that the safeguards cannot guarantee zero additional charges next to the authorization controls. Render provider blockers in the dialog while the local report remains available. Announce progress and cancellation within the existing AI review section and sidebar.

### Buttons

The shared Button and IconButton are compact and tactile but quiet. Primary, secondary, ghost, destructive, and icon variants use semantic colors. Heights are 28, 36, and 44 px. Standard icon buttons are 28 px square. Hover changes color, active darkens, keyboard focus emphasizes text or glyphs without a fill, and disabled and loading states remain distinct. Icon-only controls have accessible names and a tooltip.

### Inputs and fields

Shared Input, Select, and Textarea use the same field colors, 8 px radius, hover border, stable focus fill, disabled state, and error border. Standard fields are 36 px high with 12 px horizontal padding. Native Select and Textarea preserve their platform and editing behavior. Specialized Notebook editors keep their contextual layout.

The Chat composer keeps its existing textarea and control row. Typing `@` at the caret opens a compact dataset suggestion Popover above the field; Arrow keys, Enter or Tab, Escape, and pointer selection work without moving the text caret. Suggestions show the registered name and a short ID so duplicate filenames remain distinguishable. Selected references use the accent foreground inside the text line, with no attachment chip or extra composer row. An unavailable saved reference uses the error foreground and retains its historical label. The textarea and its visual mirror share the same typography and padding; keyboard focus remains on the textarea. Temporary attachments and persistent Sources stay separate from mentions.

### Navigation

The mode selector uses the shadcn Base Tabs `line` variant with Lucide icons before Chat, Notebook, and Dashboard labels, centered in the title bar. Its active underline identifies the mode without a filled selection or enclosing border. Source rows retain their surface when selected, with names and status readable without relying on color alone. The sidebar resize separator is keyboard accessible and retains its width as a shell preference.

### Badges, menus, and overlays

Source badges use ready, changed, and missing tones with text labels. Menus, popovers, and tooltips use elevated neutral surfaces, fine borders, rounded corners, and viewport-aware placement. Dialogs use a 12 px corner, 24 px padding, a bounded scroll area, explicit actions, and a backdrop; destructive confirmations state consequences and focus Cancel first.

### Tables and notebook

Shared native table primitives support CSV previews, analytical results, and notebook result replay. Headers stick within bounded scroll regions; wide data scrolls horizontally. Notebook Home uses a compact list, a small New Notebook action aligned to its title, and adjacent 28 px search/sort controls. Editor cells make a continuous, readable document. Selection uses a quiet left edge and exposes a contextual Edit action for preview Code and Text cells. Code/Text insertion controls at cell boundaries appear on hover or keyboard focus; selecting a cell alone does not keep them visible.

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
