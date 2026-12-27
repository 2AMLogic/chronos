# clear_preset

A design of the harness's own, for `../../../tests/clear_preset_sta.rs`: the
`clear` and the `preset` arc of a library through `chronos::sta`, against
OpenSTA 3.1.0 with its `sta_preset_clear_arcs_enabled` set and unset. Written
like the fixtures and from the same hand-linear formulas as
[`../../../../fixtures/chronos_test_stdcells.lib`](../../../../fixtures/chronos_test_stdcells.lib);
every number is arbitrary. MIT licensed, like the rest of the repository.

```
clk --> ckbuf --> clk1 --> ff1/CK, ff2/CK
rn  --> rnbuf --> rn1  --> ff1/RN        din --> ff1/D
sn  --> snbuf --> sn1  --> ff2/SN        ff1/Q --> q1 --> ff2/D
                                        ff2/Q --> q2
```

`ff1` is a `DFFRN`, a flip-flop with an asynchronous reset and a `clear` arc
from `RN` to `Q`; `ff2` is a `DFFSN`, the same flop with an asynchronous set
and a `preset` arc from `SN` to `Q`. The output of `ff1` is the port `q1` and
the data of `ff2`; the output of `ff2` is the port `q2`. Both arcs state the
tables of the edge they drive alone: the clear arc `cell_fall = 16 + 0.30 s +
0.6 c` and `fall_transition`, the preset arc `cell_rise = 16 + 0.30 s + 0.6 c`
and `rise_transition`, both `positive_unate`. Every other arc and check is
that of the fixtures' `DFFRN`: `BUF` switches after `14 + 0.30 s + 0.6 c`,
the clock-to-output arc after `25 + 0.30 s + 0.6 c` rising and
`22 + 0.30 s + 0.6 c` falling, every transition is `10 + 0.20 s + 0.5 c`,
and the setup, hold, recovery and removal tables are those of the library.

## Constraints ([clear_preset.sdc](clear_preset.sdc))

| Constraint | Value |
|---|---|
| Clock | `clk` on port `clk`, period 100 ps, waveform 0 / 50 ps, propagated |
| `clk`, `rn`, `sn`, `din` | transition 20 ps |
| `din` | input delay 50 ps |
| `rn` | input delay 90 ps (max), 5 ps (min) |
| `sn` | input delay 70 ps (max), 10 ps (min) |
| `clk1` | wire load 3 fF |
| `rn1`, `sn1` | wire load 2 fF |
| `q1` | pin load 4 fF, wire load 2 fF |
| `q2` | pin load 10 fF, wire load 2 fF |
| `q1`, `q2` | output delay 10 ps (max), 20 ps (min) |

## Derivation

| Net | Load (fF) | Delay (ps) | Transition (ps) |
|---|---|---|---|
| `clk1` | 1.5 + 1.5 + 3.0 = 6.0 | 14 + 6 + 3.6 = 23.6 | 10 + 4 + 3 = 17.0 |
| `rn1` | 2.0 + 2.0 = 4.0 | 14 + 6 + 2.4 = 22.4 | 10 + 4 + 2 = 16.0 |
| `sn1` | 2.0 + 2.0 = 4.0 | 22.4 | 16.0 |
| `q1` | 2.0 + 4.0 + 2.0 = 8.0 | | |
| `q2` | 10.0 + 2.0 = 12.0 | | |

`ff1/RN` is reached at 112.4 ps at the latest and 27.4 ps at the earliest,
`ff2/SN` at 92.4 ps and 32.4 ps, each with a 16 ps transition; the clock
edges at 23.6 ps with 17 ps.

### Through the clear arc

The falling edge of `rn` clears `Q` of `ff1` after 16 + 0.30 * 16 + 0.6 * 8 =
25.6 ps, with a 10 + 3.2 + 4 = 17.2 ps transition: `q1` and `ff2/D` are
reached at 112.4 + 25.6 = **138.0** ps at the latest and 27.4 + 25.6 =
**53.0** ps at the earliest, on their falling edge. From the clock, `ff1/Q`
rises at 23.6 + 25 + 5.1 + 4.8 = 58.5 ps and falls at 23.6 + 22 + 5.1 + 4.8 =
55.5 ps, with a 10 + 3.4 + 4 = 17.4 ps transition. So the clear arc gives both
the latest and the earliest arrival at `q1` and at `ff2/D`, and the transition
at those pins is 17.4 ps under max and 17.2 ps under min.

### Through the preset arc

