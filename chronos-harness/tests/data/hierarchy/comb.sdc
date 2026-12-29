create_clock -name v -period 200
set_input_delay 10 -clock v [get_ports {x[0] x[1] t}]
set_input_transition 20 [get_ports {x[0] x[1] t}]
set_output_delay 5 -clock v [get_ports {q[0] q[1] r s}]
set_load -pin_load 6 [get_ports {r s}]
set_load 3 [get_nets n]
set_load 2 [get_nets {u_sub/u_leaf/w[3]}]
set_load 4 [get_nets {u_two/o[1]}]
