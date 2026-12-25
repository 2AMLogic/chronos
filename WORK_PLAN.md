# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-25T10:01:14Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

- **#112**: Evaluate set_max_delay and set_min_delay during STA

## Important

`loom:important`; taken before unlabelled work.

- **#114**: Model a wire's response to its driver's ramp in the two-moment wire model

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

- **#112**: Evaluate set_max_delay and set_min_delay during STA
- **#114**: Model a wire's response to its driver's ramp in the two-moment wire model
- **#116**: Characterize combinational cells from SPICE into a Liberty file with NLDM delay and slew tables

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#133**: Stage the critical path once in chronos-wasm instead of enriching it again for the summary

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

_None._

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides).

- **#140**: refactor(wasm): stage each report path once — closes #133

## Proposed

Issues carrying `loom:curated`.

- **#112**: Evaluate set_max_delay and set_min_delay during STA *(curated)*
- **#114**: Model a wire's response to its driver's ramp in the two-moment wire model *(curated)*
- **#116**: Characterize combinational cells from SPICE into a Liberty file with NLDM delay and slew tables *(curated)*
- **#117**: Characterize flip-flops: clock-to-output tables and setup and hold times found by bisection *(curated)* *(held)*

## Proposed (Architect / Hermit)

- **#119**: Remove the power summary the WASM runner computes but the workbench no longer reads *(hermit)* *(held)*

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 1 |
| Important | 1 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 3 |
| In Progress (`loom:building`) | 1 |
| Held, no other bucket | 1 |
| PRs awaiting review | 0 |
| Approved PRs awaiting merge | 1 |
| Curated | 4 |
| Architect / Hermit proposals | 1 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
