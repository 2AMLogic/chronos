# Two clocks on the input, two generated clocks on the mux output, a
# generated clock downstream of one of them, and every clock propagated.

create_clock -name mode_a -period 100 -waveform {0 50} [get_ports clk]
create_clock -name mode_b -period 60 -waveform {10 40} -add [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock mode_a [get_ports sel]
set_propagated_clock [all_clocks]
create_generated_clock -name ga -add -source [get_pins ckmux/Z] -master_clock mode_a -divide_by 1 [get_pins ckmux/Z]
create_generated_clock -name gb -add -source [get_pins ckmux/Z] -master_clock mode_b -divide_by 2 [get_pins ckmux/Z]
create_generated_clock -name gd -source [get_pins ffa/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_propagated_clock [all_clocks]
set_clock_latency -source 4 [get_clocks mode_b]
set_input_delay 10 -clock mode_a [get_ports din]
set_input_delay 20 -clock mode_b -add_delay [get_ports din]
set_output_delay 5 -clock mode_a [get_ports pout]
set_output_delay 8 -clock mode_b -add_delay [get_ports pout]
set_output_delay 6 -clock ga [get_ports {bout cout}]
set_output_delay 9 -clock gb -add_delay [get_ports {bout cout}]
set_output_delay 7 -clock gd [get_ports gout]

set_clock_groups -physically_exclusive -group mode_a -group mode_b
set_clock_groups -logically_exclusive -group {ga gd} -group gb
