###############################################################################
# Created by write_sdc
###############################################################################
current_design io_delays
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name A -period 100.0000 -waveform {8.0000 41.0000} [get_ports {ca}]
create_clock -name B -period 100.0000 -waveform {14.0000 71.0000} [get_ports {cb}]
set_clock_latency -rise 3.0000 [get_clocks {A}]
set_clock_latency -fall 7.0000 [get_clocks {A}]
set_clock_latency -rise 6.0000 [get_clocks {B}]
set_clock_latency -fall 9.0000 [get_clocks {B}]
set_clock_latency -source -rise 2.0000 [get_clocks {A}]
set_clock_latency -source -fall 5.0000 [get_clocks {A}]
set_clock_latency -source -rise 1.0000 [get_clocks {B}]
set_clock_latency -source -fall 4.0000 [get_clocks {B}]
set_input_delay 9.0000 -clock [get_clocks {A}] -rise -add_delay [get_ports {in1}]
set_input_delay 19.0000 -clock [get_clocks {A}] -fall -add_delay [get_ports {in1}]
set_input_delay -23.0000 -clock [get_clocks {B}] -clock_fall -rise -min -add_delay [get_ports {in1}]
set_input_delay 31.0000 -clock [get_clocks {B}] -clock_fall -fall -max -add_delay [get_ports {in1}]
set_output_delay 18.0000 -clock [get_clocks {A}] -clock_fall -rise -add_delay [get_ports {out1}]
set_output_delay 3.0000 -clock [get_clocks {A}] -clock_fall -fall -add_delay [get_ports {out1}]
set_output_delay -17.0000 -clock [get_clocks {B}] -rise -min -add_delay [get_ports {out1}]
set_output_delay 35.0000 -clock [get_clocks {B}] -fall -max -add_delay [get_ports {out1}]
###############################################################################
# Environment
###############################################################################
set_input_transition 10.0000 [get_ports {ca}]
set_input_transition 10.0000 [get_ports {cb}]
set_input_transition 20.0000 [get_ports {in1}]
###############################################################################
# Design Rules
###############################################################################
