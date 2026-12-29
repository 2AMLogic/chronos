# icg.sdc
#
# The clock rises at 10 ps and falls at 50 ps. The global clock gating
# margins differ from every value of the cell's tables, and do not apply to
# it. Times are ps.

create_clock -name clk -period 100 -waveform {10 50} [get_ports clk]
create_clock -name vclk -period 100

set_input_transition 1 [get_ports {clk en d}]
set_input_delay -min -90 -clock vclk [get_ports en]
set_input_delay -max 48 -clock vclk [get_ports en]
set_input_delay 1 -clock vclk [get_ports d]
set_output_delay 0 -clock vclk [get_ports q]

set_clock_gating_check -setup 100 -hold 200
