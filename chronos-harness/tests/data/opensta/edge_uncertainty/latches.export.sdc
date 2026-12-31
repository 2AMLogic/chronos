###############################################################################
# Created by write_sdc
###############################################################################
current_design latches
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name p1 -period 100.0000000000 -waveform {0.0000000000 40.0000000000} [get_ports {ck1}]
create_clock -name p2 -period 100.0000000000 -waveform {50.0000000000 90.0000000000} [get_ports {ck2}]
set_clock_uncertainty -rise_from [get_clocks {p1}] -rise_to [get_clocks {p2}]  -hold 3.0000000000
set_clock_uncertainty -rise_from [get_clocks {p1}] -rise_to [get_clocks {p2}]  -setup 5.0000000000
set_clock_uncertainty -rise_from [get_clocks {p1}] -fall_to [get_clocks {p2}]  -hold 9.0000000000
set_clock_uncertainty -rise_from [get_clocks {p1}] -fall_to [get_clocks {p2}]  -setup 17.0000000000
set_clock_uncertainty -fall_from [get_clocks {p1}] -rise_to [get_clocks {p2}]  -hold 3.0000000000
set_clock_uncertainty -fall_from [get_clocks {p1}] -rise_to [get_clocks {p2}]  -setup 5.0000000000
set_clock_uncertainty -fall_from [get_clocks {p1}] -fall_to [get_clocks {p2}]  -hold 9.0000000000
set_clock_uncertainty -fall_from [get_clocks {p1}] -fall_to [get_clocks {p2}]  -setup 17.0000000000
set_clock_uncertainty -rise_from [get_clocks {p2}] -rise_to [get_clocks {p1}]  -setup 4.0000000000
set_clock_uncertainty -rise_from [get_clocks {p2}] -fall_to [get_clocks {p1}]  -hold 6.0000000000
set_clock_uncertainty -fall_from [get_clocks {p2}] -rise_to [get_clocks {p1}]  -setup 19.0000000000
set_input_delay 1.0000000000 -clock [get_clocks {p1}] -add_delay [get_ports {d}]
set_output_delay 0.0000000000 -clock [get_clocks {p1}] -add_delay [get_ports {z}]
###############################################################################
# Environment
###############################################################################
set_load -pin_load 3.0000000000 [get_ports {z}]
set_input_transition 10.0000000000 [get_ports {ck1}]
set_input_transition 10.0000000000 [get_ports {ck2}]
set_input_transition 10.0000000000 [get_ports {d}]
###############################################################################
# Design Rules
###############################################################################
