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
same at both ends of a wire: under this model, the default, a wire does not
degrade the slew along it. [The two-moment model](#the-two-moment-wire-model)
does.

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

## Corners

Timed at the three corners of [`../README.md`](../README.md#corners) over one
timing graph, with the parasitics of each: `typical` reads
[rc_pipeline.spef](rc_pipeline.spef); `slow` and `fast` read
`../corners/rc_pipeline.slow.spef` and `.fast.spef`, this file with every
resistance at 120 % and 80 % and every capacitance at 110 % and 90 %,
beside `../corners/chronos_test_stdcells.slow.lib` and `.fast.lib`. The
corners differ in three inputs here: the tables, the pin capacitances and the
RC trees.

| Net | Load at `typical` (fF) | at `slow` | at `fast` |
|---|---|---|---|
| `ck` | 4.5 + 3.0 = 7.5 | 4.95 + 3.3 = 8.25 | 4.05 + 2.7 = 6.75 |

The Elmore delays of the clock tree scale with both: the capture at `ff2/CK`
is latest at `slow` and earliest at `fast`, so `ff2/D` has its least setup
slack at `slow`, -37.9118 ps against -8.135 ps, and its least hold slack at
`fast`, 51.0672 ps against 67.649 ps. The hold check at `ff1/D` fails at
`slow` alone, by 5.4375 ps. `chronos-harness/tests/corners_sta.rs` compares
each corner's analysis with a standalone run on the same SPEF file, every
field by its bit pattern. The oracle is not run on the derived SPEF files:
no delay calculator of it uses the wire model of the analysis, as below.

## What checks these numbers

`chronos-harness/tests/spef_sta.rs` analyzes the fixture with
`chronos::sta::analyze_with_spef` and compares the loads, wire delays,
arrivals, required times and slacks above within 1e-4 ps and 1e-4 fF, and
once more under the two-moment wire model, under the ramp model, under the
effective-capacitance model, under that model behind the fitted ramp and
under that model with the wire timed by the ramp model against their
derivations below.
[`golden.json`](golden.json) is that analysis, serialized by

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline
```

and `chronos-harness/tests/golden.rs` checks the file against the values of
this page. Unlike the golden reports of the other fixtures it is not a report
of the oracle, for the reason below.

## The two-moment wire model

`chronos::sta::WireModel::TwoMoment` is the other wire model of the
analysis. It is not the default: its numbers describe the response of a wire
to an ideal step, and [ngspice](#the-wires-in-ngspice) below shows how far
that is from these wires behind their drivers.

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline --wire-model two-moment
```

- A wire delays an edge by the two-moment estimate of the 50 % delay of its
  step response, `ln 2 * m1^2 / sqrt(m2)`, from the first moment `m1`, which
  is the Elmore delay, and the second `m2`
  ([`Net::two_moment_delays_ps`](../../chronos/src/spef/moments.rs)).
- A wire slows an edge down. The step response has the 10–90 % transition
  `ln 9 * sigma`, with `sigma = sqrt(2 * m2 - m1^2)`. The library measures
  its transitions between 20 % and 80 % and states no derate, so the slew at
  the driver is put on 10–90 % first, with `ln 9 / ln 4`, the ratio of the
  times the step response of one RC section takes between the two pairs of
  thresholds; the two are added in quadrature
  ([`combine_slews_ps`](../../chronos/src/spef/moments.rs)); and the result
  is put back. For this library that comes to adding `ln 4 * sigma`, the
  transition of the step response between 20 % and 80 %, to the slew at the
  driver.
- An ideal clock ignores the wire as before, and the loads are the same: a
  driver still sees the total capacitance of its net.

### Derivation

The second moment of a node sums, over each resistor on the way from the
driver, its resistance times the capacitance behind it weighted by the first
moment at the node of each capacitor. At `ff1/CK`, for example,
`2 * 3.75 + 2.5 * 6.25 + 3 * 9.75 = 52.375` fF·ps lie behind the 0.5 kΩ
resistor and `2.5 * 6.25 = 15.625` behind the 1 kΩ one, so
`m2 = 0.5 * 52.375 + 15.625 = 41.8125 ps^2`,
`sigma = sqrt(2 * 41.8125 - 6.25^2) = 6.6755 ps`, the delay is
`ln 2 * 6.25^2 / sqrt(41.8125) = 4.1873 ps` and the transition of the step
response between 20 % and 80 % is `ln 4 * 6.6755 = 9.2542 ps`.

| Net | To | `m1` (ps) | `m2` (ps²) | `sigma` (ps) | 50 % delay (ps) | Step slew 20–80 % (ps) | Driver slew (ps) | Slew at the load (ps) |
|---|---|---|---|---|---|---|---|---|
| `ck` | `ff1/CK` | 6.25 | 41.8125 | 6.6755 | 4.1873 | 9.2542 | 17.75 | 20.0176 |
| `ck` | `ff2/CK` | 9.75 | 84.6875 | 8.6205 | 7.1602 | 11.9505 | 17.75 | 21.3981 |
| `tap` | `u1/A` | 7.75 | 62.5625 | 8.0661 | 5.2635 | 11.1820 | 18.7535 | 21.8342 |
| `tap` | `tap` (port) | 11.75 | 121.5625 | 10.25 | 8.6796 | 14.2095 | 18.7535 | 23.5288 |
| `n1` | `ff2/D` | 7.5 | 50 | 6.6144 | 5.5140 | 9.1695 | 16.8668 | 19.1982 |

Every slew on this page under this model is between 20 % and 80 % of the
swing, as the library states its transitions. Times below are rounded to
four decimals from unrounded values, so a sum of the terms printed here can
differ in the last digit.

### Clock tree

`ckbuf/Z` still switches after 24.5 ps with a 17.75 ps transition.

| Clock pin | Arrival (ps) | Slew (ps) |
|---|---|---|
| `ff1/CK` | 24.5 + 4.1873 = 28.6873 | 20.0176 |
| `ff2/CK` | 24.5 + 7.1602 = 31.6602 | 21.3981 |

### Data path from `ff1` to `ff2` and to `tap`

Each cell reads its tables at the slew its input now has.

| Cell | Slew at its input (ps) | Load (fF) | `cell_rise` (ps) | `cell_fall` (ps) | Output transition (ps) |
|---|---|---|---|---|---|
| `ff1` | 20.0176 | 9.5 | 25 + 0.30 * 20.0176 + 0.6 * 9.5 = 36.7053 | 33.7053 | 18.7535 |
| `u1` | 21.8342 | 5.0 | 20 + 0.40 * 21.8342 + 0.8 * 5 = 32.7337 | 15 + 0.30 * 21.8342 + 0.6 * 5 = 24.5503 | 16.8668 |
| `ff2` | 21.3981 | 12.0 | 25 + 0.30 * 21.3981 + 0.6 * 12 = 38.6194 | 35.6194 | 20.2796 |

| Pin | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `ff1/Q` | 28.6873 + 36.7053 = 65.3926 | 28.6873 + 33.7053 = 62.3926 |
| `u1/A` | 65.3926 + 5.2635 = 70.6560 | 62.3926 + 5.2635 = 67.6560 |
| `tap` (port) | 65.3926 + 8.6796 = 74.0722 | 62.3926 + 8.6796 = 71.0722 |
| `u1/ZN` | 67.6560 + 32.7337 = 100.3897 | 70.6560 + 24.5503 = 95.2063 |
| `ff2/D` | 100.3897 + 5.5140 = 105.9037 | 95.2063 + 5.5140 = 100.7202 |

### Output path from `ff2`

`dout` rises at 31.6602 + 38.6194 = 70.2796 ps, falls at
31.6602 + 35.6194 = 67.2796 ps, and switches with a 20.2796 ps transition.

### Checks

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 40.0 (from `din`, rise) | setup rise 13.0 | 80 + 28.6873 - 13.0 = 95.6873 | **55.6873** (MET) |
| `ff1/D` | min | 40.0 | hold rise 5.0 | 28.6873 + 5.0 = 33.6873 | **6.3127** (MET) |
| `ff2/D` | max | 105.9037 (rise) | setup rise 8 + 0.25 * 19.1982 = 12.7996 | 80 + 31.6602 - 12.7996 = 98.8607 | **-7.0430** (VIOLATED) |
| `ff2/D` | min | 100.7202 (fall) | hold fall 2 + 0.10 * 19.1982 = 3.9198 | 31.6602 + 3.9198 = 35.5800 | **65.1402** (MET) |
| `dout` | max | 70.2796 (rise) | output delay 5 | 80 - 5 = 75.0 | **4.7204** (MET) |
| `dout` | min | 67.2796 (fall) | output delay 2 | 0 - 2 = -2.0 | **69.2796** (MET) |
| `tap` | max | 74.0722 (rise) | output delay 5 | 80 - 5 = 75.0 | **0.9278** (MET) |
| `tap` | min | 71.0722 (fall) | output delay 2 | 0 - 2 = -2.0 | **73.0722** (MET) |

The worst negative slack is -7.043 ps and the total is the same. Against the
Elmore model every wire is shorter, by 1.99 to 3.07 ps, and every edge behind
one slower, which lengthens the cells and the setup times. `tap` now meets,
by 0.9278 ps instead of failing by 3.525 ps, and `ff2/D` fails by 7.043 ps
instead of 8.135 ps: its data path is 4.4413 ps shorter, 6.5353 ps less of
wire against 2.0940 ps more in two slower cells, while its capture path is
2.5898 ps shorter and its setup time 0.7595 ps longer.

`chronos-harness/tests/spef_sta.rs` compares the analysis under the
two-moment model with the tables above within 1e-4 ps. There is no
`golden.json` for it: the comparison with the oracle that follows is its
record.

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
is the default model of this analysis, so no setting reproduces the numbers
above. The 1e-4 tolerance is not widened for it.
`chronos-harness/tests/spef_sta.rs` states each difference instead, and
fails if either side moves, for the Elmore model, the two-moment one,
[the ramp one](#the-ramp-model) and the three effective-capacitance ones,
and [the largest difference of every model](#the-largest-difference-of-every-wire-model-from-each-captured-report)
from each report at every pin.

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

Effective capacitance at the driver is part of neither wire model of this
section; [the effective-capacitance model](#the-effective-capacitance-model)
below has it, and overshoots the oracle on this fixture.

### The two-moment model beside both oracle reports

The same eight paths under the two-moment wire model, beside the two captured
reports of the oracle. Each entry is the arrival, the slew at the endpoint
and the slack, in ps; the slews of the oracle are its library's numbers as it
read them, like those of the analysis.

| Endpoint | Analysis | Two-moment | Oracle `lumped_cap` | Oracle `dmp_ceff_elmore` |
|---|---|---|---|---|
| `dout` | min | 67.2796 / 20.2796 / 69.2796 | 59.0250 / 19.5500 / 61.0250 | 67.9468 / 20.4910 / 69.9468 |
| `dout` | max | 70.2796 / 20.2796 / 4.7204 | 62.0250 / 19.5500 / 12.9750 | 70.9468 / 20.4910 / 4.0532 |
| `ff1/D` | min | 40.0000 / 20.0000 / 6.3127 | 40.0000 / 20.0000 / 10.5000 | 40.0000 / 20.0000 / 5.8041 |
| `ff1/D` | max | 40.0000 / 20.0000 / 55.6873 | 40.0000 / 20.0000 / 51.5000 | 40.0000 / 20.0000 / 56.1959 |
| `ff2/D` | min | 100.7202 / 19.1982 / 65.1402 | 84.0150 / 16.1600 / 55.8990 | 101.9129 / 19.4453 / 65.9580 |
| `ff2/D` | max | 105.9037 / 19.1982 / -7.0430 | 88.8450 / 16.1600 / 3.6150 | 106.7861 / 19.9334 / -7.7591 |
| `tap` | min | 71.0722 / 23.5288 / 73.0722 | 57.5250 / 18.3000 / 59.5250 | 71.2351 / 25.4494 / 73.2351 |
| `tap` | max | 74.0722 / 23.5288 / 0.9278 | 60.5250 / 18.3000 / 14.4750 | 74.2351 / 25.4494 / 0.7649 |

The oracle's worst and total negative slack with `dmp_ceff_elmore` are both
-7.7591 ps, against -7.043 ps under the two-moment model; with `lumped_cap`
the oracle reports no violation.

Oracle `dmp_ceff_elmore`, its default calculator, less the two-moment model,
in ps:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | 0.6672 | 0 | 0.6672 |
| `dout` | max | 0.6672 | 0 | -0.6672 |
| `ff1/D` | min | 0 | 0.5086 | -0.5086 |
| `ff1/D` | max | 0 | 0.5086 | 0.5086 |
| `ff2/D` | min | 1.1927 | 0.3749 | 0.8178 |
| `ff2/D` | max | 0.8824 | 0.1663 | -0.7161 |
| `tap` | min | 0.1629 | 0 | 0.1629 |
| `tap` | max | 0.1629 | 0 | -0.1629 |

Oracle `lumped_cap` less the two-moment model, in ps:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | -8.2546 | 0 | -8.2546 |
| `dout` | max | -8.2546 | 0 | 8.2546 |
| `ff1/D` | min | 0 | -4.1873 | 4.1873 |
| `ff1/D` | max | 0 | -4.1873 | -4.1873 |
| `ff2/D` | min | -16.7052 | -7.4640 | -9.2412 |
| `ff2/D` | max | -17.0587 | -6.4007 | 10.6580 |
| `tap` | min | -13.5472 | 0 | -13.5472 |
| `tap` | max | -13.5472 | 0 | 13.5472 |

Against the default calculator of the oracle the two-moment model is nearer
than the Elmore model at every receiver of an annotated net, in slew and in
arrival. The slews at `ff1/CK`, `ff2/CK`, `u1/A`, `tap` and `ff2/D` are
0.4621, 1.0568, 0.1233, 1.9206 and 0.7352 ps from the oracle's
(`ff2/D` on its latest path), where the Elmore model passed on 17.75, 17.75,
18.3, 18.3 and 16.16 ps and was 1.8055, 4.7049, 3.4109, 7.1494 and 3.7734 ps
away; no arrival is more than 1.1927 ps away, against 4.2899 ps. What
remains has two causes, and neither is in the model:

- **Effective capacitance.** The oracle switches a driver sooner than its
  table gives at the total capacitance of the net, as if into a smaller one:
  `ckbuf/Z` after 23.2553 ps, where the tables give 24.5 ps. Both wire models
  of the analysis load a driver with everything on its net.
- **The waveform of the driver.** The oracle times a wire from the waveform
  its driver produces, made slower still by the effective capacitance; the
  two-moment model from the response to an ideal step. Its wires are shorter
  than the oracle's: 4.1873 ps to `ff1/CK` where the oracle has 5.9406, and
  5.5140 ps to `ff2/D` where it has 6.9553. The clock pins are reached early
  in the analysis, which loosens the hold check at `ff1/D` and tightens the
  setup check at `ff2/D`, and the data reaches `ff2/D` early as well.

So the oracle arrives 0.1629 to 1.1927 ps after the analysis at six
endpoints and with it at `ff1/D`. The worst slack is 0.7161 ps apart, where
the Elmore model was 0.3759 ps from it: `ff2/D` fails by 7.043 ps under the
two-moment model and by 7.7591 ps in the oracle. Against `lumped_cap`, which
shares the loads of the analysis and nothing of its wires, the differences
are the wires themselves and the slower edges behind them, up to 17.0587 ps
of arrival at `ff2/D`.

### The wires in ngspice

Each annotated net was simulated by ngspice-47 as the circuit of the
[Parasitics](#parasitics-rc_pipelinespef) section: its resistors, the wire
capacitances of its block, the coupling capacitor between `tap` and `n1`
grounded at its full value on each net, and at every load the capacitance of
the pin or the pin load of the port. The driver is an ideal source that ramps
from 0 to 1 V in the time a linear edge takes whose transition between 20 %
and 80 % is the slew the two-moment analysis reports at the driver: 29.5833
ps for `ck`, 31.2559 ps for `tap` and 28.1114 ps for `n1`. The simulation
runs for the ramp and five times the sum of the resistances times the sum of
the capacitances, in 20,000 steps. The deck of `ck`, as the test writes it:

```text
* rc_pipeline, net ck: a ramp of 17.7500 ps between 20 % and 80 %
Vsrc src 0 PWL(0 0 29.5833p 1 160.8333p 1)
R0 src ck_1 0.5k
R1 ck_1 ff1_ck 1k
R2 ck_1 ff2_ck 2k
C0 ck_1 0 2f
C1 ff1_ck 0 1f
C2 ff2_ck 0 1.5f
C3 ff1_ck 0 1.5f
C4 ff2_ck 0 1.5f
.option reltol=1e-6 abstol=1e-20 vntol=1e-10 chgtol=1e-26
.tran 0.008042p 160.8333p
.meas tran d_ff1_ck TRIG v(src) VAL=0.5 RISE=1 TARG v(ff1_ck) VAL=0.5 RISE=1
.meas tran s_ff1_ck TRIG v(ff1_ck) VAL=0.2 RISE=1 TARG v(ff1_ck) VAL=0.8 RISE=1
.meas tran d_ff2_ck TRIG v(src) VAL=0.5 RISE=1 TARG v(ff2_ck) VAL=0.5 RISE=1
.meas tran s_ff2_ck TRIG v(ff2_ck) VAL=0.2 RISE=1 TARG v(ff2_ck) VAL=0.8 RISE=1
.end
```

The test writes the three decks, prints them with `--nocapture`, and skips
with a message when ngspice is not on `PATH`:

```sh
cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture
```

The delay is the time from the 50 % crossing at the source to that at the
load, the slew the time between the 20 % and 80 % crossings at the load, in
ps:

| Net | To | Driver slew | Delay: two-moment, Elmore, ngspice | Slew: two-moment, passed on, ngspice |
|---|---|---|---|---|
| `ck` | `ff1/CK` | 17.75 | 4.1873, 6.25, 5.9044 | 20.0176, 17.75, 18.8306 |
| `ck` | `ff2/CK` | 17.75 | 7.1602, 9.75, 9.1675 | 21.3981, 17.75, 20.1809 |
| `tap` | `u1/A` | 18.7535 | 5.2635, 7.75, 7.2253 | 21.8342, 18.7535, 20.2552 |
| `tap` | `tap` | 18.7535 | 8.6796, 11.75, 10.8930 | 23.5288, 18.7535, 22.2140 |
| `n1` | `ff2/D` | 16.8668 | 5.5140, 7.5, 7.2023 | 19.1982, 16.8668, 18.1495 |

- **Delay.** The two-moment delay is 20.3 to 29.1 % below the simulated
  50 % crossing, where the Elmore delay is 4.1 to 7.9 % above it. The
  two-moment delay is that of the response to a step. A ramp as slow as these
  drivers, 28 to 31 ps from 0 to 100 % through wires of 2 to 7 ps, reaches
  its 50 % crossing nearer the mean of the impulse response, which is the
  Elmore delay: for one RC section the response to a slow ramp crosses 50 %
  one time constant after the ramp does, and the response to a step after
  `ln 2` of one.
- **Slew.** The slew of the two-moment model is 5.8 to 7.8 % above the
  simulated one, where the slew passed on unchanged is 5.7 to 15.6 % below
  it. Two things make it high. The ramp is put on 10–90 % as if it were the
  step response of one RC section, with `ln 9 / ln 4` where a linear ramp
  takes `80 / 60`, which overstates its 10–90 % transition by 19 %; and
  quadrature overstates how much a wire with a response of its own slows a
  ramp that is already slow.

The measurements were made with ngspice-47 on an x86-64 Intel Xeon Platinum
8488C. The test records them: it checks the analysis against the derivation
above within 1e-4 ps, a fresh simulation against the recorded values within
a fiftieth, and keeps the delay at most 30 % low and the slew at most 10 %
high, so that a change on either side fails it.


## The ramp model

`chronos::sta::WireModel::TwoMomentRamp` meets the two moments of each load
with the ramp of its driver (#114). It is not the default.

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline --wire-model two-moment-ramp
```

- A slew `s` at a driver, between 20 % and 80 %, is a linear edge that takes
  `T = s / 0.6` over the whole swing.
- The delay and the 20–80 % transition at a load come from `T`, from `sigma`
  and from the step model's 50 % delay `D` and Elmore delay `m1`, as
  [`chronos/src/spef/ramp.rs`](../../chronos/src/spef/ramp.rs) derives. With
  `x = T / sigma` and `sigma * L(p, x)` the time by which one RC section of
  time constant `sigma` crosses the level `p` after the ramp does, the delay
  is `D + w (m1 - D)` with `w = (L(0.5, x) - ln 2) / (1 - ln 2)`, and the
  transition `0.6 T + sigma (L(0.8, x) - L(0.2, x))`.
- Loads and ideal clocks are as under the other models.

### Derivation

`m1`, `sigma` and `D` are those of the
[step model's table](#derivation-1). The drivers are slower than there or
faster, since the slew behind each wire is another one: `ff1/CK` has
18.9309 ps, so `ff1/Q` leaves with 18.5362 ps, and `u1/A` has 20.3257 ps, so
`u1/ZN` leaves with 16.5651 ps.

| To | Driver slew (ps) | `T` (ps) | `x` | `L(0.5, x)` | `w` | Delay (ps) | Slew at the load (ps) |
|---|---|---|---|---|---|---|---|
| `ff1/CK` | 17.75 | 29.5833 | 4.4316 | 0.9582 | 0.8637 | 5.9688 | 18.9309 |
| `ff2/CK` | 17.75 | 29.5833 | 3.4318 | 0.9290 | 0.7686 | 9.1506 | 20.0248 |
| `u1/A` | 18.5362 | 30.8936 | 3.8300 | 0.9426 | 0.8129 | 7.2848 | 20.3257 |
| `tap` (port) | 18.5362 | 30.8936 | 3.0140 | 0.9109 | 0.7096 | 10.8584 | 21.8176 |
| `ff2/D` | 16.5651 | 27.6086 | 4.1740 | 0.9521 | 0.8440 | 7.1901 | 17.8459 |

The cell delays, output transitions and check values follow from the library's
formulas above at these slews:

| Endpoint | Analysis | Arrival (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|
| `dout` | max | 71.8581 | 75.0000 | 3.1419 |
| `dout` | min | 68.8581 | -2.0000 | 70.8581 |
| `tap` | max | 77.7064 | 75.0000 | -2.7064 |
| `tap` | min | 74.7064 | -2.0000 | 76.7064 |
| `ff1/D` | max | 40.0000 | 97.4688 | 57.4688 |
| `ff1/D` | min | 40.0000 | 35.4688 | 4.5312 |
| `ff2/D` | max | 110.4533 | 101.1892 | -9.2641 |
| `ff2/D` | min | 105.4207 | 37.4352 | 67.9855 |

The worst negative slack is -9.2641 ps and the total -11.9705 ps.

### In ngspice

The simulation of [the wires](#the-wires-in-ngspice) was repeated, with the
same circuits and each driver ramping at the slew the ramp model reports
there. ngspice-47, x86-64 Intel Xeon Platinum 8488C:

```sh
cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture
```

The delay errors and slew errors are `model / ngspice - 1`. The step model's
are beside them, from the table above, each behind the ramp of its own
analysis.

| To | Delay: ramp model, ngspice (ps) | Delay error: ramp, step, Elmore | Slew: ramp model, ngspice (ps) | Slew error: ramp, step |
|---|---|---|---|---|
| `ff1/CK` | 5.9688, 5.9044 | +1.1 %, -29.1 %, +5.9 % | 18.9309, 18.8306 | +0.5 %, +6.3 % |
| `ff2/CK` | 9.1506, 9.1675 | -0.2 %, -21.9 %, +6.4 % | 20.0248, 20.1809 | -0.8 %, +6.0 % |
| `u1/A` | 7.2848, 7.2146 | +1.0 %, -27.2 %, +7.3 % | 20.3257, 20.0575 | +1.3 %, +7.8 % |
| `tap` (port) | 10.8584, 10.8755 | -0.2 %, -20.3 %, +7.9 % | 21.8176, 22.0540 | -1.1 %, +5.9 % |
| `ff2/D` | 7.1901, 7.1900 | +0.0 %, -23.4 %, +4.1 % | 17.8459, 17.8846 | -0.2 %, +5.8 % |

The Elmore column is the Elmore delay against the step model's simulation,
as in the table above. The test keeps both errors of the ramp model within
2 %, which the step delay behind the same ramps fails at every load.

A branched tree whose trunk dominates was simulated too: two 800 Ω sections
with 5 fF at each node, then from the second a 100 Ω stub to 3 fF (`n3`) and
a branch of two 200 Ω sections with 5 and 8 fF (`n5`). `n1` is the first node
of the trunk. The ramps take 0.3, 1 and 3 times the Elmore delay of `n5`,
41.8 ps, over the whole swing:

```sh
cargo test -p chronos --lib spef::tests::ngspice_ramp -- --nocapture
```

| Ramp (ps) | Load | Delay: ramp model, ngspice (ps) | Error | Slew 20–80 %: ramp model, ngspice (ps) | Error |
|---|---|---|---|---|---|
| 12.54 | `n3` | 26.4660, 26.3268 | +0.53 % | 52.4498, 52.3520 | +0.19 % |
| 12.54 | `n5` | 30.4799, 30.4291 | +0.17 % | 52.7120, 52.6765 | +0.07 % |
| 12.54 | `n1` | 11.1254, 6.8139 | +63.27 % | 45.4129, 36.1626 | +25.58 % |
| 41.8 | `n3` | 28.1976, 28.0721 | +0.45 % | 55.4222, 55.3391 | +0.15 % |
| 41.8 | `n5` | 32.1771, 32.1518 | +0.08 % | 55.6555, 55.7243 | -0.12 % |
| 41.8 | `n1` | 13.0827, 12.6219 | +3.65 % | 49.2611, 42.9015 | +14.82 % |
| 125.4 | `n3` | 35.0382, 35.0259 | +0.04 % | 85.7711, 85.6991 | +0.08 % |
| 125.4 | `n5` | 38.9418, 38.9092 | +0.08 % | 85.9041, 85.9655 | -0.07 % |
| 125.4 | `n1` | 18.9514, 18.4714 | +2.60 % | 82.5140, 81.5338 | +1.20 % |

The ramp does not repair a load near the driver: two moments describe its
response badly whatever drives it.

### Beside the default oracle report

Oracle `dmp_ceff_elmore` less the ramp model, in ps:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | -0.9113 | 0 | -0.9113 |
| `dout` | max | -0.9113 | 0 | 0.9113 |
| `ff1/D` | min | 0 | -1.2729 | 1.2729 |
| `ff1/D` | max | 0 | -1.2729 | -1.2729 |
| `ff2/D` | min | -3.5078 | -1.4803 | -2.0275 |
| `ff2/D` | max | -3.6672 | -2.1622 | 1.5050 |
| `tap` | min | -3.4713 | 0 | -3.4713 |
| `tap` | max | -3.4713 | 0 | 3.4713 |

The oracle's wire delays at the five receivers (5.9406, 8.7550, 7.2178,
10.2664 and 6.9553 ps) are within 0.6 ps of the ramp model's. The ramp
model reads the driver's tables at the total capacitance of the net. The
oracle switches the driver sooner. The shorter wire delays of the
two-moment step model offset part of that difference.

| Model | Widest arrival difference (ps) | Worst slack: oracle less model (ps) |
|---|---|---|
| Elmore | 4.2899 | 0.3759 |
| Step | 1.1927 | -0.7161 |
| Ramp | 3.6672 | 1.5050 |

### What this says about the default

Elmore stays the default; neither this model nor the next one changes it.
Against ngspice the ramp model is the nearest of the three on these wires.
Against the default calculator of the oracle it is not the nearest in
arrival, and it inherits the two-moment error near a driver.

## The effective-capacitance model

`chronos::sta::WireModel::EffectiveCapacitance` loads each driver of an
annotated net with less than the whole capacitance of its net, and times the
wire as the default model does (#161). It is not the default.

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline --wire-model effective-capacitance
```

- The net is reduced to the pi model of the admittance its driver sees: a
  capacitance `C1` at the driver, a resistance `R`, and a capacitance `C2`
  at the far end, from the first three moments of that admittance (P. R.
  O'Brien and T. L. Savarino, “Modeling the driving-point characteristic of
  resistive interconnect for accurate delay estimation”, Proc. ICCAD, 1989,
  pp. 512–515; [`Net::driving_point_pi`](../../chronos/src/spef/moments.rs)).
- The driver is a voltage step behind a resistance `Rd`. A lumped capacitance
  has a 50 % delay of `Rd C ln 2`, so dividing the local load slope of the
  delay table (ps/fF) by `ln 2` gives `Rd` in kΩ. The delay
  table is read at the lumped capacitance whose step response behind `Rd`
  crosses 50 % when the root of `Rd` and the pi does, `Ceff_d = t50 / (Rd ln 2)`;
  the transition table at the one that takes the same time as that response
  between 20 % and 80 %, `Ceff_s = (t80 − t20) / (Rd ln 4)`, which can exceed
  the total (J. Qian, S. Pullela and L. Pillage, “Modeling the ‘effective
  capacitance’ for the RC interconnect of CMOS gates”, IEEE Trans.
  Computer-Aided Design 13(12), 1526–1535, 1994; F. Dartu, N. Menezes,
  J. Qian and L. T. Pillage, “A gate-delay model for high-speed CMOS
  circuits”, Proc. DAC, 1994, pp. 576–580).
- The effective load is a fixed point once its table slope gives the same
  `Rd` used to compute it. The tables here are linear and reach a fixed point
  after one step response and two slope reads. If the model gives no load,
  or the physical output slew is negative or non-finite, both tables are
  read at total capacitance. An invalid slew at total load gives a timing
  error naming the arc. An ideal clock's SDF annotation reads only the
  delay table. The model, iteration and failure policy are documented in
  [`chronos/src/sta/ceff.rs`](../../chronos/src/sta/ceff.rs).
- The wires delay by their Elmore delays and keep the slew, as under the
  default model. Loads in the report are the totals, and an ideal clock
  ignores the wire as before.

### Pi models

With `m1` and `m2` from the [two-moment table](#derivation-1), pin
capacitances included, the admittance at the driver has the coefficients
`y1 = Σ C`, `y2 = Σ C · m1` and `y3 = Σ C · m2` over the nodes of the net,
and `C2 = y2² / y3`, `R = y3² / y2³`, `C1 = y1 − C2`.

| Net | `y1` (fF) | `y2` (fF·ps) | `y3` (fF·ps²) | `C1` (fF) | `R` (kΩ) | `C2` (fF) |
|---|---|---|---|---|---|---|
| `ck` | 7.5 | 52.375 | 410.96875 | 0.8252 | 1.1756 | 6.6748 |
| `tap` | 9.5 | 78.625 | 731.09375 | 1.0443 | 1.0997 | 8.4557 |
| `n1` | 5.0 | 31.25 | 203.125 | 0.1923 | 1.352 | 4.8077 |

The resistance of the wires pushes most of each net behind the model's
resistance: the driver sees 0.19 to 1.04 fF at its own pin.

### Effective capacitances

The step response at the root of `Rd` and the pi, and the two loads, in ps
and fF. `u1` reads a different table for each edge, so its two rows differ.

| Net | Driver edge | `Rd` (kΩ) | `t20` | `t50` | `t80` | `Ceff_d` (fF) | `Ceff_s` (fF) |
|---|---|---|---|---|---|---|---|
| `ck` | `ckbuf/Z` | 0.8656 | 0.1753 | 0.8005 | 11.3004 | 1.3341 | 9.2709 |
| `tap` | `ff1/Q` | 0.8656 | 0.2235 | 1.0698 | 14.4579 | 1.7829 | 11.8620 |
| `n1` | `u1/ZN` rise | 1.1542 | 0.0554 | 0.3016 | 10.3751 | 0.3770 | 6.4498 |
| `n1` | `u1/ZN` fall | 0.8656 | 0.0403 | 0.1728 | 7.3765 | 0.2880 | 6.1135 |

The delay sees 6 to 19 % of each net's capacitance. The transition sees
more than the total because the far capacitance stretches the tail of the
response.

### Derivation

The clock buffer reads its delay table at 1.3341 fF, giving
`14 + 0.30 × 20 + 0.6 × 1.3341 = 20.8005` ps. Its transition table at
9.2709 fF gives `10 + 0.20 × 20 + 0.5 × 9.2709 = 18.6354` ps.
Adding the Elmore delays of 6.25 and 9.75 ps gives clock arrivals of
27.0505 ps at `ff1/CK` and 30.5505 ps at `ff2/CK`, both with the buffer's
slew. The tables below use unrounded values in the calculations.

| Cell | Input slew (ps) | Delay load (fF) | Transition load (fF) | Rise delay (ps) | Fall delay (ps) | Output slew (ps) |
|---|---|---|---|---|---|---|
| `ff1` | 18.6354 | 1.7829 | 11.8620 | 31.6604 | 28.6604 | 19.6581 |
| `u1` | 19.6581 | 0.3770 rise, 0.2880 fall | 6.4498 rise, 6.1135 fall | 28.1648 | 21.0703 | 17.1565 rise, 16.9884 fall |
| `ff2` | 18.6354 | 12.0 (lumped) | 12.0 | 37.7906 | 34.7906 | 19.7271 |

| Pin | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `ff1/Q` | 27.0505 + 31.6604 = 58.7109 | 27.0505 + 28.6604 = 55.7109 |
| `u1/A` | 58.7109 + 7.75 = 66.4609 | 55.7109 + 7.75 = 63.4609 |
| `tap` | 58.7109 + 11.75 = 70.4609 | 55.7109 + 11.75 = 67.4609 |
| `u1/ZN` | 63.4609 + 28.1648 = 91.6257 | 66.4609 + 21.0703 ≈ 87.5311 |
| `ff2/D` | 91.6257 + 7.5 = 99.1257 | 87.5311 + 7.5 = 95.0311 |
| `dout` | 30.5505 + 37.7906 = 68.3411 | 30.5505 + 34.7906 = 65.3411 |

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 40.0 | setup rise 13.0 | 80 + 27.0505 − 13 = 94.0505 | 54.0505 |
| `ff1/D` | min | 40.0 | hold rise 5.0 | 27.0505 + 5 = 32.0505 | 7.9495 |
| `ff2/D` | max | 99.1257 | setup rise 8 + 0.25 × 17.1565 = 12.2891 | 98.2613 | **−0.8643** |
| `ff2/D` | min | 95.0311 | hold fall 2 + 0.10 × 16.9884 = 3.6988 | 34.2493 | 60.7818 |
| `dout` | max | 68.3411 | output delay 5 | 75.0 | 6.6589 |
| `dout` | min | 65.3411 | output delay 2 | −2.0 | 67.3411 |
| `tap` | max | 70.4609 | output delay 5 | 75.0 | 4.5391 |
| `tap` | min | 67.4609 | output delay 2 | −2.0 | 69.4609 |

The setup check at `ff2/D` accounts for all the negative slack. Relative
to Elmore, its data arrives 11.2193 ps sooner and its capture clock
arrives 3.6995 ps sooner. Its required setup time increases by 0.2491 ps.
The falling `ff1/Q` delay drops from 33.025 to 28.6604 ps. At `tap`,
setup slack changes from −3.525 to +4.5391 ps.

### Beside both oracle reports

The signed differences below are OpenSTA 3.1.0 minus Chronos, in ps.
The endpoint columns give arrival, required time and slack, in that order.

| Endpoint | Analysis | `dmp_ceff_elmore` (arrival, required, slack) | `lumped_cap` (arrival, required, slack) |
|---|---|---|---|
| `dout` | min | 2.6057, 0, 2.6057 | -6.3161, 0, -6.3161 |
| `dout` | max | 2.6057, 0, -2.6057 | -6.3161, 0, 6.3161 |
| `ff1/D` | min | 0, 2.1454, -2.1454 | 0, -2.5505, 2.5505 |
| `ff1/D` | max | 0, 2.1454, 2.1454 | 0, -2.5505, -2.5505 |
| `ff2/D` | min | 6.8818, 1.7056, 5.1762 | -11.0161, -6.1333, -4.8828 |
| `ff2/D` | max | 7.6604, 0.7657, -6.8948 | -10.2807, -5.8013, 4.4793 |
| `tap` | min | 3.7742, 0, 3.7742 | -9.9359, 0, -9.9359 |
| `tap` | max | 3.7742, 0, -3.7742 | -9.9359, 0, 9.9359 |

All eight paths match in launch and capture pin order and edge direction.
Each row below applies to every occurrence of that pin and edge, including
clock pins on both sides of a check. The three values are arrival,
incremental delay and slew. For example, the −6.2500 ps incremental delay
at `ff1/CK` under `lumped_cap` accounts for the Elmore wire delay Chronos
includes between that pin and the clock buffer.

| Pin | Edge | `dmp_ceff_elmore` (arrival, delay, slew) | `lumped_cap` (arrival, delay, slew) |
|---|---|---|---|
| `clk` | rise | 0, 0, 0 | 0, 0, 0 |
| `ckbuf/A` | rise | 0, 0, 0 | 0, 0, 0 |
| `ckbuf/Z` | rise | 2.4548, 2.4548, -0.8517 | 3.6995, 3.6995, -0.8854 |
| `ff1/CK` | rise | 2.1454, -0.3094, 0.9201 | -2.5505, -6.2500, -0.8854 |
| `ff2/CK` | rise | 1.4598, -0.9950, 3.8195 | -6.0505, -9.7500, -0.8854 |
| `din` | rise | 0, 0, 0 | 0, 0, 0 |
| `ff1/D` | rise | 0, 0, 0 | 0, 0, 0 |
| `ff1/Q` | rise | 5.2578, 3.1124, -1.1687 | 1.8141, 4.3646, -1.3581 |
| `ff1/Q` | fall | 5.2577, 3.1124, -1.1687 | 1.8141, 4.3646, -1.3581 |
| `tap` | rise, fall | 3.7742, -1.4836, 5.7913 | -9.9359, -11.7500, -1.3581 |
| `u1/A` | rise, fall | 4.7255, -0.5322, 2.0528 | -5.9359, -7.7500, -1.3581 |
| `u1/ZN` | rise | 8.2050, 3.4795, 0.0150 | -2.7807, 3.1552, -0.9965 |
| `u1/ZN` | fall | 7.4125, 2.6868, 0.0022 | -3.5161, 2.4197, -0.8284 |
| `ff2/D` | rise | 7.6604, -0.5447, 2.7769 | -10.2807, -7.5000, -0.9965 |
| `ff2/D` | fall | 6.8818, -0.5307, 2.4569 | -11.0161, -7.5000, -0.8284 |
| `ff2/Q` | rise, fall | 2.6057, 1.1459, 0.7639 | -6.3161, -0.2656, -0.1771 |
| `dout` | rise, fall | 2.6057, 0, 0.7639 | -6.3161, 0, -0.1771 |

Run `cargo test --locked -p chronos-harness --test spef_sta` to reproduce
the comparisons from the committed captures. The tolerance is 1e-4 ps for
timing and 1e-4 fF for reported load. The harness also checks that cell
back-annotations agree with the delays on the paths.

| Model | Widest arrival difference (ps) | Worst slack: oracle less model (ps) |
|---|---|---|
| Elmore | 4.2899 | 0.3759 |
| Step | 1.1927 | -0.7161 |
| Ramp | 3.6672 | 1.5050 |
| Effective capacitance | 7.6604 | -6.8948 |

### What this says about the step source

On `rc_pipeline`, `ckbuf/Z` switches after 20.8005 ps. OpenSTA's default
calculator gives 23.2553 ps and the table at the full load gives 24.5000 ps.
The step driver sees less of the capacitance during its transition. For
these nets its lumped `Rd C ln 2` is 3.0 to 5.7 ps, while the driver
transitions are about 17 to 20 ps. The model's Elmore wire delays exceed
the oracle's by 0.31 to 1.48 ps, and the slews it carries to the five
receivers are 0.92 to 5.79 ps below the oracle's.

The largest endpoint arrival difference from the default calculator is
7.6604 ps at `ff2/D`, compared with 4.2899 ps for Elmore. Elmore remains
the default. A source with the transition of the driver, as Dartu et al.
model it, is the next refinement to measure.

## The effective-capacitance model behind the cell's own ramp

`chronos::sta::WireModel::EffectiveCapacitanceRamp` is the
[effective-capacitance model](#the-effective-capacitance-model) with the
step of its source replaced by a ramp fitted to the tables of the driver,
as Dartu, Menezes, Qian and Pillage model it. It is not the default.

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline --wire-model effective-capacitance-ramp
```

- The net is the same pi model, `Rd` the same resistance from the load
  slope of the delay table, the wires the Elmore delays and the reported
  loads the totals.
- The source behind `Rd` is a ramp that starts at `t0` and takes `Tr` to
  complete its swing. `Tr` is the duration whose response into `Rd` and the
  lumped `Cs` takes the tabulated transition of `Cs` between 20 % and 80 %;
  where a step into `Cs` already takes as much, no ramp fits and the source
  is a step. `t0` puts the 50 % crossing into `Rd` and the lumped `Cd` at
  the tabulated delay of `Cd`. So the fitted source crosses 50 % at its
  table's delay and switches with its table's transition, and a driver that
  switches slowly sees more of its net than a step does.
- Both loads are the fixed point: each round reads the tables at the loads,
  fits the source, and finds the lumped capacitances behind that source
  which cross 50 % and take the transition of the pi's root. The solve
  refits at the candidate loads once both repeat within 1e-9 fF, and checks
  that the new response reproduces both loads within the same tolerance.
  The clock buffer takes nine rounds including this check. The solver times
  the net at its total when the driver resistance or transition is invalid,
  a crossing or load cannot be resolved, or the loads fail to settle in 32
  rounds. An ideal clock can traverse an arc without a transition table.
  Its delay is then annotated behind a step. The model is documented in
  [`chronos/src/sta/ceff.rs`](../../chronos/src/sta/ceff.rs).

### Fitted sources

The pi models are those of [the step model](#pi-models). The sources fitted
at the input transitions the analysis gives each driver, in ps, fF and kΩ.

| Net | Driver edge | `Rd` | `Tr` | `t0` | `Cd` | `Cs` |
|---|---|---|---|---|---|---|
| `ck` | `ckbuf/Z` | 0.8656 | 27.3765 | 4.9104 | 5.7174 | 9.9234 |
| `tap` | `ff1/Q` rise | 0.8656 | 25.2406 | 16.5559 | 6.5999 | 12.8063 |
| `tap` | `ff1/Q` fall | 0.8656 | 25.2406 | 13.5559 | 6.5999 | 12.8063 |
| `n1` | `u1/ZN` rise | 1.1542 | 25.2589 | 14.1792 | 3.8638 | 6.8010 |
| `n1` | `u1/ZN` fall | 0.8656 | 27.6823 | 6.1673 | 4.0480 | 8.5152 |

Every ramp is 25 to 28 ps long, against 6.5 to 9.3 ps in the resistance
of each pi model with its far capacitance: the drivers switch more slowly
than their nets settle. The delay load rises from 6 to 19 % of the net
under the step to 69 to 81 % here, and the transition load rises a little,
still above the total.

### Derivation

The tables below use unrounded values in the calculations.

| Cell | Input slew (ps) | Delay load (fF) | Transition load (fF) | Rise delay (ps) | Fall delay (ps) | Output slew (ps) |
|---|---|---|---|---|---|---|
| `ckbuf` | 20 | 5.7174 | 9.9234 | 23.4304 | 23.4304 | 18.9617 |
| `ff1` | 18.9617 | 6.5999 | 12.8063 | 34.6485 | 31.6485 | 20.1955 |
| `u1` | 20.1955 | 3.8638 rise, 4.0480 fall | 6.8010 rise, 8.5152 fall | 31.1692 | 23.4874 | 17.4396 rise, 18.2967 fall |
| `ff2` | 18.9617 | 12.0 (lumped) | 12.0 | 37.8885 | 34.8885 | 19.7923 |

| Pin | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `ff1/CK` | 23.4304 + 6.25 = 29.6804 | |
| `ff2/CK` | 23.4304 + 9.75 = 33.1804 | |
| `ff1/Q` | 29.6804 + 34.6485 = 64.3289 | 29.6804 + 31.6485 = 61.3289 |
| `u1/A` | 64.3289 + 7.75 = 72.0789 | 61.3289 + 7.75 = 69.0789 |
| `tap` | 64.3289 + 11.75 = 76.0789 | 61.3289 + 11.75 = 73.0789 |
| `u1/ZN` | 69.0789 + 31.1692 = 100.2481 | 72.0789 + 23.4874 = 95.5663 |
| `ff2/D` | 100.2481 + 7.5 = 107.7481 | 95.5663 + 7.5 = 103.0663 |
| `dout` | 33.1804 + 37.8885 = 71.0689 | 33.1804 + 34.8885 = 68.0689 |

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 40.0 | setup rise 13.0 | 80 + 29.6804 − 13 = 96.6804 | 56.6804 |
| `ff1/D` | min | 40.0 | hold rise 5.0 | 34.6804 | 5.3196 |
| `ff2/D` | max | 107.7481 | setup rise 8 + 0.25 × 17.4396 = 12.3599 | 100.8205 | **−6.9276** |
| `ff2/D` | min | 103.0663 | hold fall 2 + 0.10 × 18.2967 = 3.8297 | 37.0101 | 66.0563 |
| `dout` | max | 71.0689 | output delay 5 | 75.0 | 3.9311 |
| `dout` | min | 68.0689 | output delay 2 | −2.0 | 70.0689 |
| `tap` | max | 76.0789 | output delay 5 | 75.0 | −1.0789 |
| `tap` | min | 73.0789 | output delay 2 | −2.0 | 75.0789 |

The worst negative slack is −6.9276 ps and the total −8.0065 ps, against
−0.8643 ps and −0.8643 ps behind the step source: the data reaches `ff2/D`
8.6 ps later and its capture clock 2.6 ps later. `tap` fails by 1.0789 ps
where it met by 4.5391 ps.

### Beside both oracle reports

The signed differences below are OpenSTA 3.1.0 minus Chronos, in ps.

| Endpoint | Analysis | `dmp_ceff_elmore`: arrival, required, slack | `lumped_cap`: arrival, required, slack |
|---|---|---|---|
| `dout` | min | −0.1221, 0, −0.1221 | −9.0439, 0, −9.0439 |
| `dout` | max | −0.1221, 0, 0.1221 | −9.0439, 0, 9.0439 |
| `ff1/D` | min | 0, −0.4845, 0.4845 | 0, −5.1804, 5.1804 |
| `ff1/D` | max | 0, −0.4845, −0.4845 | 0, −5.1804, −5.1804 |
| `ff2/D` | min | −1.1534, −1.0552, −0.0982 | −19.0513, −8.8941, −10.1572 |
| `ff2/D` | max | −0.9620, −1.7935, −0.8315 | −18.9031, −8.3605, 10.5426 |
| `tap` | min | −1.8438, 0, −1.8438 | −15.5539, 0, −15.5539 |
| `tap` | max | −1.8438, 0, 1.8438 | −15.5539, 0, 15.5539 |

The clock buffer switches after 23.4304 ps where the oracle has 23.2553
ps, 0.18 ps apart where the step source was 2.45 ps early, and with a
18.9617 ps transition where the oracle has 17.7837 ps. Against the default
calculator every endpoint is within 1.84 ps in arrival, where the step
source was up to 7.66 ps away and Elmore 4.29 ps. `ff2/D`, behind two
fitted drivers, is within 1.15 ps and `dout`, behind none, within 0.13 ps;
`tap`, behind `ff1/Q` alone, is 1.84 ps late, 1.48 ps of it in the Elmore
delay of its wire where the oracle takes 10.2664 ps. The oracle's worst
negative slack is −7.7591 ps against −6.9276 ps here, 0.83 ps apart, where
the step source was 6.89 ps apart and Elmore 0.38 ps.

| Model | Widest arrival difference (ps) | Endpoint and analysis | Worst slack: oracle less model (ps) |
|---|---:|---|---:|
| Elmore | 4.2899 | `tap`, min and max | 0.3759 |
| Two-moment step | 1.1927 | `ff2/D`, min | -0.7161 |
| Two-moment ramp | 3.6672 | `ff2/D`, max | 1.5050 |
| Effective capacitance, step source | 7.6604 | `ff2/D`, max | -6.8948 |
| Effective capacitance, fitted ramp | 1.8438 | `tap`, min and max | -0.8315 |
| Fitted ramp, ramp-driven wire | 1.2058 | `tap`, min and max | 0.2824 |

The last row is [the next section](#the-fitted-driver-with-the-ramp-driven-wire),
which times the wire behind the fitted driver.

### In ngspice

Each fitted source was simulated by ngspice-47 as the deck below states it:
the ramp behind its resistance, driving the tree of its net as
[the wires in ngspice](#the-wires-in-ngspice) build it, pin capacitances
included. The solver regression reads the same five stimuli as the deck
generator. It checks each source's start, duration and resistance against
the fit at the driver's timed input slew, within 0.00005 ps or kΩ.
`.meas` records the time of the 50 % crossing at the root, which
is the driver's own pin, and the time it takes between 20 % and 80 % there.
The model states the first as the driver's delay and the second as its
slew. The deck of `ck`, as the test writes it:

```text
* rc_pipeline, net ck: a ramp of 27.3765 ps from 4.9104 ps behind 0.8656 kΩ
Vsrc src 0 PWL(0 0 4.9104p 0 32.2869p 1 195.9969p 1)
Rd src root 0.8656k
R0 root ck_1 0.5k
R1 ck_1 ff1_ck 1k
R2 ck_1 ff2_ck 2k
C0 ck_1 0 2f
C1 ff1_ck 0 1f
C2 ff2_ck 0 1.5f
C3 ff1_ck 0 1.5f
C4 ff2_ck 0 1.5f
.option reltol=1e-6 abstol=1e-20 vntol=1e-10 chgtol=1e-26
.tran 0.009800p 195.9969p
.meas tran t_root WHEN v(root) = 0.5 RISE=1
.meas tran s_root TRIG v(root) VAL=0.2 RISE=1 TARG v(root) VAL=0.8 RISE=1
.end
```

```sh
cargo test --locked -p chronos --lib the_fitted_rc_pipeline_drivers_match_the_ngspice_stimuli
cargo test --locked -p chronos-harness --test spef_sta ngspice -- --nocapture
```

| Net | Driven as | Source: `Tr`, `t0`, `Rd` | 50 % crossing: model, ngspice | Transition: model, ngspice |
|---|---|---|---|---|
| `ck` | `ckbuf/Z` | 27.3765 ps, 4.9104 ps, 0.8656 kΩ | 23.4304, 23.4428 (−0.05 %) | 18.9617, 19.0307 (−0.36 %) |
| `tap` | `ff1/Q` rise | 25.2406 ps, 16.5559 ps, 0.8656 kΩ | 34.6485, 34.6702 (−0.06 %) | 20.1955, 20.3143 (−0.58 %) |
| `tap` | `ff1/Q` fall | 25.2406 ps, 13.5559 ps, 0.8656 kΩ | 31.6485, 31.6702 (−0.07 %) | 20.1955, 20.3143 (−0.58 %) |
| `n1` | `u1/ZN` rise | 25.2589 ps, 14.1792 ps, 1.1542 kΩ | 31.1692, 31.1705 (−0.00 %) | 17.4396, 17.4393 (+0.00 %) |
| `n1` | `u1/ZN` fall | 27.6823 ps, 6.1673 ps, 0.8656 kΩ | 23.4874, 23.4881 (−0.00 %) | 18.2967, 18.2915 (+0.03 %) |

The measurements were made with ngspice-47 on an x86-64 Intel Xeon
Platinum 8488C. The fitted source reproduces its delay at the root of the
real tree within 0.07 % and its transition within 0.58 %: the pi model
stands for the tree at its root, and the solve that fitted the source is
the driver's own switching. The test checks the analysis against the
derivation above within 1e-4 ps, a fresh simulation against the recorded
values within a fiftieth, and keeps the crossing within 0.2 % and the
transition within 1 % of the simulation.

### What this says about the default

Elmore stays the default. Behind the fitted ramp the effective-capacitance
model is within 1.8438 ps of the default calculator of the oracle at every
endpoint, against 7.6604 ps behind the step, and its worst slack is
0.83 ps from the oracle's where the step's was 6.89 ps away. It is still
not the nearest model in arrival: the step model, which reads the driver's
tables at the total load and times the wires by their two-moment response,
is within 1.1927 ps. In slack none is nearer than Elmore, 0.3759 ps, and
Elmore is the pessimistic side of the oracle where the fitted model is
0.83 ps optimistic at `ff2/D`. Two things keep the fitted model from the
oracle: its wires are the Elmore delays, which ngspice puts 4.1 to 7.9 %
below the model behind these drivers' ramps, where the ramp model's are
within 2 %; and it passes the slew through a wire unchanged, where the
oracle's receivers see 0.6 to 5.3 ps more. So the driver is now modelled to
the oracle's own number, and the wire behind it is what remains. The
fitted solve also requires iteration and can fall back to the total load
when a table breakpoint prevents convergence.

## The fitted driver with the ramp-driven wire

`chronos::sta::WireModel::EffectiveCapacitanceRampWire` is
[the effective-capacitance model behind the cell's own ramp](#the-effective-capacitance-model-behind-the-cells-own-ramp)
with the wire timed by [the ramp model](#the-ramp-model) (#197). It is not
the default.

```sh
cargo run -p chronos-harness --example chronos_report -- rc_pipeline --wire-model effective-capacitance-ramp-wire
```

- The driver is read as under the fitted model: the net is the pi model of
  its admittance, `Rd` the resistance the load slope of the delay table
  gives, and the source behind `Rd` the ramp fitted to the delay and the
  transition table at the effective loads `Cd` and `Cs`. The reported loads
  are the totals.
- The wire from the driver to each receiver gives the edge the delay and
  the slew of the ramp model: the two-moment response of the wire to a
  linear edge of the full swing.
- **The edge at the root of the wire is the slew the model states at the
  driver**, the transition table at `Cs`, taken as a linear edge,
  `T = transition(Cs) / 0.6`. It is not the ramp `Tr` of the fit, which is
  the ramp of the source *behind* `Rd`: the resistance of the driver and the
  near capacitance of the pi smooth that ramp, and the root takes longer
  than `0.6 Tr`, 19.0 ps against 16.4 ps on `ck`. Three things pick the
  stated slew. ngspice reproduces it at the root of the real tree within
  0.58 % ([above](#in-ngspice-1)). It is the slew the report states at the
  driver and the next cell reads, so a receiver behind a wire of no
  resistance keeps the slew of its driver, as a lump gives it, where `Tr`
  would make it switch faster than its own driver. And `through` already
  turns a driver slew into a linear edge, so the wire is timed by the code
  of the ramp model unchanged.
- **Where the fit gives no ramp**, because the transition table at `Cs` is
  no longer than the step response into `Cs` or the arc states none, the
  driver is read at the loads of that step and the wire is driven by the
  transition the table states at the step's `Cs`, the same way. An arc
  without a transition table gives no slew, and only an ideal clock, which
  ignores its wires, traverses one.
- **Where the solve falls back to the total capacitance**, for any reason
  of the [failure policy](#the-effective-capacitance-model-behind-the-cells-own-ramp),
  the net is timed as under [`WireModel::TwoMomentRamp`](#the-ramp-model):
  the tables at the total and the wire driven by the transition they state
  there. The analysis equals that model on the net exactly.
- **A net without resistance is a lump, exactly**: the pi has no far
  capacitance, so the tables are read at the total, and the wire has no
  moments, so it delays nothing and keeps the slew.

### Fitted sources

The fit is the one of [the fitted model](#fitted-sources), at the input
transitions the ramp-driven wires give the cells, which differ from `ff1`
on. The clock buffer reads the port and fits the same source for its
falling edge, its tables being the same for both; `ff1/Q` and `u1/ZN` fit a
source per edge, which differs in its start alone for `ff1/Q`.

| Net | Driver edge | Input slew (ps) | `Rd` | `Tr` | `t0` | `Cd` | `Cs` | Delay (ps) | Slew (ps) |
|---|---|---|---|---|---|---|---|---|---|
| `ck` | `ckbuf/Z` rise and fall | 20 | 0.8656 | 27.3765 | 4.9104 | 5.7174 | 9.9234 | 23.4304 | 18.9617 |
| `tap` | `ff1/Q` rise | 20.0408 | 0.8656 | 25.8284 | 16.5645 | 6.6579 | 12.7769 | 35.0069 | 20.3966 |
| `tap` | `ff1/Q` fall | 20.0408 | 0.8656 | 25.8284 | 13.5645 | 6.6579 | 12.7769 | 32.0069 | 20.3966 |
| `n1` | `u1/ZN` rise | 21.9354 | 1.1542 | 25.9368 | 14.5199 | 3.8980 | 6.8965 | 31.8926 | 17.8353 |
| `n1` | `u1/ZN` fall | 21.9354 | 0.8656 | 28.3704 | 6.3353 | 4.0799 | 8.6189 | 24.0285 | 18.6965 |

### Derivation

The wires, from the slews at the drivers as [the ramp model derives
them](#derivation-2), with `T` the full swing of the linear edge. A
falling edge is the mirror image of a rising one behind the same source, so
`ckbuf/Z` and `ff1/Q` time both edges alike.

| To | Driven by | Driver slew (ps) | `T` (ps) | Delay (ps) | Slew at the load (ps) |
|---|---|---|---|---|---|
| `ff1/CK` | `ckbuf/Z` | 18.9617 | 31.6028 | 6.0097 | 20.0408 |
| `ff2/CK` | `ckbuf/Z` | 18.9617 | 31.6028 | 9.2213 | 21.0124 |
| `u1/A` | `ff1/Q` | 20.3966 | 33.9943 | 7.3702 | 21.9354 |
| `tap` (port) | `ff1/Q` | 20.3966 | 33.9943 | 10.9938 | 23.2469 |
| `ff2/D` | `u1/ZN` rise | 17.8353 | 29.7255 | 7.2379 | 18.9821 |
| `ff2/D` | `u1/ZN` fall | 18.6965 | 31.1608 | 7.2659 | 19.7723 |

The cells read their tables at the slews their inputs now have:

| Cell | Input slew (ps) | Delay load (fF) | Transition load (fF) | Rise delay (ps) | Fall delay (ps) | Output slew (ps) |
|---|---|---|---|---|---|---|
| `ckbuf` | 20 | 5.7174 | 9.9234 | 23.4304 | 23.4304 | 18.9617 |
| `ff1` | 20.0408 | 6.6579 | 12.7769 | 35.0069 | 32.0069 | 20.3966 |
| `u1` | 21.9354 | 3.8980 rise, 4.0799 fall | 6.8965 rise, 8.6189 fall | 31.8926 | 24.0285 | 17.8353 rise, 18.6965 fall |
| `ff2` | 21.0124 | 12.0 (lumped) | 12.0 | 38.5037 | 35.5037 | 20.2025 |

| Pin | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `ff1/CK` | 23.4304 + 6.0097 = 29.4401 | |
| `ff2/CK` | 23.4304 + 9.2213 = 32.6518 | |
| `ff1/Q` | 29.4401 + 35.0069 = 64.4471 | 29.4401 + 32.0069 = 61.4471 |
| `u1/A` | 64.4471 + 7.3702 = 71.8173 | 61.4471 + 7.3702 = 68.8173 |
| `tap` (port) | 64.4471 + 10.9938 = 75.4409 | 61.4471 + 10.9938 = 72.4409 |
| `u1/ZN` | 68.8173 + 31.8926 = 100.7099 | 71.8173 + 24.0285 = 95.8458 |
| `ff2/D` | 100.7099 + 7.2379 = 107.9478 | 95.8458 + 7.2659 = 103.1117 |
| `dout` | 32.6518 + 38.5037 = 71.1555 | 32.6518 + 35.5037 = 68.1555 |

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 40.0 | setup rise 13.0 | 80 + 29.4401 − 13 = 96.4401 | 56.4401 |
| `ff1/D` | min | 40.0 | hold rise 5.0 | 34.4401 | 5.5599 |
| `ff2/D` | max | 107.9477 | setup rise 8 + 0.25 × 18.9821 = 12.7455 | 99.9062 | **−8.0415** (VIOLATED) |
| `ff2/D` | min | 103.1116 | hold fall 2 + 0.10 × 19.7723 = 3.9772 | 36.6290 | 66.4826 |
| `dout` | max | 71.1555 | output delay 5 | 75.0 | 3.8445 |
| `dout` | min | 68.1555 | output delay 2 | −2.0 | 70.1555 |
| `tap` | max | 75.4409 | output delay 5 | 75.0 | **−0.4409** (VIOLATED) |
| `tap` | min | 72.4409 | output delay 2 | −2.0 | 74.4409 |

The worst negative slack is −8.0415 ps and the total −8.4824 ps. Against
the fitted model without the ramp wire the data reaches `ff2/D` 0.1996 ps
later, its capture clock 0.5286 ps earlier and its setup time 0.3856 ps
longer, so the check fails by 1.1139 ps more; `tap` fails by 0.4409 ps
where it failed by 1.0789 ps.

### Beside both oracle reports

The same eight paths, beside the two captured reports of OpenSTA 3.1.0.
Each entry is the arrival, the slew at the endpoint and the slack, in ps.

| Endpoint | Analysis | This model | Oracle `lumped_cap` | Oracle `dmp_ceff_elmore` |
|---|---|---|---|---|
| `dout` | min | 68.1555 / 20.2025 / 70.1555 | 59.0250 / 19.5500 / 61.0250 | 67.9468 / 20.4910 / 69.9468 |
| `dout` | max | 71.1555 / 20.2025 / 3.8445 | 62.0250 / 19.5500 / 12.9750 | 70.9468 / 20.4910 / 4.0532 |
| `ff1/D` | min | 40.0000 / 20.0000 / 5.5599 | 40.0000 / 20.0000 / 10.5000 | 40.0000 / 20.0000 / 5.8041 |
| `ff1/D` | max | 40.0000 / 20.0000 / 56.4401 | 40.0000 / 20.0000 / 51.5000 | 40.0000 / 20.0000 / 56.1959 |
| `ff2/D` | min | 103.1116 / 19.7723 / 66.4826 | 84.0150 / 16.1600 / 55.8990 | 101.9129 / 19.4453 / 65.9580 |
| `ff2/D` | max | 107.9477 / 18.9821 / −8.0415 | 88.8450 / 16.1600 / 3.6150 | 106.7861 / 19.9334 / −7.7591 |
| `tap` | min | 72.4409 / 23.2469 / 74.4409 | 57.5250 / 18.3000 / 59.5250 | 71.2351 / 25.4494 / 73.2351 |
| `tap` | max | 75.4409 / 23.2469 / −0.4409 | 60.5250 / 18.3000 / 14.4750 | 74.2351 / 25.4494 / 0.7649 |

Oracle `dmp_ceff_elmore`, its default calculator, less this model, in ps:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | -0.2087 | 0 | -0.2087 |
| `dout` | max | -0.2087 | 0 | 0.2087 |
| `ff1/D` | min | 0 | -0.2442 | 0.2442 |
| `ff1/D` | max | 0 | -0.2442 | -0.2442 |
| `ff2/D` | min | -1.1987 | -0.6741 | -0.5246 |
| `ff2/D` | max | -1.1616 | -0.8792 | 0.2824 |
| `tap` | min | -1.2058 | 0 | -1.2058 |
| `tap` | max | -1.2058 | 0 | 1.2058 |

Oracle `lumped_cap` less this model, in ps:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | -9.1305 | 0 | -9.1305 |
| `dout` | max | -9.1305 | 0 | 9.1305 |
| `ff1/D` | min | 0 | -4.9401 | 4.9401 |
| `ff1/D` | max | 0 | -4.9401 | -4.9401 |
| `ff2/D` | min | -19.0966 | -8.5130 | -10.5836 |
| `ff2/D` | max | -19.1027 | -7.4462 | 11.6565 |
| `tap` | min | -14.9159 | 0 | -14.9159 |
| `tap` | max | -14.9159 | 0 | 14.9159 |

The wires beside the oracle's, each as the delay and the slew at the
receiver, the driver's slew where the pin is one:

| Pin | Edge | This model | Oracle `lumped_cap` | Oracle `dmp_ceff_elmore` |
|---|---|---|---|---|
| `ckbuf/Z` | rise | 23.4304 / 18.9617 | 24.5000 / 17.7500 | 23.2553 / 17.7837 |
| `ff1/CK` | rise | 6.0097 / 20.0408 | 0 / 17.7500 | 5.9406 / 19.5555 |
| `ff2/CK` | rise | 9.2213 / 21.0124 | 0 / 17.7500 | 8.7550 / 22.4549 |
| `ff1/Q` | rise | 35.0069 / 20.3966 | 36.0250 / 18.3000 | 34.7728 / 18.4894 |
| `ff1/Q` | fall | 32.0069 / 20.3966 | 33.0250 / 18.3000 | 31.7728 / 18.4894 |
| `u1/A` | rise and fall | 7.3702 / 21.9354 | 0 / 18.3000 | 7.2178 / 21.7109 |
| `u1/ZN` | rise | 31.8926 / 17.8353 | 31.3200 / 16.1600 | 31.6443 / 17.1715 |
| `u1/ZN` | fall | 24.0285 / 18.6965 | 23.4900 / 16.1600 | 23.7571 / 16.9906 |
| `ff2/D` | rise | 7.2379 / 18.9821 | 0 / 16.1600 | 6.9553 / 19.9334 |
| `ff2/D` | fall | 7.2659 / 19.7723 | 0 / 16.1600 | 6.9693 / 19.4453 |
| `tap` (port) | rise and fall | 10.9938 / 23.2469 | 0 / 18.3000 | 10.2664 / 25.4494 |
| `ff2/Q` | rise | 38.5037 / 20.2025 | 37.5250 / 19.5500 | 38.9365 / 20.4910 |

Against the default calculator the wire delays are within 0.73 ps of the
oracle's at every receiver, and the slews at the receivers within 2.21 ps,
where the fitted model without the ramp wire handed the drivers' slews on
up to 5.25 ps away. The oracle's worst negative slack is −7.7591 ps against
−8.0415 ps here: the model is 0.28 ps pessimistic at the endpoint that
fails, the nearest of the six models in slack and on the safe side.

#### The largest difference of every wire model from each captured report

Over the eight paths and every pin on them, launch and capture alike, in
ps: the arrival at the endpoint, the slew at a pin and the slack. The
reproducing command is `cargo test --locked -p chronos-harness --test
spef_sta`, whose
`the_largest_differences_of_every_wire_model_from_both_oracle_reports_are_the_recorded_ones`
asserts each entry.

| Model | `dmp_ceff_elmore`: arrival, slew, slack | `lumped_cap`: arrival, slew, slack | Worst slack: oracle less model (ps) |
|---|---|---|---:|
| Elmore | 4.2899, 7.1494, 4.2899 | 21.5000, 0.0000, 18.0000 | 0.3759 |
| Two-moment step | 1.1927, 1.9206, 0.8178 | 17.0587, 5.2288, 13.5472 | -0.7161 |
| Two-moment ramp | 3.6672, 3.6318, 3.4713 | 21.6083, 3.5176, 17.1814 | 1.5050 |
| Effective capacitance, step source | 7.6604, 5.7913, 6.8948 | 11.0161, 1.3581, 9.9359 | -6.8948 |
| Effective capacitance, fitted ramp | 1.8438, 5.2539, 1.8438 | 19.0513, 2.1367, 15.5539 | -0.8315 |
| Fitted ramp, ramp-driven wire | 1.2058, 2.2025, 1.2058 | 19.1027, 4.9469, 14.9159 | 0.2824 |

### In ngspice

Each annotated net was simulated by ngspice-47 as
[the fitted sources were](#in-ngspice-1), the source of each driver behind
its `Rd` driving the tree of its net, and measured at every receiver: the
delay from the 50 % crossing at the root to that at the receiver, and the
20–80 % transition there. Both edges of every driver with a path are
simulated, which covers both edges at every receiver: the two edges of
`ff1/Q` differ in the start of their source alone, and the clock buffer fits
the same source for both of its edges, which the tests of `chronos::sta`
assert. The errors are `model / ngspice − 1`.

```sh
cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture
cargo test --locked -p chronos --lib the_wired_rc_pipeline_drivers_match
```

| Net | Driven as | To | Driver slew (ps) | Delay: model, ngspice (ps) | Delay error | Slew: model, ngspice (ps) | Slew error |
|---|---|---|---|---|---|---|---|
| `ck` | `ckbuf/Z` rise and fall | `ff1/CK` | 18.9617 | 6.0097, 5.8070 | +3.49 % | 20.0408, 22.5564 | −11.15 % |
| `ck` | `ckbuf/Z` rise and fall | `ff2/CK` | 18.9617 | 9.2213, 9.0125 | +2.32 % | 21.0124, 24.5673 | −14.47 % |
| `tap` | `ff1/Q` rise and fall | `u1/A` | 20.3966 | 7.3702, 7.0331 | +4.79 % | 21.9354, 25.2243 | −13.04 % |
| `tap` | `ff1/Q` rise and fall | `tap` (port) | 20.3966 | 10.9938, 10.7485 | +2.28 % | 23.2469, 27.7010 | −16.08 % |
| `n1` | `u1/ZN` rise | `ff2/D` | 17.8353 | 7.2379, 7.0719 | +2.35 % | 18.9821, 21.5864 | −12.06 % |
| `n1` | `u1/ZN` fall | `ff2/D` | 18.6965 | 7.2659, 7.1347 | +1.84 % | 19.7723, 21.2129 | −6.79 % |

Behind the fitted sources the wire delays are 1.8 to 4.8 % high and the
slews at the receivers 6.8 to 16.1 % low, where [the ramp model](#in-ngspice)
behind an ideal ramp of a driver's slew was within 2 % in both. The
difference is the root: the fitted source is a ramp behind `Rd` into a pi
whose capacitance is mostly far, and the waveform at the root of the real
tree is not a linear edge. Its 20–80 % transition is the stated slew, within
0.58 %, but it has a tail that a linear edge has not, and the loads see the
tail. The oracle's slews at the same receivers are 7.7 to 13.9 % below the
simulation's. The measurements were made with ngspice-47 on an x86-64 Intel
Xeon Platinum 8488C. The tests check the analysis against the derivation
above within 1e-4 ps and a fresh simulation against the recorded values
within a fiftieth, and keep the delay error within 5 % and the slew error
within 17 %, so that a change on either side fails them.

#### The trunk-dominated tree behind a fitted driver

[The trunk-dominated tree of the ramp model](#in-ngspice) was simulated
behind two fitted drivers: the buffer of this fixture, with a delay table
of `14 + 0.3 s + 0.6 c` and a transition table of `10 + 0.2 s + 0.5 c` ps,
driven from a port of 20 ps; and the same delay table with a slower
transition table, `20 + 0.3 s + 0.8 c`. Each was solved for the tree by the
analysis, with the loads of no capacitance, and its fitted source simulated
behind its `Rd` at the root of the tree.

```sh
cargo test -p chronos --lib ngspice_drives_a_trunk -- --nocapture
```

| Driver | Source: `Tr`, `t0`, `Rd` | Loads: `Cd`, `Cs` | At the root: delay, slew (model, ngspice) |
|---|---|---|---|
| The fixture buffer | a step at 20.0000 ps behind 0.8656 kΩ | 1.5745, 30.4729 | 20.9447, 20.3352 (+3.00 %); 29.2365, 36.7003 (−20.34 %) |
| The slower table | a ramp of 65.9351 ps from −16.4527 ps behind 0.8656 kΩ | 14.3710, 33.6867 | 28.6226, 28.6335 (−0.04 %); 52.9494, 52.9923 (−0.08 %) |

The fixture buffer fits a **step**: a step into the lumped `Cs` of 30.5 fF
behind 0.87 kΩ takes 36.6 ps between 20 % and 80 %, longer than the 29.2 ps
its table states there, so no ramp fits. Its root jumps, and the linear edge
of the stated slew stands badly for it. The ramp of the slower table starts
before zero, so the deck moves the source 16.4527 ps later. The test subtracts
that shift from the measured root crossing to compare the cell delays in
the model's original time reference. The wire delays are measured from the
root crossing, and the slews are measured between threshold crossings.
With the slower table, the pi model agrees with the simulated tree at its
root within 0.04 % in delay and 0.09 % in transition.

| Driver | Load | Delay: model, ngspice, Elmore (ps) | Delay error | Slew 20–80 %: model, ngspice (ps) | Slew error |
|---|---|---|---|---|---|
| Step | `n1` | 13.8420, 20.7441, 20.8000 | −33.27 % | 51.0737, 73.3450 | −30.37 % |
| Step | `n3` | 28.8720, 41.6977, 37.9000 | −30.76 % | 57.0044, 82.8247 | −31.17 % |
| Step | `n5` | 32.8383, 45.7230, 41.8000 | −28.18 % | 57.2297, 82.8598 | −30.93 % |
| Ramp | `n1` | 17.3774, 15.8589, 20.8000 | +9.58 % | 65.1619, 80.4477 | −19.00 % |
| Ramp | `n3` | 32.9601, 32.9178, 37.9000 | +0.13 % | 69.7330, 87.4524 | −20.26 % |
| Ramp | `n5` | 36.8773, 36.9384, 41.8000 | −0.17 % | 69.9116, 87.6909 | −20.27 % |

Behind a ramp-fitted driver the delays at the ends of the stub and of the
branch are within 0.2 % of ngspice, `n1` next to the driver is 9.6 % high,
and the slews at all three loads are 19 to 20 % low: the root has no
capacitance of its own in this tree, and its waveform is the ramp divided
by the tree's impedance, with a tail again. Behind the step-fitted driver
the model is 28 to 33 % low at every load, in delay and in slew alike, and
the near-driver load is no worse than the others: the whole wire is timed
from an edge the root does not have. The Elmore delay is within 0.3 % at
`n1` behind the step and 9 % low at its ends, and 13 to 31 % high behind
the ramp. The test keeps each error within the bound it records: for the
step source 34 % in delay and 32 % in slew at every load, and for the ramp
0.5 % in delay at the ends, 10 % at `n1` and 21 % in slew.

### What this says about the default

Elmore stays the default.

| Model | Widest arrival difference (ps) | Widest slew difference (ps) | Worst slack: oracle less model (ps) |
|---|---:|---:|---:|
| Elmore | 4.2899 | 7.1494 | 0.3759 |
| Two-moment step | 1.1927 | 1.9206 | -0.7161 |
| Two-moment ramp | 3.6672 | 3.6318 | 1.5050 |
| Effective capacitance, step source | 7.6604 | 5.7913 | -6.8948 |
| Effective capacitance, fitted ramp | 1.8438 | 5.2539 | -0.8315 |
| Fitted ramp, ramp-driven wire | 1.2058 | 2.2025 | 0.2824 |

Against the default calculator of the oracle the new model is the nearest
of the six in slack, 0.2824 ps at the endpoint that fails and on the
pessimistic side, and within 1.2058 ps in arrival and 2.2025 ps in slew,
where the step model is 0.0131 ps nearer in arrival and 0.2819 ps in slew,
and 0.7161 ps from the oracle in slack, on the optimistic side. That is the
case for it, and it is a case against a reference, not against the circuit:
against ngspice the wire behind the fitted sources is 1.8 to 4.8 % high in
delay and 6.8 to 16.1 % low in slew on the wires of this fixture, and on
the trunk-dominated tree it is 19 to 20 % low in slew behind a ramp-fitted
driver and 28 to 33 % low in delay and in slew behind one that fits a step,
which the fixture buffer does. The fitted solve iterates and falls back to
the total load where its tables give it no fixed point. Elmore is
`lumped_cap` plus the wire delays to 1e-4, needs no iteration, and is on
the pessimistic side of the oracle where the step model, the nearest in
arrival, is 0.72 ps optimistic at `ff2/D`. What the new model adds is the
slews at the receivers, which Elmore hands on unchanged: a refinement to
select where the slew behind a wire matters, not a default to change to.
