# shared_source.sdc
#
# The enable is launched by the rise that opens the gate, so its hold check
# is against the fall 10 ps later. The source latency is 3 ps apart, which
# the enable and the clock of the gate share. Times are ps.

create_clock -name m -period 20 [get_ports clk]
create_generated_clock -name g -source [get_ports clk] -master_clock m -divide_by 1 [get_pins cbuf/Z]
set_propagated_clock [get_clocks {m g}]
set_clock_latency -source -early 1 [get_clocks m]
set_clock_latency -source -late 4 [get_clocks m]

set_input_transition 1 [get_ports {clk en d}]
set_input_delay 2 -clock g [get_ports en]
set_input_delay 10 -clock g [get_ports d]
set_output_delay 0 -clock g [get_ports q]

set_clock_gating_check -setup 2 -hold 10
