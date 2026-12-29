# source_latency_early_late.sdc
#
# async_reset with a source latency that differs early from late and both
# uncertainties, on top of async_reset.sdc. Times are ps throughout.
#
# The clock is propagated, so its network is timed. Its source latency is 4 ps
# early and 7 ps late. The recovery and removal checks at ff1/RN are launched
# from the input port rn, the latest and the earliest arrival at ff2/D comes
# from rn through the clear arc of ff1, and the output path has a clock on
# one side alone: the register-to-register path from ff1 to ff2 lies behind
# the one from rn, so no reported path has a clock network on both sides and
# nothing is given back, as OpenSTA 3.1.0 reports it. The difference is
# given back at a check launched by a register in
# chronos-harness/tests/data/opensta/clock_tree/.
#
# A setup check, a recovery check and the late analysis of an output delay
# give up 5 ps; a hold check, a removal check and the early analysis of an
# output delay give up 7 ps.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]
set_clock_latency -source -early 4 [get_clocks clk]
set_clock_latency -source -late 7 [get_clocks clk]
set_clock_uncertainty -setup 5 [get_clocks clk]
set_clock_uncertainty -hold 7 [get_clocks clk]

# Drive: 20 ps transitions everywhere; din arrives 50 ps after the clock edge.
set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports rn]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]

# The reset is released late and asserted early, each by a corner of its
# arrival: 90 ps after the clock edge at the latest, 5 ps after it at the
# earliest. The recovery check fails on the late release and the removal
# check on the early assertion.
set_input_delay 90 -clock clk [get_ports rn]
set_input_delay -min 5 -clock clk [get_ports rn]

# Wire capacitance of each internal net, on top of the pin capacitances
# (BUF/A 2.0 fF, DFF/CK 1.5 fF, DFF/D 2.0 fF, DFFRN/CK 1.5 fF, DFFRN/D 2.0 fF,
# DFFRN/RN 2.0 fF).
set_load 3 [get_nets clk1]
set_load 3 [get_nets clk2]
set_load 2 [get_nets rn1]
set_load 2 [get_nets dq]

# Load of the block driven by dout: 10 fF of pin load and 2 fF of wire.
set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

# The logic fed by dout needs 10 ps (max) after the clock edge; dout has to be
# stable until 20 ps (min) after the edge.
set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]
