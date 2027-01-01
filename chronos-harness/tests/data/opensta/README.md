# Captured oracle reports

Text that OpenSTA 3.1.0 printed for the fixtures of `../../../fixtures/`,
captured from a real run of the external program on those MIT-licensed
inputs:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- <fixture> --raw
```

`<fixture>.txt` is that run for each of the four fixtures without
parasitics, with the delay calculator left at the program's default.

`inv_chain.txt`, `comb_mux_adder.txt` and `reg_to_reg.txt` were produced with OpenSTA 3.1.0 when their fixtures landed.
`async_reset.txt` was captured for the recovery and removal checks of
`async_reset` with the `sta` executable of OpenSTA 3.1.0 as the OpenROAD
build ships it: `bin/sta` beside `bin/openroad` in the public
`openroad/orfs` image
`sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`
(OpenROAD 26Q3-1510-g6cb3f2b704; `sta -version` prints `3.1.0`). That
executable prints `inv_chain.txt`, `comb_mux_adder.txt` and `reg_to_reg.txt`
again, byte for byte, so its report of `async_reset` comes from the same
program that produced them. It runs as an external program in a container;
nothing of it is linked, embedded or vendored here.

The reports of `async_reset`, its four exception cases among them, were taken
again when its cell got a `clear` arc and the fixture a second register, with
the program told to search the arc: the run of a fixture whose library states
a `clear` or `preset` arc sets `sta_preset_clear_arcs_enabled 1`, which the
program leaves at 0 by default, and says so on a `CHRONOS_PRESET_CLEAR_ARCS`
line, as it names a delay calculator on a `CHRONOS_DELAY_CALCULATOR` one.
`chronos::sta` times those arcs by default, so its report is the one the
program prints with them searched.

`<fixture>.<case>.txt` is the same run for each constraint case under
`fixtures/<fixture>/exceptions/`. The [delay cases](../../../../fixtures/README.md#delay-bounds)
omit only the trailing blank lines from the raw output. Two cases have
no clocks. The oracle reports those paths in the
`path delay` group and names the bound with a `max_delay` or `min_delay` row.

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/exceptions/multicycle_setup_2.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/exceptions/delay_register.sdc --raw
```

`tests/exceptions_sta.rs` compares the analysis of each case with its file.
The three `*_list` cases, whose selectors are a `[list ...]` of queries, were
captured with the OpenSTA 3.1.0 embedded in the `openroad` of the image named
above, after a `read_lef` of the abstract cells that
`scripts/write-sdc-capture.sh` generates, which that executable needs to link a
design. The `read_lef` log line is not part of the captured reports; the same
run printed `reg_to_reg.false_from_cell.txt` again byte for byte.
`reg_to_reg.false_from_clock.txt` holds no path: the exception takes them
all.

## Clock latency and uncertainty

`<fixture>.<case>.txt` under this heading is the run of a constraint case
under `fixtures/<fixture>/clocks/`, which states the latency and the
uncertainty of the fixture's clock on top of its own constraints, captured
with the `sta` executable of OpenSTA 3.1.0 as the OpenROAD build ships it
(the executable the `async_reset` reports above name):

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/clocks/latency_uncertainty.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/inv_chain/clocks/latency_uncertainty.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/async_reset/clocks/uncertainty.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/async_reset/clocks/port_uncertainty.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/clocks/source_latency_early_late.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/async_reset/clocks/source_latency_early_late.sdc --raw
```

| File | Case |
|---|---|
| `reg_to_reg.latency_uncertainty.txt` | a propagated clock with a source latency, a network latency it supersedes, and both uncertainties |
| `inv_chain.latency_uncertainty.txt` | a virtual clock whose source and network latency and uncertainties its input and output delays pay |
| `async_reset.uncertainty.txt` | the recovery and removal checks pay the setup and the hold uncertainty |
| `async_reset.port_uncertainty.txt` | the uncertainties stated on the clock's port reach its checks and not its output delay |
| `reg_to_reg.source_latency_early_late.txt` | a propagated clock whose source latency is 8 ps early and 12 ps late: the check between the two registers is given the 4 ps back, the input and the output path are not |
| `async_reset.source_latency_early_late.txt` | the same with 4 ps early and 7 ps late, where no reported path has a clock network on both sides: nothing is given back |

The reports state the latency in `clock source latency` and `clock network
delay` rows, the uncertainty in a `clock uncertainty` row and the credit
in a `clock reconvergence pessimism` row, each with the sign of its
analysis, which the adapter reads as an adjustment. `tests/clocks_sta.rs`
compares the analysis of each case with its file within 0.0001 ps, and
checks the rows and the terms of the path by hand. The source latency of
the `reg_to_reg.latency_uncertainty` case is the same early and late; the
`source_latency_early_late` cases state one that differs, which OpenSTA
3.1.0 gives back at a check between two registers as clock reconvergence
pessimism, as `chronos::sta` does
([Clock reconvergence pessimism](#clock-reconvergence-pessimism)). The
program prints the row on every check, zero where it gives nothing back;
the adapter keeps a zero row as no term, since a chronos report states
none for a zero credit. Like the other captures, these files hold only
`CHRONOS_*` lines and data the program derived from the inputs.

**Mixed clock and port margins.** Chronos resolves setup and hold independently.
OpenSTA 3.1.0 clears the omitted margin at register checks when the port
specifies only one. Reproduce from the repository root with the same binary:

```sh
mkdir -p target
sed '/^set_clock_uncertainty/d' \
  fixtures/async_reset/clocks/port_uncertainty.sdc > target/mixed.sdc
