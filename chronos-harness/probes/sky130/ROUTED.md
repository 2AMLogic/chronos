# The routed SKY130 HD probe

The block of [the SKY130 HD probe](README.md), placed and routed, timed with
its extracted wires by `chronos::sta` under each of its six wire models and
by OpenSTA. Opt-in and outside CI: it needs docker and nothing else of the
pre-layout probe, and neither that probe nor CI needs OpenROAD.

```sh
scripts/sky130-routed-probe.sh
```

The script runs, in the pinned image,
[`route.tcl`](route.tcl) (floorplan, placement, routing, extraction) and
[`netlist.tcl`](netlist.tcl), builds
[`sky130_routed`](../../examples/sky130_routed.rs), and writes to
`target/sky130-routed/`: the routed netlist, DEF and SPEF, `provenance.txt`,
`summary.md`, `endpoints.csv`, `traces.md`, `arc.md` and the OpenSTA command
file and report. OpenROAD and OpenSTA run as separate programs; nothing of them is
linked or vendored. It exits non-zero, and `summary.md` starts
`**Comparison: INCOMPLETE.**`, when an input cannot be read, a `chronos`
analysis fails, the oracle is missing or prints an error, or no wire delay
can be shown in both engines. `CHRONOS_STA` names another `sta` program; set
it to nothing to run without one.

## Result

Measured on 2026-12-28 at commit `18bd5635f2897d03824ef4e5933368c65c9455ab`,
which includes #241. The files of that run are in [`routed/`](routed):
[`provenance.txt`](routed/provenance.txt),
[`summary.md`](routed/summary.md), the per-endpoint slacks
[`endpoints.csv`](routed/endpoints.csv) and the
[paths of the five largest differences](routed/traces.md). Absolute slack
difference from OpenSTA in ps; one corner (`tt_025C_1v80`), one block. No
agreement threshold is set. A run on 2027-01-02 at commit
`0e791bfa8639aa65390bc6798ebed9f8416d1b2e`, which added
[`arc.md`](routed/arc.md), gave the same `endpoints.csv` and `traces.md` byte
for byte.

| Model | Setup median | p95 | max | Hold median | p95 | max |
|---|---|---|---|---|---|---|
| `elmore` | 66.9178 | 78.4448 | 83.4372 | 1.6254 | 5.9034 | 9.4307 |
| `two-moment` | 28.6132 | 43.6292 | 49.7720 | 1.5243 | 4.6884 | 6.5193 |
| `two-moment-ramp` | 66.9178 | 78.4448 | 83.4374 | 1.6254 | 5.9034 | 9.4307 |
| `effective-capacitance` | 65.8815 | 76.5789 | 81.3183 | 1.6220 | 5.9485 | 8.6105 |
| `effective-capacitance-ramp` | 65.8716 | 76.5164 | 81.2417 | 1.6173 | 5.9519 | 8.6096 |
| `effective-capacitance-ramp-wire` | 65.8716 | 76.5165 | 81.2418 | 1.6173 | 5.9519 | 8.6096 |

Every model matched 201 setup and 201 hold endpoints, with none on one side
alone. The other check types (recovery and removal, 202 each; output late
and early, 41 each) are in [`summary.md`](routed/summary.md), also with no
unmatched endpoint.

**Matching.** An endpoint is the pair of pin (or output port) and analysis;
its slack is the least either engine reports for that pair. The check
follows from the pin: `D` is setup (`max`) or hold (`min`), `RESET_B` and
`SET_B` recovery or removal, a port output late or early. The median is the
middle value, or the mean of the two middle ones; p95 is the nearest rank,
the value at rank `ceil(0.95 n)` of `n` sorted.

## The five largest differences

All are setup checks on paths from `rst_n`; [`traces.md`](routed/traces.md)
has every pin of both paths.

| Model | Endpoint | `chronos` slack ps | OpenSTA slack ps | Difference ps |
|---|---|---|---|---|
| `two-moment-ramp` | `_1796_/D` | −3780.951 | −3697.513 | −83.437 |
| `elmore` | `_1796_/D` | −3780.951 | −3697.513 | −83.437 |
| `two-moment-ramp` | `_1778_/D` | −2875.895 | −2792.678 | −83.217 |
| `elmore` | `_1778_/D` | −2875.895 | −2792.678 | −83.217 |
| `two-moment-ramp` | `_1780_/D` | −3975.814 | −3892.639 | −83.175 |

