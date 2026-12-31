# Run from the repository root with CASE, TOP, LIB and VERILOG set: writes the
# constraints of CASE as the program exports them, unedited.
set dir chronos-harness/tests/data/opensta/edge_uncertainty
read_liberty $::env(LIB)
read_verilog $::env(VERILOG)
link_design $::env(TOP)
read_sdc $dir/$::env(CASE).sdc
write_sdc -no_timestamp -digits 10 $dir/$::env(CASE).export.sdc
