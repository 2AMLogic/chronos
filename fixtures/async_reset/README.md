# async_reset

```
clk --> ckbuf --> clk1 --> ff1/CK
rn  --> rnbuf --> rn1  --> ff1/RN        din --> ff1/D
                                         ff1/Q --> dout
```

A D flip-flop with an asynchronous reset. `ff1` captures `din` and drives
`dout`; its reset pin `RN` is driven from the port `rn` through a buffer of
its own, and its clock comes through a buffer, so every check is made against
the clock edge as it reaches the flop. Cells are from
[`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib): `DFFRN`, the
`DFF` with a reset pin.

The reset is released late and asserted early, on purpose: the recovery check
fails on the late release and the removal check on the early assertion.

## Constraints ([async_reset.sdc](async_reset.sdc))

| Constraint | Value |
|---|---|
| Clock | `clk` on port `clk`, period 100 ps, waveform 0 / 50 ps, propagated |
| `clk`, `rn`, `din` | transition 20 ps |
| `din` | input delay 50 ps |
| `rn` | input delay 90 ps (max), 5 ps (min) |
| `clk1`, `rn1` | wire load 3 fF, 2 fF |
| `dout` | pin load 10 fF, wire load 2 fF |
| `dout` | output delay 10 ps (max), 20 ps (min) |

## Derivation

### Clock tree

The `clk` port arrives at 0 ps with a 20 ps transition.

| Net | Load (fF) | Delay (ps) | Transition (ps) | Arrival (ps) |
|---|---|---|---|---|
| `clk1` | 1.5 + 3.0 = 4.5 | 14 + 0.30 * 20 + 0.6 * 4.5 = 22.7 | 10 + 0.20 * 20 + 0.5 * 4.5 = 16.25 | 22.7 |

The clock edge reaches `ff1/CK` at 22.7 ps, with a 16.25 ps transition.

### Reset path from `rn`

The `rn` port arrives at 90 ps at the latest and at 5 ps at the earliest,
with a 20 ps transition on either edge.

| Net | Load (fF) | Delay (ps) | Transition (ps) |
|---|---|---|---|
| `rn1` | 2.0 + 2.0 = 4.0 | 14 + 0.30 * 20 + 0.6 * 4.0 = 22.4 | 10 + 0.20 * 20 + 0.5 * 4.0 = 16.0 |

So `ff1/RN` is reached at 90 + 22.4 = 112.4 ps at the latest and at
5 + 22.4 = 27.4 ps at the earliest, with a 16 ps transition.

### Data and output paths

`din` reaches `ff1/D` at 50 ps, with its 20 ps transition. `dout` loads
`ff1/Q` with 12.0 fF and its clock transition is 16.25 ps:
`cell_rise = 25 + 0.30 * 16.25 + 0.6 * 12 = 37.075` ps and
`cell_fall = 22 + 0.30 * 16.25 + 0.6 * 12 = 34.075` ps. So `dout` rises at
22.7 + 37.075 = 59.775 ps and falls at 22.7 + 34.075 = 56.775 ps.

### Checks

A recovery check is timed like a setup check: the latest arrival of the edge
that ends the reset against the next clock edge less the recovery time. A
removal check is timed like a hold check: the earliest arrival of the edge
that begins the reset against the same clock edge plus the removal time.

With `rn` the transition at `RN` (16 ps) and `ck` the transition at `CK`
(16.25 ps), the cell gives `recovery rise = 9 + 0.20 rn + 0.05 ck` and
`removal fall = 4 + 0.10 rn + 0.05 ck`.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 50.0 (from `din`, rise) | setup rise 8 + 0.25 * 20 = 13.0 | 100 + 22.7 - 13.0 = 109.7 | **59.7** (MET) |
| `ff1/D` | min | 50.0 | hold rise 3 + 0.10 * 20 = 5.0 | 22.7 + 5.0 = 27.7 | **22.3** (MET) |
| `ff1/RN` | max, recovery | 112.4 (rise) | 9 + 0.20 * 16 + 0.05 * 16.25 = 13.0125 | 100 + 22.7 - 13.0125 = 109.6875 | **-2.7125** (VIOLATED) |
| `ff1/RN` | min, removal | 27.4 (fall) | 4 + 0.10 * 16 + 0.05 * 16.25 = 6.4125 | 22.7 + 6.4125 = 29.1125 | **-1.7125** (VIOLATED) |
| `dout` | max | 59.775 (rise) | output delay 10 | 100 - 10 = 90.0 | **30.225** (MET) |
| `dout` | min | 56.775 (fall) | output delay 20 | 0 - 20 = -20.0 | **76.775** (MET) |

The recovery check reads the rising edge of `RN` and the removal check its
falling edge, the only edges whose tables the cell states. The worst negative
slack is -2.7125 ps and the total negative slack -2.7125 + -1.7125 = **-4.425**
ps.

## Recovery and removal in the library

`RN` is an active-low reset: its rising edge ends the reset and its falling
edge begins it. The cell states `recovery_rising` with a `rise_constraint`
alone and `removal_rising` with a `fall_constraint` alone. Both are checks
against the rising edge of `CK`, which the `timing_type` names, as the setup
and hold checks of `D` are. An edge of `RN` whose check states no table has no
check.

The `ff` group states that `RN` clears the flop (`clear : "RN'"`). The cell
states no `clear` arc from `RN` to `Q`, no timing group of `timing_type :
clear`, and the analysis propagates nothing along one: the value of `Q` while
the reset is asserted, and the delay from `RN` to `Q`, are outside these
checks.

## Comparison with OpenSTA

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- async_reset --raw
```

The oracle, OpenSTA 3.1.0, reports the two checks of `RN` in a path group of
their own, `asynchronous`, as `library recovery time` and `library removal
time`. At the library's one operating condition `chronos::sta` agrees with
it on every path of the fixture, within 0.0001 ps and 0.0001 fF:
`../chronos-harness/tests/combinational_sta.rs` compares the two reports,
with the oracle run live and with its captured text
([`golden.json`](golden.json) is that report,
`../chronos-harness/tests/data/opensta/async_reset.txt` its text).

The SDF file of the analysis ([`golden.sdf`](golden.sdf)) states the two
checks as `RECOVERY (posedge RN) (posedge CK)` and
`REMOVAL (negedge RN) (posedge CK)` entries, one per edge whose table the
cell states. The oracle's `write_sdf` states the same two entries with the
same values, and reads the file back and reports the slacks above
(`../chronos-harness/tests/sdf.rs`).
