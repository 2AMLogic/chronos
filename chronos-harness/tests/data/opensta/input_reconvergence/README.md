# Clock reconvergence pessimism at input delays

`tests/input_reconvergence_sta.rs` compares input delays referenced to
propagated generated clocks. The designs from
[`../clock_modes/`](../clock_modes/README.md),
[`../clock_tree/`](../clock_tree/README.md) and [`driven_clock.v`](driven_clock.v)
use `fixtures/chronos_test_stdcells.lib`.

## The credit

An input delay counts from the edge of its reference as the clock reaches
the port, under the analysis of the path it launches: early for `Min`, late
for `Max`. Where the reference is a propagated generated clock, that arrival
is the source latency of the clock, the delay of the master's path to the
pin the generated clock starts at: the insertion path. A register the same
clock captures has that path behind its clock pin too, so the early launch
and the late capture pay the same pins apart. OpenSTA 3.1.0 gives the
difference back in a `clock reconvergence pessimism` row before the library
check, and so does `chronos::sta`: the lesser of what the early and the
late arrival differ by at the last shared pin, on the edge each path has
there, as between two registers.

In `mux.sdc`, `ga` is generated on `ckmux/Z` from `m` on `clk`. The master
reaches the pin at 71.2 ps early through `bufa` and at 79.35 ps late through
`invb`, so `din` arrives at `ffa/D` 8.15 ps apart, and `ga` captures `ffa`
through the same pin:

| Endpoint | Analysis | Launch | Arrival (ps) | Required without credit (ps) | Credit (ps) | Required (ps) | Slack (ps) |
|---|---|---|---:|---:|---:|---:|---:|
| `ffa/D` | min | `ga` | 76.2 | 84.35 | −8.15 | 76.2 | 0.0 |
| `ffa/D` | max | `ga` | 84.35 | 158.2 | +8.15 | 166.35 | 82.0 |
| `ffp/D` | min | `ga` | 76.2 | 29.2 | none | 29.2 | 47.0 |
| `ffp/D` | max | `ga` | 84.35 | 111.2 | none | 111.2 | 26.85 |

Without the credit the hold check at `ffa/D` reads −8.15 ps, a violation no
edge of `ga` has. `ffp` is clocked by the master `m`, whose path to it is
the same early and late, so nothing is shared apart and nothing comes back.

The outputs `bout` and `cout` of the same runs are those of
[`../output_reconvergence/`](../output_reconvergence/README.md): the
registers that launch them share the insertion with the reference `ga`, and
are given the same 8.15 ps.

## The cases

| File | Case |
|---|---|
| `mux.txt` | the four rows above |
| `mux.no_crpr.txt` | `mux.sdc` with the oracle's credit switched off (`--no-crpr`): the uncredited required times of the table, a −8.15 ps hold slack at `ffa/D` |
| `mux.competing.txt` | a virtual clock `v`, 75 ps late at its source, as a second reference of `din`: with the credit of `ga` counted first, `v` launches the worse path to `ffa/D` under both analyses, at 80 ps, and is given nothing back |
| `mux.competing.no_crpr.txt` | the same constraints with the credit switched off: `ga` is the worse launch again, at the uncredited times |
| `mux.primary.txt` | `din` counts from the primary clock `m`: a stated source latency with no pins, nothing given back at `ffa/D` or `ffp/D` |
| `mux.ideal.txt` | the master alone propagated: the ideal `ga` keeps the two source latencies and gives nothing back, at the input or at the outputs |
| `mux.virtual.txt` | `din` counts from `v` alone: the same `ffa/D` as the competing case, and `ffp/D` by `v` too |
| `mux.fall.txt` | `din` counts from the falling edge of `ga`, which reaches `ckmux/Z` 1 ps apart, early from late: the lesser spread comes back (below) |
| `two_ports.txt` | in `../clock_tree/mux_shared.v`, `d` counts from `g`, which reaches `mux/Z` from `a` early and from `b` late: the whole 13.5 ps insertion comes back at `launch/D`, whose clock pin is that source pin |
| `driven_clock.txt` | the input and output delays count from `g` before the driving cell on `gclock`. Neither shares the driver's 6.9 ps late delay. |

The endpoints the input delay reaches, under each case:

| Case | `ffa/D` launch | `ffa/D` min (ps) | `ffa/D` max (ps) | `ffp/D` launch | `ffp/D` min (ps) | `ffp/D` max (ps) |
|---|---|---:|---:|---|---:|---:|
| `mux` | `ga` | 76.2 / 76.2 / 0.0 | 84.35 / 166.35 / 82.0 | `ga` | 76.2 / 29.2 / 47.0 | 84.35 / 111.2 / 26.85 |
| `mux.competing` | `v` | 80.0 / 84.35 / −4.35 | 80.0 / 158.2 / 78.2 | `ga` | 76.2 / 29.2 / 47.0 | 84.35 / 111.2 / 26.85 |
| either, credit off | `ga` | 76.2 / 84.35 / −8.15 | 84.35 / 158.2 / 73.85 | `ga` | 76.2 / 29.2 / 47.0 | 84.35 / 111.2 / 26.85 |
| `mux.primary` | `m` | 5.0 / 84.35 / −79.35 | 5.0 / 158.2 / 153.2 | `m` | 5.0 / 29.2 / −24.2 | 5.0 / 111.2 / 106.2 |
| `mux.ideal` | `ga` | 76.2 / 84.35 / −8.15 | 84.35 / 158.2 / 73.85 | `ga` | 76.2 / 29.2 / 47.0 | 84.35 / 111.2 / 26.85 |
| `mux.virtual` | `v` | 80.0 / 84.35 / −4.35 | 80.0 / 158.2 / 78.2 | `v` | 80.0 / 29.2 / 50.8 | 80.0 / 111.2 / 31.2 |
| `mux.fall` | `ga`, falling | 122.875 / 83.35 / 39.525 | 123.875 / 159.2 / 35.325 | `ga`, falling | 122.875 / 29.2 / 93.675 | 123.875 / 111.2 / −12.675 |
| `two_ports` | `g` at `launch/D` | 71.6 / 26.6 / 45.0 | 85.1 / 122.1 / 37.0 | | | |