They share one dominant term: the cell arc `_1876_/RESET_B` to `_1876_/Q`,
which drives the unbuffered reset net `rst_dist_q` (200 pins). On its
falling output `chronos` under Elmore states 3328.066 ps of delay and
4104.104 ps of slew, OpenSTA 3248.655 ps and 4180.461 ps: 79.4 ps of the
arrival difference. With `--delay-calculator lumped_cap`, OpenSTA states
3328.065 ps and 4104.104 ps for that arc. The difference is therefore the
effective capacitance of OpenSTA's `dmp_ceff_elmore`, against the total
capacitance Elmore reads the tables at. The rest is in the arcs that follow
and about 1.6 ps (for `_1796_/D`) in the required time.

The effective-capacitance models of `chronos` recover 30.4 ps of it on the
arc, and under 3 ps in the slack of `_1796_/D`; the
[next section](#the-reset-arc-under-effective-capacitance) says why.
`two-moment` is nearer on setup, but it changes the wire delay, not the load
at which this arc is read; its smaller difference is not evidence that the
arc agrees better.

A `lumped_cap` run is a diagnostic only: it times no wire delay, so it is
reported as incomplete.

```sh
CHRONOS_PROBE_OUT=$PWD/target/sky130-routed-lumped \
    scripts/sky130-routed-probe.sh --delay-calculator lumped_cap
```

## The reset arc under effective capacitance

The falling arc `_1876_/RESET_B` to `_1876_/Q`, with 150 ps of slew at
`RESET_B`, from [`arc.md`](routed/arc.md), which the command at the top of
this page writes to `target/sky130-routed/`. `--arc <from>,<to>,<edge>` after
the command names another arc.

| Engine and model | Load used | `Rd` kΩ | `t0` ps | `Tr` ps | `Cd` fF | `Cs` fF | Delay ps | Slew ps |
|---|---|---|---|---|---|---|---|---|
| `chronos` `elmore` | total | — | — | — | 892.587 | 892.587 | 3328.066 | 4104.104 |
| `chronos` `effective-capacitance` | converged | 4.954 | — | step | 883.729 | 911.536 | 3297.643 | 4191.035 |
| `chronos` `effective-capacitance-ramp` | converged | 4.954 | 262.785 | 0 | 883.729 | 911.536 | 3297.643 | 4191.035 |
| `chronos` `effective-capacitance-ramp-wire` | converged | 4.954 | 262.785 | 0 | 883.729 | 911.536 | 3297.643 | 4191.035 |
| OpenSTA `dmp_ceff_elmore` (`report_dcalc`) | its own | not printed | not printed | not printed | 869.449 | 869.449 | 3248.655 | 4180.461 |

OpenSTA reads 3997.945 ps from the transition table at its one effective
capacitance and states the slew of its driver waveform, 4180.461 ps, instead.

The pi model of the net is `C1` 216.766 fF at the driver, `R` 182.250 Ω and
`C2` 675.821 fF in both engines (OpenSTA names the two capacitances the other
way round). Every load lies beyond the last point of the tables, 174.876 fF,
so both tables are read on their last load segment, 65.882 to 174.876 fF,
extrapolated about five times as far as they reach.

**Two effects make up the gap between 79.4 ps and 3 ps.**

1. *The slack hides most of what the arc recovers.* `Cd` takes 30.4 ps off
   the delay, but `Cs` exceeds the total capacitance and adds 86.9 ps to the
   slew. On the path to `_1796_/D` the next cell, `_1799_`, answers that slew
   with 26.0 ps more delay. With the smaller changes of the arcs after it,
   2.8 ps of the arrival difference is left at the endpoint.
2. *The driver is modelled as a resistance, and this one is not.* This is
   the other 49.0 ps, and the larger part. `Rd` is the load slope of the
   delay table, 3.434 ps/fF, over `ln 2`. Behind it a step takes 6131 ps
   between 20 % and 80 % of the swing into the net as one lump, where the
   transition table states 4104 ps. No ramp behind `Rd` is faster than the
   step, so the fit of the two ramp models gives `Tr` = 0, and all three
   models solve the same step.

The tables show what kind of driver it is. Its transition grows by 4.588 ps/fF,
1.34 times its delay. A resistance gives 2 (`ln 4 / ln 2`) and a constant
current 1.2 (`0.6 / 0.5`), so the cell is nearer the current. That decides how
much of the net is hidden at 50 %. With this pi and this delay slope the step
behind `Rd` takes 30.4 ps off the delay; a constant current takes off
`R C2² / (C1 + C2)` = 93.3 ps. The 79.4 ps of OpenSTA lies between the two.
The test `a_driver_near_a_constant_current_gets_a_step_and_less_shielding` in
[`ceff.rs`](../../../chronos/src/sta/ceff.rs) holds these numbers without the
probe.

That the source is the step that differs follows by elimination, as OpenSTA
does not print its own:

| Step | Evidence |
|---|---|
| Pi reduction of the 200-pin tree | The same pi in both engines, to the six decimals OpenSTA prints |
| Table extrapolation | The same segment in both; at equal load (`lumped_cap`) the delays agree within 0.001 ps |
| Fallback to the total capacitance | All three solves converged |
| Clamp of `Cd` to the total capacitance | `Cd` is 8.9 fF below it |
| Step against ramp source | The fit itself ends at a step, so the three models agree |

This is a limit of the model, not a defect: the solver does what
[`ceff.rs`](../../../chronos/src/sta/ceff.rs) documents, and its numbers are
unchanged. Nor does it show that OpenSTA is right. How its source is fitted is
not printed, and no transistor-level simulation of this arc was run.

## Inputs, tools and extraction

[`provenance.txt`](routed/provenance.txt) records the image digest
(`openroad/orfs@sha256:bb7f3169…`), OpenROAD `26Q3-1510-g6cb3f2b704`,
OpenSTA 3.1.0, `linux/amd64`, and the SHA-256 of the platform files,
inputs, routed netlist and SPEF. The SPEF carries a date line, so its hash
changes per run; the hash without that line was the same in the runs made
for this page.

The platform is `sky130hd` of the image: its technology and cell LEF, the
Liberty file of the pre-layout probe (same SHA-256), and OpenRCX rules
`rcx_patterns.rules`, one extraction corner. [`route.tcl`](route.tcl) uses
40 % utilisation, placement density 0.60 and two router threads; detailed
routing ended with no violations. It adds wires, tap cells, the power grid
and one tie cell for the constant `D` of the first synchroniser flip-flop.
It does **no** buffering, sizing or clock tree synthesis, so the reset and
clock nets are unbuffered and the reset arcs are far outside the tables. The
results say nothing about a timing-closed block.

## The engines

Both read the same `routed.v`, `routed.spef`,
[`sky130_block.sdc`](sky130_block.sdc) and Liberty bytes. The clock is
ideal, as the SDC states it, so neither times the wires of the clock. OpenSTA
runs `dmp_ceff_elmore`, with the `clear` and `preset` arcs searched and
`read_spef` at its defaults, which grounds coupling capacitors at full value,
as `chronos` does.

**Coverage.** `chronos` annotates all 1143 wires that have a driver and a
load, from 1143 `*D_NET` blocks. OpenSTA reports no partially unannotated
driver and one unannotated driver, `TIEOFF_one_/LO`, the unconnected output
of the tie cell. The supply nets are not in the SPEF. On the routed net
`rst_dist_q`, `_1876_/Q` to `_1879_/RESET_B`, `chronos` (Elmore) states
175.011 ps of wire delay on the rising edge and OpenSTA 174.543 ps.

**SPEF constructs.** `chronos` read the file with no diagnostic and no
skipped section; nothing was excluded.

## Time

One run on an AWS dispatch worker (Linux 7.0.0-1021-aws x86_64, Intel Xeon
Platinum 8488C, 16 CPUs visible), rustc 1.101.0, release profile, host
shared with other work:

| Step | Elapsed |
|---|---|
| place, route and extract, container start included | 116 s |
| `chronos` SPEF parse | 27 ms |
| `chronos` analysis: `elmore`, `two-moment`, `two-moment-ramp` | 64 to 72 ms |
| `chronos` analysis: `effective-capacitance` | 320 ms |
| `chronos` analysis: `effective-capacitance-ramp`, `-ramp-wire` | 77.6 s, 77.1 s |
| OpenSTA, whole process through docker | 1.0 s |

The two ramp models are about 240 times slower here than
`effective-capacitance`. The cause was not profiled.
