# mux.sdc with the master alone propagated. The ideal ga still takes its
# source latency from the master's path, 71.2 ps early and 79.35 ps late,
# but its own network is not timed: nothing is given back.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks m]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
