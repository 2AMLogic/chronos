###############################################################################
# Created by write_sdc
###############################################################################
current_design divider
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 100.0000000000 -waveform {10.0000000000 40.0000000000} [get_ports {clk}]
create_generated_clock -name gen -source [get_ports {clk}] -edges {1 2 5} -edge_shift {-2.0000000000 5.0000000000 4.0000000000} [get_pins {ckbuf/Z}]
create_generated_clock -name div2 -source [get_pins {ffdiv/CK}] -divide_by 2 [get_pins {ffdiv/Q}]
create_generated_clock -name nclk -source [get_pins {ckbuf/Z}] -divide_by 1 -invert [get_pins {ckinv/ZN}]
set_input_delay 50.0000000000 -clock [get_clocks {gen}] -add_delay [get_ports {din}]
set_output_delay 10.0000000000 -clock [get_clocks {gen}] -add_delay [get_ports {dout}]
set_output_delay 10.0000000000 -clock [get_clocks {gen}] -add_delay [get_ports {iout}]
###############################################################################
# Environment
###############################################################################
set_load  3.0000000000 [get_nets {clk1}]
set_load  4.0000000000 [get_nets {div}]
set_load  9.0000000000 [get_nets {gclk}]
set_load  2.0000000000 [get_nets {nclk}]
set_input_transition 0.0000000000 [get_ports {clk}]
set_input_transition 20.0000000000 [get_ports {din}]
###############################################################################
# Design Rules
###############################################################################
