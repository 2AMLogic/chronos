# async_reset

```
clk --> ckbuf  --> clk1 --> ff1/CK
clk --> ckbuf2 --> clk2 --> ff2/CK
rn  --> rnbuf  --> rn1  --> ff1/RN        din --> ff1/D
                                         ff1/Q --> dq --> ff2/D
                                         ff2/Q --> dout
```

A D flip-flop with an asynchronous reset, its output feeding a second
flip-flop. `ff1` captures `din`; its reset pin `RN` is driven from the port
`rn` through a buffer of its own, and its output reaches the data pin of
`ff2` across `dq`. `ff2` captures what `ff1` launches and drives `dout`.
Each flip-flop has a clock buffer of its own, so the two see the same clock
edge, and every check is made against the clock edge as it reaches its flop.
Cells are from [`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib):
`DFFRN`, the `DFF` with a reset pin, and `DFF`.

The reset is released late and asserted early, on purpose: the recovery check
fails on the late release and the removal check on the early assertion. The
assertion also clears `Q` of `ff1` through the `clear` arc of the cell, and
what it launches is both the latest and the earliest arrival at the data pin
of `ff2`: the setup check there fails on it.

## Constraints ([async_reset.sdc](async_reset.sdc))

| Constraint | Value |
|---|---|
| Clock | `clk` on port `clk`, period 100 ps, waveform 0 / 50 ps, propagated |
| `clk`, `rn`, `din` | transition 20 ps |
| `din` | input delay 50 ps |
| `rn` | input delay 90 ps (max), 5 ps (min) |
| `clk1`, `clk2` | wire load 3 fF |
| `rn1`, `dq` | wire load 2 fF |
| `dout` | pin load 10 fF, wire load 2 fF |
| `dout` | output delay 10 ps (max), 20 ps (min) |

## Derivation

### Clock tree

The `clk` port arrives at 0 ps with a 20 ps transition and drives the two
clock buffers, each behind a net of its own.

| Net | Load (fF) | Delay (ps) | Transition (ps) | Arrival (ps) |
|---|---|---|---|---|
| `clk1` | 1.5 + 3.0 = 4.5 | 14 + 0.30 * 20 + 0.6 * 4.5 = 22.7 | 10 + 0.20 * 20 + 0.5 * 4.5 = 16.25 | 22.7 |
| `clk2` | 1.5 + 3.0 = 4.5 | 22.7 | 16.25 | 22.7 |

The clock edge reaches `ff1/CK` and `ff2/CK` at 22.7 ps, with a 16.25 ps
transition.

### Reset path from `rn`

The `rn` port arrives at 90 ps at the latest and at 5 ps at the earliest,
with a 20 ps transition on either edge.

| Net | Load (fF) | Delay (ps) | Transition (ps) |
|---|---|---|---|
| `rn1` | 2.0 + 2.0 = 4.0 | 14 + 0.30 * 20 + 0.6 * 4.0 = 22.4 | 10 + 0.20 * 20 + 0.5 * 4.0 = 16.0 |

So `ff1/RN` is reached at 90 + 22.4 = 112.4 ps at the latest and at
5 + 22.4 = 27.4 ps at the earliest, with a 16 ps transition.

### Data and output paths

`din` reaches `ff1/D` at 50 ps, with its 20 ps transition. `dq` loads `ff1/Q`
with the 2.0 fF of `ff2/D` and 2.0 fF of wire, and the output of `ff1` has two
arcs: the clock-to-output arc, launched by the 16.25 ps transition at `CK`, and
the `clear` arc, launched by the 16 ps transition at `RN` and driving the
falling edge alone.

| Arc of `ff1` into `dq` | Delay (ps) | Transition (ps) |
|---|---|---|
| `CK` → `Q` | rise 25 + 0.30 * 16.25 + 0.6 * 4.0 = 32.275, fall 22 + 0.30 * 16.25 + 0.6 * 4.0 = 29.275 | 10 + 0.20 * 16.25 + 0.5 * 4.0 = 15.25 |
| `RN` → `Q` (clear) | fall 16 + 0.30 * 16 + 0.6 * 4.0 = 23.2 | 10 + 0.20 * 16 + 0.5 * 4.0 = 15.2 |

So `ff2/D` is reached from the clock at 22.7 + 32.275 = 54.975 ps (rise) and
22.7 + 29.275 = 51.975 ps (fall), and through the clear arc at 112.4 + 23.2 =
**135.6** ps at the latest and 27.4 + 23.2 = **50.6** ps at the earliest: the
clear arc is the quickest way through the flop, so the reset path is both the
latest and the earliest arrival at `ff2/D`, on its falling edge. The
transition at `ff2/D` is the worse of the two arcs' under each analysis:
15.25 ps under max and 15.2 ps under min.

`dout` loads `ff2/Q` with 12.0 fF and its clock transition is 16.25 ps:
`cell_rise = 25 + 0.30 * 16.25 + 0.6 * 12 = 37.075` ps and
`cell_fall = 22 + 0.30 * 16.25 + 0.6 * 12 = 34.075` ps. So `dout` rises at
22.7 + 37.075 = 59.775 ps and falls at 22.7 + 34.075 = 56.775 ps.

### Checks

A recovery check is timed like a setup check: the latest arrival of the edge
that ends the reset against the next clock edge less the recovery time. A
removal check is timed like a hold check: the earliest arrival of the edge
that begins the reset against the same clock edge plus the removal time. A
path through the clear arc is timed like any data path: the falling edge at
`ff2/D` against the next clock edge, less the falling setup time, and against
the clock edge itself, plus the falling hold time.

With `rn` the transition at `RN` (16 ps) and `ck` the transition at `CK`
(16.25 ps), the cell gives `recovery rise = 9 + 0.20 rn + 0.05 ck` and
`removal fall = 4 + 0.10 rn + 0.05 ck`. With `d` the transition at `ff2/D`,
the setup time of a falling edge is `6 + 0.20 d` and its hold time
`2 + 0.10 d`.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 50.0 (from `din`, rise) | setup rise 8 + 0.25 * 20 = 13.0 | 100 + 22.7 - 13.0 = 109.7 | **59.7** (MET) |
| `ff1/D` | min | 50.0 | hold rise 3 + 0.10 * 20 = 5.0 | 22.7 + 5.0 = 27.7 | **22.3** (MET) |
| `ff1/RN` | max, recovery | 112.4 (rise) | 9 + 0.20 * 16 + 0.05 * 16.25 = 13.0125 | 100 + 22.7 - 13.0125 = 109.6875 | **-2.7125** (VIOLATED) |
| `ff1/RN` | min, removal | 27.4 (fall) | 4 + 0.10 * 16 + 0.05 * 16.25 = 6.4125 | 22.7 + 6.4125 = 29.1125 | **-1.7125** (VIOLATED) |
| `ff2/D` | max | 135.6 (from `rn` through the clear arc, fall) | setup fall 6 + 0.20 * 15.25 = 9.05 | 100 + 22.7 - 9.05 = 113.65 | **-21.95** (VIOLATED) |
| `ff2/D` | min | 50.6 (from `rn` through the clear arc, fall) | hold fall 2 + 0.10 * 15.2 = 3.52 | 22.7 + 3.52 = 26.22 | **24.38** (MET) |
| `dout` | max | 59.775 (rise) | output delay 10 | 100 - 10 = 90.0 | **30.225** (MET) |
| `dout` | min | 56.775 (fall) | output delay 20 | 0 - 20 = -20.0 | **76.775** (MET) |

The recovery check reads the rising edge of `RN` and the removal check its
falling edge, the only edges whose tables the cell states. The path through
the clear arc starts at `rn`, an input port, and lists the reset pin it passes
through: `rn`, `rnbuf/A`, `rnbuf/Z`, `ff1/RN`, `ff1/Q`, `ff2/D`, with the
clock network of `ff2` as its capture path. The worst negative slack is
-21.95 ps and the total negative slack -21.95 + -2.7125 + -1.7125 =
**-26.375** ps.

## Recovery and removal in the library

`RN` is an active-low reset: its rising edge ends the reset and its falling
edge begins it. The cell states `recovery_rising` with a `rise_constraint`
alone and `removal_rising` with a `fall_constraint` alone. Both are checks
against the rising edge of `CK`, which the `timing_type` names, as the setup
and hold checks of `D` are. An edge of `RN` whose check states no table has no
check.

## The clear arc in the library

The `ff` group states that `RN` clears the flop (`clear : "RN'"`), and a
`timing` group of `timing_type : clear` on `Q` carries it: from `RN` to `Q`,
`positive_unate`, with `cell_fall = 16 + 0.30 rn + 0.6 c` and
`fall_transition = 10 + 0.20 rn + 0.5 c` alone. A clear arc drives its output
low, so it gives a falling edge alone whichever tables it states, and the
sense says which edge of `RN` launches it: the falling one, which begins the
reset. The rising edge of `rn` reaches `ff1/RN` for its recovery check and
goes no further.

`chronos::sta` reads the arc unless `AnalysisOptions::clear_preset_arcs` is
off; OpenSTA searches it only with `set sta_preset_clear_arcs_enabled 1`, and
its captured report below was taken with that set. With the arcs left out on
either side, the latest arrival at `ff2/D` is the one `ff1` launches from its
clock, 54.975 ps, and the earliest 51.975 ps.

## Corners

Timed at the three corners of [`../README.md`](../README.md#corners) over one
timing graph: `typical`, this library; and `slow` and `fast`,
`../corners/chronos_test_stdcells.slow.lib` and `.fast.lib`, the delay and
transition tables of this library at 125 % and 80 %, its constraint tables
at 120 % and 80 % and its pin capacitances at 110 % and 90 %. The cells, pins
and arcs are the same, the `clear` arc and the recovery and removal checks
included, so `chronos::sta::analyze_corners` builds the graph once and
analyzes each corner with its own tables. The three captures of the oracle
below, one per corner library, agree with the merged view within 0.0001 ps.

The merged view keeps the four checks apart that the oracle reports in two
path groups: at `ff1/D` the `fast` corner has the least setup slack, 57.688
ps against 59.7 ps at `typical`, and `slow` the least hold slack, 15.5125 ps
against 22.3 ps; at `ff1/RN` `slow` has the least recovery slack, -6.5169 ps
against -2.7125 ps, and the least removal slack, -3.7769 ps against -1.7125
ps, where the `fast` corner meets both, 0.5112 ps and 0.0008 ps. `ff2/D` and
`dout` fail latest at `slow` and earliest at `fast`. The worst negative slack
is -21.95 ps at `typical`, -32.4137 ps at `slow` and -14.0673 ps at `fast`.

## Comparison with OpenSTA

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- async_reset --raw
```

The oracle, OpenSTA 3.1.0, reports the two checks of `RN` in a path group of
their own, `asynchronous`, as `library recovery time` and `library removal
time`, and the path through the clear arc in the `clk` group like any data
path. At the library's one operating condition `chronos::sta` agrees with
it on every path of the fixture, within 0.0001 ps and 0.0001 fF:
`../chronos-harness/tests/combinational_sta.rs` compares the two reports,
with the oracle run live and with its captured text
([`golden.json`](golden.json) is that report,
`../chronos-harness/tests/data/opensta/async_reset.txt` its text).

The SDF file of the analysis ([`golden.sdf`](golden.sdf)) states the clear
arc as `IOPATH RN Q () (23.2::23.2)`, an empty triple for the rising edge it
does not drive, beside the two checks as `RECOVERY (posedge RN) (posedge CK)`
and `REMOVAL (negedge RN) (posedge CK)` entries, one per edge whose table the
cell states. The oracle's `write_sdf` states the same entries with the same
values, and reads the file back and reports the slacks above
(`../chronos-harness/tests/sdf.rs`). The falling hold check at `ff2/D` states
two ends, 3.52 ps under `Min` at the clear arc's transition and 3.525 ps under
`Max` at the clock-to-output arc's; the oracle takes the max end of a hold
check when it reads an SDF file, so the round trip is compared with what it
reports from its own file, as for `false_reconverge`.
