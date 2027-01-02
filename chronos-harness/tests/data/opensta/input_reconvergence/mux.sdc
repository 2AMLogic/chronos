# An input delay counting from a propagated generated clock. ga reaches
# ckmux/Z at 71.2 ps early through bufa and at 79.35 ps late through invb,
# launches din into ffa and captures it there. ffp is clocked by the master.
create_clock -name m -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk din sel}]
create_generated_clock -name ga -source [get_ports clk] -master_clock m -divide_by 1 [get_pins ckmux/Z]
set_propagated_clock [get_clocks {m ga}]
set_output_delay 6 -clock ga [get_ports {bout cout}]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock ga -divide_by 2 [get_pins ffdiv/Q]
set_input_delay 0 -clock m [get_ports sel]
set_input_delay 5 -clock ga [get_ports din]
