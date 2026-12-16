# Captured oracle reports

Text that OpenSTA 3.1.0 printed for the three fixtures of
`../../../fixtures/`, captured from a real run of the external program on
those MIT-licensed inputs:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- <fixture> --raw
```

The licence splash is switched off (`-no_splash`), so a file holds only the
`CHRONOS_*` lines the adapter asks for and the timing report itself, which
is data derived from the fixture tables. Nothing here comes from the tool's
source or repository. `tests/opensta.rs` parses these files to check the
adapter without needing the program installed.
