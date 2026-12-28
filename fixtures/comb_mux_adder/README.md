# comb_mux_adder

```
a ---A\
        MUX2 --m-- BUF --n--+     n1 = NAND(n, ci)     sum  = NAND(p, q)  = n ^ ci
b ---B/          |           |     p  = NAND(n, n1)    cout = NAND(n1, n1) = n & ci
sel ----S--------+           |     q  = NAND(ci, n1)
ci --------------------------+
```

A 2:1 multiplexer feeding a half adder built from five `NAND2` cells, all
from [`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib). The
`MUX2` data arcs and the `BUF` are `positive_unate`, the `NAND2` arcs are
`negative_unate`, and the `MUX2` select arc is `non_unate`, so every output
is reached along paths of both polarities and the critical one has to be
found among converging arcs.

## Constraints ([comb_mux_adder.sdc](comb_mux_adder.sdc))

| Constraint | Value |
|---|---|
| Clock | `vclk`, virtual, period 100 ps, waveform 0 / 50 ps |
| All inputs | transition 20 ps |
| `a`, `b`, `sel`, `ci` | input delay 20, 30, 40, 10 ps |
| `sum`, `cout` | pin load 8 fF, 6 fF |
| `sum`, `cout` | output delay 60 ps (max), 20 ps (min) |

Internal nets carry only pin capacitance. `sel` arrives last, so the select
arc competes with the earlier data arcs.

## Derivation

With `s` the transition at the input of an arc and `c` the total load on its
output net:

```text
BUF    delay = 14 + 0.30 s + 0.6 c
MUX2   data (A, B -> Z)  cell_rise = 18 + 0.30 s + 0.7 c   cell_fall = 16 + 0.25 s + 0.6 c
MUX2   select (S -> Z)   cell_rise = 22 + 0.40 s + 0.7 c   cell_fall = 20 + 0.35 s + 0.6 c
NAND2  cell_rise = 12 + 0.30 s + 0.6 c                    cell_fall =  9 + 0.25 s + 0.5 c
all    output transition = 10 + 0.20 s + 0.5 c
```

### Loads

| Net | Load (fF) | Driven by | Loads |
|---|---|---|---|
| `m` | 2.0 | `umux/Z` | `ubuf/A` |
| `n` | 4.0 | `ubuf/Z` | `un1/A`, `up/A` |
| `n1` | 8.0 | `un1/ZN` | `up/B`, `uq/B`, `uc/A`, `uc/B` |
| `p`, `q` | 2.0 | `up/ZN`, `uq/ZN` | `usum/A`, `usum/B` |
| `sum` | 8.0 | `usum/ZN` | output port |
| `cout` | 6.0 | `uc/ZN` | output port |

### Transitions

Each arc computes its own output transition from the transition at its own
input. A net then keeps the largest for the max analysis and the smallest
for the min analysis, which is why the two analyses see different slews on
`n1`, `p`, `q`, `sum` and `cout`.

| Net | Transitions from its arcs (ps) | Max (ps) | Min (ps) |
|---|---|---|---|
| `m` | 10 + 0.20 * 20 + 0.5 * 2.0 = 15.0 | 15.0 | 15.0 |
| `n` | 10 + 0.20 * 15.0 + 0.5 * 4.0 = 15.0 | 15.0 | 15.0 |
| `n1` | from `n`: 17.0; from `ci`: 18.0 | 18.0 | 17.0 |
| `p` | from `n`: 14.0; from `n1`: 14.4 or 14.6 | 14.6 | 14.0 |
| `q` | from `ci`: 15.0; from `n1`: 14.4 or 14.6 | 15.0 | 14.4 |
| `sum` | from `p`: 16.8 or 16.92; from `q`: 16.88 or 17.0 | 17.0 | 16.8 |
| `cout` | from `n1`: 16.4 or 16.6 | 16.6 | 16.4 |

### Arc delays

The delay of an arc uses the transition at its own input net, in the
analysis being computed.

| Arc | Load (fF) | Input transition (ps) | `cell_rise` (ps) | `cell_fall` (ps) |
|---|---|---|---|---|
| `a -> m`, `b -> m` | 2.0 | 20.0 | 25.4 | 22.2 |
| `sel -> m` | 2.0 | 20.0 | 31.4 | 28.2 |
| `m -> n` | 4.0 | 15.0 | 20.9 | 20.9 |
| `n -> n1` | 8.0 | 15.0 | 21.3 | 16.75 |
| `ci -> n1` | 8.0 | 20.0 | 22.8 | 18.0 |
| `n -> p` | 2.0 | 15.0 | 17.7 | 13.75 |
| `ci -> q` | 2.0 | 20.0 | 19.2 | 15.0 |
| `n1 -> p`, `n1 -> q` | 2.0 | 18.0 (max), 17.0 (min) | 18.6, 18.3 | 14.5, 14.25 |
| `p -> sum` | 8.0 | 14.6 (max), 14.0 (min) | 21.18, 21.0 | 16.65, 16.5 |
| `q -> sum` | 8.0 | 15.0 (max), 14.4 (min) | 21.3, 21.12 | 16.75, 16.6 |
| `n1 -> cout` | 6.0 | 18.0 (max), 17.0 (min) | 21.0, 20.7 | 16.5, 16.25 |

### Arrivals

A `positive_unate` arc turns a rising input into a rising output, a
`negative_unate` arc into a falling one, and the `non_unate` select arc
turns either input edge into either output edge. Each net takes the latest
of the edges that reach it for the max analysis and the earliest for the min
analysis. For example:

```text
m   rise (max) = max(a rise + 25.4, b rise + 25.4, sel rise + 31.4, sel fall + 31.4) = 71.4
n1  rise (max) = max(n fall + 21.3, ci fall + 22.8) = 89.1 + 21.3 = 110.4
sum rise (max) = max(p fall + 21.18, q fall + 21.3) = 124.9 + 21.3 = 146.2
sum fall (min) = min(p rise + 16.5, q rise + 16.6) = 29.2 + 16.6 = 45.8
```

| Net | Max rise (ps) | Max fall (ps) | Min rise (ps) | Min fall (ps) |
|---|---|---|---|---|
| `a` | 20.0 | 20.0 | 20.0 | 20.0 |
| `b` | 30.0 | 30.0 | 30.0 | 30.0 |
| `sel` | 40.0 | 40.0 | 40.0 | 40.0 |
| `ci` | 10.0 | 10.0 | 10.0 | 10.0 |
| `m` | 71.4 | 68.2 | 45.4 | 42.2 |
| `n` | 92.3 | 89.1 | 66.3 | 63.1 |
| `n1` | 110.4 | 109.05 | 32.8 | 28.0 |
| `p` | 127.65 | 124.9 | 46.3 | 47.05 |
| `q` | 127.65 | 124.9 | 29.2 | 25.0 |
| `sum` | 146.2 | 144.4 | 46.12 | 45.8 |
| `cout` | 130.05 | 126.9 | 48.7 | 49.05 |

### Checks

The required time is the clock edge less the output delay: 100 - 60 = 40 ps
for the max analysis and 0 - 20 = -20 ps for the min analysis.

| Endpoint | Analysis | Arrival (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|
| `sum` | max | 146.2 (rise) | 40.0 | **-106.2** (VIOLATED) |
| `cout` | max | 130.05 (rise) | 40.0 | **-90.05** (VIOLATED) |
| `sum` | min | 45.8 (fall) | -20.0 | **65.8** (MET) |
| `cout` | min | 48.7 (rise) | -20.0 | **68.7** (MET) |

The worst negative slack is -106.2 ps and the total negative slack
-106.2 - 90.05 = -196.25 ps, since two endpoints violate.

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

Both outputs fail latest at `slow` and earliest at `fast`: the late path to
`sum` has -140.5383 ps at `slow` against -106.2 ps at `typical` and -81.0689
ps at `fast`, the one to `cout` -118.4184 ps, and the early paths 57.8143 ps
and 59.6069 ps at `fast` against 65.8 ps and 68.7 ps.
