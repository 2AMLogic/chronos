# The SKY130 HD probe

The first comparison of `chronos::sta` with OpenSTA on a block mapped to a
real open-PDK library, against the full
`sky130_fd_sc_hd__tt_025C_1v80.lib` (SKY130 HD, typical corner, 25 °C,
1.80 V). Everything here is outside CI: the PDK files are fetched by pinned
reference and kept outside git, as [`CONTRIBUTING.md`](../../../CONTRIBUTING.md)
permits, and the oracle runs only where it is installed. The block, its
constraints and the probe are written for this repository and MIT licensed
like the rest of it.

```sh
scripts/sky130-probe.sh
```

fetches the inputs, checks their SHA-256, and times the block with the two
engines; the result is in `target/sky130-probe/probe.json` and summarised on
stdout. The oracle is the executable `OPENSTA_BIN` names, else `sta` on
`PATH`, else `openroad`; with none of the three the probe times `chronos`
alone and says so. A run locks its output directory, so a second run on
the same one waits for it. `scripts/sky130-probe.sh synth` maps the block with
Yosys again first.

The block with extracted wires, placed and routed, is
[the routed probe](ROUTED.md).

## Result

On 2026-12-28, with the fixes of #220 on top of `1420034`, both engines timed
the checked-in netlist and SDC with the unmodified Liberty file: corner
`tt_025C_1v80`, no SPEF, 888 endpoints (444 each under `min` and `max`), all
matched, none on one side alone. The reference is OpenSTA 3.1.0 embedded in
the host's `openroad` ([the engines](#the-engines)).

| Analysis | Matched | Max abs diff | Median abs diff | Above 0.01 ps |
|---|---|---|---|---|
| `min` | 444 | 0.004888 ps | 0.000060 ps | 0 |
| `max` | 444 | 0.007579 ps | 0.001753 ps | 0 |

| Engine | Worst negative slack | Total negative slack |
|---|---|---|
| `chronos::sta` | −1978.548048 ps | −12575.761561 ps |
| OpenSTA 3.1.0 | −1978.548828 ps | −12575.771852 ps |

`RUSTUP_TOOLCHAIN=1.101.0 scripts/sky130-probe.sh` reproduces it, on one AWS
dispatch worker (Linux 7.0.0-1021-aws x86_64, Intel Xeon Platinum 8488C,
16 CPUs visible).

### The differences that were found

Before those fixes the two engines matched all 888 endpoints but agreed on
none within 0.01 ps: the maximum difference was 56.809728 ps under `min`
and 130.235501 ps under `max`. There were two causes, both in `chronos`.

* **The transition of an ideal clock.** `chronos` gave the clock pins the
  150 ps that `set_input_transition` states on the port `clk`, and read
  every check and every clock-to-output arc at it. An ideal clock takes no
  transition from its port: it is zero unless `set_clock_transition` states
  one, which the oracle reports at each `CLK` pin. This was the removal
  time of the 184 flip-flops behind the reset synchroniser: the table is
  indexed by the `CLK` transition as well as the `RESET_B` one. The
  difference is in the SDC semantics, not in the Liberty text.
* **The capacitance of each edge.** `chronos` loaded a net with the
  `capacitance` of its pins on both edges. Liberty states `rise_capacitance`
  and `fall_capacitance` as the load while the signal rises and falls, so
  the reset synchroniser's net is 723.009 fF on its rising edge, not
  715.456 fF.

`chronos/tests/clock_and_load.rs` isolates each on a hand-written library, and
`chronos-harness/tests/clock_and_load_sta.rs` compares the same fixtures
with OpenSTA.

## Run time at several corners

On 2026-12-29, `chronos report` at revision `ebb886c` timed the 1,102-cell
SKY130 block with a Rust 1.101.0 release build. Every named corner used
the same pinned `tt_025C_1v80` Liberty file, the block's SDC, and no SPEF.
The host ran Linux 7.0.0-1021-aws on an Intel Xeon Platinum 8488C with
16 logical CPUs available and no cgroup CPU quota (`cpu.max` was
`max 100000`). The one-minute load average ranged from 34.0 to 34.9.

