###############################################################################
# Created by write_sdc
###############################################################################
current_design reg_to_reg
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 100.0000000000 [get_ports {clk}]
set_propagated_clock [get_clocks {clk}]
set_input_delay 50.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {din}]
set_output_delay 20.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {dout}]
set_output_delay 10.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {dout}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 10.0000000000 [get_ports {dout}]
set_load  3.0000000000 [get_nets {clk1}]
set_load  9.0000000000 [get_nets {clk2}]
set_load  2.0000000000 [get_nets {dout}]
set_load  2.0000000000 [get_nets {n1}]
set_load  3.0000000000 [get_nets {n2}]
set_load  2.0000000000 [get_nets {q1}]
set_input_transition 20.0000000000 [get_ports {clk}]
set_input_transition 20.0000000000 [get_ports {din}]
###############################################################################
# Design Rules
###############################################################################
