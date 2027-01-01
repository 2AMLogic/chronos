# Clock modes: `-add` on `create_clock` and `create_generated_clock`

A design of the harness's own for `tests/clock_modes_sta.rs`: one input
carries two clocks, the output of a mux on its network carries two generated
clocks of them, and a divider halves one of those into a third. Its cells are
those of `fixtures/chronos_test_stdcells.lib`.

```
clk -> ckbuf -> clk1 -> bufa -> a --.
                 -> invb -> b ----'+-> ckmux -> m (ga, gb) -> ffa, ffb, ffc, ffdiv
                 -> ffp -> ffq                            ffdiv/Q (gd) -> ffd
```

## The constraints

`clock_modes.sdc` defines `mode_a` (100 ps, `{0 50}`) and `mode_b` (60 ps,
`{10 40}`) on `clk`, the second with `-add`. On `ckmux/Z`, `ga` takes
`mode_a` undivided and `gb` halves `mode_b`, both with `-add` and so with
`-master_clock`; `gd` halves `ga` from `ffdiv/Q`. Every clock is propagated
and `mode_b` has a source latency of 4 ps. `din` has an input delay against
each mode and the outputs an output delay against the clocks that capture
them, the later ones with `-add_delay`.

| File | Case |
|---|---|
| `clock_modes.txt` | the constraints above |
| `clock_modes.groups.txt` | `mode_a` and `mode_b` physically exclusive, `{ga gd}` and `gb` logically exclusive |
| `clock_modes.widths.txt` | a high pulse width of 55 ps on `mode_a` and 40 ps on `mode_b`, as the violation table of `report_check_types -min_pulse_width` |
| `clock_modes.exported.sdc` | what the oracle's `write_sdc` writes for the first case, read back by the test |

Reproduce a capture with

```sh
OPENSTA_BIN=/path/to/sta cargo run -q -p chronos-harness --example sta_report -- --raw \
    --top clock_modes --lib fixtures/chronos_test_stdcells.lib \
    --verilog chronos-harness/tests/data/opensta/clock_modes/clock_modes.v \
    --sdc chronos-harness/tests/data/opensta/clock_modes/<case>.sdc [--clock-limits]
```

The test repeats both timing runs and the pulse-width check whenever
OpenSTA is installed.

## What is compared

The harness compares the clock names, periods and waveforms and checks
the full set of 11 endpoints under both min and max analysis, with and
without the exclusive groups. At nine endpoints, arrival, required time
and slack agree within 0.0001 ps. At the two remaining outputs, arrival
agrees and the test checks the known difference in required time and slack.

OpenSTA reports the worst path in each clock group. Chronos keeps one
worst path per endpoint and analysis. For hold at `ffb/D` and `ffc/D`,
`ga` and `gb` tie at 25.652 ps. At `ffq/D`, both primary modes give 25 ps
of hold slack. The test accepts either tied clock and compares the times
of that clock's path. For example, at `ffq/D` the arrival and required time
are 52.65 and 27.65 ps under `mode_a`, and 66.65 and 41.65 ps under `mode_b`.

### Output reconvergence at `bout` and `cout`

The generated clock reaches the mux output at 71.2 ps early and 79.35 ps
late under `ga`. OpenSTA credits the 8.15 ps spread where the launch and
output reference share that insertion path. The credit moves the hold
requirement earlier and the setup requirement later. Chronos gives no
reconvergence credit to output checks, so both slacks are 8.15 ps lower.
For example, the hold path to `bout` arrives at 118.924 ps in both tools.
OpenSTA requires 65.2 ps and Chronos requires 73.35 ps.

This difference also occurs on main at `293a765` with a single mode. The
[reproduction in #337](https://github.com/2AMLogic/chronos/issues/337)
uses one primary clock on `clk` and one generated clock on `ckmux/Z`.

## The same pin as source and target

Both `ga` and `gb` name `ckmux/Z` as their `-source` and target. The sweep
stops the master at that pin, so the insertion analysis starts at every
source port of the selected master. The earlier path passes through
`bufa` and `ckmux/A`, the later through `invb` and `ckmux/B`. The test
adds `din` as a second master port in both orders. Only `clk` leads to the
mux, so the early and late latencies stay the same.

### Combinational insertion at the mux

To reproduce the edge checks, replace `-divide_by 1` on `ga` in
`clock_modes.groups.sdc` with each option below and run the capture command
with and without `--no-crpr`. The table gives the setup path to `ffb/D` in
ps. The required time includes the credit.

| Options | Arrival | Required | Slack | Slack without credit |
|---|---:|---:|---:|---:|
| `-combinational` with or without `-divide_by 1` | 103.7 | 159.35 | 55.65 | 55.65 |
| `-combinational -invert` | 161.85 | 217.5 | 55.65 | 55.65 |
| `-combinational -edges {2 3 4}` | 161.85 | 217.5 | 55.65 | 55.65 |
| `-combinational -multiply_by 2` | 111.85 | 117.5 | 5.65 | −2.5 |

With `-combinational` alone, the rise of `ga` comes from a rise of the
master through `bufa`. Inversion or selecting edge 2 takes the master
fall through `invb`. In each case the same branch supplies both bounds.
Multiplication allows both branches, giving 8.15 ps of reconvergence
credit on the shared path.
