# With g credited for its insertion, v sets both requirements at q.
create_clock -name m -period 100 [get_ports {a b}]
set_input_transition 5 [get_ports a]
set_input_transition 50 [get_ports b]
set_input_transition 20 [get_ports {d sel}]
set_input_delay 50 -clock m [get_ports {d sel}]
create_generated_clock -name g -source [get_pins mux/Z] -master_clock m -divide_by 1 [get_pins mux/Z]
set_propagated_clock [get_clocks {m g}]
set_output_delay 60 -clock g [get_ports q]
create_clock -name v -period 100
set_clock_latency -source 30 [get_clocks v]
set_output_delay 60 -clock v -add_delay [get_ports q]
