# chronos-char

`chronos_char::characterize` turns a Liberty skeleton and a SPICE model of
each cell into one Liberty library for a supply voltage and temperature.
It measures input capacitance, combinational delay and output transition,
and for flip-flops clock-to-output delay and slew, setup and hold times and,
for a flip-flop with an asynchronous clear or preset pin, its recovery and
removal times. For a latch it measures data-to-output and enable-to-output
delay and transition and setup and hold times against the closing edge of
the enable.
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
be positive. Loads can start at zero. For a flip-flop the slews are the
clock slews of every table, the data slews of the setup and hold tables and
the release slews of the recovery and removal tables; for a latch, the
enable slews of every table and the data slews of its setup and hold
tables.
The library goes to stdout and, for every setup, hold, recovery and removal
table point, the
margin found and the number of simulator runs behind it go to stderr, so
two runs write the same bytes to stdout.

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
  The same rules serve flip-flops, whose subcircuits are in
  [flops.sp](tests/data/flops.sp), and latches, in [latch.sp](tests/data/latch.sp).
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

## Flip-flops

A cell with an `ff` group is an edge-triggered flip-flop with one clock and
one data input ([flops.lib](tests/data/flops.lib)). `clocked_on` names the
clock, negated for a falling-edge flop (`CK'` or `!CK`), and `next_state`
names the data. Every other pin is an output whose `function` is the state
or its inverse (`IQ`, `IQN`, `!IQ`); each gets its own clock-to-output arc.
The cell may name one asynchronous pin in addition: a `clear` or a `preset`
attribute naming it, negated when it asserts while low (`RN'` is an
active-low clear, `P` an active-high preset). A `clear` holds the state at
0 and a `preset` at 1. A cell with both, `clocked_on_also`,
`power_down_function`, a `latch` group beside the `ff` group, further
inputs and timing groups in the skeleton are refused.

Every capture deck gives the clock an initializing edge, a return to its
inactive level, and a measured edge. The data holds one level until the
clock has returned, then makes two transitions. Every crossing sits at
the library's input threshold. At each table point the settled margin is
at least `settled_ps`. The deck allows room for two full ramps beyond the
search limit so that even at the closest approach one data ramp finishes
before the next starts. Both the settled reference and every trial use
the same clock crossings and settled margin. They also share one horizon,
past the latest data ramp any of them can have, and each runs for
`settle_ps` beyond it before the output level is read. A margin therefore
does not change how long the output has to reach its rail.

- **Clock-to-output delay and slew** over clock slew and output load: the
  data changes to the other level one settled margin before the measured edge
  and returns one settled margin after it, both with the clock's slew. An
  inverting output is measured with the opposite data edge. The arc is
  `rising_edge` or `falling_edge` by `clocked_on`, `non_unate`, with the
  clock as its related pin.
- **Setup** of each data edge over clock slew and data slew: the
  constrained transition comes at a margin before the measured edge, and
  the data returns one settled margin after it.
- **Hold**: the data changes one settled margin before the measured edge and the
  constrained transition returns it at a margin after the edge.

The two constraint groups sit on the data pin with the clock as their
related pin: `setup_rising` or `setup_falling`, and `hold_rising` or
`hold_falling`, each with a `rise_constraint` for a rising data edge and a
`fall_constraint` for a falling one. Clock slews index their rows and data
slews their columns. They are searched on the first output of the cell,
which carries the smallest load of the sweep. The clock and data
capacitances are the largest charges through their sources around the
measured edge and the first data transition over the clock-to-output grid.

**The criterion.** A capture passes when the output ends within 5 % of the
supply at the rail opposite to its start. For a settled clock-to-output
delay `d`, the largest passing delay is `d + degradation × abs(d)`. This
also covers a negative delay when the output crosses its threshold before
the clock crosses its own. A delay or final voltage that is not finite is a
measurement error, while a missing crossing is a failed capture. A setup trial leaves the data in place long
after the edge to satisfy hold. A hold trial has the data settled well
before the edge to satisfy setup. Neither search reads the other's result.

