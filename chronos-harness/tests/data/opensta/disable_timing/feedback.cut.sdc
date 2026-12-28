create_clock -name clk -period 200
set_input_transition 20 [get_ports {a b}]
set_input_delay 1 -clock clk [get_ports {a b}]
set_output_delay 1 -clock clk [get_ports y]
set_load 4 [get_ports y]
set_disable_timing -from A -to ZN [get_cells u2]
