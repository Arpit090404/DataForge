# DataForge product context

<!-- impeccable:product-schema 1 -->

## Platform

web

DataForge is a Windows-first desktop application built with Tauri and a web-based interface.

## Users

Analysts, students, and researchers who author analyses and need to inspect their methods, results, and supporting evidence.

## Product Purpose

DataForge is an analyst-controlled analytical workspace. Analysts author and run Notebook analyses, inspect sources and results, and manually request an Analytical Audit of selected cells. Analytical Audit combines local deterministic validation with optional, explicitly authorized AI advisory review to surface evidence-linked findings, uncertainties, and suggested corrections. An audit never certifies correctness.

Chat saves project conversations and sends separately authorized questions through guarded Codex exec. Analysts can attach bounded analytical context and inspect validated, turn-scoped citations in replies. A conversation does not initiate an audit, authorize execution, change cells, or expand an audit's scope.

## Positioning

The analyst controls analytical work and consequential actions. Notebook code, execution history, schemas, outputs, provenance, and evidence stay connected within a local project. AI reviews explicitly selected material and offers advice; it cannot modify Notebook cells or execute arbitrary code.

## Operating Context

An analyst marks one or several Notebook cells as audit targets. The host suggests supporting context from recorded dependencies, labels inferred links and unknown Python lineage, and assembles a bounded review package. The analyst confirms both the audit scope and exactly what may be sent to the chosen provider before manually starting the review. Findings cite reviewed revisions, executions, and available evidence; later changes mark the review outdated. Corrections are applied and run by the analyst through normal Notebook actions.

## Capabilities and Constraints

- Local-first processing, immutable original sources by default, and host-enforced authorization remain requirements.
- Audit targets are distinct from suggested supporting context. Suggestions are not automatically included or disclosed.
- Audit completion means the requested review finished; it is never a correctness certificate or proof of reproducibility.
- Audit selection and provider disclosure are separate confirmations. Code, schemas, names, outputs, errors, and provenance may contain sensitive information.
- Existing features include local projects, CSV inspection, typed DuckDB analytics, trusted-user Notebook SQL/Python, named results, and local investigation/evidence records. Trusted Python retains ordinary user privileges; no sandbox or complete Python lineage is claimed.
- Analytical Audit, guarded Codex advisory review, durable conversations, guarded Windows Chat sends, analytical context attachments, and turn-scoped citations are implemented. Evidence-backed conversation acceptance and analyst-approved typed execution remain open. Codex App Server and ACP work are paused. See [progress.md](progress.md) for verification limits.

## Product Principles

1. Analysts initiate reviews and retain control of edits and execution.
2. Findings cite inspected evidence and disclose missing context and uncertainty.
3. Confirm scope and provider-bound data before transmission.
4. Preserve historical reviews and visibly mark outdated reviewed material.
5. Reuse project records across features while keeping audit and conversation workflows separate.
6. Remain useful without AI and present only verified capabilities.

## Evidence on Hand

[spec/PRODUCT.md](spec/PRODUCT.md) owns workflow and success criteria; [ADR 0012](spec/DECISIONS/0012-investigation-lifecycle.md) owns the proposed audit lifecycle and reuse decisions. Existing implementation and proof limits are recorded in [progress.md](progress.md). No customer outcomes or audit-quality benchmarks are established.

## Accessibility & Inclusion

Support keyboard access, visible focus, accessible names, and status cues beyond color as specified in the existing UX and design-system documents.
