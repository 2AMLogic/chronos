# Clock reconvergence pessimism at output delays

Cases for `tests/output_reconvergence_sta.rs`: an output delay that counts
from a propagated generated clock, on an output that a register clocked
through the same insertion path launches, or that the clock network drives
itself. Two of the netlists are those of other suites,
`../clock_modes/clock_modes.v` and `fixtures/reg_to_reg/reg_to_reg.v`, and
the third is `clock_outputs.v` here. The cells are those of
`fixtures/chronos_test_stdcells.lib`.

## The credit

The reference of an output delay is read under the opposite analysis: early
for the late analysis of the output, late for the early one. Where the
reference is a propagated generated clock, its source latency is the delay
of the master's path to the pin the generated clock starts at, the insertion
path, and a register clocked by that clock, by its master or by a clock
generated from it is launched through some of the same pins. Those pins are
then paid late on one side and early on the other. OpenSTA 3.1.0 gives the
difference back in a `clock reconvergence pessimism` row before the `output
external delay`, and so does `chronos::sta`: the lesser of what the early
and the late arrival differ by at the last shared pin, on the edge each path
has there.

In `mux.sdc`, `ga` is generated on `ckmux/Z` from `m` on `clk`. The master
reaches the pin at 71.2 ps through `bufa` and at 79.35 ps through `invb`, so
`ga` launches `ffb` and `ffc` and is the reference of `bout` and `cout`
8.15 ps apart:

| Output | Analysis | Arrival (ps) | Required without credit (ps) | Credit (ps) | Required (ps) | Slack (ps) |
|---|---|---:|---:|---:|---:|---:|
| `bout` | min | 118.924 | 73.35 | −8.15 | 65.2 | 53.724 |
| `bout` | max | 130.47 | 165.2 | +8.15 | 173.35 | 42.88 |
| `cout` | min | 117.424 | 73.35 | −8.15 | 65.2 | 52.224 |
| `cout` | max | 128.97 | 165.2 | +8.15 | 173.35 | 44.38 |

## The cases

| File | Case |
|---|---|
| `mux.txt` | the four rows above |
| `mux.bounded.txt` | `set_max_delay 80` to `bout` and `set_min_delay 10` to `cout`: the analysis a bound times is required at the bound less the output delay, 74 and 4 ps, with nothing given back, and the other analysis of each output keeps its 8.15 ps |
| `mux.competing.txt` | a virtual clock `v`, 75 ps late at its source, as a second reference of both outputs: with the credit of `ga` counted first, `v` is the worse reference under both analyses, required at 69 and 169 ps with nothing given back |
| `mux.competing.no_crpr.txt` | the same constraints with the oracle's credit switched off (`--no-crpr`): `ga` is the worse reference again, at the uncredited required times of the table |
| `mux.ideal.txt` | the master alone propagated: the ideal `ga` keeps the two source latencies and gives nothing back |
| `mux.mixed.txt` | every clock propagated, `m` 1 ps early and 3 ps late at its source, an uncertainty on `ga`, and one output for each kind of reference (below) |
| `reg_to_reg.txt` | `fixtures/reg_to_reg/clocks/source_latency_early_late.sdc` with a generated clock on `ckbuf2/Z` as the reference of `dout`: the 4 ps between the two source latencies of `clk` come back, for slacks of 40.975 and 56.025 ps |

| `clock_outputs.txt` | `ga` 4 ps apart at the output of the clock buffer `b0` and the reference of five outputs, four of them driven by the clock network itself (below) |

The outputs of `mux.mixed.sdc`, where `ga` reaches `ckmux/Z` 10.15 ps
apart on its rising edge and 3 ps apart on its falling edge:

| Output | Launch | Reference | Credit (ps) |
|---|---|---|---:|
| `bout` | `ga` | `ga`, and its half `gd` | 10.15 under either, `gd` the worse reference early and `ga` late |
| `cout` | `ga`, rising | `ga`, falling | 3, the lesser of the two edges' spreads |
| `gout` | `gd` | `ga`, its master | 10.15 |
| `pout` | `m` | `m` | none: a primary clock has no insertion path, though it launches and captures 2 ps apart |

The uncertainty of `ga` is stated before the credit, as at a check between
two registers.

The endpoints of `clock_outputs.sdc`, where `m` is 1 ps early and 5 ps late
at its source and every output counts from `ga`:

| Endpoint | Driven by | Credit (ps) | Slack, min (ps) | Slack, max (ps) |
|---|---|---:|---:|---:|
| `ckout` | `ga` through a buffer | none | 21.4 | 20.6 |
| `gateout` | `ga` through a NAND2 with the data of `ff` | none | 15.5 | 22.6 |
| `mout` | `m` through a buffer beside `b0` | none | −2.8 | 44.8 |
| `divout` | `gd`, the half of `ga`, through a buffer | none | 71.806 | 17.194 |
| `dout` | the register `ff`, clocked by `ga` | 4 | 75.806 | 21.194 |
| `fk/D` | `ga`, as the data of a register `ga` clocks | 4 | −26.9 | 62.5 |

## What is not given back

Both tools give nothing back to an output delay that counts from a primary,
a virtual or an ideal generated clock, to the analysis a path delay bound
times, or to a path on which the clock network drives the output with no
register to launch it. Such a path crosses pins of the insertion path of its
reference too, whether the clock is forwarded, divided or gated, but OpenSTA
3.1.0 states a credit of zero there, and a credit would be optimistic
against it: 4 ps at `mout` would hide the −2.8 ps hold violation. The
exclusion is for outputs alone. A register data pin the clock drives, as
`fk/D`, is given its credit by both.

Two cases that OpenSTA 3.1.0 credits are not modeled, and no capture here
depends on either:

- An input delay that counts from a propagated generated clock, at a
  register the same clock captures
  ([#340](https://github.com/2AMLogic/chronos/issues/340)).
- A launch by the master itself against a generated clock whose early and
  late insertion paths leave the master on different edges, as `ga` does
  here through `bufa` and `invb`: an output that `m` launches and `ga`
  captures, or a register check between the two
  ([#341](https://github.com/2AMLogic/chronos/issues/341)). The rule is the
  one a check between two registers already follows.

## Reproducing a capture

```sh
D=chronos-harness/tests/data/opensta
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top clock_modes --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/clock_modes/clock_modes.v \
    --sdc $D/output_reconvergence/<case>.sdc [--no-crpr]
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top clock_outputs --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/output_reconvergence/clock_outputs.v \
    --sdc $D/output_reconvergence/clock_outputs.sdc
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top reg_to_reg --lib fixtures/chronos_test_stdcells.lib \
    --verilog fixtures/reg_to_reg/reg_to_reg.v \
    --sdc $D/output_reconvergence/reg_to_reg.sdc
```

The captures were taken with the `sta` executable of OpenSTA 3.1.0 that the
`openroad/orfs` image named in [`../README.md`](../README.md) ships, and
omit the trailing blank lines of the raw output. That executable prints
`../clock_modes/clock_modes.txt` again byte for byte up to those lines.

## What is compared

For every endpoint of every capture and both analyses, the test compares
the clock, the arrival, the required time, the slack and the signed credit
of the path `chronos::sta` reports with the worst path the oracle reports
there, within 0.0001 ps. The `--no-crpr` capture is compared with the
analysis under `AnalysisOptions::clock_reconvergence` off. It also checks
that the slack of each output pin in `TimingResult::slacks` is the slack of
the path reported to it, and it runs the program again on every case
whenever OpenSTA is installed.
