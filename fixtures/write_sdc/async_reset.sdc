###############################################################################
# Created by write_sdc
###############################################################################
current_design async_reset
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 100.0000000000 [get_ports {clk}]
set_propagated_clock [get_clocks {clk}]
set_input_delay 50.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {din}]
set_input_delay 5.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {rn}]
set_input_delay 90.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {rn}]
set_output_delay 20.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {dout}]
set_output_delay 10.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {dout}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 10.0000000000 [get_ports {dout}]
set_load  3.0000000000 [get_nets {clk1}]
set_load  3.0000000000 [get_nets {clk2}]
set_load  2.0000000000 [get_nets {dout}]
set_load  2.0000000000 [get_nets {dq}]
set_load  2.0000000000 [get_nets {rn1}]
set_input_transition 20.0000000000 [get_ports {clk}]
set_input_transition 20.0000000000 [get_ports {din}]
set_input_transition 20.0000000000 [get_ports {rn}]
###############################################################################
# Design Rules
###############################################################################
