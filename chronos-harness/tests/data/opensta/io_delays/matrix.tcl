# Run from the repository root in OpenSTA 3.1.0.
read_liberty fixtures/chronos_test_stdcells.lib
read_verilog chronos-harness/tests/data/opensta/io_delays/io_delays.v
link_design io_delays
create_clock -name c -period 100
create_clock -name v -period 100
create_clock -name spare -period 100
set tmp [file tempfile filename]
close $tmp
foreach {name flags} {
    same             {-clock c}
    same_add         {-clock c -add_delay}
    other            {-clock v}
    other_add        {-clock v -add_delay}
    falling          {-clock c -clock_fall}
    falling_add      {-clock c -clock_fall -add_delay}
} {
    puts "CASE $name"
    foreach {command port} {set_input_delay in1 set_output_delay out1} {
        foreach args [list {5 -clock c} {7 -clock spare -add_delay} [list 3 -fall -max {*}$flags]] {
            puts "$command $args \[get_ports $port\]"
            $command {*}$args [get_ports $port]
        }
    }
    write_sdc -no_timestamp $filename
    puts "WRITE_SDC"
    set export [open $filename]
    foreach line [split [read $export] "\n"] {
        if {[string match "set_*_delay *" $line]} { puts $line }
    }
    close $export
}
file delete $filename
