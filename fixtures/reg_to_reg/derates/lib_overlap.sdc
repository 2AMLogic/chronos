# Instance, library-cell and design factors in opposite orders for late and early.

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

set_timing_derate -late 1.3 [get_cells ckbuf1]
set_timing_derate -late 1.2 [get_lib_cells chronos_test_stdcells/BUF]
set_timing_derate -late 1.1
set_timing_derate -early 0.9
set_timing_derate -early 0.8 [get_lib_cells chronos_test_stdcells/BUF]
set_timing_derate -early 0.7 [get_cells ckbuf1]

set_timing_derate -late -cell_check 1.6 [get_cells ff1]
set_timing_derate -late -cell_check 1.5 [get_lib_cells chronos_test_stdcells/DFF]
set_timing_derate -late -cell_check 1.4
set_timing_derate -early -cell_check 0.65 [get_cells ff2]
