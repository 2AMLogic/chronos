# The master alone propagated: the ideal ga keeps the two source latencies
# of its insertion but times no network of its own, so din gets nothing
# back at ffa/D.
create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks m]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_input_delay 0 -clock m [get_ports sel]
set_input_delay 5 -clock ga [get_ports din]
