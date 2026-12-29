# gates.sdc
#
# The clock rises at 10 ps and falls at 50 ps; the enables are launched by a
# virtual clock that rises at 0 ps. Times are ps.

create_clock -name clk -period 100 -waveform {10 50} [get_ports clk]
create_clock -name vclk -period 100

set_input_transition 1 [get_ports {clk en_and en_or d}]
set_input_delay -min -55 -clock vclk [get_ports en_and]
set_input_delay -max 48 -clock vclk [get_ports en_and]
set_input_delay -min 9 -clock vclk [get_ports en_or]
set_input_delay -max 58 -clock vclk [get_ports en_or]
set_input_delay 1 -clock vclk [get_ports d]
set_output_delay 0 -clock vclk [get_ports {q_and q_or q_tied data}]

set_clock_gating_check -setup 4 -hold 7
set_clock_gating_check -fall -setup 6 [get_pins g_or/B]
