# DataForge analytical workspace language

Terms for analyst-authored work, manually initiated reviews, and separate conversational investigation.

## Language

**Investigation**:
A project-scoped effort to answer an analytical question against an explicit **Objective**, independent of a conversation or review session.

**Active planned investigation**:
The one **Investigation** in a **Conversation** currently open to plan decisions and planned analytical work. Earlier investigations in that conversation remain historical and inspectable.

**Objective**:
The analyst-approved question and intended outcome for an **Investigation**; revisions do not rewrite earlier work.

**Plan step**:
An inspectable piece of proposed analytical work within an **Investigation**, with an intended outcome and status.

**Plan revision**:
An analyst-accepted version of an **Investigation**'s ordered **Plan steps** and their dependencies. A later revision does not rewrite earlier work.

**Step dependency**:
A declared earlier **Plan step** whose recorded outcome is needed before a later step can proceed; it is not proof of complete data lineage.

**Execution**:
One recorded attempt to run an authorized analytical operation. A rerun is a new **Execution**.

**Named result**:
A stable snapshot of a complete bounded table produced by a successful **Execution**. Its readable name may move to a newer snapshot; its stable identity does not.

**Supporting result**:
A saved native Chat query result shown in the turn's expandable evidence disclosure. It retains the same execution, rows, and provenance when presented in Chat or used to make a chart.

**Evidence**:
Inspectable material supporting or qualifying a **Finding**, such as a reviewed revision, recorded **Execution**, **Named result**, or validation observation.

**Finding**:
A statement with cited **Evidence** and stated limitations, identified as a deterministic observation, AI advice, or analyst-authored interpretation. An unsupported hypothesis is not an evidence-backed finding.

**Analytical Audit Layer**:
The capability for analysts to manually request scoped review of Notebook work using deterministic validation and optional AI advice. It does not certify correctness.
_Avoid_: Autonomous analyst, correctness certification

**Audit run**:
One manually initiated review of a confirmed **Audit scope** and fixed **Review package**, retaining its findings, limitations, and **Audit freshness**.
_Avoid_: Certification, pass certificate

**Audit target**:
A Notebook cell explicitly selected as work or a claim to be reviewed in an **Audit run**.

**Supporting context**:
Material offered to help interpret an **Audit target**, included only by the analyst's choice. A suggestion is neither an additional target nor proof of a dependency.

**Audit scope**:
The confirmed set of **Audit targets** and included **Supporting context**, with explicit exclusions and a review question.

**Review package**:
The fixed revisions, execution history, outputs, schemas, and provenance assembled for an **Audit run**, including known gaps and bounds.

**Disclosure confirmation**:
The analyst's permission to send specified content from a **Review package** to a named provider for the stated review. It is separate from **Audit scope** confirmation.

**Recorded dependency**:
An input or result relationship captured during an **Execution**, which may be incomplete for the overall analysis.

**Suggested dependency**:
A possible upstream relationship offered as **Supporting context**, with its basis and uncertainty. It does not establish complete Python lineage.

**Audit freshness**:
Whether the material pinned by an **Audit run** still matches current reviewed work. An outdated audit retains its historical findings; current does not mean correct.

**Suggested correction**:
An advisory change with rationale that the analyst may choose to apply and run manually.

**Conversational data investigation**:
A separate user-directed dialogue about data questions and evidence. Its messages do not initiate **Audit runs** or confer editing, execution, or disclosure authority.

**Conversation**:
A durable, project-owned dialogue that may contain planned work for multiple **Investigations** over time. Each turn and evidence link retains its original investigation association independently of a provider session.

**Conversation turn**:
One analyst message and its attempted response, with an outcome that may be completed, cancelled, failed, or uncertain after interruption.

**Provider session**:
A provider-owned continuity handle associated with a **Conversation**. It is replaceable and does not define the durable analytical record.

**Analytical proposal**:
A suggested, typed operation awaiting the analyst's explicit approval. A proposal alone cannot create an **Execution**.

**Investigation synthesis**:
An evidence-cited interpretation of an **Investigation**'s results and remaining limits, reviewed by the analyst before the investigation is considered complete.
