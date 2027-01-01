# Minimum pulse width and minimum period

Designs of the harness's own for the checks of `chronos::sta`'s
[`TimingResult::clock_limits`], with what OpenSTA 3.1.0 printed for them.
`tests/clock_limits_sta.rs` compares the two.

`clock_limits.v` puts two flip-flops and a latch on the clock port (`_p`),
behind a buffer (`_b`) and behind the buffer and an inverter (`_n`).
`clock_limits.lib` states the limits of `FFA` and `LAT` as pin attributes and
those of `FFT` as timing groups. `all_violate.lib` is the same cells with
limits of 1000 ps: the oracle lists violations alone, so this library has it
state every width and period.

## The widths

The clock has a period of 100 ps and is high from 0 to 40 ps, with a source
transition of 25 ps. The buffer's output rises 30 ps and falls 18 ps after
its input; the inverter's rises 14 ps after its input falls and falls 11 ps
after it rises. Propagated:

| Pins | Rises at | Falls at | High | Low |
|---|---|---|---|---|
| `_p` | 0 | 40 | 40 | 60 |
| `_b` | 30 | 58 | 28 | 72 |
| `_n` | 40 + 18 + 14 = 72 | 30 + 11 = 41 | 100 + 41 − 72 = 69 | 72 − 41 = 31 |

`latency.sdc` adds a source latency of 2/11 ps (early/late) to the rising
edge and 13/16 ps to the falling one. Before the pessimism removal below, a high pulse runs from the late rise to
the early fall, 40 + 13 − 11 = 42 ps on the port; a low pulse from the late
fall to the early next rise, 100 + 2 − (40 + 16) = 46 ps. Its 7 ps of clock
uncertainty changes no width and no period in either program.

The tables of `FFT` are read at the transition of the edge that opens the
pulse: the high limit is 10 ps and the low limit 20 ps over it.

## Clock reconvergence pessimism

Both programs give it back to a width by default: the lesser of what the late
and the early arrival of either edge of the pulse differ by at the pin. Under
`latency.sdc` that is 3 ps (the 9 ps of the rising edge's source latency
against the 3 ps of the falling one's), so the port's high pulse is 45 ps and
its low pulse 49 ps. `reconverge.v` clocks a flip-flop through the OR of two
branches of different delay: the widths are 5 and 83 ps with the removal
(`reconverge.txt`) and −13 and 65 ps without it. The `*.no_crpr.txt` files
were taken with the oracle's removal off and are compared with
`AnalysisOptions::clock_reconvergence` off.

## Where the two differ

- **Ideal clocks.** In these checks the oracle delays an ideal clock by its
  network: `*.ideal.txt` states the widths of the propagated clock.
  `chronos::sta` keeps an ideal clock ideal, as in its setup and hold checks:
  no delay through the network, the stated network latency in its place, and
  the transition `set_clock_transition` states, else zero. The two agree on
  the pins on the port.
- **Forms.** The oracle reads the pin attributes and the two timing groups. It
  listed no violation of a limit stated by the pin groups `min_pulse_width`
  and `minimum_period`, which `chronos::sta` reads.
- **Several forms on one pin.** `chronos::sta` applies the largest, except
  that a `minimum_period` group supersedes `min_period`. The oracle took a
  pulse width attribute of 41 ps over a timing group of 45 ps, and a minimum
  period group of 92 ps over an attribute of 90 ps. It read the
  `rise_constraint` of a `minimum_period` timing group whose two constraints
  differed, where `chronos::sta` takes the larger.
- **Pins checked.** `chronos::sta` checks every pin with a limit that a clock
  reaches. The oracle listed pulse widths at the clock pins of flip-flops and
  latches with setup and hold checks, and no limit of the input pin of a
  buffer.

The last three were observed with OpenSTA 3.1.0 on libraries written for the
purpose and are not captured here.

## `set_min_pulse_width`

The `sdc.*.txt` files are what OpenSTA 3.1.0 printed under the widths of the
constraint file each is named after. `no_limits.lib` is `clock_limits.lib`
without a limit, so every width row from it is one SDC states.
`two_clocks.v` puts a flip-flop on each of two clocks and one behind the OR
of both, with limits of 100 ps (`two_clocks.lib`).

| Capture | Library | Design | Constraints |
|---|---|---|---|
| `sdc.overlap.txt`, `sdc.overlap_reversed.txt` | `clock_limits` | `clock_limits` | `overlap`, `overlap_reversed` |
| `sdc.pins_only.txt` | `no_limits` | `clock_limits` | `overlap` |
| `sdc.lower.txt`, `sdc.named.txt`, `sdc.partial.txt` | `clock_limits` | `clock_limits` | `lower`, `named`, `partial` |
| `sdc.latency.txt`, `sdc.latency.no_crpr.txt` | `clock_limits` | `clock_limits` | `latency_widths` |
| `sdc.reconverge.txt`, `sdc.reconverge.no_crpr.txt` | `reconverge` | `reconverge` | `reconverge_widths` |
| `sdc.two_clocks.txt` | `two_clocks` | `two_clocks` | `two_clocks` |

The comparison is within 1e-4 ps. One difference is left, in
`sdc.partial.txt`: a clock states 120 ps for both levels and the instance
`fa_b` 115 ps for the low one. For the high pulse of `fa_b/CK` the oracle
takes the library's 40 ps, not looking past the instance, and
`chronos::sta` takes the clock's 120 ps. The other captures state both levels
wherever a less specific scope would show.

`named.exported.sdc` is what the oracle wrote for `named.sdc`:

```tcl
read_liberty clock_limits.lib
read_verilog clock_limits.v
link_design clock_limits
read_sdc named.sdc
write_sdc -no_timestamp -digits 10 named.exported.sdc
```

It drops a width stated without objects, so that scope is tested on the input
file alone.

## Reproducing

From `chronos-harness/`, for a library `<lib>` (`clock_limits` or
`all_violate`) and a constraint file `<sdc>` (`clock_limits`, whose capture is
`<lib>.propagated.txt`, `latency` or `ideal`):

```sh
D=$PWD/tests/data/opensta/clock_limits
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
  --top clock_limits --lib $D/<lib>.lib --verilog $D/clock_limits.v \
  --sdc $D/<sdc>.sdc --clock-limits
```

`--no-crpr` gives the `.no_crpr.txt` files. For the `sdc.*.txt` captures,
take the library, design and constraints of the table above, with the design
as `--top`.
The `propagated` captures have no pessimism to remove. The `reconverge` captures use
`--top reconverge`, `reconverge.lib`, `reconverge.v` and `clock_limits.sdc`.
The executable is the `sta` of the `openroad/orfs` image named in
[`../README.md`](../README.md). Nothing here comes from the tool's source.

[`TimingResult::clock_limits`]: ../../../../../chronos/src/sta.rs
