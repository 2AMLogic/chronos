set_input_delay 75 -clock B -max -fall -add_delay [get_ports in1]
set_output_delay 48 -clock B -clock_fall -max -fall -add_delay [get_ports out1]
