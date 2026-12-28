# sky130_block.sdc
#
# The constraints of the SKY130 HD probe block (probes/sky130/README.md).
# The numbers are in the units of the library the netlist is linked
# against, sky130_fd_sc_hd__tt_025C_1v80.lib: nanoseconds and picofarads.
# Every query names its bits, as the SDC reader of chronos takes no
# patterns.

# A 10 ns clock on the clk port, ideal: the port drives every clock pin.
create_clock -name clk -period 10.0 -waveform {0.0 5.0} [get_ports clk]

# 150 ps transitions at every input, the clock port included.
set_input_transition 0.15 [all_inputs]

# The operands reach the block 2.0 ns after the clock edge at the latest
# and 0.5 ns after it at the earliest; the opcode, the address and the
# seed 1.5 ns and 0.4 ns; the reset leaves 1.2 ns after the edge at the
# latest and 0.3 ns after it at the earliest, so its release and its
# assertion are timed from the port through the synchroniser.
set_input_delay -max 2.0 -clock clk [get_ports {a_in[0] a_in[1] a_in[2] a_in[3] a_in[4] a_in[5] a_in[6] a_in[7] b_in[0] b_in[1] b_in[2] b_in[3] b_in[4] b_in[5] b_in[6] b_in[7]}]
set_input_delay -min 0.5 -clock clk [get_ports {a_in[0] a_in[1] a_in[2] a_in[3] a_in[4] a_in[5] a_in[6] a_in[7] b_in[0] b_in[1] b_in[2] b_in[3] b_in[4] b_in[5] b_in[6] b_in[7]}]
set_input_delay -max 1.5 -clock clk [get_ports {cmd_in[0] cmd_in[1] cmd_in[2] cmd_in[3] addr_in[0] addr_in[1] seed_in[0] seed_in[1] seed_in[2] seed_in[3] seed_in[4] seed_in[5] seed_in[6] seed_in[7] seed_in[8] seed_in[9] seed_in[10] seed_in[11] seed_in[12] seed_in[13] seed_in[14] seed_in[15]}]
set_input_delay -min 0.4 -clock clk [get_ports {cmd_in[0] cmd_in[1] cmd_in[2] cmd_in[3] addr_in[0] addr_in[1] seed_in[0] seed_in[1] seed_in[2] seed_in[3] seed_in[4] seed_in[5] seed_in[6] seed_in[7] seed_in[8] seed_in[9] seed_in[10] seed_in[11] seed_in[12] seed_in[13] seed_in[14] seed_in[15]}]
set_input_delay -max 1.2 -clock clk [get_ports {rst_n}]
set_input_delay -min 0.3 -clock clk [get_ports {rst_n}]

# The outputs drive 10 fF of pin load and the logic behind them needs
# 1.5 ns after the clock edge at the latest and 0.3 ns at the earliest.
set_load -pin_load 0.010 [all_outputs]
set_output_delay -max 1.5 -clock clk [get_ports {acc_out[0] acc_out[1] acc_out[2] acc_out[3] acc_out[4] acc_out[5] acc_out[6] acc_out[7] acc_out[8] acc_out[9] acc_out[10] acc_out[11] acc_out[12] acc_out[13] acc_out[14] acc_out[15] crc_out[0] crc_out[1] crc_out[2] crc_out[3] crc_out[4] crc_out[5] crc_out[6] crc_out[7] crc_out[8] crc_out[9] crc_out[10] crc_out[11] crc_out[12] crc_out[13] crc_out[14] crc_out[15] status_out[0] status_out[1] status_out[2] status_out[3] status_out[4] status_out[5] status_out[6] status_out[7] valid_out}]
set_output_delay -min 0.3 -clock clk [get_ports {acc_out[0] acc_out[1] acc_out[2] acc_out[3] acc_out[4] acc_out[5] acc_out[6] acc_out[7] acc_out[8] acc_out[9] acc_out[10] acc_out[11] acc_out[12] acc_out[13] acc_out[14] acc_out[15] crc_out[0] crc_out[1] crc_out[2] crc_out[3] crc_out[4] crc_out[5] crc_out[6] crc_out[7] crc_out[8] crc_out[9] crc_out[10] crc_out[11] crc_out[12] crc_out[13] crc_out[14] crc_out[15] status_out[0] status_out[1] status_out[2] status_out[3] status_out[4] status_out[5] status_out[6] status_out[7] valid_out}]

# 100 ps of setup uncertainty and 50 ps of hold uncertainty on the clock.
set_clock_uncertainty -setup 0.100 [get_clocks clk]
set_clock_uncertainty -hold 0.050 [get_clocks clk]
