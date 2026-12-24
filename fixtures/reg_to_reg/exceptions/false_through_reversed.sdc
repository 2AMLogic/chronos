# reg_to_reg: a false path through the same two pins in the reverse order, which matches nothing
#
# The constraints of reg_to_reg.sdc and the exception command(s)
#
#   set_false_path -through [get_pins ubuf/A] -through [get_pins u1/ZN].
#
# Compared with OpenSTA in chronos-harness/tests/exceptions_sta.rs.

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

set_false_path -through [get_pins ubuf/A] -through [get_pins u1/ZN]
