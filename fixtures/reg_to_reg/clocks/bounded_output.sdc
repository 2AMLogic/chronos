# bounded_output.sdc
#
# reg_to_reg with path delay bounds on its output and a source latency on its
# clock. Times are ps throughout. The latency moves the launch at ff2 and
# nothing at dout: a bound less the output delay is the whole requirement,
# 80 - 10 = 70 ps late and 40 - 20 = 20 ps early.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]

set_load 3 [get_nets clk1]
set_load 9 [get_nets clk2]
set_load 2 [get_nets q1]
set_load 2 [get_nets n1]
set_load 3 [get_nets n2]

set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]

set_max_delay 80 -to [get_ports dout]
set_min_delay 40 -to [get_ports dout]
set_clock_latency -source 8 [get_clocks clk]
