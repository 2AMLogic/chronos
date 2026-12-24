# false_reconverge: a setup multicycle of 3 on the path from din
#
# The constraints of false_reconverge.sdc and the exception command(s)
#
#   set_multicycle_path -setup 3 -to [get_pins ff1/D].
#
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

set_multicycle_path -setup 3 -to [get_pins ff1/D]
