# chronos-char

`chronos_char::characterize` turns a Liberty skeleton and a SPICE model of
each cell into one Liberty library for a supply voltage and temperature.
It measures input capacitance, combinational delay and output transition,
the leakage of every input state and the internal energy of every arc, and
for flip-flops clock-to-output delay and slew, setup and hold times and,
for a flip-flop with an asynchronous clear or preset pin, its recovery and
removal times, besides the leakage of every resting state of a flip-flop and
the energy of its clock edges. For a latch it measures data-to-output and
enable-to-output delay and transition and setup and hold times against the
closing edge of the enable.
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
after the ramp. Change `Ngspice::step_ps`,
`Ngspice::settle_ps` and `Ngspice::rest_ps` for circuits that need
different limits.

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

## Power of a combinational cell

- **Leakage.** Every input combination has its own operating point: the
  inputs at their rails, no load, no stimulus. Its `leakage_power` group
  holds the supply current times the supply, in watts, under a `when`
  condition that ANDs each input or its inversion in pin order, so a
  two-input cell has `!A&!B`, `A&!B`, `!A&B` and `A&B`. The largest of
  them is also the cell's `cell_leakage_power`, the value a tool uses
  when no condition holds. Ngspice takes no `.meas` on an `.op`
  analysis, so the operating point is a 1 ps transient that starts there
  and changes nothing; its average supply current equals the operating
  point to six digits.
- **Internal energy.** Each arc on an output has one `internal_power`
  group over input slew and load, from the same runs as its delay: the
  supply source's current is integrated over the whole run. Per output
  edge and grid point, the energy is the supply charge times the supply,
  less the leakage of the two rests, less the energy the supply delivered
  to the load. The rests are the 10 ps before the ramp, in the state
  before the transition, and the settling time after it, in the state
  after: the input rests low before a rise and high before a fall. The
  leakage during the ramp itself stays with the switching energy.
- **The load's share.** The supply delivers a rising output's charge to
  the load, C·V², and nothing on a fall, when the load returns its charge
  to ground through the cell. So C·V² leaves `rise_power` alone and
  nothing leaves `fall_power`. The two edges of one transition then sum
  to what the supply spent beyond the load, and a cell that dissipates
  nothing reads zero on both. Splitting C·V²/2 over each edge gives the
  same sum with a negative fall for every cell; this split keeps a fall
  negative only when the cell really returns charge to the supply.
- **Sign.** A value is positive when the cell consumes, and is written
  as measured with nothing cut off at zero. The MOS inverter below has a
  negative `fall_power`: as its output falls, the junction and channel
  charge of its pull-up flows back into the supply, and the cycle's
  energy is the sum of the two edges, 6.2 fJ at 4 ps and 1 fF. The
  leakage estimate is the size of the residual on an edge that
  dissipates nothing, so a small value of either sign is noise.
- **Several sensitizing states.** Delay keeps the worst state. Energy
  keeps the largest over the sensitizing states too, per edge and grid
  point, so `rise_power` and `fall_power` may come from different
  states and the group carries no `when`. One group per state would
  need the tool to know the side inputs, which a delay table never asks.
- **A transition that changes no output** is not measured. The sweep
  only runs sensitizing states, so there is nothing to reuse; the
  non-sensitizing states of a wide AND or OR tree are exponentially
  many; and in a static CMOS cell such a transition draws leakage and
  short-circuit current alone, its input capacitance being charged by
  the driving net and counted as that net's switching energy.
