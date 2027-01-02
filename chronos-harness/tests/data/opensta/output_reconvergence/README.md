# Clock reconvergence pessimism at output delays

`tests/output_reconvergence_sta.rs` compares output delays referenced to
propagated generated clocks. The outputs are driven by flip-flops, latches
or the clock network itself. The latch design uses `../latches/latches.lib`.
The other designs use `fixtures/chronos_test_stdcells.lib`.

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
| `two_ports.txt` | Two ports of one master clock feed the mux that generates `g`. Both `capture/D` and `q` get 13.5 ps back. |
| `two_ports.competing.txt` | A second reference `v` sets both requirements at `q` once `g` gets its credit. |
| `latch_output.txt` | Two latches share an opening clock. The enable controls setup at `y` and the data controls setup at `z`. |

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

### Two master ports

In `../clock_tree/mux_shared.v`, the rising edge of `g` reaches `mux/Z`
at 21.6 ps through `a` and 35.1 ps through `b`. The same generated source
pin launches the data and supplies the output reference. The 13.5 ps
spread is shared even though the master ports differ. The independent
clocks in [the clock tree suite](../clock_tree/README.md) still get zero
credit on this netlist.

| References at `q` | Credit enabled | Worst reference | Min slack (ps) | Max slack (ps) |
|---|---|---|---:|---:|
| `g` | Yes | `g` | 85.75 | 8.55 |
| `g` and `v` | Yes | `v` | 77.35 | 3.45 |
| Either case | No | `g` | 72.25 | −4.95 |

### Latch openings

In `latch_output.v`, the early and late openings are 46 and 66 ps. Both
setup candidates at an output use the opening's 20 ps credit. At `y`
the data arrives at 55 ps and waits for the late opening. At `z` it
arrives at 75 ps and passes straight through. Each latch adds 1 ps.

| Output | Arrival (ps) | Required (ps) | Setup slack (ps) | Setup slack with credit off (ps) |
|---|---:|---:|---:|---:|
| `y` | 67 | 71 | 4 | −16 |
| `z` | 76 | 71 | −5 | −25 |

At a downstream register, transparent data starts a new setup path at D
without an opening credit. The [clock tree suite](../clock_tree/README.md)
covers the case where that data controls setup after credit.

The test also runs `latch_output.sdc` with `din` counting from `ga`.
Append `set_input_delay 90 -clock ga [get_ports din]` to reproduce the
first row. For the second, use 9 ps instead and append
`set_clock_latency -source -late -fall 6 [get_clocks m]`.

| Arrival at `latch1/D` (ps) | Opening credit (ps) | Closing credit (ps) | Borrowed (ps) | Limit (ps) | Chronos setup slack (ps) |
|---:|---:|---:|---:|---:|---:|
| 156 | 20 | 20 | 90 | 100 | 10 |
| 75 | 20 | 5 | 9 | 85 | 76 |

OpenSTA 3.1.0 reports the opening credit at `latch1/D`. Chronos checks
setup at the closing edge and reports that edge's credit. Both measure
borrowing from the credited opening at 66 ps to the arrival, with a limit
set by the credited closing at 166 or 151 ps. Chronos reports the same
borrow and limit on the path through the latch to `y`.

The rows use zero uncertainty. Adding
`set_clock_uncertainty -setup 2 [get_clocks ga]` to the second case
leaves 74 ps unused in both tools. Chronos subtracts the margin from
the limit (9 ps borrowed of 83 ps). OpenSTA charges it at the opening
(11 ps of 85 ps).

A `set_max_delay` to D takes the place of the closing edge, and the window
moves with it. For these rows `din` has only
`set_input_delay 6 -clock ga -clock_fall`, the output delay is 100 ps, and
the bound is `-to [get_pins latch1/D]`. Data arrives at 72 ps. The credited
opening is the bound plus 46 ps of early latency and 20 ps of credit, less
the 100 ps width.

| Bound (ps) | Credited opening (ps) | Borrowed, both tools (ps) | Limit (ps) | Chronos setup slack (ps) |
|---:|---:|---:|---:|---:|
| 6 | −28 | 100 | 100 | 0 |
| 7 | −27 | 99 | 100 | 1 |
| 8 | −26 | 98 | 100 | 2 |

With `--no-crpr` and the 7 ps bound both tools give −19 ps of slack. Chronos
reports the 119 ps the data would need, OpenSTA the 100 ps it can have.

The tools differ when the rise of `ga` launches the same data. Chronos gives
the same numbers as for the fall. OpenSTA applies the bound at the opening
edge and lends the window after it: at 7 ps it reports nothing borrowed and
1 ps of slack, and with `set_input_delay 30` 23 ps borrowed and 0 ps of slack,
where Chronos reports −23 ps.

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

An input delay can earn credit at a register. A
[combinational path from input to output](../input_reconvergence/README.md#a-combinational-output)
earns none, even if both ports reference the same generated clock.

One case that OpenSTA 3.1.0 credits is not modeled here, and no capture
depends on it:

- A launch by the master itself against a generated clock whose early and
  late insertion paths leave the master on different edges, as `ga` does
  here through `bufa` and `invb`: an output that `m` launches and `ga`
  captures, or a register check between the two
  ([#341](https://github.com/2AMLogic/chronos/issues/341)). The rule is the
  one a check between two registers already follows. An input delay that
  counts from `ga` into a register `m` clocks follows it too: with `m` 1
  ps early and 3 ps late at its source, OpenSTA 3.1.0 gives the path from
  `din` to `ffp/D` the 2 ps of `ck1` back, and `chronos::sta` nothing.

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
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top top --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/clock_tree/mux_shared.v \
    --sdc $D/output_reconvergence/two_ports.sdc
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top latch_output --lib $D/latches/latches.lib \
    --verilog $D/output_reconvergence/latch_output.v \
    --sdc $D/output_reconvergence/latch_output.sdc
```

Use `two_ports.competing.sdc` in the fourth command for the second
reference. Append `--no-crpr` to run with credit disabled.

The captures were taken with the `sta` executable of OpenSTA 3.1.0 that the
`openroad/orfs` image named in [`../README.md`](../README.md) ships, and
omit the trailing blank lines of the raw output. That executable prints
`../clock_modes/clock_modes.txt` again byte for byte up to those lines.

## What is compared

For every endpoint of every capture and both analyses, the test compares
the clock, the arrival, the required time, the slack and the signed credit
of the path `chronos::sta` reports with the worst path the oracle reports
there, within 0.0001 ps. At latch data pins the comparison accounts for
[unused borrowing time](../latches/README.md#comparison-with-opensta)
and checks both the borrow and its limit. The `--no-crpr` capture is compared with the
analysis under `AnalysisOptions::clock_reconvergence` off. It also checks
that the slack of each output pin in `TimingResult::slacks` is the slack of
the path reported to it, and it runs the program again on every case
whenever OpenSTA is installed.
