# clock_groups

`set_clock_groups` and `set_clock_uncertainty -from -to` through
`chronos::sta`, against OpenSTA 3.1.0, for
`../../../clock_groups_sta.rs`. Everything here is the repository's own and
MIT licensed.

## Design

[`clock_groups.v`](clock_groups.v), with the cells of
`../../../../../fixtures/chronos_test_stdcells.lib`: the registers `ra` and
`rb` of two clock domains reach `rc` through one mux, `rb` through a buffer
more, so that neither arrival ties; `ro` and the output `cko`, which is the
clock `a` itself, add output checks. The latch cases use the design and the
library of [`../latches/`](../latches/README.md).

## Cases

The `three` cases have the clocks `A`, `B` and `C` and the virtual clock `V`;
the `two` cases have `A`, on two ports, and `C`. All clocks of the design
have one waveform of 100 ps.

| File | What it adds to the base constraints |
|---|---|
| `two.sdc`, `three.sdc` | nothing: the baselines |
| `two.pair.sdc` | a setup margin `A -> C` and a hold margin `C -> A` |
| `two.groups.sdc` | two groups, over a pair that has a margin |
| `three.pair.sdc` | margins between clocks, over a port margin, one of them zero |
| `three.single_group.sdc` | the margins, and one group of `A` |
| `three.two_groups.sdc` | the margins, and `A` against `C`, with `B` in no group |
| `three.three_groups.sdc` | the margins, and three groups |
| `three.renamed.sdc` | a second command of one `-name`, which replaces the first |
| `latches.groups.sdc` | the two phases of the latch chain in two groups |
| `latches.pair.sdc` | a margin `p1 -> p2` at the latches |

For the register and output cases the comparison is of the whole report: the
timed endpoints and analyses, absent ones included, and every number within
1e-4 ps. At the data pin of a latch the two programs state the required time
differently, as [`../latches/`](../latches/README.md) describes, so the latch
cases compare the endpoints, the arrivals and the slacks by that relation.
OpenSTA prints a margin between clocks as `inter-clock uncertainty`, which the
harness reads as `clock uncertainty`.

## Where the two differ

OpenSTA 3.1.0 still times a `set_max_delay` between clocks of two groups at an
output port, though not at a register data pin; `chronos::sta` makes neither
check. No case here has one.

## Captures

Each `.txt` is what the `sta` executable of the OpenROAD build the
[README above](../README.md) names printed for the `.sdc` of the same name.
From the repository root:

```sh
D=chronos-harness/tests/data/opensta/clock_groups
L=chronos-harness/tests/data/opensta/latches
for f in $D/two*.sdc $D/three*.sdc; do
  OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
    --top clock_groups --lib fixtures/chronos_test_stdcells.lib \
    --verilog $D/clock_groups.v --sdc $f --raw > ${f%.sdc}.txt
done
for f in $D/latches*.sdc; do
  OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
    --top latches --lib $L/latches.lib --verilog $L/latches.v --sdc $f --raw > ${f%.sdc}.txt
done
```
