create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
create_clock -name virtual -period 100
set_propagated_clock [get_clocks clk]
set_clock_latency -source -late 20 [get_clocks clk]
set_input_transition 10 [get_ports clk]
set_input_transition 10 [get_ports d]
set_input_delay 35 -clock virtual [get_ports d]
