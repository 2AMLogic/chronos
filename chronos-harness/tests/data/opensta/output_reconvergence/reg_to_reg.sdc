# reg_to_reg under fixtures/reg_to_reg/clocks/source_latency_early_late.sdc,
# with a generated clock on the buffer that clocks ff2 as the reference of
# dout. The source latency of clk is 8 ps early and 12 ps late, so ga
# reaches ckbuf2/Z at 34.3 and 38.3 ps: the launch of ff2 and the reference
# of dout share those 4 ps.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]
set_clock_latency -source -rise -early 8 [get_clocks clk]
set_clock_latency -source -rise -late 12 [get_clocks clk]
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

# The clock of ff2, generated at the output of its buffer, captures dout in
# place of clk: without -add_delay this output delay replaces the two above.
create_generated_clock -name ga -source [get_ports clk] -divide_by 1 [get_pins ckbuf2/Z]
set_propagated_clock [get_clocks ga]
set_output_delay 6 -clock ga [get_ports dout]
