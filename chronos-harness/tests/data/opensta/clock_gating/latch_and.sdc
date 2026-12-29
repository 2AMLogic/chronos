# latch_and.sdc
#
# The clock rises at 10 ps and falls at 50 ps, ideal. The margins of the
# inferred check are large enough that both of its slacks are negative.
# Times are ps.

create_clock -name clk -period 100 -waveform {10 50} [get_ports clk]

set_input_transition 1 [get_ports {clk en d}]
set_input_delay 1 -clock clk [get_ports {en d}]
set_output_delay 0 -clock clk [get_ports q]

set_clock_gating_check -setup 70 -hold 2 [get_cells g]
