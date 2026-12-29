###############################################################################
# Created by write_sdc
###############################################################################
current_design rc_pipeline
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 80.0000000000 [get_ports {clk}]
set_propagated_clock [get_clocks {clk}]
set_input_delay 40.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {din}]
set_output_delay 2.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {dout}]
set_output_delay 5.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {dout}]
set_output_delay 2.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {tap}]
set_output_delay 5.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {tap}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 10.0000000000 [get_ports {dout}]
set_load -pin_load 3.0000000000 [get_ports {tap}]
set_load  2.0000000000 [get_nets {dout}]
set_input_transition 20.0000000000 [get_ports {clk}]
set_input_transition 20.0000000000 [get_ports {din}]
###############################################################################
# Design Rules
###############################################################################
