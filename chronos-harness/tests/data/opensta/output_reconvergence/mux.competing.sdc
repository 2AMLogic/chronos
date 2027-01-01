# mux.sdc with a second reference on the outputs: a virtual clock whose
# source latency of 75 ps lies between the early and the late insertion of
# ga. Without its credit ga would be the worse reference under both
# analyses; with it, the virtual clock is.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
create_clock -name v -period 100
set_clock_latency -source 75 [get_clocks v]
set_output_delay 6 -clock v -add_delay [get_ports {bout cout}]
