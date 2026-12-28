# wire_net.sdc
#
# reg_to_reg with the extracted parasitics of n1 and its wire delay scaled
# by 1.2 in the late analysis and by 0.8 in the early one, on top of
# reg_to_reg.sdc. No cell delay is scaled. Times are ps throughout.
#
# The parasitics of n1 come from wire.spef beside this file, read after the
# constraints: a 10 fF wire capacitance at ubuf/A behind a resistance of
# 0.25 ohm. u1 then drives 12.0 fF, the 10 fF of the wire and the 2.0 fF of
# BUF/A, and the wire delays ubuf/A by 0.25 ohm * 12.0 fF = 0.003 ps. The
# wire load of 2 fF that reg_to_reg.sdc states for n1 is left out.
#
# OpenSTA 3.1.0 times this wire as chronos::sta does, within 1e-4 ps: it
# loads u1 with the 12.0 fF and delays ubuf/A by the same 0.003 ps. The
# resistance stays below the value from which the program loads a driver
# with an effective capacitance of its net, which chronos::sta does not
# model (fixtures/rc_pipeline/README.md).
#
# The wire delays ubuf/A by 0.003 * 1.2 = 0.0036 ps in the late analysis and
# by 0.003 * 0.8 = 0.0024 ps in the early one.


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
set_load 3 [get_nets n2]

# Load of the block driven by dout: 10 fF of pin load and 2 fF of wire.
set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

# The logic fed by dout needs 10 ps (max) after the clock edge; dout has to be
# stable until 20 ps (min) after the edge.
set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]

set_timing_derate -late -net_delay 1.2
set_timing_derate -early -net_delay 0.8