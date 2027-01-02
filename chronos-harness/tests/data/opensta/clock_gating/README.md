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
| `gates g_or/B` hold in Chronos | rise, 10 | global 7 | 17 | 9 | −8 |
| `gates g_or/B` hold in OpenSTA | rise, 10 | global 7 | 17 | 109 | 92 |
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

An AND's enable must stay stable while the clock is high.
An enable launched by the rise at 0 ps of a 0/50 ps clock
is checked against the fall at 50 ps, and one launched at 20 ps against that
same fall. One launched before the gate opens is checked against the fall before
it. Each fall of the waveform is paired with the first launch at or after the
rise before it, and the closest pair of the common period is reported.

An OR's enable must stay stable while the clock is low. Chronos pairs each
rise with the first launch at or after the preceding fall. In `gates`, the
clock is low from −50 to 10 ps. The virtual clock launches the enable at
0 ps, so the arrival at 9 ps must hold until 17 ps. OpenSTA 3.1.0 uses the
launch at 100 ps instead. The test checks this one-period difference in
arrival and slack against both `gates.txt` and the live oracle.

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
both tools. The rise can give different results as described below.

The checks of an integrated gate come from the library and are paired as any
library check is. With `hold_falling` in place of `hold_rising`, and the enable
launched 1 ps after the rise of `clk`, both tools print 111 / 67 / 44 for hold
at `g/EN` of `icg`.

### A clock that is high for its whole period

The fall of a `{0 20}` waveform of a 20 ps period is at the same point of the
period as its rise, as in a `{20 20}` waveform, which is never high. The level
is therefore read from the edges the waveform states. In `shared_source`, with the
period of `m` at 40 ps, a hold margin of 1 ps and these options in place of
`-divide_by 1`, hold at `gate/B` is, as arrival / required / slack:

| `g` | Waveform | Credit on | Credit off |
|---|---|---|---|
| `-multiply_by 2 -duty_cycle 100` | `{0 20}` | 6 / 25 / −19 | 6 / 28 / −22 |
| `-multiply_by 2 -duty_cycle 99` | `{0 19.8}` | 6 / 24.8 / −18.8 | 6 / 27.8 / −21.8 |
| `-multiply_by 2 -duty_cycle 100 -invert` | `{20 20}` | 6 / 5 / 1 | 6 / 8 / −2 |

The first and the last row are the same with the enable launched by the fall.
Both tools print all of them.

### A clock inverted on its way to the gate

Behind an inverter the rise of the waveform closes an AND. Its enable holds
through the low level of the waveform, from the fall before that rise. In
`shared_source` with an `INV` `uinv` between `cbuf` and `gate`, `d` launched at
5 ps and `en` launched 2 ps after the edge named, `chronos::sta` gives these,
as arrival / required / slack for hold at `gate/B` with the credit on:

| `g` | Hold margin | Launched by the fall | Launched by the rise |
|---|---|---|---|
| `{0 10}` | 10 | 16 / 35 / −19 | 6 / 15 / −9 |
| `{0 6}` (`-multiply_by 2 -duty_cycle 30`) | 1 | 12 / 26 / −14 | 6 / 6 / 0 |
| `{0 20}`, so the gate never opens | 1 | 6 / 6 / 0 | 6 / 6 / 0 |
| `{20 20}`, so the gate never closes | 1 | 6 / 26 / −20 | 6 / 26 / −20 |

The slacks are the same when the inverted clock is a generated clock of its
own on `uinv/Z`, and there OpenSTA prints them too. Without that name it pairs
the edges of `g` as at an OR, as described below.

### An enable launched on the fall at an OR

In `shared_source.v`, change `AND2 gate` to `OR2 gate`. Replace the delay
on `en` in `shared_source.sdc` with
`set_input_delay 2.5 -rise -clock g -clock_fall [get_ports en]`.
The early clock falls at 14 ps and rises at 24 ps. Raising the enable at
16.5 ps makes the output rise at 18.5 ps, ahead of its normal rise at 26 ps.
Chronos checks against the late closing rise at 27 ps. Adding the 10 ps
hold margin and subtracting the 3 ps credit gives a requirement of 34 ps.

The equivalent NAND has a 1 ps inverter on each input. The third case
names the inverted clock on `u1/Z` as a propagated `-combinational -invert`
child of `g`. Each entry gives arrival / required / slack at `gate/B` in ps.

| Realization | Chronos, credit on | Chronos, credit off | OpenSTA 3.1.0, credit on | OpenSTA 3.1.0, credit off |
|---|---|---|---|---|
| OR | 16.5 / 34 / −17.5 | 16.5 / 37 / −20.5 | 16.5 / 14 / +2.5 | 16.5 / 17 / −0.5 |
| NAND, inverted inputs | 17.5 / 35 / −17.5 | 17.5 / 38 / −20.5 | 17.5 / 15 / +2.5 | 17.5 / 18 / −0.5 |
| NAND, named inverted clock | 17.5 / 35 / −17.5 | 17.5 / 38 / −20.5 | 17.5 / 35 / −17.5 | 17.5 / 38 / −20.5 |

These results use the scalar delays in `clock_gating.lib` on x86-64 Linux.
Run the Chronos cases with
`cargo test -p chronos-harness --test clock_gating_sta an_or_holds_a_falling_edge_launch_until_the_next_rise`.
For OpenSTA, use the modified files with the `sta_report` command above,
select `--top shared_source` and add `--no-crpr` for the uncredited rows.

### A fall past the period

