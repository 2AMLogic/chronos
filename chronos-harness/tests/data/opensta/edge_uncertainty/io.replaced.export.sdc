###############################################################################
# Created by write_sdc
###############################################################################
current_design io_delays
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name A -period 100.0000000000 -waveform {8.0000000000 41.0000000000} [get_ports {ca}]
create_clock -name B -period 100.0000000000 -waveform {14.0000000000 71.0000000000} [get_ports {cb}]
set_clock_uncertainty 2.0000000000 B
set_clock_uncertainty -rise_from [get_clocks {A}] -rise_to [get_clocks {B}]  -hold 11.0000000000
set_clock_uncertainty -rise_from [get_clocks {A}] -rise_to [get_clocks {B}]  -setup 11.0000000000
set_clock_uncertainty -rise_from [get_clocks {A}] -fall_to [get_clocks {B}]  -hold 11.0000000000
set_clock_uncertainty -rise_from [get_clocks {A}] -fall_to [get_clocks {B}]  -setup 11.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -rise_to [get_clocks {B}]  -hold 11.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -rise_to [get_clocks {B}]  -setup 11.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -fall_to [get_clocks {B}]  -hold 0.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -fall_to [get_clocks {B}]  -setup 11.0000000000
set_input_delay 10.0000000000 -clock [get_clocks {A}] -clock_fall -add_delay [get_ports {in1}]
set_output_delay 10.0000000000 -clock [get_clocks {B}] -clock_fall -add_delay [get_ports {out1}]
###############################################################################
# Environment
###############################################################################
set_input_transition 20.0000000000 [get_ports {ca}]
set_input_transition 20.0000000000 [get_ports {cb}]
set_input_transition 20.0000000000 [get_ports {in1}]
###############################################################################
# Design Rules
###############################################################################
