# The primary clock m launches ffp and ffq. The generated clock ga
# captures ffb and references pout. The early rise of ga uses the rise
# of m through bufa, the late rise its fall through invb. The falling
# edge of ga retains the other master transition in each analysis.
# Both transitions have 2 ps of spread at ckbuf/Z.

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
