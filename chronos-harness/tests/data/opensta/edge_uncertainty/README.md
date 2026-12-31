# edge_uncertainty

The `-rise_from`, `-fall_from`, `-rise_to` and `-fall_to` forms of
`set_clock_uncertainty` through `chronos::sta`, against OpenSTA 3.1.0, for
`../../../edge_uncertainty_sta.rs`. Everything here is the repository's own
and MIT licensed. Every number in the constraints is arbitrary.

## Cases

| File | Design | What it covers |
|---|---|---|
| `reg.base.sdc` | [`edge_uncertainty.v`](edge_uncertainty.v) | the baseline: registers launching and capturing on both waveform edges, half of them behind an inverter on a propagated clock |
| `reg.table.sdc` | the same | a margin for each of the four edge pairs, stated by plain, partly and fully qualified commands, with an explicit zero |
| `reg.reconverge.sdc` | the same | margins under which the other of two reconverging launch edges has the worst slack, setup and hold |
| `reg.groups.sdc` | the same | the margins on a crossing `set_clock_groups` cuts, which stays unchecked |
| `io.rr.sdc` ... `io.ff.sdc` | [`../io_delays/`](../io_delays/README.md) | input and output delays referencing each edge pair |
| `io.fallback.sdc` | the same | one edge pair stated: the others keep the margin of the capture clock |
| `io.replaced.sdc` | the same | a plain command over a narrow one, and a zero after both |
| `reset.sdc` | [`async_reset`](../../../../../fixtures/async_reset/) | recovery and removal of a reset released against the falling edge of a virtual clock |
| `latches.sdc` | [`../latches/`](../latches/README.md) | distinct margins to the opening and the closing edge of each latch |

The inverters make the register clock pins behind them rise where the
waveform falls. The margins follow the waveform. The oracle's report primes
such a clock (`A'`) and names the edge the pin sees; the harness reads the
clock's own name, and the edge times agree. At a latch the setup check pays
the margin to the edge that opens it, and the hold check that to the closing
edge; the required times are compared as
[`../latches/`](../latches/README.md) describes.

## Captures

`<case>.txt` is what the `sta` executable of OpenSTA 3.1.0 in the OpenROAD
build the [README above](../README.md) names printed for `<case>.sdc`, and
`<case>.export.sdc` what its `write_sdc -no_timestamp -digits 10` wrote for it
([`export.tcl`](export.tcl)), unedited. `reset` is captured with the clear arc
searched, as `chronos::sta` searches it. From the repository root:

```sh
OPENSTA_BIN=/path/to/sta chronos-harness/tests/data/opensta/edge_uncertainty/capture.sh
cargo test -p chronos-harness --test edge_uncertainty_sta
```
