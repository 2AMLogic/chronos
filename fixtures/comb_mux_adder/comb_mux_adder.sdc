# comb_mux_adder.sdc
#
# A 100 ps virtual clock constrains the purely combinational block. The
# inputs arrive at different times so that the critical path to each output
# has to be found among the converging arcs (see README.md). Times are ps and
# capacitances fF throughout.

create_clock -name vclk -period 100 -waveform {0 50}

# Drive: 20 ps transitions on every input.
set_input_transition 20 [all_inputs]

# Arrival of each input after the clock edge. sel is the latest, so the
# non_unate select arc competes with the earlier data arcs.
set_input_delay 20 -clock vclk [get_ports a]
set_input_delay 30 -clock vclk [get_ports b]
set_input_delay 40 -clock vclk [get_ports sel]
set_input_delay 10 -clock vclk [get_ports ci]

# Loads of the blocks driven by sum and cout. Internal nets carry only pin
# capacitance here.
set_load -pin_load 8 [get_ports sum]
set_load -pin_load 6 [get_ports cout]

# Both outputs feed logic that needs 60 ps (max) after the clock edge and
# have to be stable until 20 ps (min) after the edge.
set_output_delay 60 -clock vclk [all_outputs]
set_output_delay -min 20 -clock vclk [all_outputs]
