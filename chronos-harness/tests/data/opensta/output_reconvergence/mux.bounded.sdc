# mux.sdc with a path delay bound on each output: the late analysis of
# bout and the early analysis of cout are timed by the bound, which no
# latency of the reference moves, so there is no pessimism to give back
# there. The other analysis of each output keeps its 8.15 ps.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_max_delay 80 -to [get_ports bout]
set_min_delay 10 -to [get_ports cout]