cat >> target/mixed.sdc <<'SDC'
set_clock_uncertainty 5 [get_clocks clk]
set_clock_uncertainty -setup 9 [get_ports clk]
SDC
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --lib fixtures/chronos_test_stdcells.lib --verilog fixtures/async_reset/async_reset.v \
  --sdc target/mixed.sdc --top async_reset --raw
```

With 5 ps on the clock and a 9 ps setup override on the port, the OpenSTA
removal path at `ff1/RN` goes directly from `clock reconvergence pessimism`
to `library removal time` and reports `-1.7125   slack (VIOLATED)`. The
early output path at `dout` still shows `5.0000    9.0000   clock uncertainty`.
Chronos keeps the 5 ps hold margin on both paths, giving removal slack of
−6.7125 ps. The mixed cases in `chronos/tests/sdc_sta.rs` check this
per-margin rule independently of the four matching reports.

`rc_pipeline` has a SPEF file, which the run reads with `read_spef` and no
options. It was captured twice, once per delay calculator set with
`set_delay_calculator`:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- rc_pipeline --delay-calculator lumped_cap --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- rc_pipeline --delay-calculator dmp_ceff_elmore --raw
```

| File | Delay calculator |
|---|---|
| `rc_pipeline.lumped_cap.txt` | `lumped_cap`: the total capacitance of a net loads its driver and a wire has no delay |
| `rc_pipeline.dmp_ceff_elmore.txt` | `dmp_ceff_elmore`, which is also what the program uses when none is set |

