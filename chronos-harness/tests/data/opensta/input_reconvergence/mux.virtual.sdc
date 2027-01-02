# din counts from the virtual clock v alone, 75 ps at its source: the
# same ffa/D as the competing case, and nothing given back.
create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_input_delay 0 -clock m [get_ports sel]
create_clock -name v -period 100
set_clock_latency -source 75 [get_clocks v]
set_input_delay 5 -clock v [get_ports din]
