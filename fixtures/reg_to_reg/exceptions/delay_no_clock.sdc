# No clock is defined. The clock buffers still set the slew at CK.
set_input_transition 20 [get_ports clk]
set_max_delay 60 -from [get_pins ff1/CK] -to [get_pins ff2/D]