In the three cases above, replace `-divide_by 1` on `g` with
`-edges {1 2 3} -edge_shift {0 20 0}`. The waveform is then `{0 30}` with a
20 ps period. Its fall at 30 ps opens the low level that the rise at 40 ps
closes, 10 ps as before, so every Chronos number in the table stays the same.
The named inverted clock becomes
`-edges {2 3 4} -edge_shift {0 20 0}` of `g` in place of
`-combinational -invert`. OpenSTA 3.1.0 gives the same −17.5 and −20.5 ps for
that clock. For the OR and the NAND without it, it launches the enable a
period later and gives +22.5 ps with the credit on and +19.5 ps with it off.
`a_fall_past_the_period_still_opens_the_low_level_of_an_or` covers the three.

## A path delay bound at an enable

`set_max_delay` or `set_min_delay` takes the place of the inferred check of its
analysis. The path ends at the enable as at an internal pin: the bound alone is
the required time, without the latency, the credit, the uncertainty or the
margin of the clock of the gate, and clock groups do not remove it. The check of the
other analysis stays. In `shared_source` with `en` launched 14 ps after the
fall of `g`, both tools print, as arrival / required / slack at `gate/B`:

| Bound from `en` | Min | Max |
|---|---|---|
| `set_max_delay 18` | 28 / 24 / 4, hold | 21 / 18 / −3, bound |
| `set_min_delay 18` | 18 / 18 / 0, bound | 31 / 25 / −6, setup |

The individual bounded path has no capture clock or check. Adding
`set_false_path -setup -from [get_ports en] -to [get_clocks g]` leaves the
−3 ps max bound intact in both tools. Omitting `-to [get_clocks g]` cuts it.

The merged report groups the bound under `gating_setup` or `gating_hold`
with other paths to the same pin. With `-rise_from` on the max bound and
`set_input_delay -max -fall 5 -clock g -clock_fall [get_ports en]`, the
−3 ps rise wins over the +3 ps fall. In a second corner with a 2 ps buffer,
the max bound gives −2 ps and the min bound gives −1 ps. With both bounds,
`merged_gate_slacks_include_standalone_bounds` checks that the merged
report takes −3 ps from the original corner and −1 ps from the second.

The checks the library states, at a register and at an integrated gate, keep
their clock, credit and margin under a bound in both tools.

## Where the two differ

- For hold at an OR, Chronos checks the entire low level. OpenSTA 3.1.0
  allows an extra period in the `gates` capture and in the direct OR and
  unnamed NAND [above](#an-enable-launched-on-the-fall-at-an-or). With a
  0/50/100 ps clock, no margin and an enable launched by the fall, Chronos
  reports −50 ps and OpenSTA +50 ps.
- Hold at an AND against a rise that an inverter turns into the fall at the
  gate, where the inverted clock has no name: OpenSTA 3.1.0 prints 16 / 15 / 1
  for the first cell of the inverter table above, against the edge before the
  gate opened, and `chronos::sta` 16 / 35 / −19.
- Hold at an OR behind an inverter: `chronos::sta` covers the level, −9 ps of
  slack in `shared_source` with an `INV` and an `OR2`, `en` launched by the
  fall and the credit on, whether the inverted clock has a name or not. OpenSTA
  3.1.0 prints −9 ps without the name and 11 ps with it. With `en` launched by
  the rise, Chronos gives −19 ps in both cases. OpenSTA gives −19 ps without
  the name and 1 ps with it.
- Hold against the fall of a generated clock whose waveform reaches into the
  next period. In `shared_source` with `-waveform {10 20}` on `m`,
  `-edges {2 4 6}` in place of `-divide_by 1` and the enable launched by
  `-clock m -clock_fall`, `g` is high from 20 to 40 ps. `chronos::sta` checks
  the launch at 20 ps against the fall at 40 ps, −34 ps of slack. OpenSTA 3.1.0
  pairs both edges at 0 ps and prints −14 ps.
- Hold against a fall that `-edge_shift` puts before the rise, such as
  `-edges {1 2 3} -edge_shift {0 -60 0}` of a 0/50/100 ps clock: `chronos::sta`
  takes the clock to be high from the rise at 0 to the next fall at 90 ps, and
  gives −90 ps for an enable launched at the rise. OpenSTA 3.1.0 prints 10 ps.
- Hold against a fall more than a period after the rise, such as `{0 130}` of a
  100 ps period. `chronos::sta` holds every launch from a rise on to the fall
  the waveform states for it, −130 ps for an enable launched at 0 ps. OpenSTA
  3.1.0 prints −30 ps there, against the fall before, and −120 ps for a launch
  at 10 ps, as `chronos::sta` does. With `{10 110}` and a launch clock of 50 ps
  or 150 ps, a launch at 0 ps hides the later one from OpenSTA: −10 ps, where
  `chronos::sta` gives −60 ps.

`chronos::sta` gave the smaller hold slack wherever the two differed in 194 runs
of an AND, or an OR behind an inverter, over waveforms high for a whole period,
for more, for less and for no time. 156 of them have the same slack.
- A two-input gate whose function passes the clock at no one level, such as an
  exclusive OR: `chronos::sta` lists it as unchecked, and checks it where
  `set_clock_gating_check -high` or `-low` names the level. OpenSTA 3.1.0
  printed no check for it with or without the override.
- A level stated on an instance, with a margin and no level on its pin:
  `chronos::sta` keeps the instance's level, OpenSTA 3.1.0 returns to that of
  the function.
- A bound `-to` a clock, such as `set_max_delay 18 -to [get_clocks g]`:
  `chronos::sta` times it at the enable of a gate that clock reaches, as it does
  any other bound. OpenSTA 3.1.0 printed neither the bound nor the setup check
  there.
