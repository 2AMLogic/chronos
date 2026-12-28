# multi_period

A design of the harness's own, for `../../../tests/multi_period_sta.rs`:
registers between clocks of different periods through `chronos::sta`,
against OpenSTA 3.1.0. The cells are the `DFF` and the `INV` of
`../../../../fixtures/chronos_test_stdcells.lib`, so the arcs are those the
`README.md` of `fixtures/reg_to_reg` derives; every number below follows from
them by hand. MIT licensed, like the rest of the repository.

```
d (vin) --> s1/Q --> i1 --> f1/Q --> out (vout)      fast --> s1, f1, f2
d (vin) --> f2/Q --> s2/Q --> m1/Q  --> out2 (vout2)  slow --> s2, mid --> m1
```

Five `DFF` cells and one `INV`: `s1` and `f2` take `d`, `s1` drives `f1`
through the inverter `i1`, `f2` drives `s2`, and `s2` drives `m1`. Each
output drives one data pin of 2.0 fF, except `f1/Q` and `m1/Q`, which drive
the output ports with no load.

## Constraints ([multi_period.sdc](multi_period.sdc))

| Constraint | Value |
|---|---|
| `fast` | on `fast`, period 50 ps, waveform 0 / 25 ps |
| `slow` | on `slow`, period 100 ps, waveform 20 / 70 ps |
| `mid` | on `mid`, period 150 ps, waveform 50 / 125 ps |
| `vin`, `vout` | virtual, period 70 ps |
| `vout2` | virtual, period 50 ps |
| the clock ports, `d` | transition 20 ps |
| `d` | input delay 10 ps after the rising edge of `vin` |
| `out` | output delay 10 ps (max) and 5 ps (min) against `vout` |
| `out2` | output delay 10 ps (max) and 5 ps (min) against `vout2` |

The clocks are propagated, as those of the fixtures with registers are; each
reaches its pins directly, so the network adds no delay. `slow` and `mid`
do not start at zero. The periods are in the ratios 1:2 (`fast` into
`slow`), 2:1 (`slow` into `fast`) and 2:3 (`slow` into `mid`), and the
virtual clocks are of a period of their own.

## The arcs

With a transition `s` in ps at the input and a load `c` in fF, over the
range of the tables:

```text
DFF   CK -> Q   cell_rise = 25 + 0.30 s + 0.6 c    cell_fall = 22 + 0.30 s + 0.6 c
INV               cell_rise = 20 + 0.40 s + 0.8 c  cell_fall = 15 + 0.30 s + 0.6 c
all   output transition = 10 + 0.20 s + 0.5 c
```

| Net | Load (fF) | s (ps) | Transition (ps) | Rise (ps) | Fall (ps) |
|---|---|---|---|---|---|
| `q1` (`s1/Q`) | 2.0 | 20 | 15.0 | 32.2 | 29.2 |
| `n1` (`i1/ZN`) | 2.0 | 15.0 | 14.0 | 27.6 | 20.7 |
| `q3` (`f2/Q`) | 2.0 | 20 | 15.0 | 32.2 | 29.2 |
| `q2` (`s2/Q`) | 2.0 | 20 | 15.0 | 32.2 | 29.2 |
| `out` (`f1/Q`) | 0 | 20 | 14.0 | 31.0 | 28.0 |
| `out2` (`m1/Q`) | 0 | 20 | 14.0 | 31.0 | 28.0 |

The checks of `D` against the rising edge of `CK` read the transition `d` of
the data edge alone, in ps:

```text
setup    rise = 8 + 0.25 d    fall = 6 + 0.2 d
hold     rise = 3 + 0.10 d    fall = 2 + 0.1 d
```

| Data edge | d (ps) | Setup rise | Setup fall | Hold rise | Hold fall |
|---|---|---|---|---|---|
| from `q1`, `q2`, `q3` | 15.0 | 11.75 | 9.0 | 4.5 | 3.5 |
| from `n1` | 14.0 | 11.5 | 8.8 | 4.4 | 3.4 |
| from `d` | 20.0 | 13.0 | 10.0 | 5.0 | 4.0 |

## The pairs of edges

A check pairs a launch edge with a capture edge of the other clock. Over the
common period of the two clocks, the setup pair is the launch edge and the
first capture edge after it that are the closest, and the hold pair is the
capture edge and the first launch edge at or after it that are the closest.
The arrival is reported on that launch edge and the capture network on that
capture edge.

| Path | Ratio | Common period | Setup pair (launch, capture) | Hold pair (launch, capture) |
|---|---|---|---|---|
| `d` into `s1` (`vin`, `slow`) | 7:10 | 700 | 210, 220 | 420, 420 |
| `s1` into `f1` (`slow`, `fast`) | 2:1 | 100 | 20, 50 | 20, 0 |
| `s2` into `m1` (`slow`, `mid`) | 2:3 | 300 | 20, 50 | 220, 200 |
| `d` into `f2` (`vin`, `fast`) | 7:5 | 350 | 140, 150 | 0, 0 |
| `f2` into `s2` (`fast`, `slow`) | 1:2 | 100 | 0, 20 | 50, 20 |
| `f1` into `out` (`fast`, `vout`) | 5:7 | 350 | 200, 210 | 0, 0 |
| `m1` into `out2` (`mid`, `vout2`) | 3:1 | 150 | 50, 100 | 50, 50 |

