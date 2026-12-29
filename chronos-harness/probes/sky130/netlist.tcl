# Writes the netlist of the routed database route.tcl left, without the tap
# cells. It runs in a program of its own: the one that built the power grid
# also writes VDD and VSS as ports of the module, which the block and its SDC
# do not have, while the routed DEF has no such pins.
set platform /OpenROAD-flow-scripts/flow/platforms/sky130hd
set out $::env(OUT_DIR)
read_lef $platform/lef/sky130_fd_sc_hd.tlef
read_lef $platform/lef/sky130_fd_sc_hd_merged.lef
read_def $out/routed.def
write_verilog -remove_cells sky130_fd_sc_hd__tapvpwrvgnd_1 $out/routed.v
