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

The test runs the program again on every case whenever it is installed.

## What is compared

The clocks, and the slack, arrival and required time of the endpoints that
one clock captures, within 0.0001 ps: `ffd/D` and `gout`, which `gd` alone
captures. Both clocks reach every other register and output, and there the
two programs differ in which mode's path is the worst one, so the test
compares those endpoints by their clocks alone:

- At `ffq/D`, both programs time `ffp -> ffq` under each mode with the same
  arrival and required time, 52.65 and 27.65 ps under `mode_a` and 66.65 and
  41.65 ps under `mode_b`, and both hold slacks are 25 ps. The oracle
  reports the `mode_a` path; `chronos::sta` the `mode_b` one.
- At `bout` and `cout`, captured by `ga` with 6 ps of output delay and by
  `gb` with 9 ps, the oracle's worst early path under `ga` arrives 8.15 ps
  later than the one of `chronos::sta`: it gives back the 8.15 ps by which
  the late and early clock paths of `ga` differ at `ffb/CK` as clock
  reconvergence pessimism with the sign that makes the requirement earlier,
  which `chronos::sta` does not.

The tests state both so that a change in either program is seen. What the
design shows beyond that is checked against the analysis alone: the two
modes are told apart by the period of each clock and the group of each path,
the groups cut the paths that cross them and keep those within, and a pulse
width stated for one clock is checked against that clock's pulses at a pin
both reach.

## The same pin as source and target

`-add` on a pin has the generated clock name its own pin as `-source`, as
`ga` and `gb` do. The sweep stops the master at that pin, so the insertion
path of such a clock is taken from the master's port to the pin through the
netlist, as the oracle does: the capture path of `ffa` under `ga` runs
through `invb` and `ckmux/B`, the later of the two branches under the early
analysis.
