# port_uncertainty.sdc
#
# async_reset with the clock's source latency and its uncertainty stated on
# the clock's port, on top of async_reset.sdc. Times are ps throughout.
#
# A port stands for the clocks defined on it. The source latency of 4 ps is
# the clock's. The uncertainty stated on the port is paid by the checks the
# clock captures, the setup, hold, recovery and removal checks, and by them
# alone: the output delay of dout, which references the clock, pays the
# clock's own uncertainty, which none states here, and is the control.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]
set_clock_latency -source 4 [get_ports clk]
set_clock_uncertainty -setup 5 [get_ports clk]
set_clock_uncertainty -hold 7 [get_ports clk]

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
