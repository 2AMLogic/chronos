# master_launch.control.sdc: master_launch.sdc with the early fall of m
# at 2 ps, so that the late capture, which falls at ckbuf/Z on its way
# through invb, is there only 1 ps later than the early launch rises. The
# branches and the arrivals stay those of master_launch.sdc. OpenSTA 3.1.0
# gives nothing back under Min, where that late insertion path read early
# reaches ckbuf/Z a full 1 ps after the launch does, and keeps the 2 ps
# under Max, whose early capture rises there through bufa like the launch.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_clock_latency -source -early 1 [get_clocks m]
set_clock_latency -source -late 3 [get_clocks m]
set_output_delay 5 -clock ga [get_ports pout]
set_clock_latency -source -early -fall 2 [get_clocks m]
