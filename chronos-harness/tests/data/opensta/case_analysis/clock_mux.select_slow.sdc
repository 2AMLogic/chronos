# Written for this repository; MIT licensed.
create_clock -name fast -period 100 [get_ports fast]
create_clock -name slow -period 300 [get_ports slow]
set_propagated_clock [get_clocks {fast slow}]
set_input_delay 2 -clock fast [get_ports d]
set_output_delay 3 -clock fast [get_ports q]
set_input_transition 10 [get_ports {fast slow d}]
set_case_analysis 1 [get_ports s]