For example, `fast` has the launch edges 0, 50, 100, 150, 200, 250 and 300
over the 350 ps that `fast` and `vout` share, and `vout` the capture edges 0,
70, 140, 210 and 280: the launch at 200 is 10 ps before the capture at 210,
closer than any other launch is to the capture after it, and the capture at 0
is on a launch edge, the closest a capture is to a launch at or after it.
The output delay counts from the rising edge of `vout`, and the launch of
`f1` from the rising edge of `fast`.

## Timing

Every time is in ps, on the cycle of the pair. The external delay comes off
the capture edge under max, and off it under min as well, where the oracle
shows it with a minus sign.

| Endpoint | Launch | Capture | Arrival | Required | Slack |
|---|---|---|---|---|---|
| `s1/D` max | 210 | 220 | 220.0 | 220 − 13.0 = 207.0 | −13.0 |
| `s1/D` min | 420 | 420 | 430.0 | 420 + 5.0 = 425.0 | 5.0 |
| `f1/D` max | 20 | 50 | 20 + 29.2 + 27.6 = 76.8, rising at `n1`; the falling edge of `n1` follows `q1` rising, at 72.9 | 50 − 11.5 = 38.5 | −38.3 |
| `f1/D` min | 20 | 0 | 20 + 32.2 + 20.7 = 72.9, falling at `n1`; the rising one is at 76.8 | 0 + 3.4 = 3.4 | 69.5 |
| `m1/D` max | 20 | 50 | 52.2 | 50 − 11.75 = 38.25 | −13.95 |
| `m1/D` min | 220 | 200 | 220 + 29.2 = 249.2 | 200 + 3.5 = 203.5 | 45.7 |
| `f2/D` max | 140 | 150 | 150.0 | 150 − 13.0 = 137.0 | −13.0 |
| `f2/D` min | 0 | 0 | 10.0 | 5.0 | 5.0 |
| `s2/D` max | 0 | 20 | 32.2 | 20 − 11.75 = 8.25 | −23.95 |
| `s2/D` min | 50 | 20 | 50 + 29.2 = 79.2 | 20 + 3.5 = 23.5 | 55.7 |
| `out` max | 200 | 210 | 231.0 | 210 − 10 = 200.0 | −31.0 |
| `out` min | 0 | 0 | 28.0 | 0 − 5 = −5.0 | 33.0 |
| `out2` max | 50 | 100 | 81.0 | 100 − 10 = 90.0 | 9.0 |
| `out2` min | 50 | 50 | 78.0 | 50 − 5 = 45.0 | 33.0 |

## Multicycle paths

Four further constraint files add a multicycle path from `f2` to `s2`, the
1:2 path, between the capture edges at 20 (setup) and 20 (hold) above. The
setup time of the path is 11.75 ps and its hold time 3.5 ps; the launch
edges, 0 and 50, do not move.

| File | Command | Setup capture | Hold capture |
|---|---|---|---|
| [multi_period.multicycle_setup_2.sdc](multi_period.multicycle_setup_2.sdc) | `-setup 2 -end` | 20 + 100 = 120 | 20 + 100 = 120 |
| [multi_period.multicycle_setup_2_start.sdc](multi_period.multicycle_setup_2_start.sdc) | `-setup 2 -start` | 20 + 50 = 70 | 20 + 50 = 70 |
| [multi_period.multicycle_hold_1.sdc](multi_period.multicycle_hold_1.sdc) | `-hold 1` | 20 | 20 − 50 = −30 |
| [multi_period.multicycle_setup_2_hold_1.sdc](multi_period.multicycle_setup_2_hold_1.sdc) | `-setup 2 -start`, `-hold 1 -end` | 20 + 50 = 70 | 20 + 50 − 100 = −30 |

A setup multiplier counts cycles of the capture clock under `-end` and of
the launch clock under `-start`, and moves the hold capture edge with the
setup one. A hold multiplier counts cycles of the launch clock where neither
flag is stated and under `-start`, and of the capture clock under `-end`.
That is how OpenSTA 3.1.0 counts them between two clocks of different
periods, which the captured reports under these names show; between clocks
of one period the clocks make no difference. A moved edge is not always an
edge of the capture clock, and the report states its time as it is.

## Captures

The reports are what OpenSTA 3.1.0 printed, with the `sta` executable of the
OpenROAD build the [README above](../README.md) names, one per constraint
file, `multi_period.txt` for the design's own:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --lib fixtures/chronos_test_stdcells.lib \
  --verilog chronos-harness/tests/data/opensta/multi_period/multi_period.v \
  --sdc chronos-harness/tests/data/opensta/multi_period/multi_period.sdc --raw
```

`tests/multi_period_sta.rs` compares the analysis with each within 0.0001 ps,
and checks the pairs of edges and the numbers above by hand.
