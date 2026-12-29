# clock_tree

A design of the harness's own, for `../../../tests/clock_tree_sta.rs`: a
register-to-register design on a branching propagated clock, through
`chronos::sta` against OpenSTA 3.1.0. Every table of
`fixtures/chronos_test_stdcells.lib` is linear, so every number below is
derived by hand; every number is arbitrary. MIT licensed, like the rest of
the repository.

```
clk --> ckroot --> c0 -+-> ckA --> cA --> ff_a/CK
                       +-> ckB --> cB --> ff_b/CK    ckB inverts
                       +-> ckC --> cC --> ff_c/CK, ff_e/CK, ff_r/CK
clk2 --> ckD ------> cD ------> ff_d/CK

ff_a/Q --> ua --> ua2 --> ua3 -+
                               +-> um --> ff_c/D        din --> ff_a/D, ff_b/D, ff_r/D
ff_b/Q --> ub ----------------+

ff_d/Q --> ud --> ff_e/D                   ff_c/Q --> dout
ff_a/Q --> ur --> ff_r/RN
```

The question the design answers is what a check between two registers is
to make of the clock network its launch and capture paths share. A setup
check reads the launch clock late and the capture clock early, so on the
common part of the two paths the early and the late arrival are both
counted, once against the data and once for the capture: a pessimism no
edge of a real clock has, since one edge reaches the last common pin at
one time. The time given back, the clock reconvergence pessimism, is the
difference of the late and the early arrival at that pin. Here the
difference comes from the source latency of `clk`, which
[clock_tree.sdc](clock_tree.sdc) states 8 ps early and 12 ps late on its
rising edge and 8 ps on its falling edge; `clk2` states 8 ps on either
edge.

## Constraints ([clock_tree.sdc](clock_tree.sdc))

| Constraint | Value |
|---|---|
| `clk` | on port `clk`, period 100 ps, waveform 0 / 50 ps, propagated; source latency 8 / 12 ps on the rising edge, 8 ps on the falling edge |
| `clk2` | on port `clk2`, period 100 ps, waveform 0 / 50 ps, propagated; source latency 8 ps |
| `clk` | setup uncertainty 5 ps, hold uncertainty 7 ps |
| `clk`, `clk2`, `din` | transition 20 ps |
| `din` | input delay 50 ps after `clk` |
| `cA`, `cB`, `cC`, `cD` | wire load 3 fF, 3 fF, 9 fF, 3 fF |
| `qa`, `na`, `na2`, `na3` | wire load 6 fF, 2 fF, 2 fF, 10 fF |
| `db`, `db1`, `dc`, `nr`, `qd`, `nd` | wire load 2 fF each |
| `dout` | pin load 10 fF, wire load 2 fF |
| `dout` | output delay 10 ps (max), 20 ps (min) against `clk` |

The pin capacitances are 2.0 fF at `A` of `BUF`, `INV` and `NAND2`, at
`B` of `NAND2`, at `D` of `DFF` and `DFFRN` and at `RN` of `DFFRN`, and
1.5 fF at `CK` of either flip-flop.

## Derivation

### Clock tree

The `clk` port arrives at 0 ps of every period with a 20 ps transition, and
`clk2` likewise. A `BUF` delays by `14 + 0.30 s + 0.6 c`, an `INV` by
`20 + 0.40 s + 0.8 c` to a rising and `15 + 0.30 s + 0.6 c` to a falling
output, and every output transitions in `10 + 0.20 s + 0.5 c`, for an
input transition `s` and a load `c`.

| Driver | Load (fF) | Delay (ps) | Transition (ps) |
|---|---|---|---|
| `ckroot` | 2 + 2 + 2 = 6.0 | 23.6 | 17.0 |
| `ckA` | 1.5 + 3.0 = 4.5 | 21.8 | 15.65 |
| `ckB` | 1.5 + 3.0 = 4.5 | 30.4 | 15.65 |
| `ckC` | 3 * 1.5 + 9.0 = 13.5 | 27.2 | 20.15 |
| `ckD` | 1.5 + 3.0 = 4.5 | 22.7 | 16.25 |

At `c0`, the last pin the branches share, the clock arrives at 8 + 23.6
= 31.6 ps early and 12 + 23.6 = 35.6 ps late on the rising edge of `clk`,
and at 31.6 ps on its falling edge, early and late alike. So the rising
edge has 4 ps to give back at `c0` and the falling edge nothing.

