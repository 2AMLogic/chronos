# clock.sdc: driving_cell.sdc with an inverter driving the clock port.
#
# [all_clocks] names every clock defined so far. The inverter gives the
# clock port the load-dependent part of the delay of its arc and the
# transition of its table, in place of the transition the file states, and
# the clock network carries both to the clock pins.
#
# A 100 ps clock on clk, propagated through ckbuf: the 10 ps transition at
# the port and the buffer delay its edges at the clock pins. The inputs
# arrive 20 ps after the clock edge, each driven by a cell outside the
# block. Times are ps and capacitances fF.

create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [all_clocks]

set_input_delay 20 -clock clk [get_ports a]
set_input_delay 20 -clock clk [get_ports b]
set_input_delay 20 -clock clk [get_ports c]
set_input_delay 20 -clock clk [get_ports d]

# a: a buffer drives it, loaded by BUF/A alone (2.0 fF).
set_driving_cell -lib_cell BUF -pin Z [get_ports a]

# b: the same buffer, behind 4 fF of wire: a larger load, a slower port.
# The command names no -pin: the cell has one output pin. The transition
# stated first gives way to the driving cell, whatever the order.
set_input_transition 25 [get_ports b]
set_driving_cell -lib_cell BUF [get_ports b]
set_load 4 [get_nets b]

# c: an inverter drives it. Its input switches in 10 ps rising and 20 ps
# falling; the transition stated after the driving cell gives way to it.
set_driving_cell -lib_cell INV -pin ZN -input_transition_rise 10 -input_transition_fall 20 [get_ports c]
set_input_transition 40 [get_ports c]

# d: NAND2X, whose two inputs have different arcs. With no -from_pin, the
# first input pin of the cell that has an arc to the output drives: A.
set_driving_cell -lib_cell NAND2X -pin ZN [get_ports d]

# An inverter drives clk; its 2.0 fF load, ckbuf/A, gives the port a delay
# of 1.6 ps rising and 1.2 ps falling and a transition of 11.0 ps.
set_input_transition 10 [get_ports clk]
set_driving_cell -lib_cell INV -pin ZN [get_ports clk]

set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 5 -clock clk [get_ports dout]
