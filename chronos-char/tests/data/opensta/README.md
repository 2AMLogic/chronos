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

## The power of a latch

[latch_power.txt](latch_power.txt) is what the same `sta` 3.1.0 printed
for the library `chronos-char` writes from
[latch.lib](../latch.lib) with the `characterize` example at 1.2 V and
25 °C, slews of 8 and 32 ps and loads of 2 and 8 fF, whose cells now
carry their leakage and internal power groups:

```sh
cargo run -q -p chronos-char --example characterize --   chronos-char/tests/data/latch.lib 1.2 25 8,32 2,8   chronos-char/tests/data/models.sp chronos-char/tests/data/latch.sp > latches.lib
```

One `LATH` with a 2 ns clock at 8 ps slew and a 2 fF load on `Q` is
linked, and `report_power` is called six times: with `D` held low and
`Q` at zero activity, with `D` making one transition per cycle and `Q`
still at zero, with `Q` making one transition per cycle, with both making
one, and as the third on a copy of the library whose `Q` energies related
to `D` are multiplied by 100, and as the second on a copy whose `D` pin
rise tables are multiplied by 1000. The live test
`mos_latch_power_reads_back_and_a_cycle_matches_an_independent_deck`
repeats this whenever `OPENSTA_BIN` names a `sta` executable, and skips
with a message otherwise:

```sh
cargo test -p chronos-char --test latch_ngspice mos_latch_power_reads_back -- --nocapture
```

No run prints a line beginning `Warning` or `Error`, so the library's
leakage and internal power groups, the data-related ones included, are
read without complaint.

## What the latch reports showed

- A holding cycle reads 6.57023520e-06 W: the mean of the two stored
  bits' enable groups, each the sum of its opening and its closing edge
  over the 2 ns period (the live test's tables give 7.35260453e-06 and
  5.78766013e-06 W, whose mean is within 0.002 % of the reading). The bit is unknown to the program, so it weighs both
  groups equally, as it does a flip-flop's.
- With `Q` at zero activity, a `D` making one transition per cycle reads
  6.57020928e-06 W: the `D` pin's groups are read, and a rise and a fall on
  `D` of the closed latch nearly return each other's energy. With those
  groups' rise tables multiplied by 1000 it reads -1.37414681e-04 W.
- A `Q` making one transition per cycle reads 1.34613665e-05 W. That is
  within 0.1 % of the holding mean plus one `Q` edge per cycle from the
  enable-related group of `Q`, 1.34717364e-05 W, but the program does not
  use that group alone: giving `D` one transition per cycle as well reads
  1.33985159e-05 W, and multiplying `Q`'s energies related to `D` by 100
  reads 4.49608779e-05 W. So a switching `Q` draws on both of its groups,
  in a proportion that depends on the activity of `D`. The two groups'
  mean energies are close here, which is why the enable-only estimate
  agrees. These runs do not establish the weighting rule.
- The libraries of the latches with a reset pin, `LATHR` and `LATLRP`, are
  read and reported without a warning.
