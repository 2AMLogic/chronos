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

## What checks these numbers

`chronos-harness/tests/spef_sta.rs` analyzes the fixture with
`chronos::sta::analyze_with_spef` and compares the loads, wire delays,
arrivals, required times and slacks above within 1e-4 ps and 1e-4 fF, and
once more under the two-moment wire model, under the ramp model and under
the effective-capacitance model against their derivations below.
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
fails if either side moves, for the Elmore model, the two-moment one and
[the ramp one](#the-ramp-model).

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
10.2664 and 6.9553 ps) are within 0.6 ps of the ramp model's. Its arrivals
are not nearer for it: it switches a driver sooner than its table gives at
the total capacitance of the net, which no model of this analysis does, and
the shorter wires of the step model offset part of that.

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
- The driver is a voltage step behind a resistance `Rd`, the slope of its
  delay table along the load axis, in ps per fF, which is kilohms. The delay
  table is read at the lumped capacitance whose step response behind `Rd`
  crosses 50 % when the root of `Rd` and the pi does, `Ceff_d = t50 / (Rd ln 2)`;
  the transition table at the one that takes the same time as that response
  between 20 % and 80 %, `Ceff_s = (t80 − t20) / (Rd ln 4)`, which can exceed
  the total (J. Qian, S. Pullela and L. Pillage, “Modeling the ‘effective
  capacitance’ for the RC interconnect of CMOS gates”, IEEE Trans.
  Computer-Aided Design 13(12), 1526–1535, 1994; F. Dartu, N. Menezes,
  J. Qian and L. T. Pillage, “A gate-delay model for high-speed CMOS
  circuits”, Proc. DAC, 1994, pp. 576–580).
- `Rd` is read at the effective load, so the load is a fixed point; the
  tables here are linear, and the iteration ends in its second round. Where
  the model gives no answer the net is timed at its total capacitance. The
  model, the iteration and the failure policy are documented in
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

| Net | Driver edge | `Rd` (ps/fF) | `t20` | `t50` | `t80` | `Ceff_d` (fF) | `Ceff_s` (fF) |
|---|---|---|---|---|---|---|---|
| `ck` | `ckbuf/Z` | 0.6 | 0.1179 | 0.4570 | 6.9662 | 1.0987 | 8.2334 |
| `tap` | `ff1/Q` | 0.6 | 0.1499 | 0.5937 | 9.1108 | 1.4275 | 10.7733 |
| `n1` | `u1/ZN` rise | 0.8 | 0.0370 | 0.1528 | 6.6430 | 0.2755 | 5.9565 |
| `n1` | `u1/ZN` fall | 0.6 | 0.0272 | 0.1021 | 4.2087 | 0.2454 | 5.0272 |

The delay sees a small fraction of each net, 5 to 15 %, and the transition
more than all of it: the far capacitance charges through the resistance and
stretches the tail of the response.

### Derivation

`ckbuf` reads its delay table at 1.0987 fF, `14 + 0.30 · 20 + 0.6 · 1.0987 =
20.6592` ps, and its transition table at 8.2334 fF, `10 + 0.20 · 20 +
0.5 · 8.2334 = 18.1167` ps.

| Clock pin | Arrival (ps) | Slew (ps) |
|---|---|---|
| `ff1/CK` | 20.6592 + 6.25 = 26.9092 | 18.1167 |
| `ff2/CK` | 20.6592 + 9.75 = 30.4092 | 18.1167 |

| Cell | Slew at its input (ps) | Delay load (fF) | Transition load (fF) | `cell_rise` (ps) | `cell_fall` (ps) | Output transition (ps) |
|---|---|---|---|---|---|---|
| `ff1` | 18.1167 | 1.4275 | 10.7733 | 25 + 0.30 · 18.1167 + 0.6 · 1.4275 = 31.2915 | 22 + 0.30 · 18.1167 + 0.6 · 1.4275 = 28.2915 | 10 + 0.20 · 18.1167 + 0.5 · 10.7733 = 19.0100 |
| `u1` | 19.0100 | 0.2755 rise, 0.2454 fall | 5.9565 rise, 5.0272 fall | 20 + 0.40 · 19.0100 + 0.8 · 0.2755 = 27.8244 | 15 + 0.30 · 19.0100 + 0.6 · 0.2454 = 20.8502 | 16.7802 rise, 16.3156 fall |
| `ff2` | 18.1167 | 12.0 (lumped) | 12.0 | 25 + 0.30 · 18.1167 + 0.6 · 12 = 37.6350 | 34.6350 | 19.6233 |

