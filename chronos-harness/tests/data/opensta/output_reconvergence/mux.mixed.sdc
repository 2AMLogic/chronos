# Every clock propagated, the master 1 ps early and 3 ps late at its source,
# and one output for each kind of reference:
#
#   bout  launched by ga, captured by ga and by its half gd
#   cout  launched by ga, captured by the falling edge of ga
#   gout  launched by gd, captured by its master ga
#   pout  launched by m, captured by m: a primary clock has no insertion path
#
# ga pays an uncertainty, which is stated before the credit.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_propagated_clock [get_clocks {m ga gd}]
set_clock_latency -source -early 1 [get_clocks m]
set_clock_latency -source -late 3 [get_clocks m]
set_clock_uncertainty -setup 2 [get_clocks ga]
set_clock_uncertainty -hold 3 [get_clocks ga]
set_output_delay 6 -clock ga [get_ports bout]
set_output_delay 6 -clock gd -add_delay [get_ports bout]
set_output_delay 6 -clock ga -clock_fall [get_ports cout]
set_output_delay 7 -clock ga [get_ports gout]
set_output_delay 5 -clock m [get_ports pout]
