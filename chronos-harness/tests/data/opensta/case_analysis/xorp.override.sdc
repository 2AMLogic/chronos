# Written for this repository; MIT licensed.
create_clock -name clk -period 200
set_input_delay 2 -clock clk [all_inputs]
set_output_delay 3 -clock clk [all_outputs]
set_input_transition 10 [all_inputs]
set_case_analysis 1 [get_ports b]
set_case_analysis 0 [get_pins g3/B]
