# Written for this repository; MIT licensed.
create_clock -name clk -period 200 [get_ports clk]
set_propagated_clock [get_clocks clk]
set_input_delay 2 -clock clk [get_ports {d si se rn en}]
set_output_delay 3 -clock clk [all_outputs]
set_input_transition 10 [get_ports {clk d si se rn en}]
set_case_analysis 0 [get_ports se]
set_case_analysis 1 [get_ports rn]
set_case_analysis 0 [get_ports en]
