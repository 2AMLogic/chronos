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
without the exclusive groups. At every endpoint the arrival, the required
time, the slack and the clock reconvergence pessimism given back agree
within 0.0001 ps with the worst path of the capture.

OpenSTA reports the worst path in each clock group. Chronos keeps one
worst path per endpoint and analysis. For hold at `ffb/D` and `ffc/D`,
`ga` and `gb` tie at 25.652 ps. At `ffq/D`, both primary modes give 25 ps
of hold slack. The test accepts either tied clock and compares the times
of that clock's path. For example, at `ffq/D` the arrival and required time
are 52.65 and 27.65 ps under `mode_a`, and 66.65 and 41.65 ps under `mode_b`.

### Output reconvergence at `bout` and `cout`

The generated clock reaches the mux output at 71.2 ps early and 79.35 ps
late under `ga`. Both tools give the 8.15 ps spread back where the launch
and the output reference share that insertion path: the credit moves the
hold requirement earlier and the setup requirement later, in a `clock
reconvergence pessimism` term before the output delay. For example, the
hold path to `bout` arrives at 118.924 ps and is required at 65.2 ps, not
at the 73.35 ps of the late reference alone.

| Capture | Analysis | `bout` slack (ps) | `cout` slack (ps) | Worst path |
|---|---|---:|---:|---|
| `clock_modes.txt` | min | 53.724 | 52.224 | `ga` to `ga` |
| `clock_modes.txt` | max | −51.12 | −49.62 | `gb` to `ga` |
| `clock_modes.groups.txt` | min | 53.724 | 52.224 | `ga` to `ga` |
| `clock_modes.groups.txt` | max | 42.88 | 44.38 | `ga` to `ga` |

Each reference of an output is given its own credit before the worst is
kept, so each capture is compared with its own worst paths. The cases of
[`../output_reconvergence/`](../output_reconvergence/README.md) reduce
this to a single mode and vary the reference, and those of
[`../input_reconvergence/`](../input_reconvergence/README.md) do the same
for an input delay of `din` counting from `ga`: its path to `ffa/D` is
given the same 8.15 ps back, off the hold requirement and onto the setup
requirement, before the library check.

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
