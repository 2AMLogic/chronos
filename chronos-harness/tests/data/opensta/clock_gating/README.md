# Clock gating

Designs of the harness's own for the checks at the enable of a clock gate,
with what OpenSTA 3.1.0 printed for them. `../../../clock_gating_sta.rs`
compares `chronos::sta` with the captures and needs no OpenSTA.

| Design | What is in it |
|---|---|
| `gates` | an AND and an OR clock gate; the negative controls: an AND whose output is data alone and one with a tied enable |
| `latch_and` | a flip-flop, a latch open while the clock is low and an AND: the discrete latch-based gate |
| `icg` | a library-defined latch-based integrated gate, with global SDC margins that must not apply to it |
| `shared_source` | an AND whose enable and clock count from one propagated generated clock: the enable is launched by the edge that opens the gate, and the two share 3 ps of source latency |

The captures were made with the `sta` executable of OpenSTA 3.1.0 from the
`openroad/orfs` image the [README above](../README.md) names, run as an
external program. From the repository root, for each design:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top gates --lib chronos-harness/tests/data/opensta/clock_gating/clock_gating.lib \
  --verilog chronos-harness/tests/data/opensta/clock_gating/gates.v \
  --sdc chronos-harness/tests/data/opensta/clock_gating/gates.sdc --raw
```

## The numbers

The clock of the first three designs has a 100 ps period, rises at 10 ps and
falls at 50 ps, and its network is ideal. Setup is against the next edge after
the launch. The next section says which edge hold is against. All times are ps.

| Check | Reference edge | Margin | Required | Arrival | Slack |
|---|---|---|---|---|---|
| `gates g_and/B` setup | rise, 10 | global 4 | 6 | 48 | −42 |
| `gates g_and/B` hold | fall, 50 | global 7 | 57 | 45 (−55 from the launch edge at 100) | −12 |
| `gates g_or/B` setup | fall, 50 | pin, falling enable 6 | 44 | 58 | −14 |
| `gates g_or/B` hold | rise, 10 | global 7 | 17 | 109 | 92 |
| `latch_and g/B` setup | rise, 110 | instance 70 | 40 | 51 | −11 |
| `latch_and g/B` hold | fall, 50 | instance 2 | 52 | 51 | −1 |
| `icg g/EN` setup | rise, 10 | table, falling enable 12 | −2 | 48 | −50 |
| `icg g/EN` hold | rise, 10 | table, rising enable 17 | 27 | 10 (−90 from 100) | −17 |
| `shared_source gate/B` setup | rise, 20, at 24 | global 2, credit 3 | 25 | 9 | 16 |
| `shared_source gate/B` hold | fall, 10, at 17 | global 10, credit 3 | 24 | 6 | −18 |

The enable of `latch_and` leaves its latch as the latch opens at 50 ps, plus
its 1 ps delay. The `icg` cell states `setup_rising` and `hold_rising`, so both
of its checks are against the rise; its tables are 9 and 12 ps of setup and
17 and 14 ps of hold for a rising and a falling enable.

## The launch a hold check pairs

An AND passes the clock while it is high, so its enable must not move until
the clock has fallen. An enable launched by the rise at 0 ps of a 0/50 ps clock
is checked against the fall at 50 ps, and one launched at 20 ps against that
same fall. One launched before the gate opens is checked against the fall before
it. Each fall of the waveform is paired with the first launch at or after the
rise before it, and the closest pair of the common period is reported.

In `shared_source` the clock has a 20 ps period and `g` arrives 4 ps early and
7 ps late at `gate/A`. The enable is launched 2 ps after `g`. Each cell is
arrival / required / slack:

| Enable launched by | Credit | Hold | Setup |
|---|---|---|---|
| rise | on | 6 / 24 / −18 | 9 / 25 / 16 |
| rise | off | 6 / 27 / −21 | 9 / 22 / 13 |
| fall (`-clock_fall`) | on | 16 / 24 / −8 | 19 / 25 / 6 |
| fall (`-clock_fall`) | off | 16 / 27 / −11 | 19 / 22 / 3 |

The capture is the first row. Both tools print all four; OpenSTA's credit is
switched off with `set sta_crpr_enabled 0`.

The slacks in `a_hold_against_the_fall_of_a_waveform_covers_the_high_level_before_it`
are OpenSTA 3.1.0's for the same constraints: other phases and periods, divided
and inverted generated clocks, an inverted clock into an OR, and multicycle
paths. They come from 212 runs over AND and OR gates, of which the 106 with hold
against the fall of the waveform, and every setup check, have the same slack in
both tools. The other 106 are below.

The checks of an integrated gate come from the library and are paired as any
library check is. With `hold_falling` in place of `hold_rising`, and the enable
launched 1 ps after the rise of `clk`, both tools print 111 / 67 / 44 for hold
at `g/EN` of `icg`.

## Where the two differ

These are not in the captures.

- Hold against the rise of the waveform, as at an OR: `chronos::sta` pairs it
  as any hold check, the rise with the first launch at or after it. OpenSTA
  3.1.0 goes back one more cycle for a launch at the rise or between it and
  the fall. With a 0/50/100 ps clock, no margin and an enable launched at the
  rise, the slack is 0 in `chronos::sta` and 100 ps in OpenSTA. The slack of
  `chronos::sta` was never the greater of the two in the 106 runs. Neither tool
  checks an enable launched by the fall, while the gate passes the clock,
  against the rise that ends that level: both print 50 ps.
- A two-input gate whose function passes the clock at no one level, such as an
  exclusive OR: `chronos::sta` lists it as unchecked, and checks it where
  `set_clock_gating_check -high` or `-low` names the level. OpenSTA 3.1.0
  printed no check for it with or without the override.
- A level stated on an instance, with a margin and no level on its pin:
  `chronos::sta` keeps the instance's level, OpenSTA 3.1.0 returns to that of
  the function.
- `set_max_delay -to` an enable pin: `chronos::sta` bounds the check and
  keeps its margin, as at a register; OpenSTA 3.1.0 reported an internal path
  endpoint without the margin.
