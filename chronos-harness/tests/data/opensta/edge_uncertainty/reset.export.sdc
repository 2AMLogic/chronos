###############################################################################
# Created by write_sdc
###############################################################################
current_design async_reset
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 100.0000000000 [get_ports {clk}]
set_clock_uncertainty 2.0000000000 clk
set_propagated_clock [get_clocks {clk}]
create_clock -name R -period 100.0000000000 -waveform {10.0000000000 59.9999961853} 
set_clock_uncertainty -rise_from [get_clocks {R}] -rise_to [get_clocks {clk}]  -hold 33.0000000000
set_clock_uncertainty -rise_from [get_clocks {R}] -rise_to [get_clocks {clk}]  -setup 31.0000019073
set_clock_uncertainty -fall_from [get_clocks {R}] -rise_to [get_clocks {clk}]  -hold 9.0000000000
set_clock_uncertainty -fall_from [get_clocks {R}] -rise_to [get_clocks {clk}]  -setup 7.0000000000
set_input_delay 50.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {din}]
set_input_delay 30.0000000000 -clock [get_clocks {R}] -clock_fall -add_delay [get_ports {rn}]
set_output_delay 10.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {dout}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 10.0000000000 [get_ports {dout}]
set_load  3.0000000000 [get_nets {clk1}]
set_load  3.0000000000 [get_nets {clk2}]
set_load  2.0000000000 [get_nets {rn1}]
set_load  2.0000000000 [get_nets {dq}]
set_input_transition 20.0000000000 [get_ports {clk}]
set_input_transition 20.0000000000 [get_ports {rn}]
set_input_transition 20.0000000000 [get_ports {din}]
###############################################################################
# Design Rules
###############################################################################
