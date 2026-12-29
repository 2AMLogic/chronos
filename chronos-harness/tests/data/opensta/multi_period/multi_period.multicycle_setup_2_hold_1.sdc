# multi_period.sdc
#
# Three clocks of periods in the ratios 1:2 (fast -> slow), 2:1 (slow ->
# fast) and 2:3 (slow -> mid), two of them with waveforms that do not start
# at zero, and virtual clocks of 70 ps and 50 ps for the input and the output
# delays. Times are ps and capacitances fF throughout.

create_clock -name fast  -period 50  -waveform {0 25}   [get_ports fast]
create_clock -name slow  -period 100 -waveform {20 70}  [get_ports slow]
create_clock -name mid   -period 150 -waveform {50 125} [get_ports mid]
create_clock -name vin   -period 70
create_clock -name vout  -period 70
create_clock -name vout2 -period 50

# The clocks are propagated, as those of the fixtures with registers are;
# each reaches its pins directly, so the network adds no delay.
set_propagated_clock [get_clocks {fast slow mid}]

# Drive: 20 ps transitions everywhere.
set_input_transition 20 [get_ports fast]
set_input_transition 20 [get_ports slow]
set_input_transition 20 [get_ports mid]
set_input_transition 20 [get_ports d]

# d arrives 10 ps after the rising edge of vin. The logic outside the block
# needs out 10 ps (max) after the rising edge of vout and until 5 ps (min)
# after it, and out2 likewise against vout2.
set_input_delay 10 -clock vin [get_ports d]
set_output_delay 10 -clock vout [get_ports out]
set_output_delay -min 5 -clock vout [get_ports out]
set_output_delay 10 -clock vout2 [get_ports out2]
set_output_delay -min 5 -clock vout2 [get_ports out2]

# A setup multiplier of 2 under -start and a hold multiplier of 1 under -end.
set_multicycle_path -setup 2 -start -from [get_pins f2/CK] -to [get_pins s2/D]
set_multicycle_path -hold 1 -end -from [get_pins f2/CK] -to [get_pins s2/D]
