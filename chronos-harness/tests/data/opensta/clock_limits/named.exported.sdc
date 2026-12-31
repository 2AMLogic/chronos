###############################################################################
# Created by write_sdc
###############################################################################
current_design clock_limits
###############################################################################
# Timing Constraints
###############################################################################
create_clock -name clk -period 100.0000000000 -waveform {0.0000000000 40.0000000000} [get_ports {clk}]
set_propagated_clock [get_clocks {clk}]
set_input_delay 1.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {d}]
set_output_delay 1.0000000000 -clock [get_clocks {clk}] -add_delay [get_ports {q}]
###############################################################################
# Environment
###############################################################################
set_input_transition 25.0000000000 [get_ports {clk}]
set_input_transition 5.0000000000 [get_ports {d}]
###############################################################################
# Design Rules
###############################################################################
set_min_pulse_width 500.0000000000 [get_pins {buf0/A}]
set_min_pulse_width -high 101.0000000000 [get_pins {ft_n/CK}]
set_min_pulse_width -low 102.0000000000 [get_pins {ft_n/CK}]
set_min_pulse_width -high 101.0000000000 [get_pins {fa_p/CK}]
set_min_pulse_width -low 102.0000000000 [get_pins {fa_p/CK}]
set_min_pulse_width -high 71.0000000000 [get_cells {la_n}]
set_min_pulse_width -low 25.0000000000 [get_cells {la_n}]
set_min_pulse_width -high 71.0000000000 [get_cells {fa_n}]
set_min_pulse_width -low 25.0000000000 [get_cells {fa_n}]
set_min_pulse_width 110.0000000000 [get_cells {fa_p}]
set_min_pulse_width -high 65.0000000000 [get_clocks {clk}]
set_min_pulse_width -low 75.0000000000 [get_clocks {clk}]
