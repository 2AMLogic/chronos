create_clock -name vclk -period 100
set_input_delay -clock vclk 5 [get_ports en]
set_input_transition 3 [get_ports en]
set_output_delay -clock vclk 7 [get_ports y]
set_false_path -fall_from [get_ports en]
