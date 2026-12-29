###############################################################################
# Created by write_sdc
###############################################################################
current_design inv_chain
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name vclk -period 100.0000000000 
set_input_delay 50.0000000000 -clock [get_clocks {vclk}] -add_delay [get_ports {in1}]
set_output_delay 30.0000000000 -clock [get_clocks {vclk}] -min -add_delay [get_ports {out1}]
set_output_delay 50.0000000000 -clock [get_clocks {vclk}] -max -add_delay [get_ports {out1}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 10.0000000000 [get_ports {out1}]
set_load  4.0000000000 [get_nets {n1}]
set_load  4.0000000000 [get_nets {n2}]
set_load  4.0000000000 [get_nets {n3}]
set_load  4.0000000000 [get_nets {out1}]
set_input_transition 20.0000000000 [get_ports {in1}]
###############################################################################
# Design Rules
###############################################################################
