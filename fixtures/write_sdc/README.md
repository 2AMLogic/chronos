# `write_sdc` captures

What `write_sdc` writes for the repository's own designs and constraints,
unedited. `chronos report` reads each of these files and prints, byte for byte,
the report it prints for the committed constraints
([`../../chronos/tests/write_sdc.rs`](../../chronos/tests/write_sdc.rs)).

| | |
|---|---|
| Executable | OpenROAD `26Q3-1510-g6cb3f2b704` (image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`) |
| Embedded engine | OpenSTA 3.1.0 |
| Export command | `write_sdc -no_timestamp -digits <digits> <file>` |
| Reproduce | `scripts/write-sdc-capture.sh` |

| Capture | Constraints read | Netlist and top | Liberty | Digits |
|---|---|---|---|---|
| `<fixture>.sdc`, for `async_reset`, `comb_mux_adder`, `false_reconverge`, `inv_chain`, `rc_pipeline`, `reg_to_reg` | `../<fixture>/<fixture>.sdc` | `../<fixture>/<fixture>.v`, `<fixture>` | `../chronos_test_stdcells.lib` | 10 |
| `sky130_block.sdc` | `../../chronos-harness/probes/sky130/sky130_block.sdc` | `sky130_block_netlist.v` beside it, `chronos_sky130_block` | `sky130_fd_sc_hd__tt_025C_1v80.lib`, pinned by `scripts/sky130-probe.sh` | 4 |

OpenROAD links a design only against LEF cells. The SKY130 run reads the
pinned LEF files; the fixture runs read abstracts that the script generates,
with the cell and pin names of the synthetic library. No SPEF is read for the
export; `rc_pipeline` is timed with its SPEF file on both sides of the
comparison. The SKY130 comparison needs the fetched Liberty file and is
skipped without it.

`divider_edges_shifted.sdc` was exported by the standalone OpenSTA 3.1.0
executable used for the [generated-clock reports](../../chronos-harness/tests/data/opensta/README.md).
To reproduce it, run the following Tcl from the repository root with that
executable.

```tcl
read_liberty fixtures/chronos_test_stdcells.lib
set d chronos-harness/tests/data/opensta/generated_clocks
read_verilog $d/divider.v
link_design divider
read_sdc $d/edges_shifted.sdc
write_sdc -no_timestamp -digits 10 fixtures/write_sdc/divider_edges_shifted.sdc
```
