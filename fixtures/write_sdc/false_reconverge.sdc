###############################################################################
# Created by write_sdc
###############################################################################
current_design false_reconverge
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 100.0000000000 [get_ports {clk}]
set_propagated_clock [get_clocks {clk}]
set_input_delay 50.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {din}]
set_input_delay 25.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {in2}]
set_output_delay 20.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {dout}]
set_output_delay 10.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {dout}]
set_output_delay 20.0000000000 -clock [get_clocks {clk}] -min -add_delay [get_ports {out1}]
set_output_delay 10.0000000000 -clock [get_clocks {clk}] -max -add_delay [get_ports {out1}]
set_false_path\
    -from [get_ports {in2}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 10.0000000000 [get_ports {dout}]
set_load -pin_load 10.0000000000 [get_ports {out1}]
set_input_transition 20.0000000000 [get_ports {clk}]
set_input_transition 20.0000000000 [get_ports {din}]
set_input_transition 40.0000000000 [get_ports {in2}]
###############################################################################
# Design Rules
###############################################################################
