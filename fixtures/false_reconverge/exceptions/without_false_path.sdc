# false_reconverge: no false path: the path from in2 is the worst at the shared pin
#
# The constraints of false_reconverge.sdc and no exception at all.
# Compared with OpenSTA in chronos-harness/tests/exceptions_sta.rs.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_transition 40 [get_ports in2]
set_input_delay 50 -clock clk [get_ports din]
set_input_delay 25 -clock clk [get_ports in2]

set_load -pin_load 10 [get_ports dout]
set_load -pin_load 10 [get_ports out1]

set_output_delay 10 -clock clk [all_outputs]
set_output_delay -min 20 -clock clk [all_outputs]


