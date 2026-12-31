# latches.sdc
#
# Two clocks of one period and different waveforms, ideal at the latches.
# Times are ps and capacitances fF throughout.

create_clock -name p1 -period 100 -waveform {0 40} [get_ports ck1]
create_clock -name p2 -period 100 -waveform {50 90} [get_ports ck2]

# Drive: 10 ps transitions everywhere; d arrives 1 ps after p1 rises, while
# l1 is open.
set_input_transition 10 [get_ports ck1]
set_input_transition 10 [get_ports ck2]
set_input_transition 10 [get_ports d]
set_input_delay 1 -clock p1 [get_ports d]

# The logic fed by z needs it by the next rising edge of p1.
set_load -pin_load 3 [get_ports z]
set_output_delay 0 -clock p1 [get_ports z]

# Distinct margins to the edge that opens a latch and the one that closes it.
set_clock_uncertainty -setup -from p1 -rise_to p2 5
set_clock_uncertainty -setup -from p1 -fall_to p2 17
set_clock_uncertainty -hold -from p1 -rise_to p2 3
set_clock_uncertainty -hold -from p1 -fall_to p2 9
set_clock_uncertainty -setup -rise_from p2 -rise_to p1 4
set_clock_uncertainty -setup -fall_from p2 -rise_to p1 19
set_clock_uncertainty -hold -rise_from p2 -fall_to p1 6
