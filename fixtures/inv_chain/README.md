# inv_chain

```
in1 --> u1 --> n1 --> u2 --> n2 --> u3 --> n3 --> u4 --> out1
```

Four `INV` cells from [`../chronos_test_stdcells.lib`](../chronos_test_stdcells.lib).
A purely combinational block, and the simplest end-to-end check: a setup
violation, a hold check, wire loads and an external load.

## Constraints ([inv_chain.sdc](inv_chain.sdc))

| Constraint | Value |
|---|---|
| Clock | `vclk`, virtual, period 100 ps, waveform 0 / 50 ps |
| `in1` | input delay 50 ps, transition 20 ps |
| `n1`, `n2`, `n3` | wire load 4 fF each |
| `out1` | wire load 4 fF, pin load 10 fF |
| `out1` | output delay 50 ps (max), 30 ps (min) |

## Derivation

With `s` the transition at the input of a cell and `c` the total load on its
output net:

```text
INV   output transition = 10 + 0.20 s + 0.5 c
      cell_rise         = 20 + 0.40 s + 0.8 c      (input falls, output rises)
      cell_fall         = 15 + 0.30 s + 0.6 c      (input rises, output falls)
```

### Loads, slews and arc delays

`n1`, `n2`, `n3` load their driver with the 2.0 fF of the next `INV/A` plus
4.0 fF of wire; `out1` with 10.0 fF of pin load plus 4.0 fF of wire. Each
stage's input transition is the previous stage's output transition.

| Net | c (fF) | s (ps) | Output transition (ps) | `cell_rise` (ps) | `cell_fall` (ps) |
|---|---|---|---|---|---|
| `n1` | 6.0 | 20.0 | 17.0 | 32.8 | 24.6 |
| `n2` | 6.0 | 17.0 | 16.4 | 31.6 | 23.7 |
| `n3` | 6.0 | 16.4 | 16.28 | 31.36 | 23.52 |
| `out1` | 14.0 | 16.28 | 20.256 | 37.712 | 28.284 |

For example `n1`: transition `10 + 0.20 * 20 + 0.5 * 6 = 17.0` ps and
`cell_fall` `15 + 0.30 * 20 + 0.6 * 6 = 24.6` ps.

### Arrivals

`in1` arrives at 50 ps. A rising edge on `in1` falls through the chain
(`cell_fall`, `cell_rise`, `cell_fall`, `cell_rise`) and a falling edge rises
through it. There is a single path of each polarity, so the latest and the
earliest arrival at each net differ only by the edge:

| Net | Rising arrival (ps) | Falling arrival (ps) |
|---|---|---|
| `in1` | 50.0 | 50.0 |
| `n1` | 50 + 32.8 = 82.8 | 50 + 24.6 = 74.6 |
| `n2` | 74.6 + 31.6 = 106.2 | 82.8 + 23.7 = 106.5 |
| `n3` | 106.5 + 31.36 = 137.86 | 106.2 + 23.52 = 129.72 |
| `out1` | 129.72 + 37.712 = 167.432 | 137.86 + 28.284 = 166.144 |

### Checks at `out1`

The output delay is the time the logic outside the block needs, so it is
taken off the clock edge.

| Analysis | Capture edge (ps) | Output delay (ps) | Required time (ps) | Arrival (ps) | Slack (ps) |
|---|---|---|---|---|---|
| max (setup) | 100 | 50 | 50.0 | 167.432 | **-117.432** (VIOLATED) |
| min (hold) | 0 | 30 | -30.0 | 166.144 | **196.144** (MET) |

`out1` is the only endpoint, so the worst negative slack is -117.432 ps and
the total negative slack is -117.432 ps. The path is meant to fail: the
100 ps clock is too short for the chain.
