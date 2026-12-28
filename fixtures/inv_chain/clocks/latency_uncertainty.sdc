# latency_uncertainty.sdc
#
# inv_chain with the latency and the uncertainty of its virtual clock
# stated, on top of inv_chain.sdc. Times are ps throughout.
#
# A virtual clock has no network to time: its source latency and its network
# latency both reach every input and output delay that counts from it. The
# rising edge of the clock arrives 6 + 3 = 9 ps early and 9 + 3 = 12 ps late.
# The late analysis launches in1 at 50 ps past the late edge and captures
# out1 against the early edge one period later; the early analysis does the
# reverse. The late analysis gives up 5 ps of setup uncertainty and the early
# analysis 7 ps of hold uncertainty.

create_clock -name vclk -period 100 -waveform {0 50}
set_clock_latency -source -min -early 6 [get_clocks vclk]
set_clock_latency -source -max -late 9 [get_clocks vclk]
set_clock_latency 3 [get_clocks vclk]
set_clock_uncertainty -setup 5 [get_clocks vclk]
set_clock_uncertainty -hold 7 [get_clocks vclk]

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
