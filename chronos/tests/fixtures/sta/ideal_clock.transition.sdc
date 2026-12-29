# An ideal clock whose source port states a transition. Times are ps and
# capacitances fF.
create_clock -name ck -period 100 [get_ports ck]
set_input_transition 40 [get_ports ck]
set_input_transition 10 [get_ports {d rn}]
set_input_delay 30 -clock ck [get_ports {d rn}]
set_output_delay 10 -clock ck [get_ports q]
set_load -pin_load 4 [get_ports q]
set_clock_transition 20 [get_clocks ck]
