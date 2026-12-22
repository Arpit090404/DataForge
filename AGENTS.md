# DataForge engineering constitution

## Ownership
Act as a senior engineer and technical owner. Inspect the repository before changing it. Challenge technically unsound requirements respectfully. Implement only the requested scope. The primary Codex session owns decomposition, delegation, integration, final review, and verification.

## Instruction hierarchy
Follow platform/security requirements, this file and applicable nested `AGENTS.md`, accepted ADRs in `spec/DECISIONS/`, relevant specifications, then task scope. If instructions conflict, report the conflict. Do not silently override an accepted decision.

Before implementation, read relevant specs and inspect existing code. Planned features are not implemented features.

## Skill responsibilities
- **Impeccable** owns visual design, UX, hierarchy, spacing, and design critique. For that work, load `.agents/skills/impeccable/SKILL.md`.
- **shadcn** owns component discovery, selection, composition, and implementation. For that work, load `.agents/skills/shadcn/SKILL.md` and use the configuration in `apps/desktop/components.json`.
- **Matt Pocock's skills** own engineering and architecture. Use the relevant skill for the engineering work at hand.

For UI changes, use Impeccable to guide the experience and shadcn to implement it within the repository's design system. Prefer suitable existing shadcn components and shared project adaptations before adding custom implementations. Keep Base UI, Tailwind v4, and the existing design tokens as the only component foundation. Add dependencies only when required, and preserve working custom components unless there is a concrete reason to replace them.

## Engineering standards
- Prefer the simplest design satisfying a demonstrated requirement.
- Avoid speculative abstractions and unnecessary dependencies.
- Preserve existing behavior unless intentionally changed.
- Use typed, versioned contracts at process boundaries.
- Validate untrusted inputs; handle errors explicitly.
- Keep long-running work off the UI thread.
- Do not create fake functionality or claim untested behavior works.
- Do not commit credentials, machine-specific paths, or user data.

## Product constraints
- DataForge is an investigation workspace, not just a chatbot or chart generator.
- Chat, Notebook, and Dashboard share investigation state and artifacts.
- Preserve the approved left navigation/sources, central workspace, contextual right inspector, and bottom composer layout.
- Use the repository-owned UI component foundation defined in `spec/DESIGN_SYSTEM.md`; see ADR 0010 for the current styling decision.
- All new or modified UI must use the tokens and shared components in `spec/DESIGN_SYSTEM.md`. Do not invent colors, dimensions, radii, spacing, typography, or variants when a documented rule applies. Define a new pattern in the specification and shared foundation before using it across screens.
- Keep the application useful without an agent.
- Do not imply provider capabilities that have not been verified.

## Security and data integrity
- Treat agent-generated code, SQL, files, and tool arguments as untrusted.
- Original source datasets are immutable by default.
- Enforce permissions in host/runtime code, not only prompts or UI.
- Never expose unrestricted filesystem/network access to analytics execution.
- Keep secrets out of logs, prompts, reports, and artifacts.
- A subprocess is not automatically a sandbox. Do not claim isolation guarantees without tested OS controls.
- Require explicit approval for destructive DataForge host operations and native permission escalations. The native workspace profile may grant broad local reads after disclosure.
- Apply resource limits and cancellation.

## Provider account safety
- Use documented Codex App Server interfaces and Codex-managed sign-in, billing, usage limits, and permissions. Identify the client as DataForge in `initialize.clientInfo`.
- Never read, copy, or export provider credentials. Never call undocumented endpoints, impersonate another client, rotate accounts or models to evade limits, or disable provider safeguards.
- Stop the affected request on provider billing, quota, entitlement, or account restrictions. Never retry through another identity, model, endpoint, or transport to get around a refusal.
- Verify official support for the intended authentication and usage model. Flag ambiguity before live testing or rollout. Keep paid tests within explicit authorization, and never purchase credits, enable automatic reload, or change billing settings as part of acceptance.
- Disclose the effective native workspace scope, including broader local reads and the NTFS hardlink limitation. Preserve logical project ownership and enforce Codex's native approval controls.

## Testing
For meaningful changes, add/update tests, run relevant tests/type checks/linting, and report exact commands and outcomes. Add regression tests for bugs. Clearly state what could not be tested.

## Documentation
Update specs/ADRs when contracts, behavior, security boundaries, setup, or architecture change. Keep this file focused on durable rules.
Update `progress.md` after meaningful implementation or verification work; distinguish working features, experimental evidence, and untested plans.

## Subagents
Delegate bounded independent tasks. Avoid concurrent edits to the same files. Treat subagent findings as unverified until checked. Architect and reviewer agents should review, not implement.

## Completion report
Report changes, decisions, tests actually run, limitations, and required follow-up.
