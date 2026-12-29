# The SKY130 HD characterization probe

A comparison of `chronos-char` with ngspice against the published timing,
capacitance and leakage of three transistor-level cells:
`sky130_fd_sc_hd__inv_1`, `sky130_fd_sc_hd__nand2_1` and the positive-edge
flip-flop `sky130_fd_sc_hd__dfxtp_1`, typical corner, 1.8 V, 25 °C. It is
outside CI. From a clean checkout, with `curl`, Rust and ngspice:

```sh
scripts/sky130-char-probe.sh
```

The script fetches the inputs into `target/pdk/`, checks every SHA-256 on
a fresh download and on a cached copy alike, and stops with the name of the
file when one differs. It writes `run.log`, `report.md` and one `.lib` per
cell to `target/sky130-char-probe/`. The cells run one after another, one
single-threaded ngspice process at a time (`OMP_THREAD_LIMIT=1`): on a busy
host, ngspice's default OpenMP threads can slow these small decks a
hundredfold. There is **no numerical agreement threshold**:
the probe reports differences and passes no verdict on them.

[`results.md`](results.md) is the record of one run and its report.

## Inputs

The hashes are in the script.

| Input | Upstream and revision |
|---|---|
| `sky130_fd_sc_hd__tt_025C_1v80.lib` | OpenROAD-flow-scripts at `b5dceb3c08fd30c9a1c5c0587bc6a57e0392080a`, the pin shared with [`scripts/sky130-probe.sh`](../../../scripts/sky130-probe.sh) |
| `sky130_fd_sc_hd__{inv_1,nand2_1,dfxtp_1}.spice` | `google/skywater-pdk-libs-sky130_fd_sc_hd` at `ac7fb61f06e6470b94e8afdf7c25268f62fbd7b1`, `cells/{inv,nand2,dfxtp}/` |
| `sky130_fd_pr__{nfet_01v8,pfet_01v8_hvt}__{mismatch.corner,tt.corner,tt.pm3}.spice` | `google/skywater-pdk-libs-sky130_fd_pr` at `f62031a1be9aefe902d6d54cddd6f59b57627436`, `cells/<device>/` |

The SkyWater files are Apache-2.0. None of them is committed here.

## Process section and include closure

The cells use two devices, `nfet_01v8` and `pfet_01v8_hvt`. The deck holds,
in order:

```spice
.option scale=1.0u
.option gmin=1e-15
.include "sky130_fd_pr__nfet_01v8__mismatch.corner.spice"
.include "sky130_fd_pr__nfet_01v8__tt.corner.spice"      * includes ..._tt.pm3.spice
.include "sky130_fd_pr__pfet_01v8_hvt__mismatch.corner.spice"
.include "sky130_fd_pr__pfet_01v8_hvt__tt.corner.spice"  * includes ..._tt.pm3.spice
.include "sky130_fd_sc_hd__<cell>.spice"
* and the wrapper subcircuit below
```

This is **not** the whole `tt` section of `models/sky130.lib.spice`, but the
part of it that these two devices need, with the `scale` option of
`models/all.spice`. No Monte Carlo variation is enabled.

The reduction was checked once by hand, not by the script, with ngspice-47
on `inv_1` at one point (38.4 ps rail-to-rail input ramp, 3.57 fF load): the
body of the `tt` section of the same revision and the reduced deck both
gave a fall delay of 23.5845 ps and a fall slew of 15.6408 ps. The full
section has 150 files and, at this revision, loads in ngspice only after
line 16 of `cells/nfet_05v0_nvt/sky130_fd_pr__nfet_05v0_nvt.pm3.spice`
(`include` without its leading dot) is commented out.

## Terminals, supply and body ties

`chronos-char` instantiates a subcircuit with its signal terminals in
skeleton pin order, then supply and ground. The upstream cells also expose
the n-well (`VPB`) and substrate (`VNB`) terminals, so each cell is wrapped.
`VPB` is tied to `VPWR` (1.8 V) and `VNB` to `VGND` (0 V).

