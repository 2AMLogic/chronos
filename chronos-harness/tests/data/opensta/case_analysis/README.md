# `set_case_analysis` and netlist constants

The designs, cells and constraint files here were written for this repository
and are MIT licensed. `<design>.<case>.txt` is what the `sta` executable of
OpenSTA 3.1.0 printed for `<design>.<case>.sdc`, run as an external program in
the container that [`../README.md`](../README.md) names, with the run that
`tests/case_analysis_sta.rs` builds (`StaRun::run_raw`; the `scan` cases also
search the `clear` arcs).

| Design | What its cases hold constant |
|---|---|
| `mux` | the select of a data multiplexer, its data pins, a driver, an output port |
| `clock_mux` | the select of a clock multiplexer |
| `xorp` | one input of XOR cells with and without `when` conditions |
| `tied` | nothing but the netlist's own constants, and one value against them |
| `scan` | scan enable, reset, latch enable and a clock pin |

`xorp.override` and `tied.override` state a value against the logic, and the
program warns of each (warning 1521).

In `scan.transparent` the program gives the output of the open latch no
transition time and the buffer after it no delay, and reports no early path to
the port `l`. The test leaves that port out of this case alone.