Each cell is arrival / required / slack.

### The competing launch

Each input delay is a launch of its own, and is given its credit before the
worst path to the endpoint is chosen. In `mux.competing.sdc` the path by
`ga` is the worse one before the credit, 76.2 ps early against 80 ps, and
the better one after it, 0 against −4.35 ps of hold slack. Both tools select
`v` under both analyses with the credit on, and `ga` with it off. The slack,
the arrival and the required time of `ffa/D` in `TimingResult::slacks` are
those of the selected path.

### The falling reference

`din` counts from the falling edge of `ga`, which reaches `ckmux/Z` at
67.875 ps early and 68.875 ps late, 1 ps apart, where the rising edge that
captures `ffa` is 8.15 ps apart. Each edge is read on its own path, and the
lesser spread is given back: −1 ps off the hold requirement and +1 ps onto
the setup requirement.

### A combinational output

The test also runs a variant of `mux` in memory. To reproduce it, connect
the input of `ub` in `clock_modes.v` to `din` and append these constraints
to `mux.sdc`.

```tcl
set_output_delay -min -20 -clock ga [get_ports bout]
set_output_delay -max 70 -clock ga [get_ports bout]
```

OpenSTA 3.1.0 gives no credit at `bout`. The arrival and requirement are
96.2 and 99.35 ps for min, 104.35 and 101.2 ps for max. Both violations
also appear as −3.15 ps of slack at `ub/A` and `ub/Z` in Chronos. The
same input earns 8.15 ps at `ffa/D`, and the register driving `cout`
keeps its 8.15 ps credit. With the same changes to `mux.competing.sdc`,
`v` wins at `ffa/D` and `ga` still gives the worst slack at `bout`.

### A driving cell at the generated clock source

In [`driven_clock.sdc`](driven_clock.sdc), the input delay at `d` and the
output delay at `q` both count from the source latency of `g`. Only the
path to `capture/CK` pays the 6.9 ps late delay of the port driver.
Crediting that delay would turn the hold violation at `capture/D` into
+1 ps of slack. OpenSTA 3.1.0 and Chronos measure the spread before the
driver on both edges.

| Driver | Source early / late (ps) | Credit magnitude (ps) | Hold arrival / required / slack (ps) | Setup arrival / required / slack (ps) |
|---|---|---:|---|---|
| `-max`, 10 fF | 0 / 0 | 0 | 6 / 11.9 / −5.9 | 6 / 87 / 81 |
| `-max`, 10 fF | 1 / 4 | 3 | 7 / 12.9 / −5.9 | 10 / 91 / 81 |
| `-min`, 3.5 fF | 1 / 4 | 3 | 7 / 6 / 1 | 10 / 94 / 84 |

The capture covers the first row. For the second, append
`set_clock_latency -source -early 1 [get_clocks g]` and
`set_clock_latency -source -late 4 [get_clocks g]`. For the third, also
change the driver to `-min` and the added load to 3.5 fF. The early driver
delay of 3 ps then puts both port arrivals at 4 ps. The test checks all
three rows at `d` and `capture/D`. Adding a 12 ps input delay on a virtual
100 ps clock to the first case makes it win setup while `g` still wins hold.

The child clock test puts an inverter between `gclock` and two registers.
The rising and falling source edges have spreads of 3 and 1 ps. The I/O
paths share the lesser 1 ps. Between registers the last shared pin is the
inverter output, where the full 38 − 31.4 = 6.6 ps comes back.

The master port test generates `g` at a buffer output. The register
clocked directly by the master shares 3 ps at its port with each I/O
reference. The register clocked through the buffer shares 8.625 ps
at the buffer output, including the driver's effect on slew and delay.

## Reproducing a capture

```sh
D=chronos-harness/tests/data/opensta
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top clock_modes --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/clock_modes/clock_modes.v \
    --sdc $D/input_reconvergence/<case>.sdc [--no-crpr]
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top top --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/clock_tree/mux_shared.v \
    --sdc $D/input_reconvergence/two_ports.sdc
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top driven_clock --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/input_reconvergence/driven_clock.v \
    --sdc $D/input_reconvergence/driven_clock.sdc
```

The `<case>.no_crpr.txt` captures are `mux` and `mux.competing` with
`--no-crpr`. The captures were taken with the `sta` executable of OpenSTA
3.1.0 that the `openroad/orfs` image named in [`../README.md`](../README.md)
ships, and omit the trailing blank lines of the raw output.

## What is compared

For every endpoint of every capture and both analyses, the test compares
the clock, the arrival, the required time, the slack and the signed credit
of the path `chronos::sta` reports with the worst path the oracle reports
there, within 0.0001 ps. The `--no-crpr` captures are compared with the
analysis under `AnalysisOptions::clock_reconvergence` off. It also checks
that the slack of each register data pin in `TimingResult::slacks` is the
slack of the path reported to it, and the arrival and required time at
`ffa/D` those of its winning path, and it runs the program again on every
case whenever OpenSTA is installed.
