# Moving the early fall of m to 2 ps ties the two paths for the early
# fall of ga. The path through invb wins the tie. Both early edges of ga
# now come from a rise of m, so the late rise through invb has no early
# master fall for hold credit. The setup credit stays at 2 ps.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_clock_latency -source -early 1 [get_clocks m]
set_clock_latency -source -late 3 [get_clocks m]
set_output_delay 5 -clock ga [get_ports pout]
set_clock_latency -source -early -fall 2 [get_clocks m]
