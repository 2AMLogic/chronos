# clock_modes with ffb launched by the primary clock m through ffp and
# clocked by ga, and pout, which m launches, an output that ga references.
# The master m is 1 ps early and 3 ps late at its source on both edges, so
# its rise and its fall reach ckbuf/Z 2 ps apart. The early insertion of
# ga passes through bufa from the rise, the late one through invb from the
# fall: the launch and the reference share ckbuf/Z on different edges, and
# OpenSTA 3.1.0 gives the 2 ps back at ffb/D and at pout under both
# analyses.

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
