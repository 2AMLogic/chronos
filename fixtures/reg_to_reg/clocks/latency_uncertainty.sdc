# latency_uncertainty.sdc
#
# reg_to_reg with the clock's source latency, its network latency and its
# uncertainty stated, on top of reg_to_reg.sdc. Times are ps throughout.
#
# The clock is propagated, so its network is timed: the network latency of
# 3 ps below takes no part in any check, where the timed buffers take its
# place. The source latency stays: every register clock pin, and every input
# and output delay that counts from the clock, moves by the 8 ps source
# latency of the clock's rising edge. The falling edge states 5 ps, which no
# register of the design triggers on.
#
# A setup check, a recovery check and the late analysis of an output delay
# give up 5 ps; a hold check, a removal check and the early analysis of an
# output delay give up 7 ps.
#
# The source latency is the same early and late. OpenSTA 3.1.0 gives back the
# difference of an early and a late source latency at a check between two
# registers as clock reconvergence pessimism, as chronos does;
# source_latency_early_late.sdc next to this file states one that differs.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_clock_latency 3 [get_clocks clk]
set_propagated_clock [get_clocks clk]
set_clock_latency -source -rise 8 [get_clocks clk]
set_clock_latency -source -fall 5 [get_clocks clk]
set_clock_uncertainty -setup 5 [get_clocks clk]
set_clock_uncertainty -hold 7 [get_clocks clk]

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
