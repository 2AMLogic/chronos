# inv_chain.sdc
#
# A 100 ps virtual clock constrains the purely combinational block. The path
# is meant to fail setup: 167.432 ps of arrival against a required time of
# 50 ps, i.e. 100 ps of clock period less the 50 ps of logic outside the
# block (see README.md). Times are ps and capacitances fF throughout.

create_clock -name vclk -period 100 -waveform {0 50}

# Drive: the input arrives 50 ps after the clock edge with a 20 ps transition.
set_input_delay 50 -clock vclk [get_ports in1]
set_input_transition 20 [get_ports in1]

# Wire capacitance of each net, on top of the receiver pin capacitance
# (2.0 fF for INV/A) and of the load of the block driven by out1.
set_load 4 [get_nets n1]
set_load 4 [get_nets n2]
set_load 4 [get_nets n3]
set_load 4 [get_nets out1]
set_load -pin_load 10 [get_ports out1]

# The logic fed by out1 needs 50 ps (max) after the clock edge; out1 has to be
# stable until 30 ps (min) after the edge.
set_output_delay 50 -clock vclk [get_ports out1]
set_output_delay -min 30 -clock vclk [get_ports out1]
