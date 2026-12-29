# Three clocks of one waveform, propagated, and a virtual clock for the input.
create_clock -name A -period 100 [get_ports a]
create_clock -name B -period 100 [get_ports b]
create_clock -name C -period 100 [get_ports c]
create_clock -name V -period 100
set_propagated_clock [get_clocks {A B C}]
set_input_transition 20 [get_ports {a b c d sel}]
set_input_delay 10 -clock V [get_ports d]
set_input_delay 3 -clock A [get_ports sel]
set_output_delay -max 10 -clock B [get_ports q]
set_output_delay -min 5 -clock B [get_ports q]
set_output_delay -max 10 -clock C [get_ports qo]
set_output_delay -min 5 -clock C [get_ports qo]
set_output_delay -max 10 -clock B [get_ports cko]
set_output_delay -min 5 -clock B [get_ports cko]
set_clock_uncertainty 2 [get_clocks {A B C}]
set_clock_groups -asynchronous -name g -group A -group C
set_clock_groups -asynchronous -name g -group B -group C
