# Written for this repository; MIT licensed.
create_clock -name clk -period 200 [get_ports clk]
set_propagated_clock [get_clocks clk]
set_input_delay 2 -clock clk [get_ports {a b s}]
set_output_delay 3 -clock clk [all_outputs]
set_input_transition 10 [get_ports {clk a b s}]
set_case_analysis 0 [get_pins mux/A]
set_case_analysis 1 [get_pins mux/B]
