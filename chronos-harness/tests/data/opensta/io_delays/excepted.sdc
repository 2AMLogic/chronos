set_clock_uncertainty -setup -from [get_clocks B] -to [get_clocks A] 180
set_false_path -fall_from [get_clocks B] -fall_to [get_clocks A]
