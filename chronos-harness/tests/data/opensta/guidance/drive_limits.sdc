# drive_limits.sdc
#
# A 100 ps clock on clk. The input switches in 80 ps, more than the 60 ps
# the library allows, and n1 carries 100 fF of wire on top of its two pins.
# Times are ps and capacitances fF.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

set_input_transition 80 [get_ports in1]
set_input_transition 20 [get_ports clk]
set_input_delay 20 -clock clk [get_ports in1]

set_load 100 [get_nets n1]
set_load 50 [get_nets out1]
set_output_delay 10 -clock clk [get_ports out1]
set_output_delay -min 5 -clock clk [get_ports out1]
