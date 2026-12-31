# Reset delays against the falling edge of a virtual clock R, checked at the
# rising edge of clk (recovery and removal).
create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
create_clock -name R -period 100 -waveform {10 60}
set_propagated_clock [get_clocks clk]
set_input_transition 20 [get_ports {clk rn din}]
set_input_delay 50 -clock clk [get_ports din]
set_input_delay 30 -clock R -clock_fall [get_ports rn]
set_load 3 [get_nets {clk1 clk2}]
set_load 2 [get_nets {rn1 dq}]
set_load -pin_load 10 [get_ports dout]
set_output_delay 10 -clock clk [get_ports dout]
set_clock_uncertainty 2 [get_clocks clk]
set_clock_uncertainty -setup -rise_from R -rise_to clk 31
set_clock_uncertainty -hold -rise_from R -rise_to clk 33
set_clock_uncertainty -setup -fall_from R -rise_to clk 7
set_clock_uncertainty -hold -fall_from R -rise_to clk 9
