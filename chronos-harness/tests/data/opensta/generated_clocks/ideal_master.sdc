# An ideal master and propagated generated clocks.

create_clock -name clk -period 100 -waveform {0 30} [get_ports clk]
# Zero: OpenSTA 3.1.0 gives an ideal clock no transition at the register
# clock pins, where chronos keeps the one of the source port.
set_input_transition 0 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]
set_load 3 [get_nets clk1]
set_load 4 [get_nets div]
set_load 9 [get_nets gclk]
set_load 2 [get_nets nclk]
set_output_delay 10 -clock clk [get_ports dout]
set_output_delay 10 -clock clk [get_ports iout]
create_generated_clock -name div2 -source [get_pins ffdiv/CK] -divide_by 2 [get_pins ffdiv/Q]
create_generated_clock -name nclk -source [get_ports clk] -divide_by 1 -invert [get_pins ckinv/ZN]
set_clock_latency -source 7 [get_clocks clk]
set_propagated_clock [get_clocks {div2 nclk}]
