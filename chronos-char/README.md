# chronos-char

`chronos_char::characterize` turns a Liberty skeleton and a SPICE model of
each cell into one Liberty library for a supply voltage and temperature.
It measures input capacitance, combinational delay and output transition.
Only this crate starts the simulator. The timing engine consumes the
result through its existing Liberty reader.

## Run the example

From the workspace root, with ngspice on `PATH`, run

```sh
cargo run -q -p chronos-char --example characterize -- \
  chronos-char/tests/data/demo.lib 1.2 25 4,16,48,96 1,4,8,16 \
  chronos-char/tests/data/models.sp chronos-char/tests/data/cells.sp > demo.lib
```

The arguments are the skeleton, supply in V, temperature in °C, input
slews in ps, loads in fF, and one or more SPICE files in inclusion order.
Both axes need at least two finite, strictly increasing points. Slews must
be positive. Loads can start at zero.

- Start with [demo.lib](tests/data/demo.lib). Supply the six unit
  declarations required by `Library::from_ast`, a `cell` per subcircuit,
  scalar input and output pins in terminal order and a Boolean `function`
  of the inputs on each output. Use simple identifiers (letters, digits
  and underscores, starting with a letter or underscore). Leave timing
  groups out. Only the pin names, directions, functions and library
  thresholds carry over. The output always uses ps and fF.
- Provide **trusted** SPICE definitions, including any model files, with
  no analyses, control commands or final `.end`. The simulator reads these
  as SPICE instructions. Ngspice matches names without regard to case.
  Each Liberty cell must select a distinct subcircuit. If ngspice reports
  an ignored subcircuit redefinition anywhere in the deck, including an
  included file, characterization fails with the ambiguous name.
  Give each `.subckt` the cell name and the signal
  terminals in skeleton order followed by supply and ground, as in
  [cells.sp](tests/data/cells.sp). Leave unused outputs connected only to
  their own internal circuits. The models determine the process corner.
- The Rust API takes a `Sweep` and a `Simulator`. `Ngspice::new` takes
  definitions as text, which can include `.include` directives. Relative
  paths start in the caller's working directory. For each sensitizing state,
  the backend first asks ngspice to list the deck with its includes expanded.
  It chooses a prefix absent from that listing for the testbench nodes and
  devices, so model globals stay separate from the input, supply, observed
  output and spare outputs. Each stimulus then runs in its own `ngspice -n -b`
  process with one instance of the cell. The processes run sequentially and
  each reads the model files again.

## What the measurements mean

For each output function the characterizer enumerates the truth table.
It limits the cell to 12 inputs because the table and the number of
sensitizing states can grow exponentially. An input has an arc wherever
switching it changes the output with the other inputs held still.
If both polarities occur, the arc is `non_unate`. Each output edge at
each grid point retains the largest delay across all sensitizing states
and the slew from that same simulation. Ties keep the lowest binary
input vector, with the first input as the least significant bit and
the switching bit cleared.

Each copy starts at its DC operating point. After 10 ps the selected
input ramps linearly from rail to rail. The other inputs stay at their
assigned rails. Only the observed output has an external load. For an
input slew S, derate D and input slew threshold separation W in percent,
the full ramp takes S × D × 100 / W ps. The maximum step is the smaller
of 0.1 ps and a hundredth of the ramp. The run continues for 500 ps
after the ramp. Change `Ngspice::step_ps`
and `Ngspice::settle_ps` for circuits that need different limits.

- Delay is the time of the first output crossing minus that of the
  input crossing in the expected directions. The four
  `input_threshold_pct_*` and `output_threshold_pct_*` attributes
  default to 50 % of the supply.
- Output slew is the time between the two output slew thresholds in
  crossing order, divided by `slew_derate_from_library`. Defaults are
  10–90 % and a derate of one. The four slew thresholds are preserved
  even when the falling pair is written in increasing voltage order.
- Input `capacitance` is the maximum absolute net charge delivered by
  the switching input source divided by the supply, over both edges,
  all measured states, outputs and grid points. Integrate from time
  zero through the end of that input's ramp plus its settling time.
  This includes coupling and any leakage during that interval. It is
  an effective switching load, so it can depend on the sweep.

The file states the nominal voltage and temperature, thresholds and
derate. It preserves cell and pin order, orders arcs by input and prints
17 significant digits in scientific notation. Slews index rows and loads
index columns. A failed simulation, missing crossing, invalid measurement
or input with no sensitized arc returns an error and no library.

Sequential checks, conditional timing groups, power tables, current-source
models and a capsaicin backend are outside this implementation.

## Reproduce the comparisons

Run the following from the workspace root.

```sh
cargo test -p chronos-char -- --nocapture
```

The arc and stand-in simulator tests run without ngspice. The [live
tests](tests/ngspice.rs) print a skip message if ngspice is absent.
The following record is for ngspice-47 on an Intel Xeon Platinum 8488C
(x86-64 Linux), at 1.2 V and 25 °C.

**Ramp check.** A unity controlled voltage source drives 5, 20 or 40 fF
through 1 kΩ, with a 2.5 fF input capacitor and 8 or 28 ps input slew.
For a ramp of duration T and time constant τ the fraction of the swing
completed during the ramp is (t − τ(1 − exp(−t/τ))) / T. After T the
remaining error decays exponentially. The test inverts this function for
each crossing. It budgets one 0.02 ps step at each end of an interval
and 0.001 ps for the six significant digits ngspice reports for intervals
below 100 ps. That gives 0.041 ps for delay and 0.041 / 0.75 ps for
derated slew. The input capacitance tolerance is 0.001 fF.

**MOS tables.** [Original level-1 parameters](tests/data/models.sp)
and [cells](tests/data/cells.sp) define an inverter and NAND2.
The grid is 4, 16, 48 and 96 ps by 1, 4, 8 and 16 fF, with 50 % delay
and 10–90 % slew thresholds. The separate [inverter](tests/data/inv.cir)
and [NAND2](tests/data/nand.cir) decks use both edges of a pulse at
three grid points per cell, including both NAND inputs. The test checks
all four tables at those points to 0.1 ps, checks that exchanging rise
and fall fails that tolerance, reads back every table entry and pin
capacitance, and compares two characterizations byte for byte.

**Whole chain.** The [chain deck](tests/data/chain.cir) drives an inverter,
a NAND2 with B held high, then another inverter with 8 fF on its output.
The input transition is 16 ps. The test links the same chain against the
emitted library and compares arrivals from `chronos::sta` with a single
transistor simulation. Each row is measured from the input 50 % crossing.

| Output edge | STA (ps) | ngspice (ps) | STA − ngspice (ps) |
|---|---:|---:|---:|
| Rise | 90.54743 | 88.10720 | +2.44023 |
| Fall | 78.86859 | 79.58420 | −0.71561 |

STA interpolates ramp-driven tables and represents the receiving gate by
one input capacitance. The whole-chain simulation retains the nonlinear
loads and actual waveforms between gates. The 3 ps regression limit
applies only to this circuit, corner and grid.
