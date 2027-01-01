# Clock gating

Designs of the harness's own for the checks at the enable of a clock gate,
with what OpenSTA 3.1.0 printed for them. `../../../clock_gating_sta.rs`
compares `chronos::sta` with the captures and needs no OpenSTA.

| Design | What is in it |
|---|---|
| `gates` | an AND and an OR clock gate; the negative controls: an AND whose output is data alone and one with a tied enable |
| `latch_and` | a flip-flop, a latch open while the clock is low and an AND: the discrete latch-based gate |
| `icg` | a library-defined latch-based integrated gate, with global SDC margins that must not apply to it |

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

The clock has a 100 ps period, rises at 10 ps and falls at 50 ps, and its
network is ideal. Setup is against the next edge after the launch, hold
against the edge paired with it as for any check. All times are ps.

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

The enable of `latch_and` leaves its latch as the latch opens at 50 ps, plus
its 1 ps delay. The `icg` cell states `setup_rising` and `hold_rising`, so both
of its checks are against the rise; its tables are 9 and 12 ps of setup and
17 and 14 ps of hold for a rising and a falling enable.

## Where the two differ

These are not in the captures.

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

### Reusing a removed clock name

In [`reuse.sdc`](reuse.sdc), clock `b` takes the only port of `a`. Chronos
removes `a` and its 30 ps setup margin. The new `a` has a 100 ps period.
The enables arrive at 20 ps, so setup slack is 100 − 20 = 80 ps at the AND
and 50 − 20 = 30 ps at the OR. Omitting the definition of `b` redefines `a`
in place and preserves the margin.

OpenSTA 3.1.0 still applies the 30 ps margin after name reuse. Setup slacks
in ps on `gates` with the single `clock_gating.lib` corner and ideal clocks
were measured on an Intel Xeon Platinum 8488C.

| SDC | Chronos `g_and/B` | Chronos `g_or/B` | OpenSTA `g_and/B` | OpenSTA `g_or/B` |
|---|---:|---:|---:|---:|
| `reuse.sdc` | 80 | 30 | 50 | 0 |
| Omit `set_clock_gating_check` | 80 | 30 | 80 | 30 |

Both runs also show a separate difference in hold checks. For `g_and/B`
and `g_or/B` respectively, Chronos uses launch edges at 100 and 0 ps
(slacks 70 and 20 ps). OpenSTA uses 0 and 100 ps (slacks −30 and 120 ps).

Run both cases from the repository root with the same `sta` as above on
`PATH` or set `OPENSTA_BIN` to its path.

```sh
D=chronos-harness/tests/data/opensta/clock_gating
mkdir -p target
sed '/^set_clock_gating_check/d' "$D/reuse.sdc" > target/no_margin.sdc
for sdc in "$D/reuse.sdc" target/no_margin.sdc; do
  cargo run -p chronos-harness --example sta_report -- --top gates \
    --lib "$D/clock_gating.lib" --verilog "$D/gates.v" --sdc "$sdc" --raw
  cargo run -p chronos --bin chronos -- report --top gates \
    --liberty "$D/clock_gating.lib" --verilog "$D/gates.v" --sdc "$sdc" \
    --out target/gates.json
  jq '.paths[] | select(.check == "gating_setup" or .check == "gating_hold") |
      {endpoint, check, slack_ps}' target/gates.json
done
```
