###############################################################################
# Created by write_sdc
###############################################################################
current_design edge_uncertainty
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name A -period 100.0000000000 -waveform {8.0000000000 41.0000000000} [get_ports {a}]
set_propagated_clock [get_clocks {A}]
create_clock -name B -period 100.0000000000 -waveform {14.0000000000 71.0000000000} [get_ports {b}]
set_clock_uncertainty 2.0000000000 B
set_propagated_clock [get_clocks {B}]
set_clock_uncertainty -rise_from [get_clocks {A}] -rise_to [get_clocks {B}]  -hold 11.0000000000
set_clock_uncertainty -rise_from [get_clocks {A}] -rise_to [get_clocks {B}]  -setup 21.0000000000
set_clock_uncertainty -rise_from [get_clocks {A}] -fall_to [get_clocks {B}]  -hold 11.0000000000
set_clock_uncertainty -rise_from [get_clocks {A}] -fall_to [get_clocks {B}]  -setup 22.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -rise_to [get_clocks {B}]  -hold 12.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -rise_to [get_clocks {B}]  -setup 21.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -fall_to [get_clocks {B}]  -hold 0.0000000000
set_clock_uncertainty -fall_from [get_clocks {A}] -fall_to [get_clocks {B}]  -setup 33.0000000000
set_clock_groups -name group1 -asynchronous \
 -group [get_clocks {A}]\
 -group [get_clocks {B}]
set_input_delay 10.0000000000 -clock [get_clocks {A}] -add_delay [get_ports {d}]
set_input_delay 10.0000000000 -clock [get_clocks {A}] -add_delay [get_ports {sel}]
set_output_delay 10.0000000000 -clock [get_clocks {B}] -add_delay [get_ports {q}]
set_output_delay 10.0000000000 -clock [get_clocks {B}] -add_delay [get_ports {qo}]
###############################################################################
# Environment
###############################################################################
set_input_transition 20.0000000000 [get_ports {a}]
set_input_transition 20.0000000000 [get_ports {b}]
set_input_transition 20.0000000000 [get_ports {d}]
set_input_transition 20.0000000000 [get_ports {sel}]
###############################################################################
# Design Rules
###############################################################################
