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
| `master_launch.txt` | The primary clock `m` launches data to `ffb/D` and `pout`. Both paths share `ckbuf/Z` with the generated clock `ga` and receive 2 ps of credit. |
| `master_launch.control.txt` | With the early fall of `m` at 2 ps, both early edges of `ga` come from a master rise. Only setup gets credit. |
| `master_launch.no_crpr.txt`, `master_launch.control.no_crpr.txt` | both with the oracle's credit switched off (`--no-crpr`): no term, and the spread paid in full |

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

### Different master edges

In [#341](https://github.com/2AMLogic/chronos/issues/341), the primary
clock `m` launches `ffp` and `ffq`. The rising edge of `ga` on `ckmux/Z`
clocks `ffb` and references `pout`. The last shared pin is `ckbuf/Z`.
Each master transition has 2 ps of spread there. OpenSTA 3.1.0 gives
that spread back once, before the check or the output delay.

| Path | Analysis | Arrival (ps) | Required without credit (ps) | Credit (ps) | Required (ps) | Slack (ps) |
|---|---|---:|---:|---:|---:|---:|
| `ffp → ffb/D` | min | 54.85 | 85.9 | −2 | 83.9 | −29.05 |
| `ffp → ffb/D` | max | 59.85 | 160.325 | +2 | 162.325 | 102.475 |
| `ffq → pout` | min | 72 | 77.35 | −2 | 75.35 | −3.35 |
| `ffq → pout` | max | 77 | 167.2 | +2 | 169.2 | 92.2 |

At a shared insertion pin, the master port and transition selected in
one analysis must also be retained in the other. The falling edge of
`ga` matters even for a rising-edge check. The table shows which master
transition each insertion uses.

| Constraints | Early rise of `ga` | Early fall | Late rise | Late fall |
|---|---|---|---|---|
| `master_launch.sdc` | rise via `bufa` | fall via `bufa` | fall via `invb` | rise via `invb` |
| `master_launch.control.sdc` | rise via `bufa` | rise via `invb` | fall via `invb` | rise via `invb` |

The control puts the early fall of `m` at 2 ps. The two paths for the
early fall of `ga` tie and the one through `invb` wins. The late rise of
`ga` now lacks an early master fall, so the hold requirements stay at
85.9 ps and 77.35 ps. Setup still gets 2 ps. Changing the master phase
leaves this selection unchanged. An inverter at `ffb/CK` makes the
register capture on the fall of `ga`, which retains the master rise
under both analyses and earns 2 ps on hold too.

The falling delays of `bufa` and `invb` are 20.45 and 21.45 ps for
these loads. Their difference depends on load and derates. To change
the winning path without moving either arrival at `ckbuf/Z`, use
`master_launch.sdc`, set the output delay at `pout` to 9 ps and append
`set_timing_derate -early -clock -cell_delay 0.9 [get_cells invb]`.
The early fall of `ga` now uses `invb`, as in the control. The hold
path at `pout` arrives at 72 ps against 73.35 ps required, a violation
of 1.35 ps.

The same rule applies to a generated launch and to each ancestor of a
divided clock. Another generated clock can retain the missing transition
where its insertion crosses the shared pin. In the control, generating
a second clock from `clk` at `ffp/CK` retains the early master fall at
`ckbuf/Z`. Generating it at `ckbuf/A` instead means the two generated
clocks share the master network only through `ckbuf/A`. Ordinary
propagation of `m` stops there, so both master transitions must then
be retained by insertion paths through that pin.
A late derate of 1.05 on `ckbuf` adds 1.21 ps downstream, leaving the
shared spread at 2 ps in the base case. The
[regression tests](../../../output_reconvergence_sta.rs) give the
netlist and constraint changes for each comparison.

### A generated clock on one mux branch

Move `ga` to `ffb/CK`, set the period of `m` to 54 ps and make it the
master of `gd`. Add a propagated clock `k` derived from `clk` with
`-divide_by 1` and a minimum output delay of −37 ps at `cout` against
`ga`. The two placements of `k` in the table leave the early and late
insertions of `ga` unchanged. Times are in ps.

| Target of `k` | Check | Arrival | Credit | Required | Slack |
|---|---|---:|---:|---:|---:|
| `invb/ZN` | `ffc/D` setup | 114.85 | 0 | 114.35 | −0.5 |
| `invb/ZN` | `cout` hold | 118.424 | 0 | 119.35 | −0.926 |
| `ffc/CK` | `ffc/D` setup | 114.85 | +2 | 116.35 | 1.5 |
| `ffc/CK` | `cout` hold | 118.424 | −2 | 117.35 | 1.074 |

The late rise of `ga` comes from a fall of `m` via `invb`. The early
fall of `ga` retains that master edge via `bufa`, where it drives a
fall at `ckmux/Z`. Credit still needs an early **rise** at that pin
from the same master fall. With `k` at `invb/ZN`, the ordinary rise via
the inverter belongs to `k`. With `k` at `ffc/CK`, it belongs to `m`
and supplies the missing rise even though both paths are insertions.
Disabling credit gives the first two rows for either placement.

Insertion searches can cross a sibling clock's source even when
ordinary propagation stops there. For instance, `gd` takes its late
path via `invb` even with `k` on that branch. Its path from `clk` must
still pass through the named `-source` pin `ffdiv/CK`.

### Two muxes in series

The [two-mux tests](../../../output_reconvergence_sta.rs) feed a second
buffer and inverter from the first mux. Their outputs drive the second
mux, with `k` starting at its B input. For a late rising insertion at
`ckmux/Z`, the master falls and passes through `invb` and `bufc`. The
earlier route through `bufa` and `invd` crosses the source of `k`.
The ordinary master can supply its early rise only through `invb` and
`bufc`. The spread uses that arrival and the selected late insertion.

With the 9 ps late source latency, the two arrivals relative to the
master fall are 124.014 and 133.410 ps. The first mux has 14.9 ps early
and 16 ps late slew. That accounts for the 0.396 ps of spread left
when the source latency is removed. The tests check the winning path
and pin slack against the following OpenSTA 3.1.0 measurements in ps.

| Early factor on `bufa` | Check | Arrival | Slack without credit | Credit | Slack |
|---|---|---:|---:|---:|---:|
| 0.5 | `ffc/D` hold, 10 ps uncertainty | 134.7778 | −12.1481 | −9.396 | −2.7521 |
| 0.5 | `ffd/D` hold | 133.5778 | −35.4481 | −9.396 | −26.0521 |
| 0.7 | `ffd/D` hold, no source latency | 137.6678 | −22.3581 | −0.396 | −21.9621 |
| 0.7 | `ffc/D` setup, no source latency | 156.91 | 5.254 | +0.396 | 5.65 |

The first two rows use a period of 102 ps and `ga` at `ffc/CK`. The
other two use a period of 100 ps and `ga` at `ffb/CK`. Explicit edges
on `ga` can retain the master fall through the B input. The tests also
move `k` to the first mux, where a retained master arrival can continue
through the inverter to the second mux.

### A named source between the muxes

An intermediate `-source` ties both bounds of an insertion to one
terminal. On the two-mux design, take a period of 100 ps, a late derate
of 1.2 on `invd`, `k` at `ckm0/B` with `-edges {1 2 3}`, and `ga` at
`ffc/CK` with `-source ckmux/A`. The setup check at `ffc/D` arrives at
209.235 ps and has −5.221 ps of slack without credit.

| Edges of `ga` | Credit (ps) | Slack (ps) |
|---|---:|---:|
| `-edges {1 2 3}` | 0.396 | −4.825 |
| `-divide_by 1` | 6.106 | 0.885 |

With explicit edges, the rise of `ga` reaches `ckmux/Z` at 115.864 ps
early and 116.260 ps late, both through `ckmux/A`. `gd` has a late rise
there at 127.735 ps through `ckmux/B`, which must not widen the spread
of `ga`. With `-divide_by 1` the late rise of `ga` comes from a master
fall, so no late rise through A matches the early one and the other
insertions supply it.

The launch side follows the same rule. With a period of 89 ps and no
derate, put `ga` at `ffb/CK` with `-source invb/ZN -edges {1 2 3}` and
`k` at `ffc/CK` with `-edges {2 3 4}`. The late rise of `ga` at
`ckmux/Z` is at 122.135 ps and its early rise via `invb` at 121.629 ps.
Setup at `ffc/D` gets 0.506 ps back and fails by 0.85 ps. The early
arrival via `bufa`, at 115.864 ps, would turn that into a pass. The
slack without credit is −1.356 ps.

In both cases the rise of `ga` comes from a rise of `m`. With
`-edges {2 3 4}` it comes from a fall, and OpenSTA pairs the insertion
with another arrival at the pin. Take a period of 102 ps, a 3 ps late
source latency, an early derate of 0.5 on `bufc` and a late derate of
1.2 on `invb`. Put `ga` at `ffb/CK` with `-source bufa/Z` and `k` at
`ffc/CK` with `-divide_by 2`. Setup at `ffc/D` gets 9.956 ps back and
fails by 1.5 ps. This rule is inferred from measured reports.

The first two cases come from the review of
[#346](https://github.com/2AMLogic/chronos/pull/346). All values are from
OpenSTA 3.1.0.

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

OpenSTA 3.1.0 also credits an input delay that counts from a propagated
generated clock at a register the same clock captures. Chronos still
omits this credit ([#340](https://github.com/2AMLogic/chronos/issues/340)).

On cascaded muxes, different intermediate `-source` pins can still
change which master paths OpenSTA 3.1.0 pairs across insertions.
Chronos pairs the two bounds of one constrained insertion with each
other only under the conditions above. Across
insertions it retains an extremum per master and pin transition. It does
not keep every combination of intermediate terminals apart. Credit can
differ in either direction, including by more than the 0.4 to 0.5 ps
that a difference in slew can account for on this design.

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
for case in master_launch master_launch.control; do
  OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
      --top master_launch --lib fixtures/chronos_test_stdcells.lib \
      --verilog $D/output_reconvergence/master_launch.v --sdc $D/output_reconvergence/$case.sdc
  OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
      --top master_launch --lib fixtures/chronos_test_stdcells.lib \
      --verilog $D/output_reconvergence/master_launch.v --sdc $D/output_reconvergence/$case.sdc \
      --no-crpr
done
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
that `TimingResult::slacks` agrees with the reported path slack at output
pins and at `ffb/D` in both master launch cases. It repeats each captured
case whenever OpenSTA is installed.
