# latches.sdc with a late check factor, which scales the setup time a latch
# holds back from what it can lend.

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
set_timing_derate -late -cell_check 2