| Wrapper terminals | Upstream instance `A/CLK ... VGND VNB VPB VPWR Y/Q` |
|---|---|
| `inv_1 A Y VPWR VGND` | `A VGND VGND VPWR VPWR Y sky130_fd_sc_hd__inv_1` |
| `nand2_1 A B Y VPWR VGND` | `A B VGND VGND VPWR VPWR Y sky130_fd_sc_hd__nand2_1` |
| `dfxtp_1 CLK D Q VPWR VGND` | `CLK D VGND VGND VPWR VPWR Q sky130_fd_sc_hd__dfxtp_1` |

## Points compared

| Cell | Input or clock slews (ps) | Loads (fF) | Published reference |
|---|---|---|---|
| `inv_1` | 23.0506, 122.474 | 3.56533, 25.4232 | table points |
| `nand2_1` | 23.0506, 122.474 | 3.46659, 24.0345 | table points |
| `dfxtp_1` delay | 10, 500 | 3.43455, 23.5923 | 10 ps is a table point; 500 ps is interpolated between 282.311 and 650.743 ps |
| `dfxtp_1` setup, hold | clock and data 10, 500 | none published | table points |

`report.md` marks each row `exact` or `interp.`. Interpolation is bilinear
inside the published table; the probe refuses to extrapolate. Published
values are converted from ns, pF and nW.

## What is matched, and what can explain differences

Matched: supply, temperature, typical corner, 50 % delay thresholds, 20–80 %
slew thresholds with a slew derate of 1, the grid coordinates above, and the
10 % delay degradation the published flip-flop constraints state
(`violation_delay_degrade_pct`).

Not matched or not known to match:

- **Netlist and parasitics.** The upstream `.spice` cells carry transistor
  widths and lengths only: **no layout parasitics**, no wire capacitance or
  resistance, and no source or drain areas or perimeters (the device
  subcircuits default them to zero, so there is no junction capacitance or
  junction-area leakage). The published library does not say, in anything
  this probe reads, which netlist it was characterized from.
- **Models.** The published file may come from another model revision or
  simulator.
- **Input waveform.** `chronos-char` drives a linear rail-to-rail ramp,
  whose 20–80 % time is the stated slew. The published library declares a
  `normalized_driver_waveform`; the probe does not reproduce it.
- **Time step.** At most the smaller of 1 ps and a hundredth of the ramp,
  except in the flip-flop's leakage decks (below).
- **Constraint criterion.** A capture passes when `Q` ends within 5 % of the
  supply at its new rail and its clock-to-`Q` delay is at most 1.10 times
  the settled delay. Data and clock are linear ramps of the two table slews.
  The search brackets 0–32 ps, widens to at most 1000 ps and stops within
  0.5 ps, with 2000 ps of settled data. `Q` carries 3.43455 fF. The published
  tables have no load axis, and the load and search method behind them are
  not stated.
- **Input capacitance.** `chronos-char` reports the largest magnitude of the
  input source's integrated charge divided by the supply, over its runs, so
  it includes Miller charge and takes the worst point. The published
  `capacitance` is one number beside `rise_capacitance` and
  `fall_capacitance`, and its averaging is not stated.
- **Leakage.** The current drawn from `VPWR` (the well included) at each
  input or resting state, times 1.8 V. Current supplied by the sources that
  drive the inputs is not counted. States are matched by their `when`
  literals, with the stored bit `IQ` read as `Q`. A combinational state is
  its operating point. A flip-flop state is reached by a transient and read
  50 to 100 µs after its last edge, with a time step of up to 100 ns: read
  2 ns after it, as `chronos-char` did before this probe, seven of the
  eight states of `dfxtp_1` drew 4 to 14 nW, because a node left between
  off transistors settles only as the inverse of the time. The aggregate reported is
  the unweighted mean over the states; `cell_leakage_power` in the generated
  libraries is the largest state instead.
- **`gmin`.** ngspice's default of 1e-12 S passes picowatts at 1.8 V, more
  than several published states, so the probe sets 1e-15 S. It is a setting
  of this probe, not a default of `chronos-char`.

Internal power is measured and written to the `.lib` files but not compared.
