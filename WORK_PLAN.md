# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-29T00:44:19Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

_None._

## Important

`loom:important`; taken before unlabelled work.

- **#231**: Read create_generated_clock and time paths of a divided clock
- **#249**: Add a `chronos` command that times a design and prints the JSON report

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

_None._

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#196**: Run all corners in one timing analysis over a shared graph
- **#231**: Read create_generated_clock and time paths of a divided clock
- **#249**: Add a `chronos` command that times a design and prints the JSON report
- **#252**: Characterize a few SKY130 cells and compare them with the published Liberty
- **#255**: Read set_case_analysis in SDC and propagate constant pin/port values through STA
- **#256**: Characterize passive data, clear and preset pin internal energy on latches in chronos-char

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

- **#245**: feat(sdc): read create_generated_clock and time divided clocks
- **#259**: Read set_case_analysis in SDC and propagate constants through STA

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides), and PRs marked `*(draft: not queued)*` are drafts the Champion queue skips.

_None._

## Proposed

Issues carrying `loom:curated`.

- **#196**: Run all corners in one timing analysis over a shared graph *(curated)*
- **#231**: Read create_generated_clock and time paths of a divided clock *(curated)*
- **#249**: Add a `chronos` command that times a design and prints the JSON report *(curated)*
- **#252**: Characterize a few SKY130 cells and compare them with the published Liberty *(curated)*
- **#255**: Read set_case_analysis in SDC and propagate constant pin/port values through STA *(curated)*
- **#256**: Characterize passive data, clear and preset pin internal energy on latches in chronos-char *(curated)*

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

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 0 |
| Important | 2 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 0 |
| In Progress (`loom:building`) | 6 |
| Held, no other bucket | 1 |
| PRs awaiting review | 2 |
| Approved PRs awaiting merge | 0 |
| Curated | 6 |
| Architect / Hermit proposals | 9 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
