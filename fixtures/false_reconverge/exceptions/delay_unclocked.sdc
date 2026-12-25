# No clock or I/O delays. Only the combinational path is timed.
set_max_delay 60 -from [get_ports in2] -to [get_ports out1]
set_min_delay 35 -from [get_ports in2] -to [get_ports out1]
