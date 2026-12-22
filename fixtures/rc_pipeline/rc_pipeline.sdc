# rc_pipeline.sdc
#
# An 80 ps clock on the clk port, propagated through the clock buffer and the
# extracted clock net so the wire delays take part in the setup and hold
# checks. Times are ps and capacitances fF throughout.

create_clock -name clk -period 80 -waveform {0 40} [get_ports clk]
set_propagated_clock [get_clocks clk]

# Drive: 20 ps transitions everywhere; din arrives 40 ps after the clock edge.
set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_delay 40 -clock clk [get_ports din]

# The nets ck, tap and n1 take their wire capacitance and resistance from
# rc_pipeline.spef and have no wire load here. The pin loads of the blocks
# driven by the two output ports still come from this file.
set_load -pin_load 3 [get_ports tap]

# dout has no SPEF block: 10 fF of pin load and 2 fF of wire, as one lump.
set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

# The logic fed by each output needs 5 ps (max) after the clock edge; the
# outputs have to be stable until 2 ps (min) after the edge.
set_output_delay 5 -clock clk [get_ports dout]
set_output_delay -min 2 -clock clk [get_ports dout]
set_output_delay 5 -clock clk [get_ports tap]
set_output_delay -min 2 -clock clk [get_ports tap]
