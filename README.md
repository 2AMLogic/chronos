# chronos

A from-scratch, MIT-licensed Rust static timing analysis (STA) engine and
Liberty (`.lib`) cell timing and power characterizer, built for fast
multi-corner digital sign-off and agent-first JSON diagnostics.

**Status.** The differential timing harness and gate-level fixtures are
available, along with the Liberty front end — a lossless group parser and a
typed library model with normalized units — and NLDM table interpolation.
The structural Verilog reader links netlists, flat or hierarchical, against the Liberty model, and
the timing graph supports topological levelization and combinational loop
detection. STA propagates arrivals, slews and slack under constraints read
from SDC or built in Rust, with register-to-register setup and hold checks
on ideal or propagated clocks, with the recovery and removal checks of
asynchronous resets and with propagation through their `clear` and `preset`
arcs, and matches the five fixtures without parasitics
(`inv_chain`, `comb_mux_adder`, `reg_to_reg`, `async_reset`,
`false_reconverge`). A `set_false_path` removes a check, `set_multicycle_path`
moves its capture edge, and `set_max_delay` and `set_min_delay` replace the
clock requirement with a delay bound. The harness compares all four against
OpenSTA on [43 constraint cases](fixtures/README.md#timing-exceptions), and
`set_timing_derate` scales the cell and wire delays of the launch and the
capture side of a check as its factors state, compared on
[19 derate cases](fixtures/README.md#timing-derates), with factors on the
library checks and on named instances, Liberty cells and nets.
A `set_disable_timing` leaves arcs out of the timing graph, which also cuts a
combinational loop. A `set_case_analysis` holds pins and ports constant and
prunes the paths that can no longer switch.
The SDC reader models clocks, clock groups, uncertainty between two clocks,
I/O delays and timing exceptions, and `set_driving_cell`: a Liberty cell
drives an input port, which takes the load-dependent delay and the transition
of the cell's arc at the load of its net, as OpenSTA 3.1.0 reads it, on
[six cases](chronos-harness/tests/data/opensta/driving_cell/README.md)
compared with the oracle, with the ideal-clock case compared by slack.
It reads the forms `write_sdc` writes for these commands, checked on
[seven captured files](fixtures/write_sdc/README.md). Input and output delays can select the data transition
with `-rise` or `-fall`, the bound with `-min` or `-max`, and the falling
reference clock edge with `-clock_fall`. Each command keeps only its chosen
clock and reference edge unless it uses `-add_delay`. Timing checks every
applicable launch and capture before reporting the least slack.
[OpenSTA command matrix and timing comparisons](chronos-harness/tests/data/opensta/io_delays/README.md).
The SPEF reader computes Elmore delays and estimates delay and slew from
two moments. STA uses the extracted net load and, by default, the
Elmore wire delay, and reproduces the hand derivation of a sixth fixture
(`rc_pipeline`). By default a slew passes through a wire unchanged; a second
wire model propagates the two-moment delay and degrades the slew along a wire,
between the thresholds of the library and those of the wire; a third meets the
two moments with the ramp of the driver.
The analysis returns the delay of every cell arc and wire and the value of
every check that an arrival reaches, and `chronos::sdf` writes them as an
SDF 3.0 file for back-annotation. `chronos::sta::analyze_corners` times one
netlist at several corners, each with a library and a SPEF file of its own,
over one timing graph built once: each corner's analysis is a standalone
one, and a merged view gives the least slack and the winning corner at every
endpoint for each kind of check, setup, hold, recovery and removal apart. The
six fixtures run at three corners, two derived by scaling the shared library
([`fixtures/README.md` §Corners](fixtures/README.md#corners)), and the
merged view of `async_reset` agrees with OpenSTA on all three.
The Liberty model reads the slew thresholds and the slew derate of a library,
and its leakage and internal power data.

[`chronos-char`](chronos-char/README.md) characterizes scalar combinational
cells, flip-flops and latches. Its command reads a JSON request and writes a
library per named corner and a summary of cell refusals and simulator runs.
Given a Liberty skeleton and SPICE subcircuits, it discovers sensitizing input
states, runs transient simulations in external ngspice and writes a Liberty
library with input capacitances and NLDM delay and slew tables, and, for a
combinational cell, the leakage of every input state and the internal energy
of every arc. For a cell with an `ff` group it also measures clock-to-output
delay and finds setup and hold times by bisection, each capture judged by the
captured level and a stated rise of the clock-to-output delay, and, for a
flip-flop with an asynchronous clear or preset pin, recovery and removal
times, judged by the captured level, and the leakage of every resting
state, the energy of the clock edges of a flip-flop, that of the output edges
its clear or preset assertion causes, and that of the data,
clear and preset edges that move no output, in power groups conditional on
the stored bit. For a cell with a `latch` group it
measures data-to-output and enable-to-output delay against hand-written decks
and finds setup and hold times against the closing edge of the enable, judged
by the captured level alone, and writes the leakage of every resting state,
the energy of both enable edges conditional on the stored bit, and the
energy of the data through the open latch. Both latches and flip-flops
also have clock or enable energy tables during reset and output energy
tables for isolated clear and preset edges at either clock or enable
level. A release can let the other asserted pin or an open latch's data
drive the output. The switching outputs share the event's internal energy.
Simultaneous input transitions remain outside the power model. The example
includes an inverter, a NAND2, four D flip-flops, two D latches and a
comparison of STA with a whole-chain simulation. The tests check power
tables against ideal-switch fixtures and hand-written ngspice decks and
read the libraries back with OpenSTA.

The `chronos macro-model` command writes a black-box Liberty timing model of a
block from its linked netlist, SDC constraints and SPEF, with a JSON summary of
the checks the model hides. See
[`fixtures/README.md`](fixtures/README.md#black-box-models) for its bounds.

## Time a design

The `chronos` command times your own Liberty library,
gate-level Verilog, SDC and, optionally, SPEF. From the repository root:

```sh
cargo run -p chronos --bin chronos -- report \
  --liberty fixtures/chronos_test_stdcells.lib \
  --verilog fixtures/rc_pipeline/rc_pipeline.v \
  --sdc fixtures/rc_pipeline/rc_pipeline.sdc \
  --spef fixtures/rc_pipeline/rc_pipeline.spef \
  --top rc_pipeline \
  --out report.json
```

The report identifies clock gate checks with `"check": "gating_setup"` or
`"check": "gating_hold"`. When a path delay bound replaces an inferred gate
check, the path has no capture clock or `check` field. The merged report
still includes its slack under the check it replaced.
`unchecked_clock_gates` lists gates with a clocking output whose active
level could not be determined. Use `set_clock_gating_check` to set margins
and specify the active level. The [clock gating examples](chronos-harness/tests/data/opensta/clock_gating/README.md)
show how hold checks cover the full active level.

`report` writes the JSON timing report, `guidance` the JSON timing guidance for
place and route, and `sdf` an SDF 3.0 file. All three take the options above.
`--spef` is optional, and without `--top` the first module of the Verilog file
is timed. `report` and `guidance` also take `--no-clock-reconvergence` and
`--wire-model` with `elmore` (the default), `two-moment`, `two-moment-ramp`,
`effective-capacitance`, `effective-capacitance-ramp` or
`effective-capacitance-ramp-wire`.

The document goes to stdout; with `--out <file>` the same document goes to that
file and stdout stays empty. The exit status is 0 when the analysis completed
and the document is written, **even if slack is negative**, so read the slack
from the document. A bad input, an invalid option or a failed write exits 1,
with the reason on stderr.

### Several corners

`report` times one netlist and one SDC file at several corners in one run.
Name each corner with its Liberty file in place of `--liberty`, and give it a
SPEF file with `--corner-spef` in place of `--spef`:

```sh
cargo run -p chronos --bin chronos -- report \
  --corner typical=fixtures/chronos_test_stdcells.lib \
  --corner slow=fixtures/corners/chronos_test_stdcells.slow.lib \
  --corner fast=fixtures/corners/chronos_test_stdcells.fast.lib \
  --corner-spef typical=fixtures/rc_pipeline/rc_pipeline.spef \
  --corner-spef slow=fixtures/corners/rc_pipeline.slow.spef \
  --corner-spef fast=fixtures/corners/rc_pipeline.fast.spef \
  --verilog fixtures/rc_pipeline/rc_pipeline.v \
  --sdc fixtures/rc_pipeline/rc_pipeline.sdc \
  --threads 3
```

The document holds the merged view: one row per endpoint, check and analysis
with the least slack over the corners and the corner that gives it (the first
by name where two tie exactly). `--corner-reports` adds each corner's full
report, the one a run at that corner alone writes. `--threads <n>` (default 1)
reads and analyzes up to `n` corners at the same time; each thread holds its
own timing graph, so memory grows with it.

Each library must elaborate the same Verilog hierarchy and resolve the SDC
constraints identically. The first corner by name supplies the reference
graph for pin and arc comparisons. The output and the choice of error are
independent of argument order and thread count. A bad corner file exits 1
and names the corner. A corner name cannot contain `=`.

The merged report's rows keep finite values too large to scale during
four-decimal rounding, such as the slack under a max output delay of `1e305` ps. The reports
of `--corner-reports` are rounded as a single-corner run rounds them, and the
command exits 1, naming the corner and the field, rather than write a number
JSON cannot hold. The single-corner form is unchanged.

### Guidance over several corners

`guidance` takes the same `--corner`, `--corner-spef`, `--corner-reports`,
`--threads`, `--wire-model` and `--no-clock-reconvergence` options as
`report`, with the same input requirements:

```sh
cargo run -p chronos --bin chronos -- guidance \
  --corner typical=fixtures/chronos_test_stdcells.lib \
  --corner slow=fixtures/corners/chronos_test_stdcells.slow.lib \
  --corner-spef typical=fixtures/rc_pipeline/rc_pipeline.spef \
  --corner-spef slow=fixtures/corners/rc_pipeline.slow.spef \
  --verilog fixtures/rc_pipeline/rc_pipeline.v \
  --sdc fixtures/rc_pipeline/rc_pipeline.sdc
```

The document has its own shape, merged by these rules:

- Values are compared before rounding. Of equal values, the corner whose name
  comes first wins.
- Each net states the least `worst_setup_slack_ps`, `worst_hold_slack_ps`,
  `cap_slack_ff`, `slew_slack_ps` and `fanout_slack` over the corners, each
  chosen on its own and beside its corner (`setup_corner`, `hold_corner`,
  `cap_corner`, `slew_corner`, `fanout_corner`). A net is therefore **not one
  operating point**. A value no corner states is `null`, and so is its corner.
- The load, slew, limit and limit source beside a headroom are those of its
  corner (`total_load_ff`, `max_cap_limit_ff` and `cap_limit_source` belong to
  `cap_corner`, and likewise for slew and fanout). They are `null` when the
  headroom is.
- `criticality` applies the single-corner formula and reference to the merged
  setup slack.
- `summary` states the worst endpoint slack of each analysis and its corner.
  Total negative slack takes each endpoint's least slack over the corners
  once, then sums the negative ones. It is zero when timed endpoints have none,
  and `null` when no endpoint is timed.
- `violations` lists every violation of every corner with its `corner`, by
  pin, limit and corner. `electrical_violation_count` counts these rows, so a
  pin that fails at two corners counts twice.
- `--corner-reports` adds `reports`: per corner, the document a single-corner
  run with the same options writes.

A value that is not finite makes the command exit 1. Cell groups and net
truncation are not part of either command-line form.

## Why build this

Digital and mixed-signal flows need two tightly coupled timing capabilities:
characterizing transistor-level standard cells and macros into `.lib` timing,
slew, capacitance, and power tables across PVT corners, and propagating arrival,
required, and slack distributions across gate-level netlists with extracted RC
parasitics. Building both in one clean-room Rust workspace gives us:

1. **In-process multi-corner STA.** Evaluate all PVT/RC corners over one
   compiled timing graph without reparsing netlists or spawning per-corner
   processes.
2. **Direct `.lib` characterization over SPICE.** Drive batched
   [capsaicin](https://github.com/2AMLogic/capsaicin) (and ngspice oracle)
   characterization sweeps for combinational and sequential cells (pin
   capacitance, NLDM delay/slew tables, setup/hold/recovery/removal arcs,
   internal energy, leakage).
3. **Structured JSON timing paths.** Emit machine-readable slack histograms,
   critical-path breakdowns, and pin-load/slew diagnostics directly to agents
   and [klayout-tools](https://github.com/2AMLogic/klayout-tools). The
   histograms and breakdowns are in
   [`docs/timing-diagnostics.md`](docs/timing-diagnostics.md).

## The plan

1. **Differential harness and fixtures.** Small gate-level Verilog + `.lib` +
   SDC + SPEF corpus and automated result comparator against OpenSTA run as an
   external black-box oracle.
2. **Liberty (`.lib`) and gate-level netlist front end.** Lossless parser, unit
   normalization, NLDM 1D/2D table lookup and interpolation, and structural
   Verilog netlist reader.
3. **Timing graph and static propagation.** Graph construction, topological
   levelization, combinational loop detection, clock definitions, arrival/
   required/slack propagation, and setup/hold checks.
4. **SDC exception and constraint evaluation.** `create_clock`,
   `create_generated_clock`, `set_input_delay`, `set_output_delay`,
   `set_false_path`, `set_multicycle_path`, `set_max_delay`, `set_min_delay`,
   `set_timing_derate`, `set_disable_timing`, and `set_case_analysis`.
5. **SPEF parasitic delay calculation.** IEEE 1481 SPEF ingestion (pairing with
   [pex](https://github.com/2AMLogic/pex)), Elmore and reduced-order RC tree
   delay/slew propagation, and SDF emission for
   [iapyx](https://github.com/2AMLogic/iapyx).
6. **Batched `.lib` cell characterizer.** Stimulus arc discovery, adaptive
   bisection for setup/hold thresholds, and batched SPICE evaluation.

## Correctness

OpenSTA and ngspice are the external black-box differential oracles. Every
feature lands with unit tests and differential comparisons against the
references; disagreements are investigated against the published format
specifications and recorded.

## Licence

MIT. See [`LICENSE`](LICENSE) and [`CONTRIBUTING.md`](CONTRIBUTING.md).
