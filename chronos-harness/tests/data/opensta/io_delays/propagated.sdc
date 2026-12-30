set_propagated_clock [get_clocks {A B}]
set_clock_uncertainty -setup -from [get_clocks B] -to [get_clocks A] 180
