# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-30T01:02:32Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

_None._

## Important

`loom:important`; taken before unlabelled work.

_None._

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

_None._

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

_None._

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

_None._

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides), and PRs marked `*(draft: not queued)*` are drafts the Champion queue skips.

_None._

## Proposed

Issues carrying `loom:curated`.

_None._

## Proposed (Architect / Hermit)

- **#159**: Remove the detailed STA API that lost its only caller (analyze_detailed) *(hermit)* *(held)*
- **#165**: Return the linked netlist and constraints from the harness fixture loader *(hermit)* *(held)*
- **#177**: Remove the graph fields chronos-wasm emits that the workbench never reads *(hermit)* *(held)*
- **#240**: Reuse STA's capture-edge and analysis rules in macro-model extraction *(hermit)*
- **#242**: Compute per-wire routing guidance in one sink pass *(hermit)*
- **#244**: Share the sequential characterizer’s resting-state enumeration *(hermit)*
- **#246**: Declare Liberty timing_type names beside their enum variants *(hermit)*
- **#247**: Share the Liberty table and arc readers copied across chronos-char tests *(hermit)*
- **#248**: Share the oracle agreement assertion and live-oracle skip across chronos-harness tests *(hermit)*
- **#269**: Remove the chronos_report and chronos_sdf examples that chronos report and chronos sdf replace *(hermit)*
- **#271**: Declare wire model names once, beside WireModel *(hermit)*
- **#272**: Declare timing_sense names once, beside TimingSense *(hermit)*
- **#281**: Move each relinked netlist into the timing graph without cloning it *(hermit)*
- **#286**: Reuse one timing-constraint copy while generated clocks settle *(hermit)*
- **#298**: Remove Cursor::rewind_to by scanning Liberty bus ranges on a local cursor copy *(hermit)*

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 0 |
| Important | 0 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 0 |
| In Progress (`loom:building`) | 0 |
| Held, no other bucket | 1 |
| PRs awaiting review | 0 |
| Approved PRs awaiting merge | 0 |
| Curated | 0 |
| Architect / Hermit proposals | 15 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