| Corners | `--threads` | Median wall time | Median peak RSS |
|---|---:|---:|---:|
| 1 | 1 | 0.244 s | 98 MiB |
| 3 | 1 | 0.680 s | 131 MiB |
| 3 | 3 | 0.373 s | 252 MiB |
| 8 | 1 | 1.887 s | 190 MiB |
| 8 | 8 | 0.808 s | 622 MiB |

Five rounds ran the commands in table order. Wall time includes reading the
files, linking the Verilog against each library, analyzing the corners, and
writing the merged JSON. Peak RSS is the maximum resident set size Linux
reported for each process through `wait4`. All runs with the same corner
count produced byte-identical files.

To repeat the runs in Bash after `scripts/sky130-probe.sh` fetches the pinned
library, run the following from the repository root.

```bash
CARGO_TARGET_DIR="$PWD/target" cargo build --release -p chronos --bin chronos
lib=target/pdk/sky130_fd_sc_hd__tt_025C_1v80.lib
probe=chronos-harness/probes/sky130
TIMEFORMAT='%3R seconds'
measure() {
  local threads=$1 name
  shift
  local corners=()
  for name in "$@"; do corners+=(--corner "$name=$lib"); done
  time target/release/chronos report "${corners[@]}" \
    --verilog "$probe/sky130_block_netlist.v" --sdc "$probe/sky130_block.sdc" \
    --threads "$threads" --out target/corners.json
}
for round in {1..5}; do
  measure 1 a
  measure 1 a b c
  measure 3 a b c
  measure 1 a b c d e f g h
  measure 8 a b c d e f g h
done
```

## Inputs

