# reg_to_reg

```
clk --> ckbuf1 --> clk1 --> ff1/CK      din --> ff1/D
clk --> ckbuf2 --> clk2 --> ff2/CK
ff1/Q --> u1 --> ubuf --> ff2/D         ff2/Q --> dout
```

A two-flop pipeline: `ff1` captures `din`, an inverter and a buffer feed
`ff2`, and `ff2` drives `dout`, which is `din` inverted and delayed by two
clock edges. Two `BUF` cells form the clock tree and drive different loads,
so `ff2` captures 3.6 ps after `ff1` launches. Cells are from
[`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib).

## Constraints ([reg_to_reg.sdc](reg_to_reg.sdc))

| Constraint | Value |
|---|---|
| Clock | `clk` on port `clk`, period 100 ps, waveform 0 / 50 ps, propagated |
| `clk`, `din` | transition 20 ps |
| `din` | input delay 50 ps |
| `clk1`, `clk2` | wire load 3 fF, 9 fF |
| `q1`, `n1`, `n2` | wire load 2 fF, 2 fF, 3 fF |
| `dout` | pin load 10 fF, wire load 2 fF |
| `dout` | output delay 10 ps (max), 20 ps (min) |

## Derivation

### Clock tree

The `clk` port arrives at 0 ps with a 20 ps transition.

| Net | Load (fF) | Delay (ps) | Transition (ps) | Arrival (ps) |
|---|---|---|---|---|
| `clk1` | 1.5 + 3.0 = 4.5 | 14 + 0.30 * 20 + 0.6 * 4.5 = 22.7 | 10 + 0.20 * 20 + 0.5 * 4.5 = 16.25 | 22.7 |
| `clk2` | 1.5 + 9.0 = 10.5 | 14 + 0.30 * 20 + 0.6 * 10.5 = 26.3 | 10 + 0.20 * 20 + 0.5 * 10.5 = 19.25 | 26.3 |

### Data path from `ff1` to `ff2`

```text
DFF   CK -> Q   cell_rise = 25 + 0.30 s + 0.6 c    cell_fall = 22 + 0.30 s + 0.6 c
INV   cell_rise = 20 + 0.40 s + 0.8 c              cell_fall = 15 + 0.30 s + 0.6 c
BUF   delay     = 14 + 0.30 s + 0.6 c
all   output transition = 10 + 0.20 s + 0.5 c
```

| Net | Load (fF) | s (ps) | Transition (ps) | `cell_rise` (ps) | `cell_fall` (ps) |
|---|---|---|---|---|---|
| `q1` | 2.0 + 2.0 = 4.0 | 16.25 | 15.25 | 32.275 | 29.275 |
| `n1` | 2.0 + 2.0 = 4.0 | 15.25 | 15.05 | 29.3 | 21.975 |
| `n2` | 2.0 + 3.0 = 5.0 | 15.05 | 15.51 | 21.515 | 21.515 |

| Net | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `q1` | 22.7 + 32.275 = 54.975 | 22.7 + 29.275 = 51.975 |
| `n1` | 51.975 + 29.3 = 81.275 | 54.975 + 21.975 = 76.95 |
| `n2` | 81.275 + 21.515 = 102.79 | 76.95 + 21.515 = 98.465 |

### Output path from `ff2`

`dout` loads `ff2/Q` with 12.0 fF and its clock transition is 19.25 ps:
`cell_rise = 25 + 0.30 * 19.25 + 0.6 * 12 = 37.975` ps and
`cell_fall = 34.975` ps. So `dout` rises at 26.3 + 37.975 = 64.275 ps and
falls at 26.3 + 34.975 = 61.275 ps.

### Checks

With a 100 ps period, a setup check compares the latest arrival with the next
capture clock edge less the setup time, and a hold check the earliest arrival
with the same capture edge plus the hold time.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 50.0 (from `din`, rise) | setup rise 8 + 0.25 * 20 = 13.0 | 100 + 22.7 - 13.0 = 109.7 | **59.7** (MET) |
| `ff1/D` | min | 50.0 | hold rise 3 + 0.10 * 20 = 5.0 | 22.7 + 5.0 = 27.7 | **22.3** (MET) |
| `ff2/D` | max | 102.79 (rise) | setup rise 8 + 0.25 * 15.51 = 11.8775 | 100 + 26.3 - 11.8775 = 114.4225 | **11.6325** (MET) |
| `ff2/D` | min | 98.465 (fall) | hold fall 2 + 0.10 * 15.51 = 3.551 | 26.3 + 3.551 = 29.851 | **68.614** (MET) |
| `dout` | max | 64.275 (rise) | output delay 10 | 100 - 10 = 90.0 | **25.725** (MET) |
| `dout` | min | 61.275 (fall) | output delay 20 | 0 - 20 = -20.0 | **81.275** (MET) |

For `ff2/D` the other edge gives a setup slack of 18.733 ps and a hold slack
of 71.939 ps; only the worse of the two is reported per analysis.

Every check meets, so the worst and the total negative slack are both 0 ps.

## Corners

Timed at the three corners of [`../README.md`](../README.md#corners) over one
timing graph: `typical`, this library; and `slow` and `fast`,
`../corners/chronos_test_stdcells.slow.lib` and `.fast.lib`, the delay and
transition tables of this library at 125 % and 80 %, its constraint tables
at 120 % and 80 % and its pin capacitances at 110 % and 90 %. The cells, pins
and arcs are the same, so `chronos::sta::analyze_corners` builds the graph
once and analyzes each corner with its own tables;
`chronos-harness/tests/corners_sta.rs` compares each corner's analysis with a
standalone run linked to the same library, every field by its bit pattern.

The clock tree and the data paths scale with the delay tables and the checks
with the constraint tables, so the corners part by check: at `ff1/D`, where
`din` arrives at 50 ps behind a clock tree of one buffer, the `fast` corner
has the least setup slack, 57.688 ps against 59.7 ps at `typical`, because its
setup time shrinks more than its clock tree, and `slow` the least hold slack,
15.5125 ps against 22.3 ps; at `ff2/D`, a register path, `slow` has the least
setup slack, -17.9224 ps against 11.6325 ps, and `fast` the least hold slack,
52.35 ps against 68.614 ps. `dout` has its least slack late at `slow` and
early at `fast`. Only the `slow` corner violates: its worst and total negative
slack are both -17.9224 ps.
