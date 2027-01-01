# The enable opens at 46 ps early and 66 ps late.
create_clock -name m -period 200 [get_ports c]
create_clock -name n -period 200
set_input_transition 10 [get_ports {c din late}]
set_input_delay 55 -clock n [get_ports din]
set_input_delay 75 -clock n [get_ports late]
set_clock_latency -source -early 1 [get_clocks m]
set_clock_latency -source -late 21 [get_clocks m]
create_generated_clock -name ga -source [get_ports c] -master_clock m -divide_by 1 [get_pins b0/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 195 -clock ga [get_ports {y z}]
