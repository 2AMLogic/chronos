# Propagated clocks of two waveforms; both inverters invert at a pin only.
create_clock -name A -period 100 -waveform {8 41} [get_ports a]
create_clock -name B -period 100 -waveform {14 71} [get_ports b]
set_propagated_clock [get_clocks {A B}]
set_input_transition 20 [get_ports {a b d sel}]
set_input_delay 10 -clock A [get_ports {d sel}]
set_output_delay 10 -clock B [get_ports {q qo}]
set_clock_uncertainty 2 [get_clocks B]
set_clock_uncertainty -from A -to B 11
set_clock_uncertainty -hold -fall_from A -to B 12
set_clock_uncertainty -setup -from A -rise_to B 21
set_clock_uncertainty -setup -rise_from A -fall_to B 22
set_clock_uncertainty -hold -fall_from A -fall_to B 0
set_clock_uncertainty -setup -fall_from A -fall_to B 33
set_clock_groups -asynchronous -group A -group B
