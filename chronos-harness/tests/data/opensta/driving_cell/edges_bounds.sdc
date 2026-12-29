# edges_bounds.sdc
#
# driving_cell.sdc with the edges and the analyses of the driving cells set
# apart: -rise and -fall choose the edge of the port, -min and -max the
# analysis, and a set_input_transition states the transition where no
# driving cell drives.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [all_clocks]

set_input_delay 20 -clock clk [get_ports a]
set_input_delay 20 -clock clk [get_ports b]
set_input_delay 20 -clock clk [get_ports c]
set_input_delay 20 -clock clk [get_ports d]

# a: the rising edge is driven by BUF, the falling edge switches in 30 ps.
set_driving_cell -lib_cell BUF -pin Z -rise [get_ports a]
set_input_transition -fall 30 [get_ports a]

# b: BUF drives the early analysis and INV the late one, each on both edges.
set_driving_cell -lib_cell BUF -min [get_ports b]
set_driving_cell -lib_cell INV -pin ZN -max [get_ports b]
set_load 4 [get_nets b]

# c: as in the base file.
set_driving_cell -lib_cell INV -pin ZN -input_transition_rise 10 -input_transition_fall 20 [get_ports c]

# d: the early rising edge comes from the arc A of NAND2X, the late falling
# edge from its arc B; the other two edges switch in 20 ps.
set_driving_cell -lib_cell NAND2X -pin ZN -rise -min [get_ports d]
set_driving_cell -lib_cell NAND2X -pin ZN -from_pin B -fall -max [get_ports d]
set_input_transition -rise -max 20 [get_ports d]
set_input_transition -fall -min 20 [get_ports d]

set_input_transition 10 [get_ports clk]

set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 5 -clock clk [get_ports dout]
