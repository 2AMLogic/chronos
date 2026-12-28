# OpenSTA reading the characterized libraries

What OpenSTA 3.1.0 printed as an external program for the libraries
`chronos-char` writes from [power.lib](../power.lib) and
[demo.lib](../demo.lib): the switch cells at 4 and 16 ps by 0, 4 and
16 fF, and the MOS cells at 8 and 28 ps by 5, 20 and 40 fF, both at
1.2 V and 25 °C. The program ran as a black box and printed only its
report; nothing here comes from the tool's source or repository.

[power.txt](power.txt) is the whole output of the run. With ngspice
installed, this command repeats it whenever `OPENSTA_BIN` names a `sta`
executable or one is on the search path, and skips with a message
otherwise:

```sh
cargo test -p chronos-char --test ngspice -- --nocapture opensta
```

The test writes the two libraries and a netlist of one `SINV` to a
temporary directory and runs

```sh
sta -no_init -no_splash -exit power.tcl
```

on a command file that reads both libraries, links the netlist, holds A
low with `set_case_analysis` and calls `report_power`. It fails on a
line beginning `Warning` or `Error`, and checks that the leakage column
is the `!A` group of `SINV`, 1.44 nW, in watts.

`sta -version` printed `3.1.0`. The executable was the `bin/sta` beside
`bin/openroad` in the public `openroad/orfs` image
`sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`
(OpenROAD 26Q3-1510-g6cb3f2b704), the one
`chronos-harness/tests/data/opensta/README.md` names. No `sta` was on
the host's `PATH`, so `OPENSTA_BIN` named a shell script that started
that image in a container with the temporary directory mounted and ran
`bin/sta` there. The host's tools were not changed.

## What the reports showed

- With no input state known, `report_power` gave the MOS `NAND2` the
  mean of its four `leakage_power` groups, 2.23e-12 W, not its
  `cell_leakage_power`. With `set_case_analysis` on both inputs it gave
  the group whose `when` holds: 3.13e-12 W for `A&!B` and 1.45e-12 W for
  `!A&B`.
- It read the negative `fall_power` values of the MOS cells without a
  warning, and a chain of two inverters and a NAND2 drew its internal
  power from the groups.

## Registers with both a clear and a preset, and latches with a reset pin

[registers.txt](registers.txt) is what the same `sta` 3.1.0 printed for
the libraries `chronos-char` writes from
[flops_both.lib](../flops_both.lib) and [latch_reset.lib](../latch_reset.lib)
with the `characterize` example at 1.2 V and 25 °C, slews of 8 and 32 ps
and loads of 2 and 8 fF:

```sh
cargo run -q -p chronos-char --example characterize -- \
  chronos-char/tests/data/flops_both.lib 1.2 25 8,32 2,8 \
  chronos-char/tests/data/models.sp chronos-char/tests/data/flops_both.sp > flops_both.lib
cargo run -q -p chronos-char --example characterize -- \
  chronos-char/tests/data/latch_reset.lib 1.2 25 8,32 2,8 \
  chronos-char/tests/data/models.sp chronos-char/tests/data/latch_reset.sp > latch_reset.lib
```

Each library is read with `read_liberty` and linked into a one-instance
design with `read_verilog` and `link_design`; `report_checks` states the
setup and hold check at the data pin, the recovery and removal checks of
each asynchronous pin against the clock or the enable, the clock-to-output
and assertion paths, and `report_power` the sequential internal power and
the leakage of the twenty groups of `DFFRP`. The run prints no line
beginning `Warning` or `Error`. The program ran as a black box, from the
same image as above, with `OPENSTA_BIN` naming a script that started the
container; nothing here comes from the tool's source or repository.
