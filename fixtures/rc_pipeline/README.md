# rc_pipeline

```
clk --> ckbuf --> ck -+-> ff1/CK         din --> ff1/D
                      +-> ff2/CK
ff1/Q --> tap -+-> u1 --> n1 --> ff2/D   ff2/Q --> dout
               +-> tap (output port)
```

A two-flop pipeline whose clock net and data nets carry extracted RC trees.
One `BUF` drives the clock net `ck`, which branches to the two flops over
wires of different resistance, so the flops are clocked 3.5 ps apart by the
wire alone. `ff1/Q` drives the net `tap`, which branches to the inverter `u1`
and to the output port `tap`; `u1` drives `ff2/D` over the net `n1`. Cells are
from [`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib).

## Constraints ([rc_pipeline.sdc](rc_pipeline.sdc))

| Constraint | Value |
|---|---|
| Clock | `clk` on port `clk`, period 80 ps, waveform 0 / 40 ps, propagated |
| `clk`, `din` | transition 20 ps |
| `din` | input delay 40 ps |
| `tap` | pin load 3 fF |
| `dout` | pin load 10 fF, wire load 2 fF |
| `dout`, `tap` | output delay 5 ps (max), 2 ps (min) |

`ck`, `tap` and `n1` have no wire load in the SDC file: their wires are in
the SPEF file. `dout` has no SPEF block and keeps its lumped wire load.

## Parasitics ([rc_pipeline.spef](rc_pipeline.spef))

Resistances are in kΩ and capacitances in fF, so a resistance times a
capacitance is a time in ps. A capacitance in the file is wire capacitance
only. A coupling capacitor counts at its full value on each of its two nets,
as if its far end were grounded.

```
ckbuf/Z --0.5-- ck:1 -+--1.0-- ff1/CK
                      +--2.0-- ff2/CK

ff1/Q --0.5-- tap:1 -+--1.0-- u1/A
                     +--2.0-- tap          tap:1 ==1 fF== n1:1

u1/ZN --1.0-- n1:1 --1.0-- ff2/D
```

| Net | Node | Wire (fF) | Coupling (fF) | Pin (fF) | Total at the node (fF) |
|---|---|---|---|---|---|
| `ck` | `ck:1` | 2.0 | | | 2.0 |
| `ck` | `ff1/CK` | 1.0 | | 1.5 (`DFF/CK`) | 2.5 |
| `ck` | `ff2/CK` | 1.5 | | 1.5 (`DFF/CK`) | 3.0 |
| `tap` | `tap:1` | 2.0 | 1.0 | | 3.0 |
| `tap` | `u1/A` | 1.0 | | 2.0 (`INV/A`) | 3.0 |
| `tap` | `tap` (port) | 0.5 | | 3.0 (pin load) | 3.5 |
| `n1` | `n1:1` | 1.5 | 1.0 | | 2.5 |
| `n1` | `ff2/D` | 0.5 | | 2.0 (`DFF/D`) | 2.5 |

## Derivation

### Loads

A driver is loaded with everything on its net: the extracted capacitance, the
capacitances of the pins it drives, and the pin load of an output port.

| Net | Extracted (fF) | Pins (fF) | Load (fF) |
|---|---|---|---|
| `ck` | 2.0 + 1.0 + 1.5 = 4.5 | 1.5 + 1.5 = 3.0 | 7.5 |
| `tap` | 2.0 + 1.0 + 0.5 + 1.0 = 4.5 | 2.0 + 3.0 = 5.0 | 9.5 |
| `n1` | 1.5 + 0.5 + 1.0 = 3.0 | 2.0 | 5.0 |
| `dout` | 2.0 (wire load, no SPEF block) | 10.0 | 12.0 |

### Wire delays

The Elmore delay from the driver to a node is the sum, over the resistors on
the way, of the resistance times all the capacitance behind it, pin
capacitances included.

| Net | To | Delay (ps) |
|---|---|---|
| `ck` | `ck:1` | 0.5 * 7.5 = 3.75 |
| `ck` | `ff1/CK` | 3.75 + 1.0 * 2.5 = 6.25 |
| `ck` | `ff2/CK` | 3.75 + 2.0 * 3.0 = 9.75 |
| `tap` | `tap:1` | 0.5 * 9.5 = 4.75 |
| `tap` | `u1/A` | 4.75 + 1.0 * 3.0 = 7.75 |
| `tap` | `tap` (port) | 4.75 + 2.0 * 3.5 = 11.75 |
| `n1` | `n1:1` | 1.0 * 5.0 = 5.0 |
| `n1` | `ff2/D` | 5.0 + 1.0 * 2.5 = 7.5 |

The wire of `dout` has no resistance and delays nothing. A transition is the
same at both ends of a wire: the analysis does not degrade slew along it.

### Clock tree

The `clk` port arrives at 0 ps with a 20 ps transition. `ckbuf` drives 7.5 fF:
its delay is 14 + 0.30 * 20 + 0.6 * 7.5 = 24.5 ps and the transition of `ck`
is 10 + 0.20 * 20 + 0.5 * 7.5 = 17.75 ps.

| Clock pin | Arrival (ps) |
|---|---|
| `ff1/CK` | 24.5 + 6.25 = 30.75 |
| `ff2/CK` | 24.5 + 9.75 = 34.25 |

### Data path from `ff1` to `ff2` and to `tap`

```text
DFF   CK -> Q   cell_rise = 25 + 0.30 s + 0.6 c    cell_fall = 22 + 0.30 s + 0.6 c
INV   cell_rise = 20 + 0.40 s + 0.8 c              cell_fall = 15 + 0.30 s + 0.6 c
all   output transition = 10 + 0.20 s + 0.5 c
```

| Net | Load (fF) | s (ps) | Transition (ps) | `cell_rise` (ps) | `cell_fall` (ps) |
|---|---|---|---|---|---|
| `tap` | 9.5 | 17.75 | 18.3 | 36.025 | 33.025 |
| `n1` | 5.0 | 18.3 | 16.16 | 31.32 | 23.49 |

| Pin | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `ff1/Q` | 30.75 + 36.025 = 66.775 | 30.75 + 33.025 = 63.775 |
| `u1/A` | 66.775 + 7.75 = 74.525 | 63.775 + 7.75 = 71.525 |
| `tap` (port) | 66.775 + 11.75 = 78.525 | 63.775 + 11.75 = 75.525 |
| `u1/ZN` | 71.525 + 31.32 = 102.845 | 74.525 + 23.49 = 98.015 |
| `ff2/D` | 102.845 + 7.5 = 110.345 | 98.015 + 7.5 = 105.515 |

### Output path from `ff2`

`dout` loads `ff2/Q` with 12.0 fF and its clock transition is 17.75 ps:
`cell_rise = 25 + 0.30 * 17.75 + 0.6 * 12 = 37.525` ps,
`cell_fall = 34.525` ps and the transition is 19.55 ps. So `dout` rises at
34.25 + 37.525 = 71.775 ps and falls at 34.25 + 34.525 = 68.775 ps.

### Checks

With an 80 ps period, a setup check compares the latest arrival with the next
capture clock edge less the setup time, and a hold check the earliest arrival
with the same capture edge plus the hold time. The capture edge reaches a
flop through the clock buffer and the wire to its clock pin.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 40.0 (from `din`, rise) | setup rise 8 + 0.25 * 20 = 13.0 | 80 + 30.75 - 13.0 = 97.75 | **57.75** (MET) |
| `ff1/D` | min | 40.0 | hold rise 3 + 0.10 * 20 = 5.0 | 30.75 + 5.0 = 35.75 | **4.25** (MET) |
| `ff2/D` | max | 110.345 (rise) | setup rise 8 + 0.25 * 16.16 = 12.04 | 80 + 34.25 - 12.04 = 102.21 | **-8.135** (VIOLATED) |
| `ff2/D` | min | 105.515 (fall) | hold fall 2 + 0.10 * 16.16 = 3.616 | 34.25 + 3.616 = 37.866 | **67.649** (MET) |
| `dout` | max | 71.775 (rise) | output delay 5 | 80 - 5 = 75.0 | **3.225** (MET) |
| `dout` | min | 68.775 (fall) | output delay 2 | 0 - 2 = -2.0 | **70.775** (MET) |
| `tap` | max | 78.525 (rise) | output delay 5 | 80 - 5 = 75.0 | **-3.525** (VIOLATED) |
| `tap` | min | 75.525 (fall) | output delay 2 | 0 - 2 = -2.0 | **77.525** (MET) |

For `ff2/D` the other edge gives a setup slack of -0.497 ps and a hold slack
of 71.479 ps; only the worse of the two is reported per analysis.

The worst negative slack is -8.135 ps and the total is
-8.135 - 3.525 = -11.66 ps.

Both violations are made by the wires. With the same loads and no wire delay
the two flops are clocked together at 24.5 ps, `ff2/D` rises at
24.5 + 33.025 + 31.32 = 88.845 ps against 80 + 24.5 - 12.04 = 92.46 ps, a
slack of 3.615 ps, and `tap` rises at 24.5 + 36.025 = 60.525 ps, a slack of
14.475 ps.

## What checks these numbers

`chronos-harness/tests/spef_sta.rs` analyzes the fixture with
`chronos::sta::analyze_with_spef` and compares the loads, wire delays,
arrivals, required times and slacks above within 1e-4 ps and 1e-4 fF.
[`golden.json`](golden.json) is that analysis, serialized by

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline
```

and `chronos-harness/tests/golden.rs` checks the file against the values of
this page. Unlike the golden reports of the other fixtures it is not a report
of the oracle, for the reason below.

## Comparison with OpenSTA

OpenSTA 3.1.0 was run on this fixture as an external program, reading the
SPEF file with `read_spef` and no options: the capacitances of the file are
wire capacitance, the program adds the pin capacitances, and a coupling
capacitor is grounded at its full value. Its delay calculator was set with
`set_delay_calculator`, and each captured report names the setting on its
`CHRONOS_DELAY_CALCULATOR` line:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- rc_pipeline --delay-calculator lumped_cap --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- rc_pipeline --delay-calculator dmp_ceff_elmore --raw
```

The two outputs are committed under
[`chronos-harness/tests/data/opensta/`](../../chronos-harness/tests/data/opensta/README.md).
The fixture has one synthetic library and one SPEF file, so there is a single
corner, and the runs were made on x86-64 Linux.
None of the delay calculators the program offers times a wire by its Elmore
delay while loading the driver with the total capacitance of its net, which
is the model of this analysis, so no setting reproduces the numbers above.
The 1e-4 tolerance is not widened for it. `chronos-harness/tests/spef_sta.rs`
states each difference instead, and fails if either side moves.

### `lumped_cap`: the same loads, no wire delay

With `lumped_cap` the program loads each driver with the total capacitance of
its net and gives a wire no delay. Its report agrees with this analysis on
every load, fanout, transition, cell delay and setup and hold time, within
1e-4. The whole difference is the Elmore wire delays of this page: the
receivers of the annotated nets are later here by 6.25 to 11.75 ps, and an
arrival or a capture time by the wire delays on its way.

| Endpoint | Wire delays on the way (ps) | Arrival here (ps) | Arrival in the oracle (ps) |
|---|---|---|---|
| `ff2/D` (max) | 6.25 + 7.75 + 7.5 = 21.5 | 110.345 | 88.845 |
| `tap` (max) | 6.25 + 11.75 = 18.0 | 78.525 | 60.525 |
| `dout` (max) | 9.75 | 71.775 | 62.025 |

Removing exactly those wire delays from this analysis leaves the oracle's
report within 1e-4 ps and 1e-4 fF, at every pin of all eight paths. The
oracle reports no violation.

### `dmp_ceff_elmore`: a different wire model

`dmp_ceff_elmore` is the calculator the program uses when none is set: its
report is the same with and without the setting. The loads and fanouts it
prints are the ones above. Its delays are not, in two ways that the name of
the calculator and its numbers suggest; the program was observed as a black
box only.

- A driver switches sooner than its table gives at the total capacitance of
  the net, as it would into a smaller, effective capacitance. `ckbuf/Z`
  switches after 23.2553 ps, the table value at 5.4255 fF, where the 7.5 fF
  of `ck` give 24.5 ps.
- A wire is not timed by its Elmore delay under the total load, and the
  transition grows along it. The wire from `ckbuf/Z` to `ff2/CK` takes
  8.7550 ps where the Elmore delay is 9.75 ps, and the edge arrives with a
  22.4549 ps transition where this analysis passes on 17.75 ps. The slower
  transition lengthens the cell delay and the setup time behind it.

Oracle less this analysis, in ps:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | -0.8282 | 0 | -0.8282 |
| `dout` | max | -0.8282 | 0 | 0.8282 |
| `ff1/D` | min | 0 | -1.5541 | 1.5541 |
| `ff1/D` | max | 0 | -1.5541 | -1.5541 |
| `ff2/D` | min | -3.6021 | -1.9111 | -1.6910 |
| `ff2/D` | max | -3.5589 | -3.1830 | 0.3759 |
| `tap` | min | -4.2899 | 0 | -4.2899 |
| `tap` | max | -4.2899 | 0 | 4.2899 |

The oracle's worst and total negative slack are both -7.7591 ps, against
-8.135 ps and -11.66 ps: `ff2/D` fails in both, 0.3759 ps apart, and `tap`,
which fails by 3.525 ps here, meets by 0.7649 ps in the oracle.

Slew degradation along a wire, delay metrics beyond Elmore and effective
capacitance are not part of this analysis.
