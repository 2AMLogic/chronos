# clock_tree.sdc
#
# The constraints of clock_tree.v. Times are ps and capacitances fF
# throughout.
#
# Two 100 ps clocks on the ports clk and clk2, waveform 0 / 50 ps, both
# propagated through their buffers so that the common part of the launch and
# the capture paths is timed. The source latency of the rising edge of clk is
# 8 ps early and 12 ps late; its falling edge states 8 ps, the same early and
# late. clk2 states 8 ps on either edge, so its checks see no difference to
# give back.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
create_clock -name clk2 -period 100 -waveform {0 50} [get_ports clk2]
set_propagated_clock [get_clocks clk]
set_propagated_clock [get_clocks clk2]
set_clock_latency -source -rise -early 8 [get_clocks clk]
set_clock_latency -source -rise -late 12 [get_clocks clk]
set_clock_latency -source -fall 8 [get_clocks clk]
set_clock_latency -source 8 [get_clocks clk2]

# A setup check, a recovery check and the late analysis of an output delay
# give up 5 ps; a hold check, a removal check and the early analysis of an
# output delay give up 7 ps.
set_clock_uncertainty -setup 5 [get_clocks clk]
set_clock_uncertainty -hold 7 [get_clocks clk]

# Drive: 20 ps transitions everywhere; din arrives 50 ps after the clock edge.
set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports clk2]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]

# Wire capacitance of each internal net, on top of the pin capacitances
# (BUF/A 2.0 fF, INV/A 2.0 fF, NAND2/A 2.0 fF, NAND2/B 2.0 fF, DFF/D 2.0 fF,
# DFF/CK 1.5 fF, DFFRN/D 2.0 fF, DFFRN/CK 1.5 fF, DFFRN/RN 2.0 fF).
set_load 3 [get_nets cA]
set_load 3 [get_nets cB]
set_load 9 [get_nets cC]
set_load 3 [get_nets cD]
set_load 6 [get_nets qa]
set_load 2 [get_nets na]
set_load 2 [get_nets na2]
set_load 10 [get_nets na3]
set_load 2 [get_nets db]
set_load 2 [get_nets db1]
set_load 2 [get_nets dc]
set_load 2 [get_nets nr]
set_load 2 [get_nets qd]
set_load 2 [get_nets nd]

# Load of the block driven by dout: 10 fF of pin load and 2 fF of wire.
set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

# The logic fed by dout needs 10 ps (max) after the clock edge; dout has to be
# stable until 20 ps (min) after the edge.
set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]

# A variation margin on the cells, which parts the late arrival of the
# common clock path from its early one beyond the source latency.
set_timing_derate -late -cell_delay 1.2
set_timing_derate -early -cell_delay 0.9
