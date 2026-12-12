# Phase 8.7 release acceptance script

This is an analyst-run acceptance script for the existing release application. Preparation and synthetic checks do not authorize a provider request. Each live request below requires its own exact disclosure, consent, and subscription admission. Never retry a failed or uncertain request automatically.

## Disposable fixture

Create a project in a disposable parent folder and register `sales.csv` as a read-only source:

```csv
SaleDate,Region,Category,Product,Units,Revenue
2026-01-01,East,Snacks,Chips,2,7
2026-01-02,East,Drinks,Juice,1,11
2026-01-03,West,Snacks,Chips,1,2
2026-01-04,North,Drinks,Tea,2,5
2026-01-05,South,Snacks,Nuts,3,9
2026-01-06,West,Drinks,Water,4,8
```

Independent checks: 6 rows, 13 units, total revenue 42. Revenue by region is East 18, West 10, North 5, South 9. Revenue by category is Drinks 24 and Snacks 18. Keep the original file unchanged; a changed source should stop a fresh operation.

## Consolidated live investigation

Start a new conversation in this project. In Investigate mode, create the objective locally: “Explain how revenue varies by region and category in the registered sales data, with evidence and limitations.” Attach the sales source as selected context. This local start spends no model request. Keep Ask, Analyze, and Investigate in the same conversation; verify switching modes does not move or authorize the plan.

| Request | Analyst action and expected artifact | Separate decisions and checks |
| --- | --- | --- |
| 1: Plan | Request a two-step inert plan: group summed `Revenue` by `Region`, then by `Category`. Review the exact disclosure and authorize one provider turn. | Validate source, objective, step order, limits, and dependency; edit if needed and explicitly accept the draft. Plan opens in the existing inspector. No analysis runs. |
| 2: Step 1 | Request a typed `group` proposal for the first accepted step, using the selected sales source. | Inspect the exact typed operation. Approve that proposal, then select Run. Verify the four regional values and total 42. Switch the saved result between Table and Chart and check partial-data labeling and source provenance. Publish or select its result for the progress request. |
| 3: Progress | Request evaluation of the completed regional step and the selected current saved result. Prefer a Continue recommendation carrying the next typed `Category` group proposal in this same response. | Verify citation points to the saved regional result. Explicitly accept or reject the recommendation. If accepted, separately approve and Run the linked category operation; verify Drinks 24, Snacks 18, total 42. If no linked proposal is returned, use one separately disclosed Step 2 request (five requests total). Do not infer or run automatically. |
| 4: Synthesis | Select one saved current result per completed execution and explicitly request synthesis. | Verify the five sections: executive summary, observed findings, AI interpretations, limitations, and recommendations. Check citations against both results and numerical statements against the independent totals. Reopen the project and navigate from Plan to the persisted synthesis before explicitly completing the investigation. |

The preferred path uses **four claimed planned model requests out of eight**. The optional separate Step 2 proposal uses five. A failed, cancelled, or uncertain claim still spends its request. Do not run Ask/Analyze provider turns in this cost-minimized script; their mode independence is checked locally. Stop and record an issue if the accepted plan needs more than two analytical steps, evidence is stale, a citation is invalid, a disclosure differs from the intended source or action, a proposal requires an unsupported operation, or totals disagree. A synthesis draft does not complete the investigation; completion is an explicit analyst decision after review.

## Acceptance criteria

- The release executable opens its packaged UI in native WebView2 without a development server. Project creation, CSV preview, Chat, inspector tabs, and project reopening work through native controls.
- Investigate starts within the current conversation. Ask and Analyze mode changes preserve unsent state and do not inherit plan authority or spend the plan budget. A second investigation can start only after the first releases the active slot; historical plans and evidence stay readable.
- Plan uses the existing inspector tab bar. First draft opens it once, duplicate opening selects the same tab, switching and closing work, manual closure is respected, and reopening or a step/synthesis link navigates to the saved Chat artifact.
- Every provider request shows fresh exact disclosure and admission. Every typed operation has separate proposal approval and Run. A recommendation decision and plan acceptance cannot run analysis. No automatic inference, retry, execution, or completion occurs.
- Regional and category totals match the independent fixture calculations. Table and Chart present the same persisted bounded result. Progress and synthesis cite selected saved results; observations and interpretations are visibly separate.
- Reopening retains objective, accepted revision, decisions, proposals, executions, evidence, recommendations, synthesis, and limits. Stale sources, grants, results, or revisions fail closed without mutating history.

## Preparation evidence and outstanding gate

The 2026-12-13 native pass verified packaged WebView2 launch, project and source creation, six-row preview, local inline investigation creation, two-step draft/acceptance, first-draft automatic Plan opening, duplicate prevention, tab switching/closing/reopening, step navigation, mode switching, and project reopening. Two separately generated synthetic host projects then exposed a pending typed proposal and a completed two-step investigation in the same release window. Native Chat approval followed by explicit Run produced the expected 18/2 fixture result and Plan updated to 1/2 done. A saved 2/2 investigation showed an accepted Continue recommendation, a rendered chart, five cited synthesis sections, and Plan-to-synthesis navigation. The accepted recommendation was seeded through the host, so its native decision interaction remains open. These projects use the existing dedicated investigation shape; one native inline conversation progressing through every provider-driven stage and model quality remain unverified. The focused Rust provider suite and rendered Chat fixtures passed, including cancellation and stale-state guards. No provider request was sent. The live script above is pending separate authorization for each request.
