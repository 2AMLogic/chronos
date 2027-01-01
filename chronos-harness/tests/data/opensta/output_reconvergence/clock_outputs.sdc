# Every output counts from ga, which the master reaches b0/Z 4 ps apart for
# its 1 ps early and 5 ps late source latency. The register that launches
# dout shares that insertion path and is given the 4 ps back. The outputs
# the clock network drives are not launched by a register: ckout by ga,
# mout by its master, divout by its half and gateout by ga through a gate.
# They are given nothing, while fk/D, which g drives too, is a check between
# two paths of the clock and gets its 4 ps.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din}]
set_input_delay 0 -clock m [get_ports din]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins b0/Z]
create_generated_clock -name gd -source [get_pins fdiv/CK] -master_clock ga -divide_by 2 [get_pins fdiv/Q]
set_propagated_clock [get_clocks {m ga gd}]
set_clock_latency -source -early 1 [get_clocks m]
set_clock_latency -source -late 5 [get_clocks m]
set_output_delay 6 -clock ga [get_ports {ckout gateout mout divout dout}]