| Clock pin | Early (ps) | Late (ps) |
|---|---|---|
| `ff_a/CK`, on the rising edge | 8 + 23.6 + 21.8 = 53.4 | 12 + 23.6 + 21.8 = 57.4 |
| `ff_c/CK`, `ff_e/CK`, `ff_r/CK`, on the rising edge | 58.8 | 62.8 |
| `ff_d/CK`, on the rising edge of `clk2` | 30.7 | 30.7 |
| `ff_b/CK`, on the falling edge of `clk` at 50 ps | 50 + 8 + 23.6 + 30.4 = 112.0 | 112.0 |

### The credit of each check

| Path | Launch edge at `c0` | Capture edge at `c0` | Credit (ps) |
|---|---|---|---|
| `ff_a` to `ff_c` | rising | rising | min(4, 4) = 4 |
| `ff_b` to `ff_c` | falling | rising | min(0, 4) = 0 |
| `ff_a` to `ff_r/RN` | rising | rising | 4 |
| `ff_d` to `ff_e` | no common pin: `clk2` and `clk` | | 0 |
| `din` to a register, `ff_c` to `dout` | a clock network on one side alone | | 0 |

A setup check adds the credit to its required time and a hold, a removal
check takes it off. The credit is the lesser of what the launch path and
the capture path each find at the common pin on their own edge, so that
nothing is given back that either path does not pay in common: the
variants below turn this on each edge in turn. OpenSTA 3.1.0 computes the
same credit on the same rule, as the captures next to this file show.

### The data paths to `ff_c/D`

`ff_a/Q` rises `35.695` ps after its clock (`25 + 0.30 * 15.65 + 0.6 *
10.0`) and falls `32.695` ps after it; the chain of `ua`, `ua2` and `ua3`
delays a falling edge by 22.839, 21.0878 and 25.7376 ps and a rising one
by 30.452, 21.0878 and 25.7376 ps; `um` then delays by 20.1075 ps to a
rising output from `A` and by 15.7563 ps to a falling one. The latest
arrival from `ff_a` is the rising one, at 57.4 + 35.695 + 22.839 +
21.0878 + 25.7376 + 20.1075 = 182.8669 ps; the earliest is the rising one
as well, at 53.4 + 35.695 + ... = 178.8669 ps, 0.5681 ps before the
falling one at 179.1286 ps.

`ff_b/Q` falls `29.095` ps after its clock and rises `32.095` ps after it,
`ub` delays by 20.939 ps and `um` by 18.9078 ps to a rising output from
`B` and by 14.7565 ps to a falling one. The latest arrival from `ff_b` is
the rising one, at 112 + 29.095 + 20.939 + 18.9078 = 180.9418 ps; the
earliest is the falling one, at 112 + 32.095 + 20.939 + 14.7565 =
179.7905 ps.

The transition at `ff_c/D` is 15.805 ps at the latest and 15.0052 ps at
the earliest, the worst over the two paths, so the setup times are
`8 + 0.25 * 15.805 = 11.9513` ps on the rising edge and `6 + 0.20 *
15.805 = 9.161` ps on the falling one, and the hold times `3 + 0.10 *
15.0052 = 4.5005` ps and `3.5005` ps.

| Path to `ff_c/D` | Arrival (ps) | Required time (ps) | Slack before the credit (ps) | Slack (ps) |
|---|---|---|---|---|
| `ff_a`, setup | 182.8669 | 158.8 − 5 + 4 − 11.9513 = 145.8487 | **−41.0181** | −37.0181 |
| `ff_b`, setup | 180.9418 | 158.8 − 5 + 0 − 11.9513 = 141.8488 | −39.0931 | **−39.0931** |
| `ff_a`, hold | 178.8669 | 62.8 + 7 − 4 + 4.5005 = 70.3005 | 104.5664 | 108.5664 |
| `ff_b`, hold | 179.7905 | 62.8 + 7 + 0 + 3.5005 = 73.3005 | 106.49 | **106.49** |

The setup check is captured at 100 + 8 + 23.6 + 27.2 = 158.8 ps, the
early edge a period later, and the hold check at 12 + 23.6 + 27.2 = 62.8
ps, the late edge of the cycle the data left in. The falling data of
`ff_a` reaches `ff_c/D` at 183.1286 ps late with a setup slack of
−34.4896 ps, and the rising data of `ff_b` gives the hold slack of
106.6413 ps; the rising edge is the worse one for each register under each
analysis.

