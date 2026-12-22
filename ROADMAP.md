# Roadmap

`chronos` is a from-scratch, MIT-licensed Rust static timing analysis (STA)
engine and Liberty (`.lib`) cell timing and power characterizer
([`README.md`](README.md)). It is driving toward the six steps of the README
plan: an engine that reads gate-level Verilog, Liberty, SDC and SPEF, reports
arrival, required time and slack with setup and hold checks, emits SDF, and
characterizes cells into `.lib` tables through batched SPICE runs. Each step is
done when it has unit tests and a differential comparison against OpenSTA or
ngspice, run as external black-box programs, with none of their code in this
repository ([`README.md` §Correctness](README.md#correctness),
[`CONTRIBUTING.md`](CONTRIBUTING.md)).

Initial status as of 2026-12-21, `main` @ `b807561`, with SDC progress
updated for #84 and RC tree delay and slew for #91. This file orders the
work. It is not the evidence: that is the code and tests under
[`chronos/`](chronos/) and [`chronos-harness/`](chronos-harness/), the
fixtures under [`fixtures/`](fixtures/README.md), and the merged pull
requests cited below. [`WORK_PLAN.md`](WORK_PLAN.md) is a generated snapshot
of the tracker, not direction.

## Where it stands

Against the six steps of [`README.md` §The plan](README.md#the-plan):

1. **Differential harness and fixtures: done.** `chronos-harness` holds the
   JSON report schema, a tolerance comparator and a black-box OpenSTA adapter
   (#2, #16). Three hand-derived fixtures (`inv_chain`, `comb_mux_adder`,
   `reg_to_reg`) carry golden reports produced with OpenSTA 3.1.0
   ([`fixtures/README.md`](fixtures/README.md)). The fixture corpus has SDC
   but no SPEF file yet.
2. **Liberty and netlist front end: done.** Lossless group parser, unit
   normalization, typed cell/pin/arc model and NLDM 1D/2D interpolation (#3,
   #4, #5, #6); structural Verilog reader and Liberty link (#24). The model
   also reads pin functions, `ff`/`latch` groups, bus and bundle members
   (#59, #66), and leakage and internal power groups (#60).
3. **Timing graph and static propagation: done for the three fixtures.** Graph
   construction, levelization and loop detection (#25); arrival, slew and
   slack propagation (#42); clock-to-Q arcs, ideal and propagated clocks, and
   setup and hold checks (#43). `chronos::sta` matches the captured OpenSTA
   reports of all three fixtures within 1e-4 ps and 1e-4 fF (#44,
   [`chronos-harness/tests/combinational_sta.rs`](chronos-harness/tests/combinational_sta.rs)).
   Recovery and removal checks are refused with an error, not analyzed
   ([`chronos/src/sta.rs`](chronos/src/sta.rs)).
4. **SDC drives fixture timing.** The three fixtures use
   `TimingConstraints::try_from` to analyze the clocks, I/O delays, transitions
   and loads in their committed `.sdc` files. Conversion returns a typed error
   for constraints the analysis cannot represent, including all four timing
   exception commands (#39, #56, #84).
5. **SPEF: read, not yet in the analysis.** `chronos::spef` parses `*D_NET`
   blocks, computes Elmore tree delays (#41, #52), and estimates the 50 %
   delay and the 10–90 % slew of each load from two moments (#91). The module
   documentation of
   [`chronos/src/spef/moments.rs`](chronos/src/spef/moments.rs) states, with
   its circuits, ngspice version and reproducing command, where those
   estimates are poor. In `chronos::sta` a net is still one lumped
   capacitance that delays nothing
   ([`chronos/src/sta.rs`](chronos/src/sta.rs)). SDF emission is not started.
6. **Batched `.lib` cell characterizer: not started.** The SPEF tests invoke
   ngspice to measure RC step responses.

Also true on `main`:

- The licence gate (cargo-deny, copyleft-notice scan, spec-route path check)
  runs in CI (#1, #11). No specification has been written under the spec
  route: [`docs/specs/`](docs/specs/README.md) holds only its README.
- CI does not install OpenSTA or ngspice. The live-oracle test and the
  ngspice step-response test skip there, and the differential evidence in CI
  is the comparison against the captured reports
  ([`chronos-harness/tests/data/opensta/`](chronos-harness/tests/data/opensta/README.md)).
- No speed claim has been made. The only accuracy figures are the errors of
  the two-moment delay and slew against ngspice step responses, which
  [`chronos/src/spef/moments.rs`](chronos/src/spef/moments.rs) states with
  its circuits, tool version and reproducing command (#91)
  ([`CLAUDE.md`](CLAUDE.md), "No unmeasured performance claims").

## Now

The remaining work on plan steps already begun is listed in plan order.

- **Evaluate timing exceptions** (plan step 4): apply `set_false_path`,
  `set_multicycle_path`, `set_max_delay` and `set_min_delay` during
  propagation, where the model leaves overlap resolution "to the analysis"
  ([`chronos/src/sdc/mod.rs`](chronos/src/sdc/mod.rs)).
- **Use extracted parasitics in the analysis** (plan step 5): take net load
  and wire delay from `chronos::spef`, with a SPEF fixture and an oracle
  comparison, as step 1 of the plan describes for the corpus.

## Next

The rest of plan step 5, each with a differential comparison:

- Propagating RC tree delay and slew in the analysis, beyond Elmore: the
  two-moment estimates of #91 reach each load, but no timing path uses them.
- SDF emission (IEEE 1497), which the README pairs with
  [iapyx](https://github.com/2AMLogic/iapyx).

## Later

- **Batched `.lib` cell characterizer** (plan step 6): stimulus arc discovery,
  adaptive bisection for setup and hold thresholds, and batched SPICE
  evaluation, with ngspice as the oracle
  ([`README.md` §Why build this](README.md#why-build-this), item 2).
- **In-process multi-corner STA**: all PVT/RC corners over one compiled timing
  graph (README §Why build this, item 1). The plan has no step for it.
- **Structured JSON timing diagnostics from the engine**: slack histograms,
  critical-path breakdowns and pin-load/slew diagnostics (README §Why build
  this, item 3). Today the JSON report schema lives in the harness crate.
- **Open-PDK regression libraries** fetched by pinned reference, which
  [`CONTRIBUTING.md`](CONTRIBUTING.md) permits; today the tree holds one
  one-cell IHP sg13g2 excerpt.

## Blocked and waiting

- No direction item is blocked on a recorded issue or decision.
- #74 (a tooling version bump, not direction) is approved and held for an
  operator merge decision.

## Not planned

Only what the repository already rules out
([`CLAUDE.md`](CLAUDE.md), [`CONTRIBUTING.md`](CONTRIBUTING.md)):

- Copying or translating code, comments, grammars, lookup tables, error
  messages or test files from another STA or characterization tool.
- Linking, embedding or vendoring OpenSTA or any other copyleft tool. They run
  as external programs only; their source is read only through the spec route.
- Dependencies outside the permissive licence list.
- Speed or accuracy claims without the benchmark circuit, corner, hardware,
  reference version and reproducing command.
- Interchange schemas that duplicate what a sibling project already defines.
- Guessing at SDC the reader does not evaluate (Tcl variables, nested
  commands, patterns, expressions): such a file is an error
  ([`chronos/src/sdc/mod.rs`](chronos/src/sdc/mod.rs)).

## Open direction questions

1. Should evaluating timing exceptions or using SPEF parasitics in the analysis come first?
2. Should the cell characterizer (plan step 6) wait until plan steps 3 to 5 are complete, or start in parallel now, and is there an agreed interface to capsaicin for batched SPICE runs that this repository should link to?
3. In-process multi-corner STA is the first reason the README gives for building chronos, but the plan has no step for it. Where does it sit in the order, and what is its acceptance test?
4. Should the engine crate own the JSON report schema and a command-line binary (the crate is categorised `command-line-utilities` but has no binary), or does the schema stay in `chronos-harness`?
5. Should CI install OpenSTA so the live-oracle comparison runs on every pull request, and should the fixture corpus grow to a design built on an open-PDK library, and if so which PDK?