- **Flip-flops** have their own accounting, which keeps the stored state:
  see [Power of a flip-flop](#power-of-a-flip-flop).

The file states the nominal voltage and temperature, thresholds and
derate. It preserves cell and pin order, orders arcs by input and prints
17 significant digits in scientific notation. Slews index rows and loads
index columns. Leakage is written in nanowatts and energy in femtojoules,
the units the header declares. A failed simulation, missing crossing,
invalid measurement or input with no sensitized arc returns an error and
no library.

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

### Power of a flip-flop

The power of a flip-flop depends on its stored bit, so every group that
measures an edge states the bit it holds for. The clear or preset pin rests
inactive throughout, and the data is stable around every edge measured.

- **Leakage.** Every resting state has its own deck: the clock and the data
  at either level with either stored bit, eight for a flip-flop without a
  reset pin. An initializing capture stores the bit, the clock returns and,
  when the state rests at the active level, captures the same bit again,
  since at that level the stored bit follows the data; the data then takes
  its level, which the cell holds the stored bit against. After
  `settle_ps` the cell rests `rest_ps`, 2 ns by default, and the supply
  current is averaged over the latter half. The current after an edge
  takes about a nanosecond to settle: the return edge leaves the slave's
  node above the supply and its charge flows back for some 300 ps, and
  ngspice's recovered source current carries a step-to-step ripple of
  about 100 nA that only a long window averages out. One `leakage_power`
  group per state holds that current times the supply under a `when`
  condition that ANDs each input in pin order at its level, the clear or
  preset pin at its inactive one, with the state variable or its inverse:
  `!CK&!D&!IQ` through `CK&D&IQ` for the DFF. Every combination of pin
  levels and stored bit selects exactly one group, and the largest of them
  is the cell's `cell_leakage_power`.
- **Clock energy.** At every grid point a deck per stored bit holds the
  output through the active edge, with the data at the stored bit from the
  start, and a deck per output and stored bit captures the other bit onto
  it: the data steps a settled margin before the active edge, at the
  clock's slew, and holds. The observed output carries the load. The
  inactive edge that returns the clock is read in the hold decks, where it
  comes with the data at the stored bit. The supply current is integrated
  over two windows: from the start of the return ramp to the start of the
  next ramp of the deck, and from the start of the measured ramp to the end
  of the run. An edge's energy is the charge of its window times the
  supply, less the leakage of the rest that follows its ramp, read from
  the groups above with the clock at the level the edge leaves it and the
  data settled, less C·V² for the observed output of a capture that rises
  and nothing for a fall: the [`internal_energy`](src/lib.rs) of a
  combinational arc, with no rest before the ramp. The hold decks must
  keep the output at its rail and the captures must reach the opposite
  one, or characterization fails with a measurement error.
- **The groups.** The clock pin states one `internal_power` group per
  stored bit, `when : "!IQ"` and `when : "IQ"`, with the energy of the
  active edge while the output holds and that of the return edge, each on
  the clock as its related pin. Each output states one per stored bit with
  the capture's energy **beyond the hold of that bit**, on the one edge the
  bit gives it: `!IQ` a `rise_power` of Q and a `fall_power` of QN, `IQ`
  the other way round. So a tool that knows the state accounts each clock
  edge once. A cycle holding IQ = q reads the clock pin's group of q, rise
  and fall. A cycle capturing onto q reads the active edge through the
  clock pin's group of q, the capture through the output's group of q, and
  the return edge through the clock pin's group of the new bit. Each pin
  also states a group without a `when` for a tool that cannot evaluate
  the state: the clock pin's holds the mean of the two, and an output's
  rebases both its edges on the mean hold, so that the pair still sums to
  the capture's energy. The stored bit is kept because the edges depend on
  it: for the DFF below the active edge reads −4.75 fJ holding 0 and
  −1.14 fJ holding 1, and the return edge 26.43 and 23.49 fJ, so the
  larger of each would overestimate a cycle holding 0 by 17 %, while the
  means come within 2 %. Every table is over clock slew and load in
  `power_slew_load`, like a combinational arc's.
- **Not measured.** The energy of the data pin's own transitions, which a
  capture deck makes while the clock is inactive, is left to the data pin's
  driver: no group sits on the data pin.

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
latch power, the energy of a flip-flop's data pin, conditional timing
groups, current-source models and a capsaicin backend are outside this
implementation.

## Reproduce the comparisons

Run the following from the workspace root.

```sh
cargo test -p chronos-char -- --nocapture
```

The arc and stand-in simulator tests run without ngspice, the power
arithmetic among them: a stand-in whose supply charge, rests and leakage
are known writes the groups the rules above give it. The [live
tests](tests/ngspice.rs) and the live flip-flop and latch tests print a
skip message if ngspice is absent. The flip-flop power arithmetic is in
the stand-in tests: the energies of a rule known to the test, read back
group by group, each cycle summed once.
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
time, the search alone, the typed error naming its point, the STA
pipeline, and the power groups against a rule of leakage and energy known
to the test. The [live tests](tests/sequential_ngspice.rs) characterize
both cells. For every one of the 16 constraint points, three hand-written decks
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
was before these tables were added. The reset cells get the flip-flop
power below as well, with the pin inactive; their stand-in tests check
the decks' shapes and count their runs.

**Flip-flop power.** The same parameters, cells, grid and settings, with
`rest_ps` at its 2 ns default. The stand-in tests run without ngspice:
a rule gives the leakage of every resting state, the hold and return
energies by stored bit and a capture's energy beyond the hold, with the
load's C·V² added to a rising capture's charge and the leakage of each
rest to both edges. Read back with `chronos::liberty`, the eight
`leakage_power` groups select exactly one value for each combination of
CK, D and IQ, including D different from IQ, and `cell_leakage_power` is
the largest; each clock and output group states its condition, its
related pin and the rule's energies at every grid point, at both loads
alike since the load's share left the rise; and each cycle sums once: a
hold cycle to the hold and return energies of its bit, a capture cycle to
the hold, the capture and the return energy of the new bit. A simulator
that measures no resting state, a wrong count of currents, a non-finite
current or supply charge, a negative rest and an output that moves when
it should hold are errors. The [live test](tests/sequential_ngspice.rs)
records every deck and checks each written value against the rule applied
to it, selects the leakage of each of the eight states by condition, and
checks the load's share at two loads: a rising capture at 8 ps draws
8.80 fJ more from the supply at 8 fF than at 2 fF against the 6 fF × 1.2²
= 8.64 fJ of the load (1.9 %; the output stage's short-circuit current
grows with its load), and after the correction the internal energies read
10.60 and 10.77 fJ (1.5 %). The cells leak 14.5 to 18.8 pW, gmin through
their junctions, the same whatever the stored bit. For the DFF at 8 ps
and 2 fF the tables read:

| Group | `when` | 8 ps, 2 fF | 32 ps, 2 fF |
|---|---|---:|---:|
| CK `rise_power` (the active edge) | `!IQ` / `IQ` | −4.76 / −1.14 fJ | −5.85 / −1.78 fJ |
| CK `fall_power` (the return edge) | `!IQ` / `IQ` | 26.43 / 23.49 fJ | 25.73 / 22.91 fJ |
| Q `rise_power` from `!IQ` | `!IQ` | 15.36 fJ | 15.69 fJ |
| Q `fall_power` from `IQ` | `IQ` | 11.34 fJ | 10.89 fJ |

Then a hand-written deck of one cycle, with the characterizer's timeline,
integrates the supply from the capture's ramp to 400 ps after the return
edge, with the data settled 250 ps before the capture and held, and the
test compares it with the sum of the selected groups, less the leakage of
the deck's three rests and the load's energy, read from the library. The
tolerance is 0.5 % of the integral: the return edge after a falling
capture reads up to 0.3 % below its value after a hold, the history of the
capture's relaxation; halving the solver's step moved an edge integral by
0.02 %; and the leakage of the rests is picowatts over a nanosecond. The
record for ngspice-47 on the same host:

| Cycle of DFF | Slew, load | Tables (fJ) | Deck (fJ) | Difference (fJ) |
|---|---|---:|---:|---:|
| Q rises, then the return edge | 8 ps, 2 fF | 34.0921 | 34.0896 | +0.0025 |
| Q falls, then the return edge | 8 ps, 2 fF | 36.5447 | 36.6277 | −0.0830 |
| Q rises, then the return edge | 8 ps, 8 fF | 34.2530 | 34.2512 | +0.0018 |
| Q falls, then the return edge | 8 ps, 8 fF | 36.7275 | 36.8105 | −0.0830 |
| Q rises, then the return edge | 32 ps, 2 fF | 32.7198 | 32.7386 | −0.0188 |
| Q falls, then the return edge | 32 ps, 2 fF | 34.7544 | 34.8535 | −0.0991 |
| Q rises, then the return edge | 32 ps, 8 fF | 32.8875 | 32.9076 | −0.0200 |
| Q falls, then the return edge | 32 ps, 8 fF | 34.9068 | 35.0060 | −0.0992 |

The largest difference is 0.28 % of its integral. Characterizing both
cells with power took 37 to 54 s on this host, the 16 resting decks of
2.6 ns and the 40 power decks included.

**Power.** The [switch fixture](tests/data/power.sp) is an inverter
`SINV` of ideal voltage-controlled switches with 10 fF inside at its
output and 2 fF at its input, and a NAND2 `SNAND2` of the same switches
with three resistive paths from the supply: 10 kΩ while A is high, 20 kΩ
while B is high and 40 kΩ while both are high, each gated by a 1 Ω
switch. Neither has gate charge, junction capacitance or short-circuit
current, since neither output switch is on between 40 % and 67 % of the
1.2 V supply. The grid is 4 and 16 ps by 0, 4 and 16 fF.

- `SINV` charges 10 fF and the load through 1 kΩ on a rise and
  discharges them on a fall, so its closed form is 10 fF × 1.2² = 14.4 fJ
  on the rise and zero on the fall at every load. Measured, 14.376 to
  14.400 fJ on the rise and at most 3.3e-5 fJ of either sign on the
  fall. The 0.17 % at 16 ps and 0 fF is the solver's 0.1 ps step at the
  abrupt turn-on of an ideal switch, which the test's 2 % covers. Its
  input capacitance is 2 fF.
- `SINV` leaks 1.2 V through the 1 GΩ of its off switch in either
  state: 1.44 nW, measured to six digits.
- `SNAND2` leaks the sum of its gated paths and of the output's own
  pull-up and pull-down in series: 4.32 nW, 144.0 µW, 72.0 µW and
  252.0 µW for `!A&!B`, `A&!B`, `!A&B` and `A&B`. The test derives each
  from V²/R with the switches' 1 Ω and 1 G and checks 2 %; measured to
  3e-6 relative.
- The MOS cells of the earlier sections get 2 and 4 leakage groups of
  1.4 to 3.1 pW: the level-1 models leak nothing themselves, and this is
  the simulator's minimum junction conductance, gmin, 1.2 pA at 1.2 V,
  through the junctions of the output. Their energy tables are read
  back from the file against the arithmetic of the rule, sample by
  sample.
- OpenSTA 3.1.0, run as an external program, reads both libraries and
  reports the `!A` group of `SINV` as the leakage of a design with A
  held low. The live test prints a skip message when no `sta` is found.
  The record, the command and the output are in
  [tests/data/opensta/README.md](tests/data/opensta/README.md).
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
