# false_reconverge

```
clk --> ckbuf --> c1 --> ff1/CK        din --> ff1/D
                           ff2/CK        ff2/Q --> dout

ff1/Q ---------A\
                 NAND2 -- n3 --+--> ff2/D
in2 --> un1 ---B/              +--> ubuf --> out1
```

A register path and an input path reconverge on one pin, `un2/ZN`, the net
`n3` that feeds the data pin of `ff2` and the buffer to `out1`. The branch
through `un1` arrives at that shared pin later than the register `ff1` does,
so with no exception the input path is the latest arrival at the pin and is
reported at both endpoints behind it. A `set_false_path -from [get_ports in2]`
takes it out, and the register path it hid becomes the path reported. Cells
are from [`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib).

The directory `exceptions/` holds one more constraint file per case of the
timing exceptions: the constraints of this file with another exception, or
none. `chronos-harness/tests/exceptions_sta.rs` analyzes each and compares
it with the report OpenSTA 3.1.0 printed for it.

## Constraints ([false_reconverge.sdc](false_reconverge.sdc))

| Constraint | Value |
|---|---|
| Clock | `clk` on port `clk`, period 100 ps, waveform 0 / 50 ps, propagated |
| `clk`, `din` | transition 20 ps |
| `in2` | transition 40 ps |
| `din` | input delay 50 ps |
| `in2` | input delay 25 ps |
| `dout`, `out1` | pin load 10 fF |
| `dout`, `out1` | output delay 10 ps (max), 20 ps (min) |
| Exception | `set_false_path -from [get_ports in2]` |

## Derivation

With `s` the transition at the input of an arc and `c` the total load on its
output net:

```text
BUF   delay = 14 + 0.30 s + 0.6 c
INV   cell_rise = 20 + 0.40 s + 0.8 c    cell_fall = 15 + 0.30 s + 0.6 c
NAND2 cell_rise = 12 + 0.30 s + 0.6 c    cell_fall =  9 + 0.25 s + 0.5 c
DFF   CK -> Q   cell_rise = 25 + 0.30 s + 0.6 c    cell_fall = 22 + 0.30 s + 0.6 c
all   output transition = 10 + 0.20 s + 0.5 c
```

### Clock tree

The `clk` port arrives at 0 ps with a 20 ps transition. `c1` loads `ckbuf`
with the two clock pins, 3.0 fF: delay `14 + 0.30 * 20 + 0.6 * 3 = 21.8` ps,
transition `10 + 0.20 * 20 + 0.5 * 3 = 15.5` ps. Both registers clock at
21.8 ps.

### The branches to the shared pin

| Net | Load (fF) | `s` (ps) | Rising arrival (ps) | Falling arrival (ps) | Transition (ps) |
|---|---|---|---|---|---|
| `q1` | 2.0 | 15.5 | 21.8 + 30.85 = 52.65 | 21.8 + 27.85 = 49.65 | 14.1 |
| `n2` | 2.0 | 40.0 | 25 + 28.2 = 53.2 | 25 + 37.6 = 62.6 | 19.0 |
| `n3` via `un2/A` | 4.0 | 14.1 | 49.65 + 18.63 = 68.28 | 52.65 + 14.525 = 67.175 | 14.82 |
| `n3` via `un2/B` | 4.0 | 19.0 | 53.2 + 20.1 = 73.3 | 62.6 + 15.75 = 78.35 | 15.8 |

`n3` loads `un2` with `ubuf/A` and `ff2/D`, 4.0 fF. The inverter `un1` turns
its input over: `in2` falling makes `n2` rise, and `in2` rising makes it fall;
the NAND gate turns its inputs over again.

The latest arrival at the shared pin is the rising edge of `in2` passing
`un2/B`, at 78.35 ps; the earliest is the falling edge of the register path,
at 67.175 ps. The transition at the pin is the worst over both branches: the
19 ps transition of `in2` gives 15.8 ps through `un2/B`, more than the
14.82 ps of the register branch.

### To `out1`

`out1` loads `ubuf` with 10 fF. The analysis reads the transition at `n3`
over every arrival at the pin, so the register path is timed with the 15.8 ps
set by the branch through `un1`, with or without the false path:

| Analysis | `s` at `n3` (ps) | Delay (ps) | Arrival (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| max, from `ff1` | 15.8 | 14 + 0.30 * 15.8 + 6 = 24.74 | 68.28 + 24.74 = 93.02 | 100 - 10 = 90.0 | **-3.02** (VIOLATED) |
| min, from `ff1` | 14.82 | 14 + 0.30 * 14.82 + 6 = 24.446 | 67.175 + 24.446 = 91.621 | 0 - 20 = -20.0 | **111.621** (MET) |

Without the false path the latest arrival at `out1` comes from `in2`:
78.35 + 24.74 = 103.09 ps, a slack of **-13.09** ps. The hold check at `out1`
takes the earliest arrival, which is the register path with or without the
exception, and does not move.

### The checks

A setup check compares the latest arrival with the capture edge a period
later less the setup time, read at the transition of the data edge; a hold
check the earliest arrival with the capture edge plus the hold time.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 50.0 (from `din`, rise) | setup rise 8 + 0.25 * 20 = 13.0 | 100 + 21.8 - 13.0 = 108.8 | **58.8** (MET) |
| `ff1/D` | min | 50.0 | hold rise 3 + 0.10 * 20 = 5.0 | 21.8 + 5.0 = 26.8 | **23.2** (MET) |
| `ff2/D` | max | 68.28 (from `ff1`, rise) | setup rise 8 + 0.25 * 15.8 = 11.95 | 121.8 - 11.95 = 109.85 | **41.57** (MET) |
| `ff2/D` | min | 67.175 (fall) | hold fall 2 + 0.10 * 14.82 = 3.482 | 21.8 + 3.482 = 25.282 | **41.893** (MET) |

Without the false path the setup check at `ff2/D` is made against the path
from `in2`, 78.35 ps of falling arrival with the same 15.8 ps transition:
setup fall `6 + 0.20 * 15.8 = 9.16`, required time 112.64 ps, a slack of
**34.29** ps.

### From `ff2`

`ff2/Q` loads `dout` with 10 fF at a 15.5 ps clock transition: `cell_rise =
25 + 0.30 * 15.5 + 6 = 35.65` and `cell_fall = 32.65`. `dout` rises at
21.8 + 35.65 = 57.45 ps and falls at 54.45 ps: a slack of **32.55** ps under
max against 90.0 ps and of **74.45** ps under min against -20.0 ps.

With the false path the worst and the total negative slack are both -3.02 ps,
the register path to `out1`; without it they are -13.09 ps, the path from
`in2`.

## Corners

Timed at the three corners of [`../README.md`](../README.md#corners) over one
timing graph, under the constraints of this page with their false path: the
`slow` and `fast` libraries scale the tables and the pin capacitances of this
one as [`../README.md`](../README.md#corners) states. The merged view has
eight rows, two per endpoint. At `ff1/D` the `fast` corner has the least
setup slack, 56.896 ps, and `slow` the least hold slack, 16.525 ps; at
`ff2/D` and at `out1`, which the register path alone reaches, `slow` has the
least setup slack and `fast` the least hold slack. `out1` has -32.2551 ps at
`slow` against -3.02 ps at `typical`, and the `fast` corner violates
nothing. `chronos-harness/tests/corners_sta.rs` compares each corner with a
standalone run under the same constraints.

## Comparison with OpenSTA

The oracle times the fixture exactly as `chronos::sta` does, with the
transition at `n3` set by the false path: `golden.json` is its report, and
`chronos-harness/tests/combinational_sta.rs` compares the two within
0.0001 ps.