**Recovery and removal.** A clear or preset pin is held inactive for every
capture above. Its own captures keep the data at the value opposite to the
reset state and assert the pin from the start until it releases with the
release slew: a margin before the measured edge in a recovery trial and
after it in a removal trial. The reference of recovery releases it a
settled margin before the edge and must capture; the reference of removal
asserts it throughout and the output must hold the reset level, or
characterization fails with a measurement error. Both checks are judged by
the level alone, since a late capture relaxes towards the settled delay
with no sharp bound: a recovery trial passes when the output ends within
5 % of the supply at the rail of the data, so the edge still captured,
however late, and a removal trial when it ends that close to the rail of
the reset state, so the edge did not. Where the output resolves to a rail
on either side of one release time, as in the cells here, the two values
are opposites. The two groups sit on
the reset pin with the clock as their related pin, `recovery_rising` or
`recovery_falling` and `removal_rising` or `removal_falling` by
`clocked_on`, and each states the table of the release edge alone: a
`rise_constraint` for an active-low pin and a `fall_constraint` for an
active-high one, over the clock slews in rows and the release slews in
columns. The pin's capacitance is the charge of its release in the
reference of recovery. The same `SetupHold` settings govern the search.

**The search.** [`search::find`](src/search.rs) takes a closure from a
margin to the verdict of its trial and knows nothing about circuits. It
starts from a bracket of 0 to 32 ps, tries both ends, moves an end with
the wrong verdict outward in steps that double (32, 64, 128 …) up to
`limit_ps`, and bisects what remains until the passing and failing margins
lie within `resolution_ps`. The margin it returns passed the criterion, and
a failing margin lies within the resolution below it, so the true threshold
is at most one resolution below the result. A lower end that passes while
the upper end fails, or a resolution finer than floating-point margins can
be split, is an error. The limit must stay below
`settled_ps` so that, in a hold trial, the first data transition precedes
the second. A bracket with no passing or no failing margin up to the limit
is `Error::NoBracket`, which names the cell, the data or reset pin, the
check, the data or release edge and both slews, and no library is written. `SetupHold::DEFAULT` is a bracket of
0 to 32 ps, a limit of 250 ps, a resolution of 0.1 ps, a degradation of 5 %
and a settled time of 500 ps.

**The report.** `characterize_with_report` returns the library and a
`Report` with one entry per setup, hold, recovery and removal table point,
a latch's included: the margin written and the number of simulator runs
behind it, the settled reference plus the trials of the search.

## Latches

A cell with a `latch` group is a level-sensitive latch with one enable and
one data input ([latch.lib](tests/data/latch.lib)). `enable` names the
enable and holds while the latch is open: `E` for a latch that is open
while E is high, `E'` or `!E` for one that is open while it is low.
`data_in` names the data. Every other pin is an output whose `function` is
the state or its inverse. The latch is open while the enable expression
holds and closed otherwise: the edge of the enable pin that closes it is
the closing edge, and the edge that opens it the opening edge. A
`clear` or `preset` attribute, `enable_also`, `power_down_function`, an
`ff` group beside the `latch` group, further inputs and timing groups in
the skeleton are refused: a latch with an asynchronous pin is outside this
implementation.

- **Data-to-output delay and transition** over data slew and output load:
  a combinational measurement with the enable held at the level that opens
  the latch, as for a combinational cell. The arc is `combinational`,
  `positive_unate` or `negative_unate` by the output's inversion, with the
  data as its related pin.
- **Enable-to-output delay and transition** over enable slew and output
  load: the capture deck of a flip-flop with the enable as its clock and
  the opening edge as the active edge. The initializing edge opens the
  latch to the first data level, the data changes to the other level with
  the enable's slew while the latch is closed, and the measured opening
  edge lets the new level through. The data then holds its level, since an
  open latch would follow it back. The arc is `rising_edge` or
  `falling_edge` by the opening edge, `non_unate`, with the enable as its
  related pin.