The rising edge of `sn` sets `Q` of `ff2` after 16 + 0.30 * 16 + 0.6 * 12 =
28.0 ps: `q2` is reached at 92.4 + 28.0 = **120.4** ps at the latest and
32.4 + 28.0 = 60.4 ps at the earliest, on its rising edge. From the clock,
`ff2/Q` rises at 23.6 + 25 + 5.1 + 7.2 = 60.9 ps and falls at
23.6 + 22 + 5.1 + 7.2 = 57.9 ps, with a 10 + 3.4 + 6 = 19.4 ps transition. So
the preset arc gives the latest arrival at `q2`, rising, and the clock the
earliest, 57.9 ps falling.

### Checks

With `ck` the transition at `CK` (17 ps) and `d` the transition at the data
pin: the recovery time of a rising reset or set edge is 9 + 0.20 * 16 +
0.05 * 17 = 13.05 ps and its removal time 4 + 0.10 * 16 + 0.05 * 17 = 6.45 ps;
the setup time of a falling data edge at `ff2/D` is 6 + 0.20 d and its hold
time 2 + 0.10 d.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff1/D` | max | 50.0 | setup rise 13.0 | 100 + 23.6 - 13.0 = 110.6 | **60.6** (MET) |
| `ff1/D` | min | 50.0 | hold rise 5.0 | 23.6 + 5.0 = 28.6 | **21.4** (MET) |
| `ff1/RN` | max, recovery | 112.4 | 13.05 | 123.6 - 13.05 = 110.55 | **-1.85** (VIOLATED) |
| `ff1/RN` | min, removal | 27.4 | 6.45 | 23.6 + 6.45 = 30.05 | **-2.65** (VIOLATED) |
| `ff2/D` | max | 138.0 (clear, fall) | setup fall 6 + 0.20 * 17.4 = 9.48 | 123.6 - 9.48 = 114.12 | **-23.88** (VIOLATED) |
| `ff2/D` | min | 53.0 (clear, fall) | hold fall 2 + 0.10 * 17.2 = 3.72 | 23.6 + 3.72 = 27.32 | **25.68** (MET) |
| `ff2/SN` | max, recovery | 92.4 | 13.05 | 110.55 | **18.15** (MET) |
| `ff2/SN` | min, removal | 32.4 | 6.45 | 30.05 | **2.35** (MET) |
| `q1` | max | 138.0 (clear, fall) | output delay 10 | 90.0 | **-48.0** (VIOLATED) |
| `q1` | min | 53.0 (clear, fall) | output delay 20 | -20.0 | **73.0** (MET) |
| `q2` | max | 120.4 (preset, rise) | output delay 10 | 90.0 | **-30.4** (VIOLATED) |
| `q2` | min | 57.9 (from `ff2`'s clock, fall) | output delay 20 | -20.0 | **77.9** (MET) |

The worst negative slack is -48.0 ps and the total negative slack
-48.0 + -23.88 + -30.4 + -1.85 + -2.65 = **-106.78** ps.

### With the arcs left out

Without the arcs, on either side, the latest arrivals at `q1` and `ff2/D` are
the 58.5 ps `ff1` launches from its clock, and at `q2` the 60.9 ps `ff2`
launches from its own; `ff2/D` keeps the falling data edge for its hold
check, at 55.5 ps, with a 17.4 ps transition and a hold time of 3.74 ps.

| Endpoint | Analysis | Arrival (ps) | Constraint (ps) | Required time (ps) | Slack (ps) |
|---|---|---|---|---|---|
| `ff2/D` | max | 58.5 (rise) | setup rise 8 + 0.25 * 17.4 = 12.35 | 123.6 - 12.35 = 111.25 | **52.75** (MET) |
| `ff2/D` | min | 55.5 (fall) | hold fall 2 + 0.10 * 17.4 = 3.74 | 23.6 + 3.74 = 27.34 | **28.16** (MET) |
| `q1` | max | 58.5 | output delay 10 | 90.0 | **31.5** (MET) |
| `q1` | min | 55.5 | output delay 20 | -20.0 | **75.5** (MET) |
| `q2` | max | 60.9 | output delay 10 | 90.0 | **29.1** (MET) |
| `q2` | min | 57.9 | output delay 20 | -20.0 | **77.9** (MET) |

The worst negative slack is -2.65 ps and the total negative slack -4.5 ps.

## Reproduce the captures

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top clear_preset --lib tests/data/opensta/clear_preset/clear_preset.lib \
  --verilog tests/data/opensta/clear_preset/clear_preset.v \
  --sdc tests/data/opensta/clear_preset/clear_preset.sdc --preset-clear-arcs --raw
```

gives [`clear_preset.txt`](clear_preset.txt); without `--preset-clear-arcs`,
[`clear_preset.arcs_off.txt`](clear_preset.arcs_off.txt). The captures were
taken with the `sta` executable of OpenSTA 3.1.0 as the public `openroad/orfs`
image ships it, run as an external program in a container, as the reports of
the fixtures were ([`../README.md`](../README.md)).
