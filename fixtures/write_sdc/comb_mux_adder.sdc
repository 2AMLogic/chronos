###############################################################################
# Created by write_sdc
###############################################################################
current_design comb_mux_adder
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name vclk -period 100.0000000000 
set_input_delay 20.0000000000 -clock [get_clocks {vclk}] -add_delay [get_ports {a}]
set_input_delay 30.0000000000 -clock [get_clocks {vclk}] -add_delay [get_ports {b}]
set_input_delay 10.0000000000 -clock [get_clocks {vclk}] -add_delay [get_ports {ci}]
set_input_delay 40.0000000000 -clock [get_clocks {vclk}] -add_delay [get_ports {sel}]
set_output_delay 20.0000000000 -clock [get_clocks {vclk}] -min -add_delay [get_ports {cout}]
set_output_delay 60.0000000000 -clock [get_clocks {vclk}] -max -add_delay [get_ports {cout}]
set_output_delay 20.0000000000 -clock [get_clocks {vclk}] -min -add_delay [get_ports {sum}]
set_output_delay 60.0000000000 -clock [get_clocks {vclk}] -max -add_delay [get_ports {sum}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 6.0000000000 [get_ports {cout}]
set_load -pin_load 8.0000000000 [get_ports {sum}]
set_input_transition 20.0000000000 [get_ports {a}]
set_input_transition 20.0000000000 [get_ports {b}]
set_input_transition 20.0000000000 [get_ports {ci}]
set_input_transition 20.0000000000 [get_ports {sel}]
###############################################################################
# Design Rules
###############################################################################
