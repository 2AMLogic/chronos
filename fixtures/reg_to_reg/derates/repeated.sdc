# repeated.sdc
#
# reg_to_reg under five derate commands, on top of reg_to_reg.sdc. Each
# command sets what it names and leaves the rest: the late clock cells take
# 1.2 where the first command had set 1.1, the late data cells keep 1.1,
# the late net delay is 1.3 for the clock and the data paths, the early
# clock cells take 0.9 and the early data cells 0.95. The early net delay
# stays 1.0. Times are ps throughout.
#
# The derate commands come last. A late factor scales the delays of the
# launch clock and of the data path of a setup check, and the early factor
# those of its capture clock; a hold check exchanges early and late. The
# clock edges, the input and output delays, the slews and the values of the
# checks are not scaled.


create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

# Drive: 20 ps transitions everywhere; din arrives 50 ps after the clock edge.
set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]

# Wire capacitance of each internal net, on top of the pin capacitances
# (BUF/A 2.0 fF, INV/A 2.0 fF, DFF/D 2.0 fF, DFF/CK 1.5 fF).
set_load 3 [get_nets clk1]
set_load 9 [get_nets clk2]
set_load 2 [get_nets q1]
set_load 2 [get_nets n1]
set_load 3 [get_nets n2]

# Load of the block driven by dout: 10 fF of pin load and 2 fF of wire.
set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

# The logic fed by dout needs 10 ps (max) after the clock edge; dout has to be
# stable until 20 ps (min) after the edge.
set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]

set_timing_derate -late -cell_delay 1.1
set_timing_derate -late -clock -cell_delay 1.2
set_timing_derate -late -net_delay 1.3
set_timing_derate -early -cell_delay 0.9
set_timing_derate -early -data -cell_delay 0.95
