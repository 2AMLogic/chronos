# Timing diagnostics

`chronos::diagnostics::diagnostics` reads an analysis and states slack
histograms and per-stage breakdowns of the worst paths.
`chronos_harness::diagnostics::DiagnosticsReport` is the same as JSON. No CLI
command writes it yet.

```rust,ignore
let diagnostics = chronos::diagnostics::diagnostics(&netlist, &result, &DiagnosticsOptions {
    bin_edges_ps: vec![-100.0, 0.0, 100.0],
    worst_paths: 10,
})?;
let json = DiagnosticsReport::new(&netlist.module, &diagnostics).to_json()?;
```

It is one analysis of one corner. Times are ps and capacitances fF. For a
view over several corners, `chronos guidance` states the limiting corner of
each net's slacks and electrical margins: see
[the command](../README.md#guidance-over-several-corners) and its merge rules.

## Options

| Option | Rule |
|---|---|
| `bin_edges_ps` | 1 to 1000 edges (`MAX_BIN_EDGES`), finite, strictly increasing |
| `worst_paths` | 0 to 1000 per analysis (`MAX_WORST_PATHS`) |

Anything else is a `DiagnosticsError`; nothing is clamped.

## Endpoints and bins

An endpoint is a pin with a timing check, or an output or bidirectional port.
It is *constrained* under an analysis when a path is timed to it, and
*unconstrained* otherwise. Unconstrained endpoints include:

- an output with no output delay that no path delay bound times;
- a checked pin that no timed path reaches (for example one tied to a
  constant);
- an endpoint whose every path a `set_false_path` removes;
- an endpoint with no check under that analysis.

They are counted in `unconstrained_endpoints` and appear nowhere else.

For edges `e0 … ek` the histogram has `k + 2` counts, for `(-inf, e0)`,
`[e0, e1)`, …, `[ek, +inf)`. A slack equal to an edge is in the bin that starts
there; comparisons are exact. The counts add up to `constrained_endpoints`.

## JSON, schema version 1

Fields are in a fixed order, so the same design gives the same bytes. A field
that does not apply is left out. `schema_version` changes when a field is
removed, renamed or takes another meaning.

Top level: `schema_version`, `design`, `bin_edges_ps`, `setup`, `hold`.

`setup` and `hold`:

| Field | Meaning |
|---|---|
| `constrained_endpoints`, `unconstrained_endpoints` | as above |
| `worst_slack_ps` | least slack, not capped at zero; absent with no path |
| `total_negative_slack_ps` | sum of the negative slacks, else 0 |
| `failing_endpoints` | endpoints with slack below 0 |
| `histogram` | bin counts |
| `worst_paths` | breakdowns, by slack, then endpoint name |

A breakdown:

| Field | Meaning |
|---|---|
| `endpoint`, `startpoint`, `clock` | `clock` is the capture clock |
| `slack_ps`, `arrival_ps`, `required_ps` | the path's totals |
| `start_arrival_ps` | arrival at the first pin |
| `launch_reference` | `edge_ps`, `latency_ps`, `input_delay_ps` before the first pin |
| `launch_clock_latency_ps` | source and network latency of the launch clock |
| `stages` | launch clock network, then data |
| `capture` | `time_ps`, `reference`, `clock_latency_ps`, `stages` |
| `margins` | `path_delay_ps`, `uncertainty_ps`, `reconvergence_credit_ps`, `check` (`kind`, `delay_ps`), signed as added to `capture.time_ps` |
| `borrows` | latch time borrowing: `pin`, `borrowed_ps`, `limit_ps` |

`check.kind` is `setup`, `hold`, `recovery`, `removal` or `output_delay`.

A stage is a cell arc and the wire its output drives:

| Field | Meaning |
|---|---|
| `kind` | `clock` or `data` |
| `cell`, `from_pin`, `from_edge`, `cell_delay_ps` | the arc; absent for a port |
| `pin`, `edge`, `slew_ps`, `load_ff`, `fanout` | the driving pin |
| `load_pin`, `wire_delay_ps`, `load_slew_ps` | the wire to the next pin of the path; delay 0 without parasitics |
| `latch_wait_ps` | time data waited for a latch to open |
| `clock_latency_ps` | ideal clock network latency paid here |
| `arrival_ps` | arrival at the end of the stage |

Under `set_timing_derate`, `cell_delay_ps` and `wire_delay_ps` are the scaled
delays, so the parts add up as without a derate. A stage does not state the
factor. A latch wait is not scaled.

## How the parts add up

Within 1e-6 ps (`SUM_TOLERANCE_PS`):

- `arrival_ps = start_arrival_ps + Σ (cell_delay_ps + wire_delay_ps +
  clock_latency_ps + latch_wait_ps)` over `stages`;
- `start_arrival_ps` is the sum of `launch_reference`, when present;
- `capture.time_ps` is the sum of `capture.reference` and the same sum over
  `capture.stages`, or 0 without a reference. For a path under `set_max_delay`
  or `set_min_delay` the reference edge excludes the bound;
- `required_ps = capture.time_ps` + the margins;
- slack is `required − arrival` for setup and `arrival − required` for hold.
