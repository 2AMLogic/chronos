# Two clocks of one waveform; A clocks ra, rb and ro.
create_clock -name A -period 100 [get_ports {a b}]
create_clock -name C -period 100 [get_ports c]
set_propagated_clock [get_clocks {A C}]
set_input_transition 20 [get_ports {a b c d sel}]
set_input_delay 10 -clock A [get_ports d]
set_input_delay 3 -clock C [get_ports sel]
set_output_delay -max 10 -clock A [get_ports q]
set_output_delay -min 5 -clock A [get_ports q]
set_output_delay -max 10 -clock C [get_ports qo]
set_output_delay -min 5 -clock C [get_ports qo]
set_output_delay -max 10 -clock C [get_ports cko]
set_output_delay -min 5 -clock C [get_ports cko]
set_clock_uncertainty 2 [get_clocks {A C}]
set_clock_uncertainty -setup -from A -to C 5
set_clock_uncertainty -hold -from C -to A 4
