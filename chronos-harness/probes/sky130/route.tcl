# Places and routes the SKY130 HD probe block and extracts its parasitics,
# with the sky130hd platform files of the pinned OpenROAD-flow-scripts image
# (ROUTED.md). Run by scripts/sky130-routed-probe.sh.
set platform /OpenROAD-flow-scripts/flow/platforms/sky130hd
set in $::env(PROBE_DIR)
set out $::env(OUT_DIR)
set_thread_count 2

read_lef $platform/lef/sky130_fd_sc_hd.tlef
read_lef $platform/lef/sky130_fd_sc_hd_merged.lef
read_liberty $platform/lib/sky130_fd_sc_hd__tt_025C_1v80.lib
read_verilog $in/sky130_block_netlist.v
link_design chronos_sky130_block
read_sdc $in/sky130_block.sdc
# The router takes no constant net: the one constant pin gets a tie cell.
# No buffering, sizing or clock tree: only wires are added to the block.
insert_tiecells sky130_fd_sc_hd__conb_1/HI

initialize_floorplan -utilization 40 -aspect_ratio 1 -core_space 2 -site unithd
source $platform/make_tracks.tcl
place_pins -hor_layers met3 -ver_layers met2
set ::env(TAP_CELL_NAME) sky130_fd_sc_hd__tapvpwrvgnd_1
source $platform/tapcell.tcl
source $platform/pdn.tcl
pdngen
global_placement -density 0.60
detailed_placement
check_placement -verbose

source $platform/setRC.tcl
set ::env(MIN_ROUTING_LAYER) met1
set ::env(MAX_ROUTING_LAYER) met5
set ::env(MIN_CLK_ROUTING_LAYER) met3
source $platform/fastroute.tcl
global_route
detailed_route -output_drc $out/drc.rpt -verbose 1

write_def $out/routed.def
define_process_corner -ext_model_index 0 X
extract_parasitics -ext_model_file $platform/rcx_patterns.rules
write_spef $out/routed.spef
