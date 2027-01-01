# One clock on the input and one generated clock on the mux output, which
# launches ffb and ffc and is the reference of the outputs they drive. The
# master reaches ckmux/Z at 71.2 ps through bufa and at 79.35 ps through
# invb, so the launch and the reference share an insertion path that is
# 8.15 ps later late than early.

create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
set_input_delay 0 -clock m [get_ports {sel din}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