| Pin | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `ff1/Q` | 26.9092 + 31.2915 = 58.2008 | 26.9092 + 28.2915 = 55.2008 |
| `u1/A` | 58.2008 + 7.75 = 65.9508 | 55.2008 + 7.75 = 62.9508 |
| `tap` (port) | 58.2008 + 11.75 = 69.9508 | 55.2008 + 11.75 = 66.9508 |
| `u1/ZN` | 62.9508 + 27.8244 = 90.7751 | 65.9508 + 20.8502 = 86.8010 |
| `ff2/D` | 90.7751 + 7.5 = 98.2751 | 86.8010 + 7.5 = 94.3010 |

`dout` rises at 30.4092 + 37.6350 = 68.0442 ps and falls at
30.4092 + 34.6350 = 65.0442 ps.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 40.0 (from `din`, rise) | setup rise 13.0 | 80 + 26.9092 − 13.0 = 93.9092 | **53.9092** (MET) |
| `ff1/D` | min | 40.0 | hold rise 5.0 | 26.9092 + 5.0 = 31.9092 | **8.0908** (MET) |
| `ff2/D` | max | 98.2751 (rise) | setup rise 8 + 0.25 · 16.7802 = 12.1951 | 80 + 30.4092 − 12.1951 = 98.2142 | **-0.0609** (VIOLATED) |
| `ff2/D` | min | 94.3010 (fall) | hold fall 2 + 0.10 · 16.3156 = 3.6316 | 30.4092 + 3.6316 = 34.0408 | **60.2602** (MET) |
| `dout` | max | 68.0442 (rise) | output delay 5 | 80 − 5 = 75.0 | **6.9558** (MET) |
| `dout` | min | 65.0442 (fall) | output delay 2 | 0 − 2 = −2.0 | **67.0442** (MET) |
| `tap` | max | 69.9508 (rise) | output delay 5 | 80 − 5 = 75.0 | **5.0492** (MET) |
| `tap` | min | 66.9508 (fall) | output delay 2 | 0 − 2 = −2.0 | **68.9508** (MET) |

The worst negative slack is -0.0609 ps and the total is the same.

Against the Elmore model the three drivers of an annotated net switch
3.4956 to 4.7335 ps sooner (`ckbuf/Z` after 20.6592 ps instead of 24.5,
`ff1/Q` falls after 28.2915 instead of 33.025, `u1/ZN` rises after 27.8244
instead of 31.32), with transitions 0.16 to 0.71 ps slower, since the
transition table is read above the total. `tap` now meets, by 5.0492 ps
instead of failing by 3.525 ps, and `ff2/D` fails by 0.0609 ps instead of
8.135 ps: its data path is 12.07 ps shorter and its capture path 3.84 ps,
and its setup time is 0.1551 ps longer.

`chronos-harness/tests/spef_sta.rs` compares the analysis under this model
with the tables above within 1e-4 ps and 1e-4 fF, checks that the back-
annotation states the same cell delays as the paths, and records the
differences from the two oracle reports that follow.

### Beside both oracle reports

Oracle less this model, in ps, with `dmp_ceff_elmore`:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | 2.9026 | 0 | 2.9026 |
| `dout` | max | 2.9026 | 0 | -2.9026 |
| `ff1/D` | min | 0 | 2.2867 | -2.2867 |
| `ff1/D` | max | 0 | 2.2867 | 2.2867 |
| `ff2/D` | min | 7.6119 | 1.9141 | 5.6978 |
| `ff2/D` | max | 8.5110 | 0.8128 | -7.6982 |
| `tap` | min | 4.2843 | 0 | 4.2843 |
| `tap` | max | 4.2843 | 0 | -4.2843 |

And with `lumped_cap`, which shares the loads and the cell delays of the
Elmore model and has no wire delay:

| Endpoint | Analysis | Arrival | Required time | Slack |
|---|---|---|---|---|
| `dout` | min | -6.0192 | 0 | -6.0192 |
| `dout` | max | -6.0192 | 0 | 6.0192 |
| `ff1/D` | min | 0 | -2.4092 | 2.4092 |
| `ff1/D` | max | 0 | -2.4092 | -2.4092 |
| `ff2/D` | min | -10.2860 | -5.9248 | -4.3612 |
| `ff2/D` | max | -9.4301 | -5.7542 | 3.6759 |
| `tap` | min | -9.4258 | 0 | -9.4258 |
| `tap` | max | -9.4258 | 0 | 9.4258 |

The eight paths have the same pins on the same edges in all three reports,
so every pin can be compared; nothing prevents it. Oracle
`dmp_ceff_elmore` less this model at each pin of the two paths to `ff2/D`,
each with its launch network first and its capture network last. The latest:

| Pin | Edge | Arrival | Delay | Slew |
|---|---|---|---|---|
| `clk` | rise | 0 | 0 | 0 |
| `ckbuf/A` | rise | 0 | 0 | 0 |
| `ckbuf/Z` | rise | 2.5961 | 2.5961 | -0.3330 |
| `ff1/CK` | rise | 2.2867 | -0.3094 | 1.4388 |
| `ff1/Q` | fall | 5.7678 | 3.4813 | -0.5206 |
| `u1/A` | fall | 5.2356 | -0.5322 | 2.7009 |
| `u1/ZN` | rise | 9.0556 | 3.8199 | 0.3913 |
| `ff2/D` | rise | 8.5110 | -0.5447 | 3.1532 |
| `clk` (capture) | rise | 0 | 0 | 0 |
| `ckbuf/A` (capture) | rise | 0 | 0 | 0 |
| `ckbuf/Z` (capture) | rise | 2.5961 | 2.5961 | -0.3330 |
| `ff2/CK` (capture) | rise | 1.6011 | -0.9950 | 4.3382 |

The earliest:

| Pin | Edge | Arrival | Delay | Slew |
|---|---|---|---|---|
| `clk` | rise | 0 | 0 | 0 |
| `ckbuf/A` | rise | 0 | 0 | 0 |
| `ckbuf/Z` | rise | 2.5961 | 2.5961 | -0.3330 |
| `ff1/CK` | rise | 2.2867 | -0.3094 | 1.4388 |
| `ff1/Q` | rise | 5.7679 | 3.4813 | -0.5206 |
| `u1/A` | rise | 5.2356 | -0.5322 | 2.7009 |
| `u1/ZN` | fall | 8.1426 | 2.9069 | 0.6750 |
| `ff2/D` | fall | 7.6119 | -0.5307 | 3.1297 |
| `clk` (capture) | rise | 0 | 0 | 0 |
| `ckbuf/A` (capture) | rise | 0 | 0 | 0 |
| `ckbuf/Z` (capture) | rise | 2.5961 | 2.5961 | -0.3330 |
| `ff2/CK` (capture) | rise | 1.6011 | -0.9950 | 4.3382 |

The subtraction order is oracle less model, and the tolerance of every
recorded number is 1e-4 ps: `cargo test --locked -p chronos-harness --test
spef_sta`.

| Model | Widest arrival difference (ps) | Worst slack: oracle less model (ps) |
|---|---|---|
| Elmore | 4.2899 | 0.3759 |
| Step | 1.1927 | -0.7161 |
| Ramp | 3.6672 | 1.5050 |
| Effective capacitance | 8.5110 | -7.6982 |

### What this says about the step source

The model has the cause of the oracle's driver delays, and more of it than
the oracle has: `ckbuf/Z` switches after 20.6592 ps where the oracle has
23.2553 and the tables give 24.5 at the whole net, and the two data drivers
alike. Its source switches as a step, which leaves out the transition the
driver would have into a small load. These drivers switch slowly against
their nets, `Rd · C · ln 2` being about 3 ps against transitions of 18 to
20 ps, and a driver that switches slowly sees more of its net than a step
does. The wires are the Elmore delays, as under the default model, 0.31 to
1.48 ps longer than the oracle's, and the transitions at the five receivers
are 1.44 to 6.44 ps below the oracle's, where the default model passed on
slews 1.81 to 7.15 ps above them.

So, against the default calculator of the oracle, the model is farther from
it in arrival than any model above, by 8.5110 ps at `ff2/D`, and the worst
slack is 7.6982 ps apart where the Elmore model was 0.3759 ps from it. A
source with the transition of the driver, as Dartu et al. model it, is the
next refinement; until it is weighed, Elmore stays the default.
