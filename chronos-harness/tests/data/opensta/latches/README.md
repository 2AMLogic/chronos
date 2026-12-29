# latches

A design of the harness's own, for `../../../tests/latches_sta.rs`: a chain
of transparent latches with time borrowing through `chronos::sta`, against
OpenSTA 3.1.0. Every table is constant, so every number below is derived by
hand; every number is arbitrary. MIT licensed, like the rest of the repository.

```
d --> l1/Q --> g1 --> l2/D         l2/Q --> g2 --> l3/Q --> z
ck1 --> l1/E, l3/E                 ck2 --> l2/E
```

Three `DLAT` cells, positive level-sensitive latches open while `E` is high,
and two buffers: `g1` of 60 ps and `g2` of 45 ps. The latch's data-to-output
arc and its enable-to-output arc each take 1 ps, every transition is 1 ps,
and the setup and hold times at `D` against the falling edge of `E` are zero.

## Constraints ([latches.sdc](latches.sdc))

| Constraint | Value |
|---|---|
| `p1` | on `ck1`, period 100 ps, waveform 0 / 40 ps |
| `p2` | on `ck2`, period 100 ps, waveform 50 / 90 ps |
| `ck1`, `ck2`, `d` | transition 10 ps |
| `d` | input delay 1 ps after the rising edge of `p1` |
| `z` | pin load 3 fF, output delay 0 ps against `p1` |

Each latch is open for 40 ps: `l1` and `l3` from 0 ps to 40 ps of a period,
`l2` from 50 ps to 90 ps. The clocks are ideal.

## Timing

`d` arrives at 1 ps, while `l1` is open, so `l1` passes the data on its
arrival: 1 ps of the 40 ps `l1` lends is borrowed, and `l1/Q` follows at
2 ps. `g1` brings the data to `l2/D` at 62 ps, 12 ps after `l2` opened at
50 ps, and `l2` lends those 12 ps: `l2/Q` follows at 63 ps. `g2` brings the
data to `l3/D` at 108 ps, 8 ps after `l3` opened at 100 ps in the next
period, and `l3` lends those 8 ps: `l3/Q` follows at 109 ps. `z` is
captured by the rising edge of `p1` at 100 ps of the period after that
launch, at 200 ps counted from `d`, which is 100 ps after the launch from
`l3`: the arrival at `z` is 9 ps on that cycle.

| Endpoint | Arrival | Required | Slack | Borrowed / limit |
|---|---|---|---|---|
| `l1/D` max | 1 | 40 | 39 | 1 / 40 |
| `l2/D` max | 62 | 90 | 28 | 12 / 40 |
| `l3/D` max | 108 | 140 | 32 | 8 / 40 |
| `z` max | 9 | 100 | 91 | |
| `l1/D` min | 101 | 40 | 61 | |
| `l2/D` min | 161 | 90 | 71 | |
| `l3/D` min | 96 | 40 | 56 | |
| `z` min | 1 | 0 | 1 | |

The required time at the data pin of a latch is its closing edge, the
falling edge of its enable, less its setup time: 40 ps for `l1`, 90 ps for
`l2` and 140 ps for `l3`, the closing edge after the opening edge the data
left on. A path through a latch is captured on the edge that follows from
that latch, not from the launch further back: `l3/D` is checked against
140 ps, not against the 40 ps edge the launch from `p1` would name, since
the data went through `l2`, which opened at 50 ps. The hold checks are
against the same closing edges, with the data a period on where the launch
precedes the closing edge in the cycle.

## Comparison with OpenSTA

[latches.txt](latches.txt) is what OpenSTA 3.1.0 printed for the design, as
the [README above](../README.md) records the program. Reproduce it with

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top latches --lib tests/data/opensta/latches/latches.lib \
  --verilog tests/data/opensta/latches/latches.v \
  --sdc tests/data/opensta/latches/latches.sdc --raw
```

The oracle needs the output of a latch to name the state of its `latch`
group in its `function` (`IQ` here) to time the cell as a latch, and a
library with a `delay_model`; without the first it times the cell as an
edge-triggered flip-flop and borrows nothing.

Every arrival time agrees within 0.0001 ps, and so does every hold slack
and the slack at `z`. The required time at the data pin of a latch is stated
differently. The oracle states the opening edge of the latch plus the time
the data borrowed, so its slack there is zero while the data borrows within
the limit and negative only over it; it also ends the launch of a path that
over-borrows at the opening edge plus the limit, where `chronos::sta` lets
the late data go on. `chronos::sta` states the closing edge less the setup
time, the latest the data may arrive, so its slack is the time left to
borrow. The two slacks differ by exactly the limit less the borrowed time:

| Endpoint | Oracle required | Oracle slack | Borrowed / limit | `chronos::sta` slack |
|---|---|---|---|---|
| `l1/D` max | 1 | 0 | 1 / 40 | 0 + (40 − 1) = 39 |
| `l2/D` max | 62 | 0 | 12 / 40 | 0 + (40 − 12) = 28 |
| `l3/D` max | 108 | 0 | 8 / 40 | 0 + (40 − 8) = 32 |

The borrowed time and its limit are the same in both. The test checks the
relation rather than equality at those three endpoints. The oracle reports
the borrow of the latch a path ends at alone, and a path through a latch as
a path starting at that latch; `chronos::sta` reports the borrows of every
latch along the path, which `z` max shows with all three.

`latches_setup.lib` states 5 ps of setup time at `DLAT/D` in place of zero,
and `latches_setup.sdc` adds `set_timing_derate -late -cell_check 2`: the
latches can lend 10 ps less than their 40, in both tools.