| Input | Where | Identity | Licence |
|---|---|---|---|
| Liberty | [OpenROAD-flow-scripts](https://raw.githubusercontent.com/The-OpenROAD-Project/OpenROAD-flow-scripts/b5dceb3c08fd30c9a1c5c0587bc6a57e0392080a/flow/platforms/sky130hd/lib/sky130_fd_sc_hd__tt_025C_1v80.lib) at `b5dceb3c08fd30c9a1c5c0587bc6a57e0392080a`, `flow/platforms/sky130hd/lib/` | `sky130_fd_sc_hd__tt_025C_1v80.lib`, 12 800 135 bytes, SHA-256 `ec0e1067a35c8bf20b11e58d1e8ac53326067e4dac84a125cc1b917a3518d0d9`, 428 cells | The file carries no licence header; the SkyWater sky130 PDK it comes from is Apache-2.0 and the OpenROAD-flow-scripts copy is under that repository's BSD-3-Clause licence |
| Technology LEF | same revision, `flow/platforms/sky130hd/lef/sky130_fd_sc_hd.tlef` | SHA-256 `fc5585b2618123f0f660082307f1be920491d2d0d35c50e90459db09d145c1c1` | Apache-2.0, Copyright 2020 The SkyWater PDK Authors |
| Cell LEF | same revision, `flow/platforms/sky130hd/lef/sky130_fd_sc_hd_merged.lef` | SHA-256 `31fb89ed453fc41c4a5f95c1cbdc59ae2605e7971d6c2f7796029554d0eb2c72` | Apache-2.0, Copyright 2020 The SkyWater PDK Authors |

The two LEF files are the oracle's alone: OpenROAD embeds OpenSTA but links
a design only after a technology and its cells are read, which the `sta`
program never reads. `chronos` reads the Liberty bytes, the netlist and the
SDC, nothing else. The script checks every SHA-256 before anything reads a
file and fails on a mismatch; a changed file has to be removed from
`target/pdk/` by hand before it is fetched again. The files are not in
git.

The design is [`sky130_block.v`](sky130_block.v): a three-stage pipeline
around an 8 × 8 multiplier and a 16-bit accumulator, with a barrel shifter,
a CRC-16 update, a four-entry register file and a small controller, every
register reset through a two-flop synchroniser. It was written for this
repository, revision `9871c32` plus this probe, top module
`chronos_sky130_block`. [`synth.ys`](synth.ys) maps it with Yosys 0.67+post
(git sha1 `b8e7da6f40ae8f552c116bf6c359b07c6533e159`) to the Liberty above,
leaving out the `lpflow_*` isolation cells, which `abc` would otherwise
pick for their AND and OR functions; the `synth` command of the script
reproduces it byte for byte. The mapped netlist,
[`sky130_block_netlist.v`](sky130_block_netlist.v), is checked in with its
provenance, the Yosys log of that command in [`synth.log`](synth.log):
1102 cell instances of 42 cell types, 202 of them
flip-flops (186 `sky130_fd_sc_hd__dfrtp_1`, 16 `sky130_fd_sc_hd__dfstp_2`),
the rest NAND, NOR, XOR, XNOR, AOI and OAI cells, multiplexers and
majority gates. The netlist is as Yosys writes it: the reset net reaches
200 pins from one flip-flop, without the buffers a place-and-route flow
inserts, so its slew is far outside the tables and every arc it drives is
extrapolated.

[`sky130_block.sdc`](sky130_block.sdc) constrains it: a 10 ns ideal clock
on `clk`, 150 ps input transitions on every input, input delays with
separate `-min` and `-max` bounds on the operands, the control, the seed
and the reset, so that the release and the assertion of the reset are timed
from the port through the synchroniser into every recovery and removal
check; 10 fF of load and `-min` and `-max` output delays on the 41 output
bits; 100 ps of setup and 50 ps of hold uncertainty. The numbers are in the
units of the library, nanoseconds and picofarads. There is no SPEF.

## The engines

The initial run on 2026-12-28 used these versions.

| Engine | Identity | Command |
|---|---|---|
| `chronos::sta` | this repository at the revision of this probe, release profile, rustc 1.101.0 (4fe83d837 2026-12-22) | `target/release/examples/sky130_probe --lib … --netlist … --sdc … --top chronos_sky130_block --oracle … --lef … --lef …`, which `scripts/sky130-probe.sh` runs |
| OpenSTA | OpenSTA 3.1.0 (`sta::version`) embedded in OpenROAD `26Q3-1510-g6cb3f2b704`, docker image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`, run through the host's `openroad` wrapper | [`oracle.tcl`](#the-oracle-command), the command file of the harness adapter with the probe's last lines |

The oracle is run as a separate program on the same unmodified Liberty
bytes, top module, netlist and SDC; nothing of it is linked, embedded or
vendored ([`chronos-harness/src/opensta.rs`](../../src/opensta.rs)). The probe
writes the command file to `target/sky130-probe/oracle.tcl`; it asks the
oracle for every endpoint's worst early and late path with six decimals,
and to search the `clear` and `preset` arcs of the library, which
`chronos::sta` times by default and the oracle leaves out otherwise. The
`sta` program of OpenSTA 3.1.0 was not available on the host; the embedded
OpenSTA reports the same version.

Host: one AWS dispatch worker, Linux 6.17.0-1019-aws x86_64, Intel Xeon
Platinum 8488C, 16 CPUs visible, 61 GiB of memory; the oracle ran in its
container with the same CPU model visible.

## Initial result (2026-12-28, before #218 and #219)

`chronos` stopped at the Liberty model. OpenSTA timed the block.

| Engine | Outcome | Elapsed | Peak resident |
|---|---|---|---|
| `chronos::sta` | stopped at stage `liberty_model`: `115:22: unknown template variable "normalized_voltage"` | 66 to 78 ms over six runs, of which `liberty_parse` 54 to 63 ms | 95.4 to 95.6 MiB (`VmHWM` of the probe process) |
| OpenSTA 3.1.0 | 888 endpoints: 201 `D`, 186 `RESET_B`, 16 `SET_B`, 41 output ports, each under `min` and `max`; worst negative slack −1978.548828 ps at the setup check of `_1780_/D`, the `acc_out[15]` register, total negative slack −12575.771852 ps over nine setup checks on `D` pins and the two removal checks of the flip-flops on `rst_n`, `_1875_/RESET_B` and `_1876_/RESET_B`, at −86.893326 ps | 1.70 to 2.00 s through the docker wrapper over five runs, of which 1.4 to 1.8 s is the container's start (`openroad -exit /dev/null`); 0.45 to 0.48 s inside the container over three runs, measured with `/usr/bin/time` | 119.3 to 120.5 MiB as the program reports its own `VmHWM`; 125.8 to 126.4 MB as `/usr/bin/time` measures it inside the container |

Every one of the nine setup checks starts at the `rst_n` port and takes
the `clear` arc of the reset synchroniser onto `rst_dist_q`, whose 200
pins give the net a 3.3 ns transition, then the carry chain of the adder
the reset clears: the worst, through 14 `maj3_1` cells, arrives at
`_1780_/D` at 11.775 ns against a required time of 9.796 ns. It is the
unbuffered reset net of the Yosys netlist, not the multiplier, that
sets the worst negative slack.

The 202 flip-flops give 201 setup and 201 hold checks on their `D` pins,
186 recovery and 186 removal checks on the `RESET_B` pins of the `dfrtp`
flip-flops and 16 of each on the `SET_B` pins of the `dfstp` flip-flops;
the one `D` pin without a check belongs to the first synchroniser flop,
whose `D` is tied to `1'h1`, which no path reaches. The 41 ports give 41
late and 41 early checks. Both slack totals in the table are from that
OpenSTA run.

The stages of `chronos::sta` that ran: the Liberty syntax parse, 54 to
63 ms. The model load did not complete. The result of the probe run, with
the command file of the oracle and its report, is in
`target/sky130-probe/` after the script runs; none of it is checked in, as
the report of the oracle is 2 MB and the PDK inputs are not in git.

### Blockers

The table records the first diagnostic of each stage, its location and a
minimal reproducer. A throwaway build accepted each construct in turn to
reach the later stages.

| # | Stage | Diagnostic | Where | Reproducer |
|---|---|---|---|---|
| 1 | `liberty_model` | `115:22: unknown template variable "normalized_voltage"` | the `lu_table_template ("driver_waveform_template")` group of the library, lines 115 to 117: `variable_1 : "input_net_transition"; variable_2 : "normalized_voltage";`, the template of the `normalized_driver_waveform` group, which an NLDM delay calculation does not read | a library whose `lu_table_template` states `variable_2 : "normalized_voltage"`, as in `chronos/tests/liberty_model.rs`'s style |
| 2 | `liberty_model` | `49122:31: "min_pulse_width" is not a timing_type`; then `49654:31: "non_seq_setup_rising"`, `49667:31: "non_seq_hold_rising"` and `67002:34: "three_state_enable"` likewise | `timing` groups of the library: 113 `min_pulse_width` groups on the `CLK`, `CLK_N`, `GATE` and `GATE_N` pins, 12 each of `non_seq_setup_rising` and `non_seq_hold_rising` on the `RESET_B` and `SET_B` pins of six flip-flop cells, 13 `three_state_enable` groups on the `Z` pins of the tri-state `ebufn`, `einvn` and `einvp` cells; `three_state_disable` is accepted | a `timing` group with `timing_type : "min_pulse_width"` (and each of the other three) |
| 3 | `liberty_model` | `67027:34: no lu_table_template named "scalar", referenced by fall_transition` | the `three_state_disable` arcs of the tri-state cells, the first in `sky130_fd_sc_hd__ebufn_1`: `fall_transition ("scalar") { values("0.0000000000"); }`, 26 transition tables in all; the format defines a scalar template with no axis beforehand, as it does for `power_lut_template`, which the model reads | a library whose `rise_transition ("scalar") { values("0.0"); }` sits in a `timing` group |
| 4 | `netlist_parse` | `6676:8: expected a net name, found the number 1'h1` | `.D(1'h1)` of the first synchroniser flip-flop `_1875_`, line 6676 of the netlist: a constant tied to a pin. With the literal replaced, the next is `assign … = 1'h0;` in a netlist with a constant output bit, which is what an earlier revision of the block had | a module with `sky130_fd_sc_hd__dfrtp_1 ff (.CLK(clk), .D(1'h1), .Q(q), .RESET_B(rst_n));` |
| 5 | `netlist_parse` | `7130:3: expected a port or net declaration, an instance or 'endmodule', found 'assign'` | lines 7130 to 7132 of the netlist: three `assign` statements with which Yosys names a wire that is an alias of others, `assign sum_ext[15:0] = sum;` among them | a module with `assign b = a;` |
| 6 | `netlist_link` | `22:59: no port "cmd_in[1]" in the netlist` (`sdc_parse`) | reached by an earlier revision of the block, which left an input bit unused: the linker makes a net for a bus bit only when an instance connects it, so a declared port bit that nothing connects has no net for a constraint to name. The block as checked in connects every port bit | a module with `input [1:0] a;` whose bit `a[1]` no instance connects, and an SDC with `[get_ports {a[1]}]` |

An early check of the netlist reader (#219) used a Liberty AST pruned of
the constructs behind blockers 1 to 3. The checked-in netlist and SDC
passed `netlist_parse`, `netlist_link` and `sdc_parse` with 1102
instances, 1181 net bits, one pin tied to a constant (`.D(1'h1)` of
`_1875_`) and 47 net bits in the groups the three assignments join.

### The oracle command

The command file is [`StaRun::command_file`](../../src/opensta.rs) of the
harness adapter for the run with the Liberty, the netlist and the SDC, six
decimals and the `clear` and `preset` arcs enabled, followed by:

```tcl
if {![catch {sta::version} version]} { puts "CHRONOS_ORACLE_VERSION\t$version" }
if {![catch {open /proc/self/status r} status]} {
    set text [read $status]
    close $status
    foreach line [split $text "\n"] {
        if {[string match "VmHWM:*" $line]} {
            puts "CHRONOS_ORACLE_MAXRSS\t[string trim [string range $line 6 end]]"
        }
    }
}
```

which have the program state its version and its own peak resident size.
The script takes `sta` on `PATH` over `openroad` and passes it without the
LEF files, so the command file then has no `read_lef` line.

## With the Liberty constructs of #218 read

In an intermediate run on 2026-12-28 at `9443f60` (the branch of #222),
`liberty_parse` and `liberty_model` completed on the same inputs. The probe
then stopped at `netlist_parse` on the constant pin connection (blocker 4).

```text
6676:8: expected a net name, found the number 1'h1
```

The following command reproduced the diagnostic with rustc 1.100.0
(0ef1bc386 2026-11-09), release profile, on Linux 7.0.0-1018-aws x86_64,
Intel Xeon Platinum 8488C, 16 CPUs visible, after the probe script had
fetched the pinned library.

```sh
cargo build --release -p chronos-harness --example sky130_probe
target/release/examples/sky130_probe \
    --lib target/pdk/sky130_fd_sc_hd__tt_025C_1v80.lib \
    --netlist chronos-harness/probes/sky130/sky130_block_netlist.v \
    --sdc chronos-harness/probes/sky130/sky130_block.sdc \
    --top chronos_sky130_block --out target/sky130-probe --no-oracle
```