Each of the two names its setting on a `CHRONOS_DELAY_CALCULATOR` line.
Neither equals the report of `chronos::sta`: under its default wire model a
wire has an Elmore delay and leaves the slew alone, under its two-moment
wire model a two-moment delay and a slower slew. `tests/spef_sta.rs` holds
the differences of both for every wire model, and the largest difference of
each in arrival, slew and slack at every pin, and
[`fixtures/rc_pipeline/README.md`](../../../../fixtures/rc_pipeline/README.md#comparison-with-opensta)
explains them.

The licence splash is switched off (`-no_splash`), so a file holds only the
`CHRONOS_*` lines the adapter asks for and the timing report itself, which
is data derived from the fixture tables. Nothing here comes from the tool's
source or repository. `tests/opensta.rs` and `tests/spef_sta.rs` parse these
files to check the adapter and the analysis without needing the program
installed.

## Corners

`corners/async_reset.<corner>.txt` is the run of `async_reset` at each of the
three corners of the fixture corpus
([`fixtures/README.md` §Corners](../../../../fixtures/README.md#corners)),
with its matching corner library, the same Verilog and SDC and the clear arc
searched, captured with the `sta` executable of OpenSTA 3.1.0 as the OpenROAD
build ships it (the executable the `async_reset` reports above name):

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top async_reset --lib fixtures/chronos_test_stdcells.lib \
  --verilog fixtures/async_reset/async_reset.v --sdc fixtures/async_reset/async_reset.sdc \
  --preset-clear-arcs --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top async_reset --lib fixtures/corners/chronos_test_stdcells.slow.lib \
  --verilog fixtures/async_reset/async_reset.v --sdc fixtures/async_reset/async_reset.sdc \
  --preset-clear-arcs --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top async_reset --lib fixtures/corners/chronos_test_stdcells.fast.lib \
  --verilog fixtures/async_reset/async_reset.v --sdc fixtures/async_reset/async_reset.sdc \
  --preset-clear-arcs --raw
```

| File | Corner |
|---|---|
| `corners/async_reset.typical.txt` | `typical`: the shared library; byte for byte `../async_reset.txt` |
| `corners/async_reset.slow.txt` | `slow`: delay and transition tables × 1.25, constraint tables × 1.2, pin capacitances × 1.1 |
| `corners/async_reset.fast.txt` | `fast`: tables × 0.8, pin capacitances × 0.9 |

`opensta::parse_checks` reads each capture into its checks. The endpoint of
a check is the full pin or port that the data path ends at, not the instance
the `Endpoint:` line names, so `ff1/D` and `ff1/RN` stay apart. The kind is
that of the path's own term: `library setup time`, `library hold time`,
`library recovery time`, `library removal time` or, for `output`,
`output external delay`. Each capture gives eight checks at four endpoints:
`dout` (output, early and late), `ff1/D` (setup and hold), `ff1/RN`
(recovery and removal) and `ff2/D` (setup and hold).

`tests/corners_sta.rs` compares the three with the merged view of
`chronos::sta::analyze_corners` over the same three libraries within
0.0001 ps, every corner's own check with its capture and the merged slack
with the least of them, and checks the winner wherever the captures tell the
corners apart, as they do for all eight rows. Setup and hold at `ff1/D` have
different winning corners: `fast` has the least setup slack, 57.688 ps, and
`slow` the least hold slack, 15.5125 ps. The test runs from these files and
needs no oracle; like the other captures, they hold only `CHRONOS_*` lines
and data the program derived from the inputs.

## Clock reconvergence pessimism

`clock_tree/` is a design of the harness's own, for
`tests/clock_tree_sta.rs`: registers on the branches of a propagated clock
whose source latency differs early from late, with its netlist, four
constraint files, a `README.md` deriving the numbers and the rule of the
credit, and a capture per file, each compared with `chronos::sta` within
0.0001 ps:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top clock_tree --lib fixtures/chronos_test_stdcells.lib \
  --verilog chronos-harness/tests/data/opensta/clock_tree/clock_tree.v \
  --sdc chronos-harness/tests/data/opensta/clock_tree/clock_tree.sdc --raw
```

| File | Case |
|---|---|
| `clock_tree/clock_tree.txt` | the rising edge of `clk` 8 ps early and 12 ps late, the falling edge 8 ps |
| `clock_tree/clock_tree.both_edges.txt` | either edge 8 ps early and 12 ps late |
| `clock_tree/clock_tree.rise_5_fall_2.txt` | a difference of 5 ps on the rising edge and 2 ps on the falling edge |
| `clock_tree/clock_tree.rise_2_fall_5.txt` | 2 ps on the rising edge and 5 ps on the falling edge |
| `clock_tree/clock_tree.derated.txt` | the latencies of the first under cell derates of 1.2 late and 0.9 early |

The captures state the credit in a `clock reconvergence pessimism` row,
compared term for term. OpenSTA 3.1.0 names the clock behind the inverter
of the clock tree `clk'`, a derived clock of its own, where `chronos::sta`
times that branch on the falling edge of `clk` and names `clk`: the test
reads the captures with `clk'` as `clk`, the difference between the two's
reports of the design, as the `README.md` of the design sets out. The
captures credit the inverted branch against its source. The mux cases in
the same directory compare independent sources that meet on a common net.
The launch and capture waveforms must trace to the same source for credit.
The latch cases compare data-controlled and enable-controlled departures.
The test runs the program again whenever it is installed.

An output delay is given a credit too where its reference is a propagated
generated clock, whose insertion path is a clock path the launch can share:
[`output_reconvergence/`](output_reconvergence/README.md). The outputs of
the `source_latency_early_late` cases above count from a primary clock,
which has no such path, and get nothing back. Neither does an output that
the clock network drives itself.

An input delay is given a credit in the same way, where its reference is a
propagated generated clock and the capture is that clock or one derived
from it: [`input_reconvergence/`](input_reconvergence/README.md). An input
delay that counts from a primary, a virtual or an ideal generated clock
gets nothing back.

## Timing derates

`reg_to_reg.<case>.txt` is the run of a derate case under
`fixtures/reg_to_reg/derates/`, which states `set_timing_derate` on top of
the constraints of `reg_to_reg`, captured with the `sta` executable of
OpenSTA 3.1.0 as the OpenROAD build ships it (the executable the clock and
`async_reset` reports above name), with its delay calculator left at its
default, `dmp_ceff_elmore`:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/derates/late_cell.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/derates/wire_net.sdc --spef fixtures/reg_to_reg/derates/wire.spef --raw
```

| File | Case |
|---|---|
| `reg_to_reg.late_cell.txt` | every cell delay of the late analysis at 1.1 |
| `reg_to_reg.early_cell.txt` | every cell delay of the early analysis at 0.9 |
| `reg_to_reg.clock_cell.txt` | the cell delays of the clock network alone at 1.1, late |
| `reg_to_reg.data_cell.txt` | the cell delays of the data paths alone at 1.1, late |
| `reg_to_reg.repeated.txt` | five commands, each setting what it names and leaving the rest |
| `reg_to_reg.wire.txt` | the parasitics of `n1` read from `wire.spef` with `read_spef`, and no derate |
| `reg_to_reg.wire_net.txt` | the same wire with `-net_delay` 1.2 late and 0.8 early |
| `reg_to_reg.wire_cell.txt` | the same wire under a late `-cell_delay` of 1.1: the wire keeps its nominal delay |

`tests/derates_sta.rs` compares the analysis of each case with its file
within 0.0001 ps, and checks the rows by hand against the baseline of the
fixture. The program takes exactly one of `-early` and `-late` (errors 111
and 110), refuses `-min`, `-max`, `-static`, `-dynamic` and `-constexpr` as
unknown flags (562), and refuses a factor that is not a number (`derate
'abc' is not a float`, 571). It reads a second positional argument as an
object and warns that it is not found, and it takes a zero or a negative
factor without an error; `chronos::sdc` refuses both. A flag stated twice is
an error here and not there.

| File | Case |
|---|---|
| `reg_to_reg.instance_cell.txt` | factors on named cells beside design-wide ones |
| `reg_to_reg.instance_omitted.txt` | commands on named cells without `-cell_delay`, or without `-clock` and `-data` |
| `reg_to_reg.wire_local.txt` | a factor on the net `n1` over a design-wide net factor, with `wire.spef` |
| `reg_to_reg.check_global.txt`, `reg_to_reg.check_instance.txt` | `-cell_check`, design-wide and on `ff2` |
| `reg_to_reg.lib_data.txt`, `reg_to_reg.lib_clock.txt` | library-cell delays on data and propagated clock arcs |
| `reg_to_reg.lib_check.txt` | setup and hold on both DFF instances |
| `reg_to_reg.lib_overlap.txt` | instance, library-cell and design settings on the same path |
| `async_reset.derate_check_global.txt`, `async_reset.derate_check_instance.txt` | the same on recovery and removal checks, from `fixtures/async_reset/derates/` |
| `clock_tree/clock_tree.instance_derated.txt` | factors on the shared buffer `ckroot` and on the checks, with a nonzero credit |
| `latches/latches_setup.txt` | a late check factor on the setup time of a borrow limit |

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/derates/check_instance.sdc --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/reg_to_reg/derates/wire_local.sdc --spef fixtures/reg_to_reg/derates/wire.spef --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- fixtures/async_reset/derates/check_global.sdc --raw
D=chronos-harness/tests/data/opensta/clock_tree
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --top clock_tree --lib fixtures/chronos_test_stdcells.lib --verilog $D/clock_tree.v --sdc $D/clock_tree.instance_derated.sdc --raw
D=chronos-harness/tests/data/opensta/latches
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --top latches --lib $D/latches_setup.lib --verilog $D/latches.v --sdc $D/latches_setup.sdc --raw
```

The four `lib_*` reports use the same OpenSTA 3.1.0 executable and
`sta_report --raw` command, with trailing blank lines omitted. In
`lib_overlap`, the setup path to `ff2/D` has increments of 29.5100 ps at
`ckbuf1/Z` (22.7 × 1.3, instance), 25.8180 ps at `ubuf/Z` (21.515 × 1.2,
library cell) and 32.2300 ps at `u1/ZN` (29.3 × 1.1, design). The hold
path uses 0.7, 0.8 and 0.9 at the same pins with the commands in the reverse
order. For setup checks, `ff1/D` takes its instance factor of 1.6 and
`ff2/D` the DFF factor of 1.5, despite the later design-wide factor of 1.4.

What the program does with selectors, as these runs and probes of the same
executable show: a factor on an object overrides the design-wide one in
either command order; a setup or recovery check takes the late check factor
and a hold or removal check the early one; `-clock` leaves the checks alone;
a command without `-cell_check` does; and the margins of
`set_clock_gating_check` are not scaled. It ignores `-cell_delay` and
`-cell_check` on a net with warning 470, and on a cell it derates the delay
arcs when `-net_delay` is stated alone. `chronos::sdc` refuses all three.

The `reg_to_reg` cases have one clock whose source latency is the same
early and late, and its launch and capture paths share no cell, so every
path of every report states `clock reconvergence pessimism` as 0.0000: the
credit is zero on the compared paths and nothing in the reference is
switched off. The test checks the row on every path. `clock_tree` with a
derate, below, compares a credit that the derate makes nonzero.

`wire.spef` extracts `n1` with a 10 fF wire capacitance at `ubuf/A` behind
0.25 ohm. The program times the wire by its Elmore delay, 0.003 ps, and
loads `u1` with the whole 12.0 fF of the net: under its default calculator
it does so only while the resistance of the wire is a fraction of an ohm
(0.25 ohm here; at 0.5 ohm the early slews of the driver already differ,
at 0.75 ohm its late ones too), and above that loads a driver with an
effective capacitance, which `rc_pipeline` records. The wire stays below,
so the nominal report agrees with the analysis within the tolerance and the
two derated reports show the wire alone scaled. Like the other captures, these files hold only `CHRONOS_*`
lines and data the program derived from the inputs.

## Ideal clock transition and pin capacitance per edge

`ideal_clock.txt`, `ideal_clock.clock_transition.txt` and `edge_load.txt` are
for the hand-written fixtures under `../../../../chronos/tests/fixtures/sta/`,
which `tests/clock_and_load_sta.rs` compares by the slack of every endpoint.
They were written with the `sta` executable of OpenSTA 3.1.0 as the public
`openroad/orfs` image ships it, run as an external program in a container,
from the harness's directory:

```sh
F=../chronos/tests/fixtures/sta
cargo run -p chronos-harness --example sta_report -- --top ideal_clock \
  --lib $F/ideal_clock.lib --verilog $F/ideal_clock.v --sdc $F/ideal_clock.sdc --raw
```

gives `ideal_clock.txt`; `--sdc $F/ideal_clock.transition.sdc` gives
`ideal_clock.clock_transition.txt`, and the three `edge_load` files with
`--top edge_load` give `edge_load.txt`.

## Driving cells

`driving_cell/` is a design of the harness's own, for `tests/driving_cell_sta.rs`:
four inputs, each through one cell to a register, and a clock through a
buffer, with a library whose `NAND2X` has two input pins of different arcs.
Its six constraint files state a driving cell on the inputs in the ways
`set_driving_cell` allows, and each is compared with the report of the `sta`
executable of OpenSTA 3.1.0 within 0.0001 ps, except the ideal-clock case, whose
slacks alone are compared: the two engines list the capture path of an ideal
clock differently, as the cases above record. The
[`README.md`](driving_cell/README.md) of the design derives the numbers at
every port, states what the oracle does with the driving cell's own delay and
which wire model the comparison with a SPEF file used, and gives the commands:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
    --top driving_cell --lib tests/data/opensta/driving_cell/driving_cell.lib \
    --verilog tests/data/opensta/driving_cell/driving_cell.v \
    --sdc tests/data/opensta/driving_cell/<case>.sdc [--spef tests/data/opensta/driving_cell/spef.spef]
```

| File | Case |
|---|---|
| `driving_cell/driving_cell.txt` | a buffer driving one input, the same buffer behind a larger load, an inverter with a nonzero input transition, and a cell of two inputs named without `-from_pin` |
| `driving_cell/from_pin.txt` | the same with `-from_pin B`, the other arc |
| `driving_cell/edges_bounds.txt` | `-rise`, `-fall`, `-min` and `-max` setting edges and analyses apart |
| `driving_cell/clock.txt` | the clock propagated and driven by an inverter |
| `driving_cell/clock_ideal.txt` | the clock ideal and driven by an inverter: no effect |
| `driving_cell/spef.txt` | the net of one input extracted in `spef.spef`, read with `read_spef` |

The test runs the program again on every case whenever it is installed. Like
the other captures, these files hold only `CHRONOS_*` lines and data the
program derived from the inputs.

## The clear and preset arcs

`clear_preset/` is a small design of the harness's own, written like the
fixtures and from the same hand-linear formulas: a flip-flop with a clear
arc whose output feeds a flip-flop with a preset arc, with its library,
netlist, constraints and a `README.md` deriving the numbers. It is not a
fixture: `tests/clear_preset_sta.rs` loads it, analyzes it through
`chronos::sta` and compares the report with the two captures, within
0.0001 ps:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top clear_preset --lib tests/data/opensta/clear_preset/clear_preset.lib \
  --verilog tests/data/opensta/clear_preset/clear_preset.v \
  --sdc tests/data/opensta/clear_preset/clear_preset.sdc --preset-clear-arcs --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top clear_preset --lib tests/data/opensta/clear_preset/clear_preset.lib \
  --verilog tests/data/opensta/clear_preset/clear_preset.v \
  --sdc tests/data/opensta/clear_preset/clear_preset.sdc --raw
```

| File | Setting |
|---|---|
| `clear_preset/clear_preset.txt` | `--preset-clear-arcs`: the program searches the `clear` and `preset` arcs, as `chronos::sta` does by default (`AnalysisOptions::clear_preset_arcs` on) |
| `clear_preset/clear_preset.arcs_off.txt` | the program's default, no such arc searched: what `chronos::sta` reports with the option off, no path through a reset or a set pin |

The test runs the program again under both settings whenever it is installed.
Like the other captures, these files hold only `CHRONOS_*` lines and data the
program derived from the inputs.

## Latches

`latches/` is a design of the harness's own, a two-phase chain of three
transparent latches, with its library, netlist, constraints and a `README.md`
deriving the numbers and the comparison. `tests/latches_sta.rs` loads it,
analyzes it through `chronos::sta` and compares the report with the capture
within 0.0001 ps, with the one stated difference: the oracle's required time
at the data pin of a latch is the opening edge plus the time borrowed, where
`chronos::sta` states the closing edge less the setup time, so the two
slacks there differ by the limit less the borrowed time, which both report
alike. Reproduce the capture with

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top latches --lib tests/data/opensta/latches/latches.lib \
  --verilog tests/data/opensta/latches/latches.v \
  --sdc tests/data/opensta/latches/latches.sdc --raw
```

The test runs the program again whenever it is installed.

## Clocks of two periods

`multi_period/` is a design of the harness's own, registers between clocks
of periods in the ratios 1:2, 2:1 and 2:3, with an input delay and two
output delays against virtual clocks of other periods and two waveforms
that do not start at zero. Its cells are those of
`fixtures/chronos_test_stdcells.lib`; its netlist, constraints and a
`README.md` deriving the numbers sit beside the captures, four of which add
a multicycle path between two of the clocks. `tests/multi_period_sta.rs`
loads it, analyzes it through `chronos::sta` and compares the report with
each capture within 0.0001 ps. Reproduce the capture of the design's own
constraints with

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top multi_period --lib fixtures/chronos_test_stdcells.lib \
  --verilog chronos-harness/tests/data/opensta/multi_period/multi_period.v \
  --sdc chronos-harness/tests/data/opensta/multi_period/multi_period.sdc --raw
```

| File | Case |
|---|---|
| `multi_period/multi_period.txt` | the design's own constraints |
| `multi_period/multi_period.multicycle_setup_2.txt` | `set_multicycle_path -setup 2 -end` on the 1:2 path |
| `multi_period/multi_period.multicycle_setup_2_start.txt` | `-setup 2 -start` |
| `multi_period/multi_period.multicycle_hold_1.txt` | `-hold 1`, naming neither `-start` nor `-end` |
| `multi_period/multi_period.multicycle_setup_2_hold_1.txt` | `-setup 2 -start` and `-hold 1 -end` |

The test runs the program again on every case whenever it is installed.

## Minimum pulse width and minimum period

`clock_limits/` holds designs of the harness's own, their libraries and
constraints, and the violation tables of `report_check_types
-min_pulse_width -min_period`. Its [`README.md`](clock_limits/README.md)
derives the numbers, states where the oracle and `chronos::sta` differ and how
to reproduce the captures.

## Captured guidance reports

`guidance/<fixture>.txt` is what the oracle printed for the guidance queries
of `chronos_harness::opensta` on each fixture, in ps and fF with six
decimals: `report_check_types -max_slew -max_capacitance -max_fanout
-violators`; then for every pin of an instance and every port
`report_checks -through <pin>` under each analysis in the `slack_only`
format, the worst path through the pin per clock group; then `report_net`
for every net, its total capacitance and its number of loads. Each query is
preceded by a `CHRONOS_PIN` or `CHRONOS_NET` line naming its object.

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_guidance -- <fixture> --raw
```

`rc_pipeline.lumped_cap.txt` was captured with `--delay-calculator
lumped_cap`, which names itself on a `CHRONOS_DELAY_CALCULATOR` line:
chronos times its wires by their Elmore delay, the oracle there by none, so
`tests/guidance.rs` compares the slacks within the 11.75 ps the wire delays
move them and the loads within 0.0001 fF.

`guidance/drive_limits.lib`, `.v` and `.sdc` are a small design of the
harness's own, written like the fixtures and with the same hand-linear
tables: drive-strength variants of an inverter, a buffer and a flip-flop for
the cell groups, and a netlist and constraints that break the drive limits.
Only `INV1` states limits on pins (`max_transition` on `A`,
`max_capacitance` and `max_fanout` on `ZN`). The library sets output-pin defaults of 60 ps
and 40 fF.
OpenSTA 3.1.0 reports four violations, including the default transition
limit on `u1/ZN`. Chronos also reports the 50 fF load on `ff1/Q`, which
exceeds the default capacitance limit by 10 fF. The two inputs on net
`n1` have no transition limit. A live test lowers the default transition
limit and compares the output pins that violate it. Reproduce the capture with

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_guidance -- \
  --top drive_limits --lib tests/data/opensta/guidance/drive_limits.lib \
  --verilog tests/data/opensta/guidance/drive_limits.v \
  --sdc tests/data/opensta/guidance/drive_limits.sdc --raw
```

`tests/guidance.rs` compares every net's least setup and hold slack and its
load with these files within 0.0001 ps and 0.0001 fF, on the five fixtures
without parasitics and on `drive_limits`, and runs the queries again
whenever the program is installed. Like the other captures, these files hold
only `CHRONOS_*` lines and data the program derived from the inputs; nothing
in them comes from the tool's source or repository.

### SDC electrical limits

`guidance/limits/` holds four SDC fragments for `drive_limits` and the
electrical check tables captured for each with the OpenSTA 3.1.0 binary
identified above. `tight` and `loose` place all three limits below and
above the Liberty limits, respectively. `ports` checks the input driver's
capacitance, slew and fanout and the output port's slew. `overlap` combines
port and design rules, in both command orders. The load on `in1` is one
pin with the library default of five fanout loads. The two loads on `n1`
each state two loads. OpenSTA prints fanout columns at integer precision
and can leave a violated row's slack blank. The comparison uses integer
fanout cases and subtracts the value from the limit for a blank slack.

Reproduce any table from the repository root with the existing harness:

```sh
d=chronos-harness/tests/data/opensta/guidance
mkdir -p target
cat "$d/drive_limits.sdc" "$d/limits/overlap.sdc" > target/limits.sdc
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_guidance -- \
  --top drive_limits --lib "$d/drive_limits.lib" --verilog "$d/drive_limits.v" \
  --sdc target/limits.sdc --raw | sed -n '/^CHRONOS_CHECK_TYPES$/,/^CHRONOS_PIN/{ /^CHRONOS_PIN/!p; }'
```

The comparisons use a propagated clock. Chronos checks each measured value
against its limit, including small negative slacks and loads on ideal-clock
ports. OpenSTA's violator listing can omit those checks. For example,
`set_max_capacitance 1 [current_design]` on this fixture omits the
1.5 fF load on `clk`. Removing `set_propagated_clock` from the base SDC
also omits that port's slew and capacitance checks under `tight`. Chronos
retains the Liberty default capacitance limit on `ff1/Q` under `loose`
and `ports`, as it does without the SDC limits.

`case.txt` is the table for `case.sdc`, which sets `in1` to a constant.
chronos checks the capacitance and fanout of a driver whatever case
analysis says, as it did for Liberty capacitance limits before; OpenSTA
skips a constant driver. So chronos alone reports both at `in1`, `u1/ZN`
and `u2/ZN`. chronos checks a transition only where it times one, so
OpenSTA alone reports one at the constant `u1/A`.

`inout.txt` is the table for the base SDC with `drive_limits.lib` edited:
`INV1/ZN` is `inout` with no `max_fanout`, and `default_max_fanout` is 1.
chronos applies the default fanout limit to a bidirectional driver. It
applies the default transition limit to outputs alone, so OpenSTA alone
reports the transition of `u1/ZN`.

The `guidance` tests make both edits, and the fractional fanout ones, in
memory, and run the oracle on the edited files whenever it is installed.

## Three-state controls and set/reset checks

`pin_controls/` contains two hand-written designs and seven reports captured
with the OpenSTA 3.1.0 executable identified above. Reproduce a report from
the repository root by choosing a design and one of its cases.

| Design | Cases | What the report measures |
| --- | --- | --- |
| `three_state` | `enable`, `disable` | Rising EN launches both output edges through enable. Falling EN launches both through disable. Distinct cell delays expose the selected arc and output edge in the min and max paths. |
| `three_state` | `driving_cell` | An external TBUF driven on EN supplies both port transitions from its last control group. The input rises in 2 ps and falls in 8 ps. |
| `set_reset` | `ideal`, `propagated` | Both checks time rising SN against rising RN. With 8 ps of ideal capture latency, setup slack is +4 ps and hold slack is −29 ps. With a propagated clock through the buffer data pin, the slacks are −38 ps and +5 ps. |
| `set_reset` | `unclocked`, `clock_control` | The register still launches from CK. RN receives ordinary data in the first case. In the second, a clock on the buffer enable launches a data path to the output. Neither case activates a check on SN. |

```sh
d=chronos-harness/tests/data/opensta/pin_controls
top=set_reset
case_name=propagated
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top "$top" --lib "$d/cells.lib" --verilog "$d/$top.v" --sdc "$d/$case_name.sdc"
```

The captures omit trailing blank lines. `tests/pin_controls_sta.rs` compares
the paths within 0.0001 ps. OpenSTA prints an ideal capture network as one
latency row followed by the reference pin. The comparison sums the delays
of the expanded ideal trace into that row and compares the reference pin
and arrival time. Propagated clock paths are compared pin by pin.

## Captured SDF files

`<fixture>.sdf` is the file OpenSTA 3.1.0 writes with its `write_sdf` for
each of the five fixtures without parasitics, with six decimals:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- <fixture> --write-sdf <fixture>.sdf
```

Only the `DATE` line changes from one run to the next. The files are data
derived from the fixture tables; `tests/sdf.rs` compares them with the files
`chronos::sdf` writes for the same analyses, in two ways.

- **Values.** Every `IOPATH`, `SETUP`, `HOLD`, `RECOVERY` and `REMOVAL`
  value agrees within 0.0001 ps. The oracle computes in single precision and prints the noise
  (`32.274999` for 32.275), so the files are compared as numbers, not as text.
- **Structure.** The differences are these, and the test checks each: the
  oracle states a `DATE`, `VENDOR`, `PROGRAM`, `VERSION`, `VOLTAGE`,
  `PROCESS` and `TEMPERATURE` that the analysis does not compute and that
  would change the bytes from run to run; it writes an `INTERCONNECT` of
  zero for every net although none has parasitics, where `chronos::sdf`
  writes one only for an extracted wire; it writes one value for an arc
  whose rising and falling delays are equal, where `chronos::sdf` always
  writes both; and it sorts its cells and its checks, where `chronos::sdf`
  keeps the order of the netlist and of the cell.

When `OPENSTA_BIN` names the program, the same test writes the files again
and checks that only the date differs, and it has the oracle read the files
`chronos::sdf` writes for the five fixtures with `read_sdf`: the slacks it
then reports equal the golden reports within 0.001 ps, and they move by the
28.485 ps a delay changed by hand adds. `false_reconverge` is the exception:
the hold check on `ff2/D` states two different ends, and reading an SDF file
the oracle takes the max end, from its own file as from ours, so the two
reports it reads them into are compared with each other instead.

`hierarchy.<case>.txt` is the report of a hierarchical design of
`../hierarchy/`, taken with the same executable by the ignored test of
`tests/hierarchy_sta.rs`, whose documentation gives the command.

`generated_clocks/` holds a design of its own, `divider.v`, with its
constraint files and, for each `<case>.sdc`, the report `<case>.txt` of the
`sta` executable of the `openroad/orfs` image named above:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
    --top divider --lib fixtures/chronos_test_stdcells.lib \
    --verilog chronos-harness/tests/data/opensta/generated_clocks/divider.v \
    --sdc chronos-harness/tests/data/opensta/generated_clocks/<case>.sdc
```

The `edges`, `edges_asymmetric`, `edges_shifted` and `duty_cycle` cases
start with a 100 ps master rising at 10 ps and falling at 40 ps. In
`edges_shifted`, the resulting 206 ps clock drives the divider and
references the I/O. Its divided and inverted children exercise timing
between domains with a short common period. Pairing the 100 ps and 206 ps
domains directly places checks several thousand ps from the first rise,
where the oracle's single-precision times can round by more than the
suite's 0.0001 ps tolerance.

The `edges_propagated` report follows a rising-edge divider whose
generated fall selects the master fall. `edges_late` checks absolute times
when the first selected edge starts in the fourth master cycle.
In `edges_late_shifted`, the 215 ps generated rise holds against the
210 ps master rise at `ffm2/D`. The equivalent selection `-edges {1 2 3}
-edge_shift {205 205 205}` produces the same waveform and slack. OpenSTA
3.1.0 prints that hold pair one period earlier for the equivalent input.
Chronos reports the same pair for both spellings.
`edges_next_cycle` checks the hold path from a generated fall at 113 ps
when the selected rise is at 45 ps and the generated period is 100 ps.
`duty_cycle_inverted` checks the inverted waveform and its divided child
when the master rises at 110 ps. These captures omit trailing blank lines.
A separate large-index regression checks the exact 100 ps period and
native path times. At those timestamps the oracle's printed absolute
times exceed the suite's comparison tolerance.
The nested large-index regression checks that a 120 ps child and its
100 ps master time all endpoint pairs. At that offset OpenSTA 3.1.0 uses
80 ps and 20 ps edge separations for setup and hold at `ffg1/D`. Chronos
searches the 600 ps common period and finds 20 ps and 0 ps separations.

`combinational` and `combinational_ideal` use `-combinational` on both
generated clocks of `propagated` and `ideal`. Excluding the divider from
the insertion delay of `div2` changes the propagated hold slack at
`ffg1/D` from −15.418 ps to 53.832 ps. The insertion path of `nclk` is
already combinational and stays the same.

The [clock modes design](clock_modes/README.md) has two clocks on one
input, two generated clocks on one mux output and a divider downstream.
`tests/clock_modes_sta.rs` checks the clocks, exclusive groups, I/O delays
and pulse widths. The design notes give the capture commands and the
8.15 ps of clock reconvergence pessimism given back at its outputs.

[`output_reconvergence/`](output_reconvergence/README.md) holds the cases
of `tests/output_reconvergence_sta.rs`. They cover shared insertion at
outputs driven by registers and latches, a master with two source ports,
competing references and outputs driven directly by the clock network.
The case notes include capture commands with and without credit.

[`input_reconvergence/`](input_reconvergence/README.md) holds the cases of
`tests/input_reconvergence_sta.rs`: an input delay that counts from the
propagated `ga`, a competing virtual reference that wins once `ga` is
credited, a primary, a virtual and an ideal generated reference, a falling
reference, and a capture pin that is the source pin of the generated clock.
The case notes include capture commands with and without credit.
