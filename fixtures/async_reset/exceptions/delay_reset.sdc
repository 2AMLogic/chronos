# async_reset with path delay constraints. Times in ps, loads in fF.
create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports rn]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]

set_input_delay 90 -clock clk [get_ports rn]
set_input_delay -min 5 -clock clk [get_ports rn]

set_load 3 [get_nets clk1]
set_load 3 [get_nets clk2]
set_load 2 [get_nets rn1]
set_load 2 [get_nets dq]

set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]

set_max_delay 80 -to [get_pins ff1/RN]
set_min_delay 10 -to [get_pins ff1/RN]
