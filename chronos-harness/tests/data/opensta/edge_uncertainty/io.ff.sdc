# Input delay on the falling edge of A, output delay on the falling edge of B.
create_clock -name A -period 100 -waveform {8 41} [get_ports ca]
create_clock -name B -period 100 -waveform {14 71} [get_ports cb]
set_input_transition 20 [get_ports {ca cb in1}]
set_input_delay 10 -clock A -clock_fall [get_ports in1]
set_output_delay 10 -clock B -clock_fall [get_ports out1]
set_clock_uncertainty 2 [get_clocks B]
set_clock_uncertainty -from A -to B 11
set_clock_uncertainty -hold -fall_from A -to B 12
set_clock_uncertainty -setup -from A -rise_to B 21
set_clock_uncertainty -setup -rise_from A -fall_to B 22
set_clock_uncertainty -hold -fall_from A -fall_to B 0
set_clock_uncertainty -setup -fall_from A -fall_to B 33
