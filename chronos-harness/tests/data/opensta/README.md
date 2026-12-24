# Captured oracle reports

Text that OpenSTA 3.1.0 printed for the fixtures of `../../../fixtures/`,
captured from a real run of the external program on those MIT-licensed
inputs:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- <fixture> --raw
```

`<fixture>.txt` is that run for each of the three fixtures without
parasitics, with the delay calculator left at the program's default.

`rc_pipeline` has a SPEF file, which the run reads with `read_spef` and no
options. It was captured twice, once per delay calculator set with
`set_delay_calculator`:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- rc_pipeline --delay-calculator lumped_cap --raw
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- rc_pipeline --delay-calculator dmp_ceff_elmore --raw
```

| File | Delay calculator |
|---|---|
| `rc_pipeline.lumped_cap.txt` | `lumped_cap`: the total capacitance of a net loads its driver and a wire has no delay |
| `rc_pipeline.dmp_ceff_elmore.txt` | `dmp_ceff_elmore`, which is also what the program uses when none is set |

Each of the two names its setting on a `CHRONOS_DELAY_CALCULATOR` line.
Neither equals the report of `chronos::sta`: under its default wire model a
wire has an Elmore delay and leaves the slew alone, under its two-moment
wire model a two-moment delay and a slower slew. `tests/spef_sta.rs` holds
the differences of both, and
[`fixtures/rc_pipeline/README.md`](../../../../fixtures/rc_pipeline/README.md#comparison-with-opensta)
explains them.

The licence splash is switched off (`-no_splash`), so a file holds only the
`CHRONOS_*` lines the adapter asks for and the timing report itself, which
is data derived from the fixture tables. Nothing here comes from the tool's
source or repository. `tests/opensta.rs` and `tests/spef_sta.rs` parse these
files to check the adapter and the analysis without needing the program
installed.
