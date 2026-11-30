# DataForge investigation language

Terms for the shared analytical record used by Chat, Notebook, and future Dashboard views.

## Language

**Investigation**:
A project-scoped effort to answer an analytical question against an explicit objective. It remains available independently of any agent session.

**Objective**:
The user-approved question and intended analytical outcome for an **Investigation**. Revisions do not rewrite earlier work.

**Plan step**:
An inspectable piece of proposed analytical work within an **Investigation**, with an outcome and status. A step is a proposal until its actions are authorized and executed.

**Execution**:
One recorded attempt to run an authorized analytical operation. A rerun is a new **Execution**, even when it belongs to the same **Plan step**.

**Named result**:
A project-scoped, stable snapshot of a complete bounded table produced by a successful **Execution**. Its readable name may move to a newer snapshot; its stable identity does not.

**Evidence**:
An inspectable reference to an **Execution**, **Named result**, or Notebook result that supports or qualifies a **Finding**.

**Finding**:
An analytical statement in an **Investigation** with cited **Evidence** and stated limitations. It is distinct from an agent message or unsupported hypothesis.

**Agent session**:
A provider conversation associated with an **Investigation**. It may end or be replaced without erasing the investigation's analytical record.
