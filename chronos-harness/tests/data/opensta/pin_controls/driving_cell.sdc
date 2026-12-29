create_clock -name vclk -period 100
set_input_delay -clock vclk 5 [get_ports a]
set_driving_cell -lib_cell TBUF -pin Y -from_pin EN -input_transition_rise 2 -input_transition_fall 8 [get_ports a]
set_output_delay -clock vclk 7 [get_ports y]
