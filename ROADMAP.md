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

Status checked on 2026-12-31 UTC against `origin/main` at
[`8e74c3c`](https://github.com/2AMLogic/chronos/commit/8e74c3cfd541bf4d74322ec838cbb535ceaeced5).
The evidence is in the code and tests under [`chronos/`](chronos/),
[`chronos-char/`](chronos-char/) and [`chronos-harness/`](chronos-harness/), the fixtures under
[`fixtures/`](fixtures/README.md), and the merged pull requests cited below.
[`WORK_PLAN.md`](WORK_PLAN.md) is a generated snapshot of the tracker.

## Where it stands

Against the six steps of [`README.md` §The plan](README.md#the-plan):

1. **Differential harness and fixtures: done.** `chronos-harness` compares
   timing reports within a tolerance and runs OpenSTA as a black-box oracle
   (#2, #16). Five hand-derived fixtures (`inv_chain`, `comb_mux_adder`,
   `reg_to_reg`, `async_reset`, `false_reconverge`) carry golden reports
   produced with OpenSTA 3.1.0
   ([`fixtures/README.md`](fixtures/README.md)). A sixth, `rc_pipeline`,
   adds a SPEF file to the corpus (#90); its golden report is its hand
   derivation, because no delay calculator of the oracle uses the wire model
   of the analysis
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md)).
2. **Liberty and netlist front end: done.** Lossless group parser, unit
   normalization, typed cell/pin/arc model and NLDM 1D/2D interpolation (#3,
   #4, #5, #6); structural Verilog reader and Liberty link (#24). The model
   also reads pin functions, `ff`/`latch` groups, bus and bundle members
   (#59, #66), and leakage and internal power groups (#60).
   The Verilog linker flattens nested modules and preserves hierarchical
   pin and net names for SDC and SPEF.
   [PR #266](https://github.com/2AMLogic/chronos/pull/266) and
   [hierarchical designs compared with OpenSTA](chronos-harness/tests/hierarchy_sta.rs).
3. **Timing graph and static propagation: done for the fixtures without
   parasitics.** Graph
   construction, levelization and loop detection (#25); arrival, slew and
   slack propagation (#42); clock-to-Q arcs, ideal and propagated clocks, and
   setup and hold checks (#43). `chronos::sta` matches the captured OpenSTA
   reports of those five fixtures within 1e-4 ps and 1e-4 fF (#44, #101,
   [`chronos-harness/tests/combinational_sta.rs`](chronos-harness/tests/combinational_sta.rs)).
   Recovery and removal checks are timed like setup and hold checks, on the
   clock edge their `timing_type` names, and a data edge without a constraint
   table has no check (#101,
   [`fixtures/async_reset/README.md`](fixtures/async_reset/README.md)).
   The `clear` and `preset` arcs of a register are timed as delay arcs
   (#172): a `clear` arc drives a falling output edge alone and a `preset`
   arc a rising one, from the input edges its `timing_sense` names, and a
   path through a reset or a set pin goes on through the register's output
   past the pin's recovery and removal checks. `chronos::sta` reads them
   by default, where OpenSTA searches them only with
   `sta_preset_clear_arcs_enabled` set;
   `AnalysisOptions::clear_preset_arcs` leaves them out. `async_reset` has a
   second register whose data pin the reset reaches through the clear arc as
   the latest and the earliest arrival, and agrees with the oracle within
   1e-4 ps with the arcs searched
   ([`fixtures/async_reset/README.md`](fixtures/async_reset/README.md));
   `chronos-harness/tests/clear_preset_sta.rs` compares a clear and a preset
   arc with the oracle under both settings of the option. An arc without the
   table of the edge it drives is a typed error once a path needs it, and a
   reset fed from the register's own output is a loop.
   The analysis runs at several corners over one timing topology
   (#196): `chronos::sta::analyze_corners` links the netlist against each
   corner's library. It builds and levelizes the graph once, then rebinds
   its arcs in place at each corner. A pin or arc mismatch identifies the
   corner and the cell. Each corner's result is that of a standalone run, and a merged view
   states the least slack and the winning corner per endpoint, kind of check
   and analysis, setup, hold, recovery and removal apart. Every fixture is
   timed at three corners, two of them derived from the shared files by
   scaling their numbers ([`fixtures/README.md` §Corners](fixtures/README.md#corners)),
   and the merged view of `async_reset` agrees with three OpenSTA reports
   of its corner libraries within 0.0001 ps.
   `chronos report` takes named corners, and `--threads` analyzes them at the
   same time on one graph per thread, with the same output at any thread
   count ([PR #280](https://github.com/2AMLogic/chronos/pull/280)). On the
   SKY130 block with the pinned TT library at all eight corners, median wall
   time was 1.887 s with one thread and 0.808 s with eight
   ([measurements and command](chronos-harness/probes/sky130/README.md#run-time-at-several-corners)).
4. **SDC drives fixture timing, with timing exceptions.** The fixtures use
   `TimingConstraints::try_from` to analyze the clocks, I/O delays, transitions
   and loads in their committed `.sdc` files (#39, #56, #84).
   The reader accepts the forms OpenSTA's `write_sdc` emits for supported
   constraints. For all six fixtures and the SKY130 block, the exported
   and original SDC give byte-identical `chronos report` output.
   [PR #291](https://github.com/2AMLogic/chronos/pull/291)
   and [seven captured SDC files](fixtures/write_sdc/README.md).
   STA checks setup and hold at clock-gate enables. Discrete gates take
   margins from `set_clock_gating_check`, and integrated gates with Liberty
   checks use their constraint tables.
   [PR #283](https://github.com/2AMLogic/chronos/pull/283) and
   [OpenSTA clock-gating comparisons](chronos-harness/tests/data/opensta/clock_gating/README.md).
   Input and output delays select data edges (`-rise`, `-fall`) independently
   of their reference edge (`-clock_fall`) and analysis (`-min`, `-max`).
   A command replaces the selected values on its reference and drops other
   references. With `-add_delay`, references coexist and repeated values
   widen the bounds. The [OpenSTA 3.1.0 comparisons](chronos-harness/tests/data/opensta/io_delays/README.md)
   cover sparse references, clock pairs, ideal and propagated clocks, and
   a `write_sdc` round trip ([PR #296](https://github.com/2AMLogic/chronos/pull/296)).
   `set_min_pulse_width` states pulse widths for leaf pins, leaf instances,
   clocks and the design, checked at flip-flop clocks and latch enables and
   [compared with OpenSTA 3.1.0](chronos-harness/tests/data/opensta/clock_limits/README.md)
   within 1e-4 ps (#331).
   A vertex keeps arrivals with different selector matches apart. In `false_reconverge`
   this lets `set_false_path` remove the latest arrival at a shared pin
   while the analysis still times the path behind it. A `set_multicycle_path`
   moves the capture edge (#102). A `set_max_delay` or `set_min_delay` sets
   the requirement for one analysis, even without a clock (#112).
   A false path wins over a delay bound, which wins over a multicycle path.
   The analysis lists exceptions that match no path. The `exceptions/`
   directories of `reg_to_reg`, `false_reconverge` and `async_reset` hold
   [43 constraint cases](fixtures/README.md#timing-exceptions),
   each compared with OpenSTA 3.1.0 within 1e-4 ps
   ([`chronos-harness/tests/exceptions_sta.rs`](chronos-harness/tests/exceptions_sta.rs)).
   A `set_disable_timing` removes instances, arcs, pins or ports from the
   graph before it is levelized (#232), compared with OpenSTA 3.1.0 within
   1e-4 ps in
   [`chronos-harness/tests/disable_timing_sta.rs`](chronos-harness/tests/disable_timing_sta.rs).
   A `set_case_analysis 0|1`, and the constants of the netlist, propagate
   through the cells' `function` expressions and prune the arcs and checks
   that can no longer switch, `when` conditions included
   ([PR #259](https://github.com/2AMLogic/chronos/pull/259)), compared
   with OpenSTA 3.1.0 within 1e-4 ps in
   [`chronos-harness/tests/case_analysis_sta.rs`](chronos-harness/tests/case_analysis_sta.rs).
   The [SDC module documentation](chronos/src/sdc/mod.rs) lists the known
   differences; `rise` and `fall` values are not read.
   `chronos::sdc` reads `set_driving_cell` and `[all_clocks]`
   ([PR #273](https://github.com/2AMLogic/chronos/pull/273)). A Liberty
   cell drives an input port, which pays the load-dependent delay of
   the cell's arc and takes its transition at the load of its net, its edges
   and analyses set apart by `-rise`, `-fall`, `-min` and `-max`, and a
   propagated clock pays the cell where an ideal one does not, compared with
   OpenSTA 3.1.0 within 1e-4 ps in
   [`chronos-harness/tests/driving_cell_sta.rs`](chronos-harness/tests/driving_cell_sta.rs).
   The exception budget limits the bits of state along a path. Where paths
   reconverge, the states a vertex keeps double with every `-through`
   exception they branch on, so a vertex also keeps at most 8192 arrivals
   under an analysis, one per edge in each state
   ([`AnalysisOptions::max_arrivals_per_vertex`](chronos/src/sta.rs)); above
   it the analysis returns `StaError::ArrivalBudget`, which names the
   vertex, and drops no path (#113).
   `chronos-harness/examples/exception_growth.rs` times the chain that
   grows. `chronos::sdc` reads `set_clock_latency` and
   `set_clock_uncertainty`, on a clock or on the port it is defined on
   (#183). A source latency moves every register clock pin and every I/O
   delay that counts from the clock; an ideal clock pays its network latency
   at its registers' clock pins and in its I/O delays, where a propagated
   clock times its network instead. The setup uncertainty lowers the
   required time of a setup, a recovery check and the late analysis of an
   output, the hold uncertainty raises that of a hold, a removal check and
   the early analysis of an output, each stated as a term of the path
   ([`Adjustment`](chronos/src/sta.rs)). Four cases under the `clocks/`
   directories of `reg_to_reg`, `inv_chain` and `async_reset` agree with
   OpenSTA 3.1.0 within 1e-4 ps
   ([`chronos-harness/tests/clocks_sta.rs`](chronos-harness/tests/clocks_sta.rs)).
   A check between clocks of two periods pairs their edges over the common
   period of the two: setup and recovery the closest launch and capture
   edges, hold and removal the matching pair, as OpenSTA 3.1.0 does; a data
   arrival keeps the period of its launch clock, so paths launched by
   clocks that share a phase but not a period never merge. Two clocks with
   no common period within 1000 cycles of either are a
   `StaError::NoCommonPeriod`, and a latch is timed within one period, a
   `StaError::LatchClockPeriod` otherwise. A design of the harness's own
   with the ratios 1:2, 2:1 and 2:3, I/O delays against virtual clocks of
   other periods and four multicycle paths agrees with the oracle within
   1e-4 ps
   ([`chronos-harness/tests/multi_period_sta.rs`](chronos-harness/tests/multi_period_sta.rs)).
   A check between two registers on a propagated clock is given the clock
   reconvergence pessimism of its launch and capture clock paths back: the
   lesser of the differences of the late and the early clock arrival at
   the last common pin on the edge each path has there, a term of the path
   after the uncertainty ([`Adjustment`](chronos/src/sta.rs)), with the
   worst path to an endpoint chosen once it is paid
   (`AnalysisOptions::clock_reconvergence`). Nothing is given back under an
   ideal clock, between independent clock sources, or on a path with a
   clock network on one side alone. Multiple waveforms at one launch pin
   retain their own credit. Data passing an open latch starts a new setup
   path at its D pin. Seven cases under the
   `clocks/` directories and the branching clock of
   [`chronos-harness/tests/clock_tree_sta.rs`](chronos-harness/tests/clock_tree_sta.rs)
   agree with OpenSTA 3.1.0 within 1e-4 ps.
   `set_timing_derate` scales the cell and the extracted net delays of the
   clock and the data paths, late on the launch and data side of a setup
   check and early on its capture side, the other way round for a hold
   check, before the worst path is chosen, and states the factor at each
   stage of the report. `-cell_check` scales the library checks, and a
   `get_cells`, `get_lib_cells` or `get_nets` list limits a factor to the named
   instances, Liberty cells or nets. For each cell arc or check, an instance
   setting overrides its library-cell setting, which overrides the design
   setting. Seventeen cases under `reg_to_reg/derates/`, four with a companion SPEF
   wire, and two under `async_reset/derates/` agree with OpenSTA 3.1.0 within
   1e-4 ps
   ([`chronos-harness/tests/derates_sta.rs`](chronos-harness/tests/derates_sta.rs)).
   `set_clock_groups` suppresses the checks between clock groups and
   `set_clock_uncertainty -from -to` states a margin for one launch and
   capture clock; two- and three-clock cases agree with OpenSTA 3.1.0 within
   1e-4 ps
   ([`chronos-harness/tests/clock_groups_sta.rs`](chronos-harness/tests/clock_groups_sta.rs)).
   Its `-rise_from`, `-fall_from`, `-rise_to` and `-fall_to` forms state the
   margin for one edge of either waveform, at registers, resets, latches and
   I/O references; twelve cases and their `write_sdc` exports agree with
   OpenSTA 3.1.0 within 1e-4 ps
   ([`chronos-harness/tests/edge_uncertainty_sta.rs`](chronos-harness/tests/edge_uncertainty_sta.rs)).
5. **SPEF net load and wire delay in the analysis.** `chronos::spef`
   parses `*D_NET` blocks and computes Elmore tree delays (#41, #52).
   `chronos::sta::analyze_with_spef` matches the nets of a SPEF file to the
   netlist, loads each driver with the extracted capacitance and the pin
   capacitances of its net, and delays each receiver by the Elmore delay of
   its wire, on data and on a propagated clock (#90,
   [`chronos/src/sta.rs`](chronos/src/sta.rs)). It reproduces the hand
   derivation of `rc_pipeline` within 1e-4 ps and 1e-4 fF
   ([`chronos-harness/tests/spef_sta.rs`](chronos-harness/tests/spef_sta.rs)).
   Against OpenSTA 3.1.0 on that fixture it equals the `lumped_cap` report
   plus the Elmore wire delays. Arrival times differ from the default
   `dmp_ceff_elmore` report by up to 4.2899 ps. The fixture documents the
   differences and reproducing commands
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md#comparison-with-opensta)).
   The Elmore and two-moment wire models load a driver with the total
   capacitance of its net, and STA takes one SPEF file per corner. By
   default a slew passes through a wire unchanged.

   The SPEF module estimates each load's 50 % delay and 10–90 % slew from two
   moments (#91); its documentation gives the circuits, ngspice version and
   reproducing command for the measured errors
   ([`chronos/src/spef/moments.rs`](chronos/src/spef/moments.rs)). The Liberty
   model reads the four `slew_*_threshold_pct_*` attributes and
   `slew_derate_from_library`, at the defaults of the format otherwise, and
   `chronos::sta::analyze_with_options` selects `WireModel::TwoMoment`, which
   delays an edge by the two-moment 50 % delay and combines the slew at the
   driver with the wire's step slew in quadrature, once the driver's slew is
   put on 10–90 %: not at all where the library states a derate, its slews
   being then normalized, else by the ratio `ln 9 / ln 4` that the step
   response of one RC section gives between 20 % and 80 % (#103,
   [`chronos/src/sta.rs`](chronos/src/sta.rs)). On `rc_pipeline` its arrivals
   are within 1.1927 ps of the default `dmp_ceff_elmore` report of OpenSTA
   3.1.0 (4.2899 ps under Elmore) and its slews at the receivers within 1.92 ps
   (7.15 ps). Behind a ramp of the driver's slew, ngspice-47 puts its wire
   delays 20.3 to 29.1 % above the model, where the Elmore delay is 4.1 to 7.9
   % above them, so the default stays Elmore
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md#the-two-moment-wire-model)).

   `WireModel::TwoMomentRamp` meets the two moments with the ramp of the
   driver (#114). On the five wires of `rc_pipeline` it is within 1.1 % of
   ngspice-47 in delay and 1.3 % in slew. It is not the default: at the first
   node of a tree with a dominating trunk it is up to 63 % high, and its
   arrivals are up to 3.6672 ps from the default OpenSTA report, which loads a
   driver with less than the whole net
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md#the-ramp-model)).

   `WireModel::EffectiveCapacitance` loads a driver with an effective
   capacitance (#161). Each annotated net is reduced to the pi model of its
   driving-point admittance from three moments
   ([`Net::driving_point_pi`](chronos/src/spef/moments.rs), O'Brien and
   Savarino). A step drives this load through a resistance equal to the
   50 % delay-table load slope divided by `ln 2`. The delay and transition
   tables are read at the lumped capacitances that
   give the response's 50 % crossing and its 20–80 % transition, the latter
   able to exceed the total (Qian, Pullela and Pillage; Dartu, Menezes, Qian
   and Pillage)
   ([`chronos/src/sta/ceff.rs`](chronos/src/sta/ceff.rs)). The slope is read
   at the effective load, so the load is a fixed point, found in at most 32
   rounds; where the model gives no answer the net is timed at its total.
   The wires are the Elmore delays and the reported loads are the totals. A
   net without resistance is timed exactly as a lump. On `rc_pipeline`
   `ckbuf/Z` switches after 20.8005 ps against 24.5 at the whole net, where
   OpenSTA 3.1.0 with `dmp_ceff_elmore` has 23.2553; the model's arrivals are
   up to 7.6604 ps from that report (4.2899 ps under Elmore), since a step
   source shields more of a net than a driver switching slowly sees
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md#the-effective-capacitance-model)).

   `WireModel::EffectiveCapacitanceRamp` puts the cell's own transition in
   place of that step (#171). The source is a ramp behind the same `Rd`,
   whose start and duration are fitted to the delay and the transition table
   at the effective loads and solved with them to a bounded fixed point, as
   Dartu, Menezes, Qian and Pillage model the driver. On `rc_pipeline`
   `ckbuf/Z` switches after 23.4304 ps, and the model's arrivals are within
   1.8438 ps of the default report of OpenSTA 3.1.0, the worst slack 0.83 ps
   from it. ngspice-47 measures each fitted source at the root of the tree
   it drives within 0.07 % of the model's delay and 0.58 % of its slew.
   Elmore stays the default: the step model is still nearer in arrival
   (1.1927 ps), Elmore in slack (0.3759 ps) and on the pessimistic side,
   and the fitted model keeps Elmore's wires and slews, which are what
   remains between it and the oracle
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md#the-effective-capacitance-model-behind-the-cells-own-ramp)).

   `WireModel::EffectiveCapacitanceRampWire` times the wire behind the
   fitted driver with the ramp model (#197). The driver is read as under
   the fitted model, and the edge at the root of the wire is the slew that
   model states at the driver, the transition table at its effective load,
   as a linear edge; not the ramp of the fit, which is the ramp of the
   source behind `Rd`. Where the fit gives a step the wire is driven the
   same way by the slew the table states at the loads of the step, where
   the solve falls back to the total the net is timed as under
   `WireModel::TwoMomentRamp`, and a net without resistance is a lump
   exactly. On `rc_pipeline` its arrivals are within 1.2058 ps of the
   default report of OpenSTA 3.1.0 and its slews at the pins within
   2.2025 ps, and its worst slack is 0.2824 ps from the oracle's, the
   nearest of the six wire models and on the pessimistic side. ngspice-47
   puts its wire delays 1.8 to 4.8 % high and the slews at the receivers
   6.8 to 16.1 % low behind the fitted sources, since the root of a fitted
   source is not a linear edge; on the trunk-dominated tree it is 9.6 %
   high at the near-driver load and 19 to 20 % low in slew behind a
   ramp-fitted driver, and 28 to 33 % low in delay and in slew behind a
   driver that fits a step. Elmore stays the default: behind a driver that
   fits a step the new model is a third low at every load of that tree, it
   inherits the fitted solve's iteration and fallback, and what it adds is
   the slews at the receivers, a refinement to select where the slew behind
   a wire matters
   ([`fixtures/rc_pipeline/README.md`](fixtures/rc_pipeline/README.md#the-fitted-driver-with-the-ramp-driven-wire)).

   `chronos::sdf` writes the delays and the checks of an analysis as an SDF 3.0
   file (#104). The analysis returns them as `TimingResult::annotations` in
   [`chronos/src/sta.rs`](chronos/src/sta.rs), which state every arc delay,
   wire delay and check value an arrival reaches under both analyses. Each
   fixture has a `golden.sdf` that equals the analysis byte for byte, and whose
   arc delays and checks equal its hand-derived report
   ([`chronos-harness/tests/sdf.rs`](chronos-harness/tests/sdf.rs)). On the
   five fixtures without parasitics, every `IOPATH`, `SETUP`, `HOLD`,
   `RECOVERY` and `REMOVAL` value agrees with what OpenSTA 3.1.0 writes with
   `write_sdf` within 0.0001 ps. The `read_sdf` comparison checks slacks
   within 0.001 ps, using OpenSTA's own SDF as the reference for the two
   fixtures with unequal min and max hold values
   ([`chronos-harness/tests/data/opensta/`](chronos-harness/tests/data/opensta/README.md)).
6. **Batched `.lib` cell characterizer across named corners.** The
   [characterization command](chronos-char/README.md#characterize-named-corners)
   reads one request and writes a library for each corner, with cell refusals
   and simulator counts in a JSON summary (#279). At each corner the
   characterizer discovers the states that sensitize an arc from the output
   function, runs ngspice transients through a simulator trait and writes input
   capacitances and NLDM delay and slew tables (#116, #117, #162). A cell
   with an `ff` group gets clock-to-output tables and setup and hold tables, each margin found
   by a simulator-free bisection over a trial closure with a typed error
   when no bracket exists; with one asynchronous clear or preset pin, the
   pin is held inactive for those and gets recovery and removal tables over
   clock and release slews from the same bisection, judged by the captured
   level, with the table of its release edge alone, and its assertion gives
   each output a `clear` or `preset` arc with the delay and transition of
   the edge it drives alone, over assertion slew and load. Its tests compare a
   controlled source with an RC ramp response, an inverter and a NAND2 with
   separate transistor decks, and STA on the resulting library with ngspice
   on a three-cell chain; the flip-flop tests check every reported margin,
   recovery and removal included, with hand-written decks one resolution on
   either side and time a two-stage pipeline, and a reset flip-flop, with
   the library; every delay and transition from the assertion of its pin is
   checked against a hand-written deck of its own, and the library times a
   path from the pin through each arc. The crate README records the grid,
   measurements and reproducing command.
   For three-state buffers and inverters the characterizer measures driven
   data arcs as well as enable and disable arcs.
   [PR #284](https://github.com/2AMLogic/chronos/pull/284) and
   [three-state measurements](chronos-char/README.md#three-state-cells).
   It also measures the minimum high and low pulse widths of flip-flop clocks
   and latch enables and writes a Liberty `min_pulse_width` timing group on
   each characterized clock or enable pin.
   [PR #306](https://github.com/2AMLogic/chronos/pull/306),
   [flip-flop clock trials](chronos-char/README.md#flip-flops) and
   [latch enable trials](chronos-char/README.md#latches).

Also true on `main`:

- A black-box Liberty timing model of a block (#149).
  [`chronos::timing_model`](chronos/src/timing_model.rs) times a linked
  netlist under its SDC constraints and SPEF at a grid of input slews and
  output loads and writes one NLDM library per analysis, with the block's
  ports, their capacitances, combinational and clock-to-output arcs and
  setup and hold constraints that carry the internal clock latency, plus a
  JSON summary of the checks the model hides. A register with an
  asynchronous clear or preset pin is modelled (#198): its reset port
  states recovery and removal groups per data edge, which carry as well the
  setup and hold of the data pins the reset reaches through the arc, and
  a one-edge `clear` or `preset` arc to each output the reset reaches. The
  `chronos macro-model` command writes the two views and the summary. A
  parent of two parallel instances agrees with the flat netlist within
  0.01 ps on every grid point of the four fixtures it is tested on, and of
  designs of the harness's own whose reset reaches an output through the
  arc; the bounds off the grid and under unequal slews are in
  [`fixtures/README.md`](fixtures/README.md#black-box-models).
- The same binary times a user-supplied design. `chronos report` writes
  timing JSON, `chronos guidance` writes place-and-route guidance JSON, and
  `chronos sdf` emits SDF 3.0. The engine crate defines the report and
  guidance JSON types in [`chronos/src/cli/`](chronos/src/cli/), and
  [the harness re-exports them](chronos-harness/src/lib.rs).
  [PR #260](https://github.com/2AMLogic/chronos/pull/260) and
  [CLI usage](README.md#time-a-design).
- The licence gate (cargo-deny, copyleft-notice scan, spec-route path check)
  runs in CI (#1, #11). No specification has been written under the spec
  route: [`docs/specs/`](docs/specs/README.md) holds only its README.
- CI builds ngspice-47 from its release tarball, checked by its hash and
  cached per runner architecture (#200), and requires it, so the ngspice
  tests of step responses, ramp-driven wires and cell characterization run
  there and the log shows what each measured. CI does not install OpenSTA,
  so the live-oracle test still skips there. CI runs the characterizer's
  arc discovery and stand-in simulator tests and compares timing against the
  captured reports
  ([`chronos-harness/tests/data/opensta/`](chronos-harness/tests/data/opensta/README.md)).
- The accuracy comparisons above cover
  `rc_pipeline` against OpenSTA (#90), two-moment delay and slew against
  ngspice step responses (#91), and the two-moment wire model on
  `rc_pipeline` against OpenSTA and against ngspice driven by the driver's
  ramp (#103), the ramp wire model against both and on a trunk-dominated
  tree (#114), the effective-capacitance model against both captured
  calculators of `rc_pipeline` (#161), its fitted source against the same
  reports and against ngspice at the root of each tree (#171), and the
  fitted source with the ramp-driven wire against both reports, against
  ngspice at every receiver behind the fitted sources, and on the
  trunk-dominated tree behind two fitted drivers (#197). The
  [characterizer comparisons](chronos-char/README.md#reproduce-the-comparisons)
  cover the circuits and corner recorded there (#116)
  ([`CLAUDE.md`](CLAUDE.md), "No unmeasured performance claims").

## Now

The two opt-in SKY130 HD probes time the same block at `tt_025C_1v80`
against OpenSTA 3.1.0.

- **Pre-layout, without SPEF.** The Liberty and Verilog readers accept the
  pinned library and the 1,102-cell netlist. With ideal clock transitions
  and edge-specific pin loads accounted for, the engines matched 888/888
  endpoint-analysis pairs (444 min and 444 max).
  Every absolute slack difference was within 0.01 ps, with a maximum of
  0.007579 ps. [Liberty support (#222)](https://github.com/2AMLogic/chronos/pull/222),
  [Verilog support (#227)](https://github.com/2AMLogic/chronos/pull/227),
  [timing fixes (#241)](https://github.com/2AMLogic/chronos/pull/241) and
  [pre-layout results and reproduction command](chronos-harness/probes/sky130/README.md#result).
- **Routed, with extracted SPEF.** Each of the six wire models matched
  201 setup and 201 hold endpoints. Recovery, removal and output checks
  also matched by endpoint. With default Elmore, the maximum absolute slack
  differences were 83.4372 ps for setup and 9.4307 ps for hold. The largest
  setup differences follow reset paths. The cell arc driving the unbuffered
  reset net accounts for 79.4 ps of arrival difference under Elmore. The
  effective-capacitance models recover 30.4 ps of it on the arc, most of
  which their longer slew costs again in the next cell. The other 49.0 ps
  comes from modelling the driver as a resistance, where its tables are
  nearer a constant current
  ([the reset arc (#347)](chronos-harness/probes/sky130/ROUTED.md#the-reset-arc-under-effective-capacitance)).
  This single-corner comparison reports differences without an agreement threshold.
  [PR #257](https://github.com/2AMLogic/chronos/pull/257) and
  [routed results and path traces](chronos-harness/probes/sky130/ROUTED.md#result).

The four timing exceptions of plan step 4 are implemented, and so is the
effective capacitance of plan step 5 (#161), with the cell's own transition
in its driver (#171) and the ramp-driven wire behind it (#197). The default
wire model has been weighed against each and stays Elmore. The engine times
`clear` and `preset` arcs on flip-flops (#172) and extracts them in a block's
black-box model (#198). The characterizer measures those arcs for flip-flops
with one asynchronous pin (#188), flip-flops with both a clear and a preset,
and latches with a clear, a preset, or both (#199), and writes the leakage
and internal power of combinational cells (#174), flip-flops (#182) and
latches (#217), with the data, clear and preset edges of flip-flops (#233)
and latches (#256), and a latch's enable edges under a clear or preset,
that change no output. Flip-flops and latches also have output energy tables
for isolated clear and preset assertions and switching releases at either
clock or enable level, including transitions with the other control held
(#263, #289). Both flip-flop clock edges are characterized during reset.
The [power comparisons](chronos-char/README.md#power-of-a-flip-flop) cover the
conditional groups against hand-written ngspice decks. Energy for inputs
switching simultaneously remains outside the single-input model.

## Next

No approved implementation item is ready at this refresh.
[Open issues labeled `loom:issue`](https://github.com/2AMLogic/chronos/issues?q=is%3Aissue%20is%3Aopen%20label%3Aloom%3Aissue).

## Later

- **Structured timing diagnostics.** The guidance report gives per-net
  timing and electrical margins, drive-limit violations and optional cell
  sizing groups (#148, [fixture comparisons](fixtures/README.md#goldenguidancejson)).
  `chronos guidance` takes the same named corners and `--threads` option
  as `report`. For each net it identifies
  the limiting corner independently for setup slack, hold slack and each
  electrical margin (capacitance, slew and fanout).
  [PR #297](https://github.com/2AMLogic/chronos/pull/297) and
  [multi-corner guidance](README.md#guidance-over-several-corners).
  For a single corner the engine also computes slack histograms and
  per-stage breakdowns of the worst paths. Their JSON type,
  `DiagnosticsReport`, lives in the harness and is available through its
  Rust API. Whether to expose it through the CLI remains open.
  [Issue #250](https://github.com/2AMLogic/chronos/issues/250),
  [harness JSON definition](chronos-harness/src/diagnostics.rs) and
  [timing diagnostics](docs/timing-diagnostics.md).
- **Open-PDK regression coverage.** The tree includes a one-cell IHP sg13g2
  Liberty excerpt. The [SKY130 timing probes](#now) run outside CI. The
  pre-layout probe fetches the full library by pinned revision and checks
  its SHA-256 (#216). The characterization probe (#252) compares an
  inverter, NAND2 and flip-flop with the same published library. Adding an
  open-PDK design to the regular fixture corpus is an open direction question.
  [SKY130 characterization probe](chronos-char/probes/sky130/README.md).

## Blocked and waiting

- No direction item is blocked on a recorded issue or decision.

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

1. The cell characterizer has started in parallel with steps 4 and 5. Is there an agreed interface to capsaicin for batched SPICE runs that this repository should link to?
2. In-process multi-corner STA is available in the engine and CLI. Where should it sit in the plan, and what should its acceptance test be?
3. The engine crate ships the CLI and the report and guidance JSON types. The harness defines the histogram and worst-path breakdown JSON. Which formats and commands should the engine own long term?
4. Should CI install OpenSTA so the live-oracle comparison runs on every pull request, and should the fixture corpus grow to a design built on an open-PDK library, and if so which PDK?