- **Setup and hold** of each data edge over enable slew and data slew,
  against the **closing** edge: the same waveforms as a flip-flop's, with
  the closing edge as the clock's active edge, so the latch rests open at
  the first data level, the data moves at the margin from the closing edge
  and the latch stays closed after it. The groups sit on the data pin with
  the enable as their related pin: `setup_rising` and `hold_rising` when
  the enable closes the latch on a rising edge, `setup_falling` and
  `hold_falling` when it closes it on a falling one.

**The criterion.** A latch trial passes when the output ends within 5 % of
the supply at the rail of the level the data holds at the closing edge.
It is judged by the level alone, as a recovery or removal trial is: the
output follows the data while the latch is open, so a delay measured from
the closing edge says nothing about the capture. Before each search the
settled reference moves the data a settled margin before the closing edge
and returns it a settled margin after it, and the output must end at the
level the edge captured. An output that ends at the level the data
returned to belongs to a latch that stays transparent after its enable
closes: characterization fails with `Error::Transparent`, which names the
cell and the output, and no library is written. The `degradation` setting
plays no part in a latch's searches; the other `SetupHold` settings govern
them as they do a flip-flop's. The setup time of a transmission-gate latch
is the time its storage node needs to take the level of the data before the
loop closes around it. Its hold time is often negative: the storage node
lags the data, so the data may return towards its first level some time
before the closing edge and the node still holds the level the edge
captures when the loop closes. The
data's capacitance is its largest charge over the data-to-output grid, the
enable's the largest charge through its source around the opening edge
over the enable-to-output grid.

**Timing a design with the library.** `chronos::sta` reads a latch by its
timing groups alone, as it reads a flip-flop, and does no time borrowing.
It times the data-to-output arc like any combinational arc, whatever the
phase of the enable; it launches paths from the opening edge of the
enable through the enable-to-output arc, as from a clock; and it checks
setup and hold at the data pin against the closing edge. A path through
the latch therefore cannot use the time the latch is open, and the engine
does not model the latch closing: a transition at the data pin is timed
through to the output whether the latch is open or closed.

Minimum pulse width, the propagation arcs from a clear or preset pin to
the outputs, a cell with both, latches with clear or preset, scan cells,
power tables, conditional timing groups, current-source models and a
capsaicin backend are outside this implementation.

## Reproduce the comparisons

Run the following from the workspace root.

```sh
cargo test -p chronos-char -- --nocapture
```

The arc and stand-in simulator tests run without ngspice. The [live
tests](tests/ngspice.rs) and the live flip-flop and latch tests print a
skip message if ngspice is absent.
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

**Flip-flops.** [Original level-1 parameters](tests/data/models.sp) and
the [flip-flops](tests/data/flops.sp), transmission-gate master-slave D
flip-flops with the inverting clock made in the cell, at 1.2 V and 25 °C.
`DFF` captures on the rising edge of CK, `DFFN` on the falling edge and
with an inverting output. The grid is 8 and 32 ps by 2 and 8 fF, with 50 %
thresholds and 10–90 % slews, a settled time of 250 ps, a limit of 100 ps,
a resolution of 1 ps, a 5 % degradation, a 0.2 ps step and 150 ps of
settling. The stand-in tests ([sequential.rs](tests/sequential.rs)) run
without ngspice: thresholds known to the test, one of them a negative hold
time, the search alone, the typed error naming its point, and the STA
pipeline. The [live tests](tests/sequential_ngspice.rs) characterize both
cells. For every one of the 16 constraint points, three hand-written decks
with their own timeline and `when` measurements show the settled delay, a
capture at the reported margin plus the resolution that passes the
criterion, and one at the margin minus the resolution that fails it.
Substituting the failing side, or the other check's threshold, fails the
same check on the stand-in. The written library is linked as a two-stage
pipeline, and every setup and hold value `chronos::sta` reports equals the
library's table at the slews of its data and clock. A master slowed by a
40 fF capacitor gives no passing setup margin up to the limit, and a clock
delayed by eight inverters gives no failing one; both are `NoBracket`
errors naming the point. With 112 and 116 fF loads, a further test checks
both sides of a `DFF` hold margin against decks that all end at the same
time. The record for ngspice-47 on an Intel Xeon
Platinum 8488C (x86-64 Linux):

