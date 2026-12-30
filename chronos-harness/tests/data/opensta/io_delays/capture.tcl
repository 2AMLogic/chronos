# Run from the repository root with CASE set to a case name.
set dir chronos-harness/tests/data/opensta/io_delays
set case $::env(CASE)
read_liberty fixtures/chronos_test_stdcells.lib
read_verilog $dir/io_delays.v
link_design io_delays
read_sdc $dir/shared.sdc
if {$case ne "shared"} {
    read_sdc $dir/$case.sdc
} else {
    write_sdc -no_timestamp $dir/shared.export.sdc
}
puts "CHRONOS_DESIGN\tio_delays"
report_clock_properties
report_checks -path_delay min_max -format full_clock_expanded -digits 6 -no_line_splits -group_path_count 100