Before the credit the path from `ff_a` is the worst setup path to
`ff_c/D` and the path from `ff_b` the worst hold path after it: the
credit moves the slack of the first by 4 ps and leaves the second alone.
The worst path is chosen after the credit, so `ff_b` is reported under
both analyses. Without the credit, `ff_a` would be reported under `Max`
with a slack of −41.0181 ps, and `ff_a` under `Min` with 104.5664 ps.

### The other checks

`ur` delays the rising release of the reset by 30.452 ps and its falling
assertion by 22.839 ps, with a 15.626 ps transition at `ff_r/RN`. The
recovery time is `9 + 0.20 * 15.626 + 0.05 * 20.15 = 13.1327` ps and the
removal time `4 + 0.10 * 15.626 + 0.05 * 20.15 = 6.5701` ps.

| Endpoint | Analysis | Arrival (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|
| `ff_r/RN` | max | 57.4 + 32.695 + 30.452 = 120.547 | 158.8 − 5 + 4 − 13.1327 = 144.6673 | **24.1203** (MET) |
| `ff_r/RN` | min | 53.4 + 35.695 + 22.839 = 111.934 | 62.8 + 7 − 4 + 6.5701 = 72.3701 | **39.5639** (MET) |

The recovery check, timed like a setup check, gets the 4 ps; the removal
check, timed like a hold check, gets it taken off.

`ff_d/Q` rises 32.275 ps after its clock and falls 29.275 ps after it,
and `ud` delays by 20.975 ps with a 15.05 ps transition: `ff_e/D` is
reached at 83.95 ps late and 80.95 ps early. Captured from `clk` but
launched from `clk2`, nothing is given back: the setup slack is 158.8 −
5 − (8 + 0.25 * 15.05) − 83.95 = 58.0875 ps and the hold slack 80.95 −
(62.8 + 7 + 2 + 0.10 * 15.05) = 7.645 ps.

`ff_c/Q` rises 38.245 ps and falls 35.245 ps after its clock of 20.15 ps:
`dout` arrives at 101.045 ps late and 94.045 ps early, against 100 + 8 −
5 − 10 = 93 ps and 12 + 7 − 20 = −1 ps: slacks of −8.045 ps and 95.045 ps.

`din` arrives 50 ps after its clock, 62 ps late and 58 ps early, and
nothing is given back on an input path. Against `ff_a`, whose clock has
no uncertainty of its own to add, the slack is 100 + 53.4 − 5 − 13 − 62 =
73.4 ps under `Max` and 58 − (57.4 + 7 + 5) = −11.4 ps under `Min`;
against `ff_r`, 78.8 ps and −16.8 ps. `ff_b` captures on the rising edge
of `ckB/ZN` at 50 + 8 + 23.6 + 30.4 = 112 ps, the clock `clk` of
OpenSTA's report names `clk'`: against it the slack is 112 − 5 − 13 − 62 =
32 ps under `Max`, and 58 − (12 + 7 + 5) = 34 ps under `Min`, the hold
check against the edge of the cycle before, at 50 − 100 + 8 + 23.6 + 30.4
= 12 ps. `ff_d` is captured by `clk2`, which states no uncertainty:
100 + 30.7 − 13 − 62 = 55.7 ps under `Max` and 58 − (30.7 + 5) = 22.3 ps
under `Min`.

The design fails its setup check at `ff_c/D` and `dout` and its hold
checks from `din`, so the worst negative slack is −39.0931 ps and the
total −39.0931 − 8.045 − 11.4 − 16.8 = −75.3381 ps.

## Variants

Three more constraint files state the source latency of the two edges of
`clk` so that the credit of a check whose edges differ at `c0` is read on
each edge in turn. Everything else is as above.

| File | Rising edge early / late | Falling edge early / late | Credit `ff_a` to `ff_c` | Credit `ff_b` to `ff_c` |
|---|---|---|---|---|
| [clock_tree.sdc](clock_tree.sdc) | 8 / 12 | 8 / 8 | 4 | 0 |
| [clock_tree.both_edges.sdc](clock_tree.both_edges.sdc) | 8 / 12 | 8 / 12 | 4 | 4 |
| [clock_tree.rise_5_fall_2.sdc](clock_tree.rise_5_fall_2.sdc) | 8 / 13 | 8 / 10 | 5 | 2 |
| [clock_tree.rise_2_fall_5.sdc](clock_tree.rise_2_fall_5.sdc) | 8 / 10 | 8 / 13 | 2 | 2 |

The last two tell the rule apart from its two neighbours: `ff_b` to
`ff_c` is given the lesser of 5 and 2, not the 5 of its own launch edge
nor the 2 of the capture edge alone. In `rise_5_fall_2` the falling edge
has 2 ps and the rising 5 ps, and the check from `ff_b` gets 2; in
`rise_2_fall_5` the falling edge has 5 ps, and the check from `ff_b` still
gets 2.

`clock_tree.derated.sdc` is `clock_tree.sdc` with `set_timing_derate` of
1.2 late and 0.9 early on the cells. The arrivals the credit is read from
are the derated ones, so the common part of the clock network pays apart
early from late beyond the source latency, and both `chronos::sta` and the
captured report give the whole difference back.
`clock_tree.instance_derated.sdc` adds factors of their own on the shared
buffer `ckroot` and on the library checks.

## The captures

`clock_tree.txt` and `clock_tree.<variant>.txt` are what OpenSTA 3.1.0
printed for each file, taken with the `sta` executable of OpenSTA 3.1.0 as
the OpenROAD build ships it (`openroad/orfs`
`sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`),
run as an external program in a container:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top clock_tree --lib fixtures/chronos_test_stdcells.lib \
  --verilog chronos-harness/tests/data/opensta/clock_tree/clock_tree.v \
  --sdc chronos-harness/tests/data/opensta/clock_tree/clock_tree.sdc --raw
```

`clock_tree.<variant>.txt` is the same run with the variant's file in
place of `clock_tree.sdc`. Each states its credit in a `clock
reconvergence pessimism` row with the sign of its analysis, which the
adapter reads as an adjustment.

**The name of the inverted clock.** OpenSTA names the clock behind `ckB`
`clk'`, a clock of its own derived from the falling edge of `clk`, and
heads the paths of `ff_b` with it; its `Path Group` and the capture clock
of every path stay `clk`. `chronos::sta` has no derived clocks and times
`ff_b` on the falling edge of `clk` directly, so its reports name `clk`
throughout. The two agree on every time; the test compares the reports
with the oracle's `clk'` read as `clk`. The source latency of `clk'` is
that of the falling edge of `clk`, as the captures show, which is what
the rule of the lesser credit above reads at `c0`.

**Clock origin.** The path from `ff_b` to `ff_c` shares the source of
`clk'` and `clk`. The path from `ff_d` on `clk2` to `ff_e` on `clk`
has independent sources and zero credit. An OpenSTA probe with a propagated
`create_generated_clock` on `cA` gave the path from `ff_a` to `ff_r`
the same 4 ps. Chronos supports inversion on a propagated clock.

## Mux and latch regressions

Each row is the worst path to `capture/D` in OpenSTA 3.1.0. The tests
check these slacks in ps at the endpoint and its driving pin. When the
oracle is installed, they also compare its arrival and required times.

| Netlist and SDC | Setup slack | Hold slack | Controlling setup event |
|---|---:|---:|---|
| `mux_launch` | −7.1625 | 39.2800 | B reaches the same launch CK as A. B has the worse slack after A receives its 20 ps credit. |
| `mux_shared` | −2.3750 | 4.4400 | A launches and B captures through the same mux output. Both source latencies are independent. |
| `open_latch` | −4.2500 | 57.9000 | Input data arrives at 35 ps. The open latch and buffer add 61 ps, against a 91.75 ps requirement. |
| `open_latch.v`, `latch_opening.sdc` | 25.7500 | 57.9000 | Input data arrives at 5 ps between the 0 ps and 20 ps openings. Once the opening receives its credit, data controls setup. |

In the latch design a second path starts at a flip-flop. The data passes
through `latch2/D` while the latch is open. At `reg_capture/D` OpenSTA
reports 109.60 ps arrival, 91.75 ps required and −17.85 ps slack. The
upstream flip-flop and the capture flip-flop share a clock. The intervening
latch starts a new setup path on its data arrival.

Run the comparison from the repository root with the pinned oracle.

```sh
OPENSTA_BIN=/path/to/sta cargo test -p chronos-harness --test clock_tree_sta
```
