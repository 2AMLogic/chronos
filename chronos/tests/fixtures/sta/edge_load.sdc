# Times are ps and capacitances fF.
create_clock -name v -period 100
set_input_transition 10 [get_ports a]
set_input_delay 10 -clock v [get_ports a]
set_output_delay 5 -clock v [get_ports b]
set_load -pin_load 3 [get_ports b]
