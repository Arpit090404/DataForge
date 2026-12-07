# Product specification

**Status:** Analytical Audit and guarded Codex advisory review are implemented and manually accepted. Durable conversations, guarded Windows Chat turns, bounded analytical context attachments, and turn-scoped citations are implemented. Evidence-backed conversation acceptance and analyst-approved typed execution remain open. See [progress.md](../progress.md) for verification limits.

## Vision

DataForge is an analyst-controlled workspace for authoring, running, and reviewing analysis. Analytical Audit reviews selected Notebook work. Chat keeps project conversations, sends separately authorized questions through guarded Codex exec, and displays cited, pinned analytical context. The next gates are evidence-backed conversation acceptance and analyst-approved analytical execution.

## Problem and audience

Analysts, students, and researchers need to understand whether analytical methods and interpretations are supported by the work they actually ran. Code, outputs, mutable kernel state, source versions, and written conclusions can diverge. A useful review must show what was inspected and what remains unknown, without suggesting that AI certifies correctness.

## Audit workflow

1. Mark one or multiple Notebook cells as **audit targets**, including Code, Result, or Text cells relevant to the review question.
2. The Rust host assembles current saved revisions, selected execution history, bounded saved outputs, schemas, and recorded provenance. Unsaved edits must be saved or explicitly excluded. No code is rerun to prepare a review.
3. Suggest upstream **supporting context** using recorded input/result references and conservative static hints. Explain each suggestion and its basis; distinguish recorded dependencies from inferred links. Dynamic Python, direct file reads, imports, and hidden kernel state can make lineage incomplete.
4. The analyst confirms the target/context scope and separately confirms the exact provider-bound payload, including exclusions, truncation, destination, and limits. Suggested context is opt-in; local selection does not authorize disclosure. If confirmed material changes before submission, require fresh confirmation.
5. Run deterministic validation locally over recorded material, then optional AI advisory reasoning over only the confirmed payload. The analyst manually initiates each run. Findings cite inspected evidence and distinguish validation observations, AI advice, and analyst-authored interpretations.
6. Present uncertainties and suggested corrections with their rationale. The analyst edits and runs cells through normal Notebook controls; there is no AI apply-fix or execution action.
7. Preserve the review. When a reviewed target or included context revision, selected/latest execution, or relevant source version changes, mark it outdated with reasons. Missing or released material is explicitly unavailable. A fresh review requires another manual run and confirmation.

## Separate conversational investigation

Conversation supports user-directed questions, explanations, and navigation of project evidence. It owns a separate interaction history and disclosure scope. Sharing a project or investigation does not copy audit payloads or grants into a conversation. Explicit links may connect a conversation to an audit; a chat answer is not an audit finding. Proposed typed analytical actions require separate host authorization under ADR 0013. Autonomous planning and execution are outside the active direction.

[The conversation specification](CONVERSATIONAL_INVESTIGATION.md) and [ADR 0013](DECISIONS/0013-conversational-investigation.md) define the implemented conversation boundary and remaining release gates. Chat uses Codex exec; App Server integration is paused. Model-facing analytical proposals and execution approval are planned.

## Principles and constraints

The analyst owns decisions; source data is immutable by default; host code enforces permissions and disclosure. Provider-private reasoning is never promised. Reuse existing investigations, execution records, named results, evidence citations, and project storage. Do not create a parallel analytical engine, generic agent framework, or duplicate evidence store. Complete Python lineage and AI certification are non-goals.

## Release sequence and success criteria

[tasks/ROADMAP.md](../tasks/ROADMAP.md) owns the implementation sequence. Local audit, bounded advisory review, durable Chat, analytical attachments, and turn-scoped citations have been delivered. Phase 7.4.4 verifies evidence-backed conversation behavior before model-facing typed analysis. ACP and App Server conversation work are paused.

Acceptance means analysts can identify exactly what was reviewed and disclosed, follow findings to stable evidence, inspect unavailable context, cancel a review, reopen it, and see outdated status after edits or reruns. Evaluation measures deterministic-rule accuracy, useful and unsupported AI findings, citation validity, uncertainty reporting, and scope/disclosure enforcement separately. No overall audit score or badge implies correctness.

## Non-goals

Autonomous analysis, AI cell modification, AI arbitrary code execution, automatic/background reviews, complete Python lineage, correctness certification, multi-agent orchestration, cloud collaboration, and unrestricted provider access to project storage.
