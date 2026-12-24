# false_reconverge.sdc
#
# A 100 ps clock on the clk port, propagated through its buffer. The input
# in2 reaches the shared pin n3 later than the register ff1 does, and its
# path is declared false from the port: the analysis then reports the path
# ff1 -> un2 -> n3 that the false path hid. Times are ps and capacitances fF
# throughout.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

# Drive: 20 ps transitions everywhere but in2, which switches slowly and
# arrives 25 ps after the clock edge. din arrives 50 ps after the edge.
set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_transition 40 [get_ports in2]
set_input_delay 50 -clock clk [get_ports din]
set_input_delay 25 -clock clk [get_ports in2]

# Internal nets carry only pin capacitance. The blocks driven by dout and
# out1 load them with 10 fF.
set_load -pin_load 10 [get_ports dout]
set_load -pin_load 10 [get_ports out1]

# The logic fed by dout and out1 needs 10 ps (max) after the clock edge; the
# ports have to stay stable until 20 ps (min) after the edge.
set_output_delay 10 -clock clk [all_outputs]
set_output_delay -min 20 -clock clk [all_outputs]

# The path from in2 is not timed: neither its check at ff2/D nor its path to
# out1.
set_false_path -from [get_ports in2]