| Cell | Constraint | Data edge | 8 ps slews | 32 ps slews |
|---|---|---|---:|---:|
| DFF | setup | rise / fall | 51 / 34 ps | 59 / 31 ps |
| DFF | hold | rise / fall | 11 / 3 ps | 25 / 2 ps |
| DFFN | setup | rise / fall | 36 / 44 ps | 31 / 50 ps |
| DFFN | hold | rise / fall | 0 / 11 ps | 0 / 24 ps |

Each point took 8 or 9 simulator runs.

**Reset flip-flops.** The same parameters and the [reset
flip-flops](tests/data/flops_reset.sp): `DFFRN` is `DFF` with an inverter
and two transistors that clear its master and slave while `RN` is low, and
`DFFNP` is `DFFN` with two transistors that preset it while `P` is high.
The grid and settings are those of the flip-flops above. The stand-in tests
([sequential_reset.rs](tests/sequential_reset.rs)) cover both polarities,
both attributes and both clock edges without ngspice, with a capture that
turns on at a known release time and is late for a while after, the search
alone, the typed error naming the pin, references that do not hold, and
refusal of both attributes together, of one naming anything but one pin of
the cell, and of `clocked_on_also`. The [live
test](tests/sequential_ngspice.rs) confirms every one of the 16 recovery
and removal points with three hand-written decks at one resolution on
either side of the reported margin, by the level alone, and reads both
checks back with `chronos::sta` from a design using the library. The record
for ngspice-47 on the same host:

| Cell | Constraint | Release edge | 8 ps slews | 32 ps slews |
|---|---|---|---:|---:|
| DFFRN | recovery | rise | 46 ps | 58 ps |
| DFFRN | removal | rise | −45 ps | −57 ps |
| DFFNP | recovery | fall | −14 ps | −24 ps |
| DFFNP | removal | fall | 15 ps | 25 ps |

Each point took 8 to 11 simulator runs. `DFFNP` keeps sampling its data
while the reset holds, so its release may follow the clock edge and still
capture: a negative recovery time with a positive removal time. For cells
without a clear or preset, the written library is byte for byte what it
was before these tables were added.

**Latches.** The same parameters and the [latches](tests/data/latch.sp):
transmission-gate latches built like the master stage of the flip-flops
with an output inverter, `LATH` open while E is high and `LATL` open while
E is low and with an inverting output. The grid and settings are those of
the flip-flops, with 400 ps of settling, since the inverting output of
`LATL` follows a small inverter. The stand-in tests
([latch.rs](tests/latch.rs)) run without ngspice: thresholds known to the
test, both enable polarities, the typed `Transparent` error naming the
cell, the typed `NoBracket` error naming the point, broken enable-to-output
readings, refusal of clear, preset, `enable_also`, an SR latch and the
other skeletons outside the scope, and the STA timing of a design with each
latch, where the delay of each output stage on the reported paths equals
the library's table at the 10 ps data or 20 ps enable slew and the 4 fF
load, and each setup and hold value equals the table at the slews of its
data and enable. The [live test](tests/latch_ngspice.rs) checks every
corner of the data-to-output and enable-to-output tables of both outputs of
both cells against hand-written decks to 0.1 ps, confirms every one of the
32 setup and hold points with three hand-written decks at one resolution on
either side of the reported margin by the level alone, refuses a latch
whose input gate is tied open with `Error::Transparent`, and times a design
with the library through `chronos::sta`. The record for ngspice-47 on the
same host:

| Cell | Constraint | Data edge | 8 ps slews | 32 ps slews |
|---|---|---|---:|---:|
| LATH | setup | rise / fall | 15 / 16 ps | 20 / 30 ps |
| LATH | hold | rise / fall | −14 / −15 ps | −19 / −29 ps |
| LATL | setup | rise / fall | 24 / 11 ps | 36 / 16 ps |
| LATL | hold | rise / fall | −23 / −10 ps | −35 / −15 ps |

Each point took 8 or 9 simulator runs, one 11. The hold times are
negative, as above: the storage node lags the data.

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
