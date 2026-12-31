# chronos-char

`chronos_char::characterize` turns a Liberty skeleton and a SPICE model of
each cell into one Liberty library for a supply voltage and temperature.
It measures input capacitance, combinational delay and output transition,
the leakage of every input state and the internal energy of every arc, and
for flip-flops clock-to-output delay and slew, setup and hold times and,
for a flip-flop with an asynchronous clear, a preset or both, the delay and
transition from each pin's assertion to each output and its recovery and
removal times, besides the leakage of every resting state of a flip-flop,
the energy of its clock edges, that of the output edges a clear or preset
assertion or release causes and that of the data, clear and preset edges
that move no output. For a latch it measures data-to-output
and enable-to-output delay and transition and setup and hold times against
the closing edge of the enable, the same assertion, recovery and removal
tables for an asynchronous clear or preset pin, the leakage of every
resting state, the energy of both enable edges and of an opening edge that
changes the output, the energy of the data through the open latch,
the output energy of clear and preset edges, and the energy of input edges
that move no output. The clock or enable pin also gets high and low pulse
width tables.
For a tri-state buffer or inverter it also measures enable and disable
delay and the capacitance of the released output (see [Three-state
cells](#three-state-cells)).
Only this crate starts the simulator. The timing engine consumes the
result through its existing Liberty reader.

## Characterize named corners

With ngspice on `PATH`, run the two-corner inverter and flip-flop example
from the workspace root.

```sh
cargo install --locked --path chronos-char
chronos-char chronos-char/tests/data/two-corner.json --jobs 2 --out-dir characterized
```

The [JSON request](tests/data/two-corner.json) supplies the following fields.
Paths in the request are relative to its directory. All SPICE inputs and
their nested includes must be **trusted**, since ngspice executes SPICE
instructions.

| Field | Meaning |
| --- | --- |
| `skeleton` | Liberty file containing the cells to characterize, one `cell` per SPICE subcircuit. |
| `spice_files` | Nonempty list of shared SPICE files in inclusion order. |
| `slews_ps`, `loads_ff` | Input transitions in ps and external loads in fF. Each axis has at least two strictly increasing values. Slews are positive and loads are nonnegative. |
| `setup_hold.limits` | `bracket_ps` gives the lower and upper starting margins in ps, both within ±`limit_ps`. The search widens up to that limit and bisects to `resolution_ps`. Pulse widths use the same resolution. The limit and resolution must be positive. |
| `setup_hold.settled_ps`, `setup_hold.degradation` | Settled margin in ps, greater than the search limit, and maximum clock-to-output delay increase as a fraction of the absolute settled delay (e.g. 0.05 for 5%). The widest reference pulse holds its rail for `settled_ps`. |
| `corners` | Nonempty list with a unique `name`, positive `voltage` in V and `temperature` in °C for each corner. Optional `model_files` are included in order before the shared files. Names allow ASCII letters, digits, underscores, hyphens and non-leading dots. Corner names must be distinct ignoring case. |

The command visits corners in request order. `--jobs N` lets up to N cells
run concurrently within a corner and defaults to one. Use a new or empty
output directory. The command writes `<name>.lib` for each corner and
`summary.json` when the run finishes. A new directory appears with all of
them at once. An existing directory keeps its permissions, and the files
move into it one at a time, `summary.json` last. The summary lists cells in
skeleton order with status `completed` or `refused` and a `reason` for each
refusal. Only completed cells appear in the corresponding library. A syntax
error, an error in the shared library model or a cell without a unique name
fails the whole request instead.
`simulator_invocations` counts processes started per cell and per corner,
including model listings, leakage and transient measurements, constraint
searches, retries and runs that failed.

| Exit code | Result |
| --- | --- |
| 0 | Wrote all corner results. In default mode a cell refusal is recorded and characterization continues. |
| 1 | Invalid request, unreadable input, failure to start ngspice or other command error. The diagnostic goes to stderr. |
| 2 | With `--strict`, wrote all corner results and at least one cell was refused. |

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
clock slews of every table, the data slews of the setup and hold tables,
the release slews of the recovery and removal tables and the assertion
slews of the tables from its clear or preset pins; for a latch, the enable
slews of every table, the data slews of its setup and hold tables and the
release and assertion slews of its clear or preset pins.
The example sends the measured margin or pulse width and the simulator run
count for each constraint point to stderr. Repeated runs write the same
library bytes to stdout.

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
  process with one instance of the cell. Within each cell the processes run
  sequentially and each reads the model files again.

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
  and changes nothing, at `reltol=1e-5`; at ngspice's default tolerance
  such a transient can drift from the operating point it starts at.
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
- **Flip-flops and latches** have their own accounting, which keeps the
  stored state: see [Power of a flip-flop](#power-of-a-flip-flop) and
  [Power of a latch](#power-of-a-latch).

The file states the nominal voltage and temperature, thresholds and
derate. It preserves cell and pin order, orders arcs by input and prints
17 significant digits in scientific notation. Slews index rows and loads
index columns. Leakage is written in nanowatts and energy in femtojoules,
the units the header declares. A failed simulation, missing crossing,
invalid measurement or input with no sensitized arc refuses that cell.
The one-corner `characterize` API returns the first error.

## Three-state cells

A combinational cell with one output can give it a `three_state`
condition of its inputs beside its `function`, as in
[tristate.lib](tests/data/tristate.lib): the output is released while the
condition is true. An input may appear in the condition alone, as the
enable of the usual buffer and inverter does. The written output states
both expressions. A flip-flop or latch with a three-state output, a
condition naming anything but an input, a cell with several outputs, a
condition that no input switches and a control that cannot enable the
output at both levels are refused.

- **Data arcs.** `combinational` tables and `internal_power` as above,
  over the states in which the output is driven both before and after the
  input switches. The output carries its load and no pull.
- **The pull.** Each input that switches the condition gets a
  `three_state_enable` and a `three_state_disable` arc. For these runs a
  resistor of `Ngspice::pull_ohms`, 100 kΩ unless changed, joins the
  output to one rail, beside the load. The disable delay depends on it,
  and the written library does not record it. It must be weak against the
  driver: the output has to start each release within 5 % of the supply of
  the rail it drives, and each enable within 5 % of the pull's rail, or
  characterization fails.
- **Enable.** The output starts released at the rail opposite to the level
  it is about to drive, held there by the pull. Delay and transition are
  measured as for a data arc: `cell_rise` and `rise_transition` are Z to 1
  from ground, `cell_fall` and `fall_transition` Z to 0 from the supply.
- **Disable.** The output starts driven, with the pull to the opposite
  rail. It **has let go when it has moved 10 % of the supply away from the
  rail it drove**, toward the pull. The delay runs from the input threshold
  crossing of the control to the last crossing of that level, so a pulse
  coupled from the control edge does not end it early. A run that ends
  with the output back on the driven side of that level is an error: a
  longer `Ngspice::settle_ps` may reach the release. It includes the
  time the pull takes to move the load and the cell's own capacitance, so
  it grows with both. `cell_rise` is the release from 0, where the output
  rises, and `cell_fall` the release from 1. A released output has no edge
  of its own, so `rise_transition` and `fall_transition` hold zeros;
  OpenSTA warns when they are absent.
- **Sense.** An arc is `positive_unate` when the rising edge of its control
  makes the event (enable or release), `negative_unate` when the falling
  edge does, and `non_unate` when the side inputs decide. Each table point
  keeps the largest delay over the side inputs, per output edge.
- **Input capacitance**, enable pins included, is the largest over the data,
  enable and disable runs, by the rule above.
- **Disabled output capacitance** is written as the output pin's
  `capacitance`: what a released cell adds to a shared net. The released
  output is ramped from one rail to the other, over the full ramp of the
  first input slew, and the charge of its source, integrated from time zero
  through the ramp and settling time, is divided by the supply. The current
  the source conducts before the ramp and after settling is subtracted
  first, each over its side of the ramp's midpoint, so that leakage does
  not count as capacitance. The largest magnitude over both edges and every
  releasing input state is written.
- **Enabled output capacitance is not written.** Liberty has no pin
  attribute for a second, enabled-state capacitance. The driver's own
  parasitic capacitance is already part of the delay and transition tables,
  which are measured with the external load alone.
- **Disabled leakage.** A releasing input state would leave the output
  floating, so it is measured twice, with the output tied to ground and to
  the supply, and the larger supply current is written. The holding
  connection at the supply draws from the cell's supply source.
- **Power.** Enable and disable edges have no `internal_power` group.

## Flip-flops

A cell with an `ff` group is an edge-triggered flip-flop with one clock and
one data input ([flops.lib](tests/data/flops.lib)). `clocked_on` names the
clock, negated for a falling-edge flop (`CK'` or `!CK`), and `next_state`
names the data. Every other pin is an output whose `function` is the state
or its inverse (`IQ`, `IQN`, `!IQ`); each gets its own clock-to-output arc.
The cell may name up to two asynchronous pins in addition, a `clear` and a
`preset` attribute each naming one pin, negated when it asserts while low
(`RN'` is an active-low clear, `P` an active-high preset). A `clear` holds
the state at 0 and a `preset` at 1. A cell with both states, in
`clear_preset_var1` and `clear_preset_var2`, what `IQ` and `IQN` are while
both assert: each `L` or `H`, the two need not be complements, and one
alone means the other variable is its inverse. A `N`, `T` or `X` value
states no level an output can be checked at, and is refused before any
simulation; so are `clocked_on_also`, `power_down_function`, a `latch`
group beside the `ff` group, further inputs and timing groups in the
skeleton.

Before any table, the bench captures D low and D high in separate runs for
each output. After the clock settles, clear and preset assert with ramps
of equal duration that cross their respective input thresholds at the same
time. The settling interval starts when the later ramp ends. From either
captured state, the output must reach the rail given by its `function` on
the two attribute values, with a tolerance of 5 % of the supply voltage.
For example, with `L`, `L` the outputs `IQ` and `IQN` must both end low.
A disagreement raises `Error::ResetLevels` with the cell, both pins, the
output and its expected level.

The setup, hold and clock-to-output decks give the clock an initializing
edge, a return to its inactive level, and a measured edge. The data holds one level until the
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

**Minimum clock pulse width.** The clock pin carries a self-related
`min_pulse_width` timing group. Its `rise_constraint` bounds the time high
and its `fall_constraint` bounds the time low, each indexed by the slew of
the edge that starts the pulse. Both ramps use that slew in their own edge
convention. Each trial observes the first output at the smallest load, uses
the fastest data slew in the sweep, and holds all asynchronous pins inactive.

The initializing clock edge captures the old bit. For an active-level pulse,
the clock returns to idle before D changes. The trial pulse must capture the
new bit and retain it after the return. For an inactive-level pulse, the
clock stays active while D changes. The pulse must rearm the flop so its
trailing active edge captures the new bit. In both cases D settles at least
`settled_ps` before the pulse begins and stays there. Q must show the old
bit before the pulse and the new bit after settling, each within 5% of VDD.
For each data polarity every width uses the same final observation time.
A width must pass with both data polarities. A falling-edge flop therefore
uses the low table for its active pulse.

Widths are measured between the library's rising and falling input
thresholds. Where full-swing ramps would overlap, the two linear slopes
meet at a triangular peak or trough. The index describes the nominal slope
even when the pulse turns before traversing the whole slew window. At equal
input thresholds the smallest trial just touches the threshold at zero
width. With unequal thresholds the floor is the travel time between the two
levels on the ramp that must traverse both. The upper bound is a full-swing
pulse that stays at its rail for `settled_ps` between ramps. Bisection
locates the passing width to `resolution_ps`. If both bounds pass or both
fail, `Error::NoPulseBracket` names the cell, pin, pulse level, slew and
bounds. A table entry requires a measured fail/pass pair.

**Setup and hold criterion.** A capture passes when the output ends within 5 % of the
supply at the rail opposite to its start. For a settled clock-to-output
delay `d`, the largest passing delay is `d + degradation × abs(d)`. This
also covers a negative delay when the output crosses its threshold before
the clock crosses its own. A delay or final voltage that is not finite is a
measurement error, while a missing crossing is a failed capture. A setup trial leaves the data in place long
after the edge to satisfy hold. A hold trial has the data settled well
before the edge to satisfy setup. Neither search reads the other's result.

**Recovery and removal.** The clear and preset pins are held inactive for
every capture above. Each one's own captures keep the data at the value
opposite to its reset state, the other pin inactive, and assert the pin
from the start until it releases with the release slew: a margin before
the measured edge in a recovery trial and after it in a removal trial. The reference of recovery releases it a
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
each reset pin with the clock as their related pin, `recovery_rising` or
`recovery_falling` and `removal_rising` or `removal_falling` by
`clocked_on`, and each states the table of the release edge alone: a
`rise_constraint` for an active-low pin and a `fall_constraint` for an
active-high one, over the clock slews in rows and the release slews in
columns. The pin's capacitance is the charge of its release in the
reference of recovery. The same `SetupHold` settings govern the search.

**Assertion to output.** Each pin, asserted with the other inactive, gives
each output a delay and a transition table over assertion slew and output
load: the grid of the clock-to-output tables with the assertion in place
of the measured edge. Each deck captures the data at the value opposite to
the pin's reset state, so that every output settles opposite to the level
the pin drives it to, and lets the clock return to its inactive level at
the slowest slew of the sweep.
A settled margin after the clock reaches its inactive rail, the assertion
ramp starts. At that point the output must be at the opposite rail, within
5 % of the supply voltage. The delay runs from the input threshold crossing
to the output threshold crossing, and the transition is the time between the
output slew thresholds, stated with the library's derate. The ngspice
backend searches from the start of the assertion ramp for the last crossing
of each threshold toward the reset rail. A reverse crossing through any
threshold after the first selected crossing makes the measurement ambiguous.
An output crossing before the input threshold gives a negative delay. The
output must cross all three thresholds on one transition and finish at its
reset rail within the same tolerance, or characterization fails with
`Error::NoAssertion`, which names the cell, the pin, the output and the edge
it was to take. The arc sits on the output with the pin as its related pin.
A falling output gets a `clear` arc and a rising output gets a `preset` arc.
This rule applies to inverting outputs too, so one preset pin gives a
`preset` arc to Q and a `clear` arc to QN.
It is `positive_unate` when the assertion and the output edge have the same
direction and `negative_unate` when they differ, and states the tables of
that edge alone: `cell_rise` and `rise_transition` for a rising output,
`cell_fall` and `fall_transition` for a falling one. `chronos::sta` times
a path from the pin through the arc as through any delay arc; the
transition it leaves at the output is the arc's table at the assertion
slew and the load where that is the worst of the arcs reaching the output
on that edge under the analysis, as for every pin.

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
`Report::pulse_widths` records each pulse table point and its number of
simulated transients across both data polarities.

### Power of a flip-flop

The power of a flip-flop depends on its stored bit. Leakage includes the
asserted clear and preset states. Clock energy is measured with the data stable around every measured edge,
including while one or both asynchronous pins are asserted.

- **Leakage.** Every realizable resting state has its own deck. The clock
  and data can each rest at either physical level, with either stored bit
  while the asynchronous pins are inactive. This gives eight states without
  a reset, twelve with one pin and twenty with both: four additional input
  combinations with each pin asserted alone and the bit forced to its reset
  state, and four with both asserted and the bit at the `clear_preset_var1`
  level. Over the leakage window the outputs must then show the levels the
  two attribute values give their functions, as in the check before the
  tables. An initializing capture
  stores the bit, the clock returns and, for a requested active clock
  level, captures the same bit again. The data then takes its requested
  level. Each ramp ends at least `settle_ps` before the next
  starts. After `settle_ps` the cell rests for `leakage_rest_ps` (100 µs by
  default), and supply current is averaged over the latter half; the time
  step may grow to a thousandth of that rest. Over that same
  window, each output must stay at the rail its function predicts for
  the requested bit, within 5 % of the supply voltage. If the measurement
  fails, ngspice retries that state once with an extra `rest_ps` (2 ns by
  default) of settling time between ramps and before sampling. This gives a
  delayed internal clock more time to close before D changes. A second
  failure stops characterization. The rest is long because a node left
  between off transistors settles only as the inverse of the time since the
  last edge: nanoseconds after it, a transistor-level flip-flop can still
  draw hundreds of times its leakage
  ([SKY130 probe](probes/sky130/README.md)). The toggle decks of the energy
  tables rest for `rest_ps`. A
  `leakage_power` group per state holds that current times the supply
  under a `when` condition ANDing each input in pin order with the state
  variable or its inverse, e.g. `!CK&!D&!IQ` through `CK&D&IQ` for DFF,
  and `RN&!P&!IQ` through `RN&!P&IQ` with both pins inactive for a cell
  whose pin order is CK, D, RN, P. Each realizable combination selects
  exactly one group, and the largest value is the cell's
  `cell_leakage_power`.
- **Clock energy.** At every grid point there are four decks: a hold and
  a capture for each stored bit. Every output carries the table's load.
  A hold keeps data at the stored bit from the start. A capture steps data
  to the other bit a settled margin before the measured clock edge.
  The active and return ramps each use their own threshold window at the
  table's clock slew. The power decks use at least 2 ns for the settled
  margin so delayed charge returning to the supply is included in the
  energy. Chosen timing-search margins still follow `SetupHold`.
  Supply current is integrated from the start of the return ramp to the
  start of the next ramp, and from the start of the measured ramp to the
  end of the run. The energy of an edge is the charge times the supply,
  less the leakage of the physical state over the rest after its ramp,
  less C·V² for **each** loaded output that rises and zero for each that
  falls. This uses the same [`internal_energy`](src/lib.rs) calculation
  as a combinational arc, with no rest before the ramp.
- **The groups.** With reset released, the clock pin has two `internal_power` groups, one per
  stored bit (`when : "!IQ"` and `when : "IQ"`), containing both holding
  clock edges. They were measured with the asynchronous pins inactive, so
  with one the conditions require that too (`RN&!IQ`, `!P&IQ`), and with
  both, every pin (`RN&!P&!IQ`, `RN&!P&IQ`). While a clear or preset is asserted, the
  clock has a group per held data level and forced bit, with the charge of
  each clock edge measured under that combination of pin levels. The
  additional cell-wide capture energy, above the hold energy of the old
  bit, is divided equally among the output pins. Each output has one
  group without a `when`, holding its share on the rise and on the fall:
  the edge already tells the old bit, and a condition on it made OpenSTA
  weigh the bit twice and count half the energy of a toggling Q. Summing all
  selected output shares and the
  active clock group gives the capture energy once. A whole holding
  cycle uses both clock edges for the same state; a changing cycle uses
  the old state's active edge and output groups, then the new state's
  return edge. The two complementary conditions alone cover a released clock,
  including a held output with zero activity in OpenSTA's `report_power`.
  An extra unconditional mean would contribute a second clock cycle in
  that consumer. Tables use the `power_slew_load` grid. The multi-output
  energy allocation is calibrated with equal simultaneous loads; a
  two-dimensional Liberty table cannot describe arbitrary combinations
  of different output loads.
- **Assertions with the clock at rest and the other pin released.** An
  output that a clear or preset assertion switches has one more `internal_power` group per such pin, with that pin as its
  `related_pin` and no `when`, as the timing arc has none. It states the
  table of the output's edge alone: `fall_power` for an output that falls,
  such as Q on a clear, and `rise_power` for one that rises, such as QN on a
  clear. The index columns are the slew of the asserting pin and the load.
- **Their decks.** One deck per pin and grid point is the deck of the
  [assertion tables](#flip-flops) with every output loaded, the
  assertion at least 1 ns after the clock returned and at least 2 ns plus
  `settle_ps` of rest after its ramp. The supply is integrated from the
  start of the ramp to the end of the run. The energy is that charge times
  the supply, less the leakage of the asserted state over the rest, less
  C·V² for each output that rises and nothing for one that falls. It is
  divided equally among the output pins, so the groups of one pin sum to the
  energy of the event once. There is no hold baseline to subtract. As with
  the capture energy, the division assumes equal loads. The tests compare
  the sum with a hand-written deck for `DFFRN`, `DFFNP` and `DFFRP` at two
  slews and two loads; they agree within 0.01 fJ with ngspice 47 at 1.2 V
  and 25 °C (`cargo test -p chronos-char --test sequential_ngspice --
  --nocapture mos_reset_flip_flops_assert mos_flip_flop_with_clear`).
- **Consumers.** OpenSTA 3.1.0 also draws on these groups for ordinary
  clocked switching when the reset pin has nonzero switching activity, which
  `set_case_analysis` alone did not remove in our runs. See
  [the recorded readings](tests/data/opensta/README.md#assertion-energy-of-a-flip-flop).
- **Data, clear and preset edges.** An edge of one of these pins that
  leaves the stored bit and every output where they were has an
  `internal_power` group on the switching pin, with the pin as its own
  `related_pin`. The `when` names every other input in pin order and the
  stored bit (`!CK&RN&!IQ` on D, `!CK&!D&!IQ` on RN), so each covered edge
  selects exactly one group; `rise_power` and `fall_power` are the physical
  edges of the pin. The data moves from the level of the stored bit and
  back, with the clock at either level, with the asynchronous pins released
  and in each realizable asserted combination. A clear or preset pin asserts
  and releases, with the clock and data at either level, only where the
  asserted state is realizable with the same bit and every output at the
  same level: in a dual-control cell that includes an edge of one pin while
  the other holds the state both force. An edge that changes the bit or an
  output selects no such input group.
- **Their decks.** One deck per group and grid point brings the cell to the
  starting state as a resting-state deck does, moves the pin over a ramp of
  the table's slew, rests, and moves it back. Each rest is at least 2 ns of
  settled time plus `settle_ps`. Each output carries the table's load and
  must be within 5 % of its rail before the first edge and after each edge,
  and stay on its side of half the supply in between. The supply is
  integrated from each ramp's start to the next ramp's start or the end of
  the run; initialization is outside both windows. The energy is that charge
  times the supply less the leakage of the state the edge rests in, with no
  load deducted. It is signed: a rising D with the clock low reads about
  −4.5 fJ on `DFFRN` and the fall 18.9 fJ.
- **Conditional reset energy.** With the clock at its active level, or
  the other asynchronous pin held asserted at either clock level, the
  characterizer pulses each clear or preset in turn. A release that lets
  the other asserted pin drive an output has its own measured energy.
  Each output that switches gets a group related to the pulsed pin. Its
  `when` names the clock, data and other asynchronous pin in declaration
  order. The output edge selects the table. For example, on a rising-edge
  flip-flop with an active-low clear, Q's falling table under `CK&D`
  measures the clear asserting with clock and data high. The original
  clock-at-rest assertion group remains unconditional.
- **Allocation and scope.** Each pulse loads every output equally. Each
  edge's energy is the integral of supply current times voltage, corrected
  for the following state's leakage and C·V² per rising output. Only the
  outputs that switch share that energy, equally. The tables cover one
  moving input at a time. The single- and dual-control fixture tests compare
  the new output and clock entries with separate ngspice decks at each
  grid point (`mos_reset_flip_flops_assert_at_the_reported_delays` and
  `mos_flip_flop_with_clear_and_preset` in `sequential_ngspice`).


## Latches

A cell with a `latch` group is a level-sensitive latch with one enable and
one data input ([latch.lib](tests/data/latch.lib)). `enable` names the
enable and holds while the latch is open: `E` for a latch that is open
while E is high, `E'` or `!E` for one that is open while it is low.
`data_in` names the data. Every other pin is an output whose `function` is
the state or its inverse. The latch is open while the enable expression
holds and closed otherwise: the edge of the enable pin that closes it is
the closing edge, and the edge that opens it the opening edge. The latch
may name up to two asynchronous pins, a `clear` and a `preset`, under the
rules for a flip-flop's, `clear_preset_var1` and `clear_preset_var2`
included ([latch_reset.lib](tests/data/latch_reset.lib)). The simultaneous
assertion check exercises each output with the latch open and closed,
at both data levels. `enable_also`,
`power_down_function`, an `ff` group beside the `latch` group, further
inputs and timing groups in the skeleton are refused.

- **Data-to-output delay and transition** over data slew and output load:
  a combinational measurement with the enable held at the level that opens
  the latch and the asynchronous pins inactive, as for a combinational
  cell. The arc is `combinational`, `positive_unate` or `negative_unate` by
  the output's inversion, with the data as its related pin.
- **Enable-to-output delay and transition** over enable slew and output
  load: the capture deck of a flip-flop with the enable as its clock and
  the opening edge as the active edge. The initializing edge opens the
  latch to the first data level, the data changes to the other level with
  the enable's slew while the latch is closed, and the measured opening
  edge lets the new level through. The data then holds its level, since an
  open latch would follow it back. The arc is `rising_edge` or
  `falling_edge` by the opening edge, `non_unate`, with the enable as its
  related pin.
- **Assertion, recovery and removal** of each asynchronous pin, as a
  flip-flop's, with the enable in place of the clock: the assertion deck
  opens the latch on the initializing edge and closes it on the return, so
  the pin asserts on a closed latch; recovery and removal are measured
  against the **closing** edge, `recovery_rising` and `removal_rising` when
  the enable closes the latch on a rising edge, and so on, with the other
  pin inactive throughout.
- **Setup and hold** of each data edge over enable slew and data slew,
  against the **closing** edge: the same waveforms as a flip-flop's, with
  the closing edge as the clock's active edge, so the latch rests open at
  the first data level, the data moves at the margin from the closing edge
  and the latch stays closed after it. The groups sit on the data pin with
  the enable as their related pin: `setup_rising` and `hold_rising` when
  the enable closes the latch on a rising edge, `setup_falling` and
  `hold_falling` when it closes it on a falling one.

**Minimum enable pulse width.** An open pulse starts with the latch
closed and new D already settled. Q must start at the old rail and retain
the new bit after the pulse closes the latch. A closed pulse tests
isolation. The latch starts open with Q at the old bit. The leading edge
closes it and D changes once. D starts moving after the end of a full
closing ramp and its threshold crossing is at least the measured hold time
plus one resolution past the closing crossing. The trial uses the earliest
data crossing satisfying both conditions and keeps it fixed as the
reopening edge moves.

The isolation window starts with the data ramp. It ends at the later of
the end of that ramp and one open-latch delay plus one measured output
transition after the data crossing. Those readings come from the open
D-to-Q table at the same data edge, slew and load. Throughout the window
Q must stay below 5% of VDD when holding low or above 95% when holding high
(inclusive). Capacitive feedthrough beyond the old rail still holds the bit.
After reopening Q must settle within 5% of the new rail. This defines the closed
width for a specified data disturbance and observation time. Both starting
bits must pass the 5% rail test. The grid, waveform floor, bisection and
physical high/low table mapping are the same as for the flop clock.

**Setup and hold criterion.** A latch trial passes when the output ends within 5 % of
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
`latch` group as well as its timing groups: `enable` says which pin opens
it and on which edge, `data_in` which pin is the data, and the output's
`function` naming the state is what tells a tool the cell is a latch. The
data pin is an endpoint checked for setup and hold against the closing edge
of the enable, as before. The data-to-output arc is now crossed only when
the latch is open: data reaching the pin while the latch is shut waits for
the opening edge and launches there through the arc, and data reaching it
while the latch is open launches on arrival and borrows the time since the
opening edge from the logic behind the latch, after Sakallah, Mudge and
Olukotun (ICCAD 1990); the most a latch lends is its open time less its
setup time, and a report states what each latch lent and that limit. A path
through a latch is captured on the edge that follows from that latch, and
chains and loops of latches are timed by sweeping to a fixed point. The
arcs the characterizer writes are the ones this needs: the data-to-output
arc `combinational`, the enable-to-output arc on the opening edge, and the
checks on the closing edge. The [sta module documentation](../chronos/src/sta.rs)
states the model in full; [latches_sta.rs](../chronos-harness/tests/latches_sta.rs)
compares it with OpenSTA.

### Power of a latch

The power of a latch depends on its stored bit and on whether the latch is
open. The decks are a flip-flop's with the enable as their clock and its
opening edge as the active one; the asynchronous pins are inactive for
the hold and step decks and the data-to-output runs, and the input edges
that move no output have decks of their own.

- **Leakage.** Every realizable resting state has its own deck, as a
  flip-flop's has. With the reset pins inactive, the closed latch can
  store either bit at either data level (four states), and the open
  latch stores its data (two states). At either enable level, a single
  asserted pin forces its reset bit at both data levels. When both pins
  are asserted, `clear_preset_var1` gives the bit at both data levels.
  That is six states without a reset, ten with one pin and eighteen
  with both. The backend checks these rules before simulating a resting
  state. The `when` condition of each `leakage_power` group names each
  input in pin order and the bit, e.g. `!E&!D&!IQ` and `E&D&IQ` for
  LATH, and `!D&!RN&E&P&IQ` for LATLRP with both pins asserted. Each
  realizable combination selects exactly one group, and the largest value
  is the cell's `cell_leakage_power`.
- **Enable energy.** At every grid point a hold and a step run for each
  stored bit, as for a flip-flop, with every output loaded. The hold's
  data sits at the stored bit from the start: the initializing edge opens
  the latch onto it, the return closes it on it and the measured edge
  opens it again, the output keeping its level throughout. The step's data
  moves to the other bit a settled margin before the measured opening
  edge, which lets it through. The supply integral around the closing edge
  less the leakage of the closed rest, and around the opening edge less
  the leakage of the open rest, each with the data at the stored bit, give
  the two holding energies; the step's, less the hold's opening energy and
  C·V² for each rising output, the additional energy of an opening edge
  that changes the output. The rests follow the open or closed state, so
  the leakage subtracted is that of the state the latch rests in, which an
  open latch takes from its data.
- **The groups.** The enable pin has two `internal_power` groups, one per
  stored bit (`when : "!IQ"` and `when : "IQ"`, with the inactive
  asynchronous levels before them when the cell has such pins), besides
  the groups of an asserted clear or preset below, holding
  the opening edge in the table of its direction and the closing edge in
  the other: `rise_power` is the opening edge of a latch that opens while
  the enable is high and the closing edge of one that opens while it is
  low. Each
  output has one group related to the enable, without a `when`, with its
  equal share of the additional energy on each edge, as a flip-flop's
  outputs have. A holding cycle uses both edges of the stored bit's
  group; a cycle that captures uses the old bit's opening edge, the
  output groups, and the new bit's closing edge.
- **The data through the open latch.** Each output has one more group,
  related to the data pin and without a `when`, over data slew and load:
  its equal share of the internal energy of a data transition through the
  open latch. That energy is the supply energy of the whole cell with every
  output loaded, less the leakage energy of the open rests and C·V² for
  each output that rises, so the outputs' tables add up to it once. A latch
  with one output reads it from the runs of the data-to-output tables; one with
  several takes further runs, as those load one output. A pin held high for
  the run (the enable of a latch that opens high, an inactive active-low
  reset) has a source of its own, as in the resting decks, so neither the
  supply energy nor the leakage taken from it holds that pin's current. A consumer that
  knows when the latch is transparent adds, per data transition while it is
  open, the table of each output's edge.
- **Edges that move no output.** The data, clear and preset pins have
  `internal_power` groups with the pin as its own related pin, measured as
  a [flip-flop's](#clock-to-output-power) are: the pin leaves a resting
  state and returns, `rise_power` and `fall_power` are its physical edges,
  and the value is the signed supply integral less the leakage of the
  state the edge rests in, over slew by load, with no load deducted. A
  group exists only where the states on both sides are realizable with the
  same bit and output levels: the data against the closed latch with either
  bit, or against an asserted clear or preset with the enable open or
  closed; and an asynchronous pin asserting and releasing where the bit and
  outputs already have the state it forces, the other pin asserted
  included. The data of an open latch with the pins inactive switches the
  output, so it has no such group. The enable pin has such groups too for
  its edges while a clear or preset is asserted; they name the data, so no
  condition selects both one of these and a stored-bit group. Each `when`
  names every other input in pin order, then the bit, e.g. `!E&IQ` on D of
  LATH and `D&!RN&!IQ` on E of LATHR.
- **What OpenSTA 3.1.0 counts.** With the bit unknown, `report_power`
  gives a holding cycle the mean of the two stored bits' groups. For a
  switching latch output it reads both the enable-related and the
  data-related group, in a proportion that depends on the data's activity;
  these runs do not establish the weighting rule. With `Q` at zero activity
  the data's activity draws on the data pin's own groups, whose rise and
  fall nearly cancel in these latches. The record is in
  [tests/data/opensta/latch_power.txt](tests/data/opensta/latch_power.txt).
- **Without resting states.** A `Simulator` that does not implement
  `resting` gets a latch's timing tables with no leakage or power groups. A
  resting measurement that is implemented and fails is an error.
- **Clear and preset output edges.** The pulse and allocation follow the
  flip-flop rule above, with the physical enable level in the condition.
  An assertion can switch a closed or an open latch. Releasing the last
  asserted pin lets an open latch follow D again. With the other pin held,
  the declared both-asserted levels determine which outputs switch on
  assertion and release. The `mos_latches_with_reset_pins` test compares
  the tables for `LATHR` and `LATLRP` with hand-written decks.

Simultaneous input energy, direct minimum-period characterization, scan cells,
a latch the engine reads as transparent when
it has a `clear` or `preset` (its data-to-output arc is timed as
combinational), conditional timing groups, current-source models and a
capsaicin backend are outside this implementation.

## Reproduce the comparisons

For a comparison with the published Liberty of three SKY130 HD cells, opt-in
and outside CI, see [the SKY130 probe](probes/sky130/README.md). The
comparisons below use this repository's own decks.

Run the following from the workspace root.

```sh
cargo test -p chronos-char -- --nocapture
```

The arc and stand-in simulator tests run without ngspice, the power
arithmetic among them: a stand-in whose supply charge, rests and leakage
are known writes the groups the rules above give it. The [live
tests](tests/ngspice.rs) and the live flip-flop and latch tests print a
skip message if ngspice is absent, and fail instead when
`CHRONOS_REQUIRE_NGSPICE` is set, as it is in CI, which builds ngspice-47
from its release tarball. The flip-flop and latch power arithmetic is in
the stand-in tests: the energies of a rule known to the test, read back
group by group, each cycle summed once.

The [command tests](tests/cli.rs) check simulator process counts and worker
overlap and compare serial and parallel output byte for byte. With ngspice
installed they compare the inverter and flip-flop libraries at both corners
against direct `characterize_with_report` calls, then use each library to
time a design with `chronos report`.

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

**Three-state cells.** A [buffer and an inverter](tests/data/tristate.sp)
with the level-1 parameters, at 1.2 V and 25 °C over 4 and 16 ps by 1 and
8 fF. The [hand deck](tests/data/tristate.cir) checks the 16 ps, 8 fF
point of the buffer's data arc and of the enable and disable arcs of both
cells to 0.5 ps, and the buffer's released capacitance and one disabled
leakage state to 2 %. The test ([tristate.rs](tests/tristate.rs)) reads
the library back with `chronos::liberty`; with an OpenSTA executable it
also requires OpenSTA to read it without a warning or error.

**Clock and enable pulses.** On the level-1 MOS DFF, DFFN, LATH and LATL
fixtures at 1.2 V and 25 °C, the clock-slew grid is 8 and 32 ps, the D
slew is 8 ps and Q carries 2 fF. The input thresholds are 50%, the slew
window is 10–90%, and the search resolution is 1 ps. The independent
ngspice-47 decks check both data directions one resolution either side of
each of the 16 widths. The narrower pulse fails in at least one direction
and the wider passes in both. The table gives widths in ps, rounded to two decimals, from
an x86-64 run on an Intel Xeon Platinum 8488C.

| Cell | High, 8 ps slew | Low, 8 ps slew | High, 32 ps slew | Low, 32 ps slew |
| --- | ---: | ---: | ---: | ---: |
| DFF | 44.69 | 40.12 | 49.84 | 49.28 |
| DFFN | 31.48 | 49.77 | 42.48 | 60.04 |
| LATH | 24.88 | 31.99 | 34.55 | 39.65 |
| LATL | 46.72 | 31.48 | 52.68 | 44.75 |

```sh
CHRONOS_REQUIRE_NGSPICE=1 cargo test -p chronos-char --test sequential_ngspice mos_flip_flops_capture_at_the_reported_margins -- --nocapture
CHRONOS_REQUIRE_NGSPICE=1 cargo test -p chronos-char --test latch_ngspice mos_latches_time_as_characterized -- --nocapture
```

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
the cell, and of `clocked_on_also`. Its assertion switches every output to
the reset state after a delay and with a transition of their own, which the
test reads back from the file with the related pin, the sense and the tables
of the driven edge alone, and an output that does not switch, or stops short
of the reset level, is the typed `NoAssertion` error naming the cell, the
pin, the output and the edge. A design with each library is timed with
`chronos::sta`: the path from the pin to each output port takes the
assertion edge and the edge the arc drives, its output stage has the delay
of the arc's table at the transition of the pin and the 4 fF load of the
port under both analyses, and the transition at the output is the arc's own
under `Max`, where the stand-in makes it the largest, and the
clock-to-output arc's under `Min`. The [live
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
power below as well, including leakage at both reset levels. Their
stand-in tests check the decks, select the leakage groups and count runs.

**A flip-flop with both pins.** [flops_both.sp](tests/data/flops_both.sp)
has `DFFRP`: the reset flip-flop `DFFRN` with the preset transistors of
`DFFNP`, cleared while `RN` is low and preset while `P` is high, with `Q`
and `QN`. While both assert, each reset acts on the slave input node and
the preset's pull-down wins: the skeleton states `clear_preset_var1 : H`
and `clear_preset_var2 : L`. The stand-in tests cover both polarities, a
falling clock, the omitted, `N`, `T` and `X` values, the both-asserted
check against each output's function with the two values equal as well as
complementary, the twenty leakage conditions, clock energy under each
reset combination, and the STA paths and checks of each pin. The
[live test](tests/sequential_ngspice.rs) confirms every recovery and
removal point of each pin with hand-written decks, the other pin held
inactive, compares each assertion delay and transition of both pins on
both outputs with a deck of its own to 0.1 ps (the largest difference
measured is 0.010 ps), reads both pins asserted together through the
backend, times a design with the library through `chronos::sta`, and
refuses a skeleton stating the clear dominates with `Error::ResetLevels`.
The record for ngspice-47 on the same host:

| Pin | Constraint | Release edge | 8 ps slews | 32 ps slews |
|---|---|---|---:|---:|
| RN | recovery | rise | 47 ps | 59 ps |
| RN | removal | rise | −46 ps | −58 ps |
| P | recovery | fall | −1 ps | −15 ps |
| P | removal | fall | 2 ps | 17 ps |

`P` keeps sampling its data while it asserts, as `DFFNP` does. To
reproduce, with ngspice on `PATH`:

```sh
cargo test -p chronos-char --test sequential_ngspice mos_flip_flop_with_clear_and_preset -- --nocapture
```

**Flip-flop power.** The same fixtures, voltage, temperature, slew and
load grid, with `rest_ps` at 2 ns. The stand-in tests check the eight
leakage conditions of DFF and DFFN and the twelve of each reset cell.
They also check the physical clock levels, asymmetric slew windows,
related pins, both holding edges, and the sum over all outputs at each
grid point. The live test `resting_decks_drive_physical_clock_and_reset_levels`
uses voltage-controlled supply current probes in the MOS reset cells to
distinguish the requested physical levels. The independent
`asymmetric_clock_ramps_measure_their_own_supply_windows` test checks
the analytically known integral of a clock-dependent supply current over
10 ps and 20 ps ramps and the exact post-ramp rests.

The [live cycle test](tests/sequential_ngspice.rs) records the cell-wide
decks, independently derives the written powers, and checks the load
correction. At 8 ps a DFF rising capture draws 8.8008 fJ more at 8 fF
than at 2 fF, against 6 fF × 1.2² = 8.64 fJ. The internal energies are
10.6066 and 10.7674 fJ after the correction. With both outputs loaded,
a DFFN capture raising QN draws 9.0713 fJ more at 8 fF per pin than at
2 fF per pin, and its internal energies are 34.6441 and 35.0754 fJ.
The residual reflects load-dependent internal switching. A DFFN capture
raising Q at 8 ps and 2 fF on each output draws 41.1137 fJ in total;
its clock group and both output groups together account for 38.2337 fJ
after the rising load and the negligible resting leakage are deducted.

A hand-written deck integrates the raw supply energy over a full capture
and return cycle, with the same physical rest intervals and loads as
the measured windows. At 8 ps, the capture rests for 2155 ps and the
return for 2990 ps. At 32 ps they rest for 2170 and 2960 ps. The test
restores the leakage of each physical rest and the C·V² of each rising
load to the sum of the selected groups. It checks the capture alone
within 0.1 % and the cycle within 0.5 % of the raw integral. The latter
allows solver and residual history differences between a return after
a hold and after a change of state; the 2 ns settled margin lets that
delayed charge relax.

The following record is for ngspice-47 on an Intel Xeon Platinum 8488C
(x86-64 Linux), at 1.2 V and 25 °C, from

```sh
cargo test -p chronos-char --test sequential_ngspice mos_flip_flop_power_reads_back_and_a_cycle_matches_an_independent_deck -- --nocapture
```

| Cell | Captured IQ | Slew, load per output | Restored tables (fJ) | Raw integral (fJ) | Difference (fJ) |
|---|---:|---|---:|---:|---:|
| DFF | 1 | 8 ps, 2 fF | 36.9746 | 36.9745 | +0.0001 |
| DFF | 0 | 8 ps, 2 fF | 36.6311 | 36.6311 | +0.0000 |
| DFF | 1 | 8 ps, 8 fF | 45.7758 | 45.7758 | −0.0000 |
| DFF | 0 | 8 ps, 8 fF | 36.8136 | 36.8135 | +0.0001 |
| DFF | 1 | 32 ps, 2 fF | 35.6183 | 35.6184 | −0.0001 |
| DFF | 0 | 32 ps, 2 fF | 34.8521 | 34.8522 | −0.0001 |
| DFF | 1 | 32 ps, 8 fF | 44.4274 | 44.4274 | +0.0000 |
| DFF | 0 | 32 ps, 8 fF | 35.0047 | 35.0047 | −0.0000 |
| DFFN | 1 | 8 ps, 2 fF | 35.9850 | 35.9850 | +0.0000 |
| DFFN | 0 | 8 ps, 2 fF | 36.9488 | 36.9488 | −0.0000 |
| DFFN | 1 | 8 ps, 8 fF | 45.0516 | 45.0516 | −0.0000 |
| DFFN | 0 | 8 ps, 8 fF | 46.0201 | 46.0201 | −0.0000 |
| DFFN | 1 | 32 ps, 2 fF | 34.2566 | 34.2566 | −0.0000 |
| DFFN | 0 | 32 ps, 2 fF | 35.0383 | 35.0382 | +0.0001 |
| DFFN | 1 | 32 ps, 8 fF | 43.3047 | 43.3048 | −0.0000 |
| DFFN | 0 | 32 ps, 8 fF | 44.1092 | 44.1092 | −0.0000 |

When `OPENSTA_BIN` names a `sta` executable (or `sta` is on PATH),
the same test links a DFF with a 2 ns clock at 8 ps slew, 2 fF output
load, constant D and zero Q activity. Its sequential internal power
must be within the measured hold-cycle powers for the two stored
states, allowing 2 % for table evaluation and report precision.

The test also reports the same DFF with D and Q each making one
transition per clock at 50 % duty, and requires the clock groups' mean
plus one Q edge and one D edge per cycle, within 2 %.

**Flip-flop input edges.** The [waveform
test](tests/sequential_ngspice.rs) characterizes `DFFRN` and runs one
longer hand-written deck: D rises and falls, RN asserts and releases while
Q is low, D rises, CK captures it and CK returns, each edge followed by the
rest the characterization used (2150 ps after an input edge). It adds the
seven selected table entries, the leakage of each rest from the library's
own `leakage_power` groups and C·V² for the rising Q, and compares that sum
with the supply integral over the whole window, which must agree within
0.5 % (`WAVEFORM_TOLERANCE`). Recorded with ngspice-47 on an Intel Xeon
Platinum 8488C (x86-64 Linux), at 1.2 V and 25 °C, from

```sh
cargo test -p chronos-char --test sequential_ngspice input_edges_and_a_capture_match_an_independent_supply_integral -- --nocapture
```

| Slew, load | Window (ps) | Restored tables (fJ) | Raw integral (fJ) | Difference (fJ) |
|---|---:|---:|---:|---:|
| 8 ps, 2 fF | 15965 | 66.8399 | 66.8398 | +0.0001 |
| 8 ps, 8 fF | 15965 | 75.6619 | 75.6618 | +0.0001 |
| 32 ps, 2 fF | 16160 | 63.1282 | 63.1290 | −0.0008 |
| 32 ps, 8 fF | 16160 | 71.9496 | 71.9503 | −0.0007 |

With OpenSTA present the same test links `DFFRN` and fails on any error or
warning. With OpenSTA 3.1.0 we observed that an input-pin group counts as
the pin's transition density times the sum, over its groups, of the
probability of the `when` times the mean of `rise_power` and `fall_power`.
It takes the probability of the stored bit from the data pin's duty, not
from any activity set on Q, and treats it as independent of the clock and
data. An edge the conditions do not cover contributes nothing. The test
requires the data and clear contributions, each a difference of two
reports, to agree with that rule within 2 %.

**Assertion to output.** The same two cells and settings give each output
its arc from the assertion of the pin: `DFFRN` a `clear` arc to Q,
`positive_unate`, and `DFFNP` a `preset` arc to Q, `positive_unate`, and a
`clear` arc to QN, `negative_unate`. The [live
test](tests/sequential_ngspice.rs) compares the delay and the transition of
every output at all four corners of the grid with a hand-written deck of
its own: the clock captures at 100 ps and returns at 400 ps, the data sits
at the level opposite to the reset state, and the reset pin asserts with a
ramp centred on its 50 % crossing at 1000 ps, measured with `when` at the
same 50 % and 10–90 % thresholds on the same load. Each must agree within
0.1 ps (`ASSERTION_TOLERANCE_PS`). The largest difference measured is
0.028 ps. It also times a design with the library through `chronos::sta`
as the stand-in test does, where the arc's own transition is the worst at
QN under `Max` and at Q under `Min`, and refuses a skeleton whose `clear`
states the polarity opposite to its subcircuit with the measurement error
of the clock-to-output capture, so that no library is written. To
reproduce, with ngspice on `PATH`:

```sh
cargo test -p chronos-char --test sequential_ngspice mos_reset_flip_flops_assert -- --nocapture
```

The record for ngspice-47 on the same host, the characterizer's table and
the hand-written deck in ps:

| Cell | Arc | Slew (ps) | Load (fF) | Delay | Hand-written | Transition | Hand-written |
|---|---|---:|---:|---:|---:|---:|---:|
| DFFRN | clear, Q fall | 8 | 2 | 42.614 | 42.610 | 23.618 | 23.620 |
| DFFRN | clear, Q fall | 8 | 8 | 53.330 | 53.330 | 39.397 | 39.400 |
| DFFRN | clear, Q fall | 32 | 2 | 51.040 | 51.040 | 23.654 | 23.650 |
| DFFRN | clear, Q fall | 32 | 8 | 61.774 | 61.770 | 39.416 | 39.410 |
| DFFNP | preset, Q rise | 8 | 2 | 31.119 | 31.130 | 27.955 | 27.960 |
| DFFNP | preset, Q rise | 8 | 8 | 43.747 | 43.760 | 49.981 | 49.980 |
| DFFNP | preset, Q rise | 32 | 2 | 38.373 | 38.380 | 28.014 | 28.020 |
| DFFNP | preset, Q rise | 32 | 8 | 51.155 | 51.160 | 50.009 | 50.010 |
| DFFNP | clear, QN fall | 8 | 2 | 29.855 | 29.870 | 35.854 | 35.850 |
| DFFNP | clear, QN fall | 8 | 8 | 38.712 | 38.740 | 51.838 | 51.820 |
| DFFNP | clear, QN fall | 32 | 2 | 37.161 | 37.170 | 37.717 | 37.700 |
| DFFNP | clear, QN fall | 32 | 8 | 45.954 | 45.970 | 53.113 | 53.090 |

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

**Latch power.** The same fixtures, voltage, temperature, slew and load
grid, with `rest_ps` at 2 ns. The stand-in tests check the six, ten and
eighteen leakage conditions against the rule, each realizable state
selecting exactly one group and each unrealizable one none, both enable
edges for each stored bit with the inactive reset levels in their
conditions, the share of an opening edge that changes the output, the
data through the open latch with the leakage of its rests and its load
deducted, and every cycle summed once; a latch with two rising outputs
shows the loads deducted once each before the division. The live test
`mos_latch_power_reads_back_and_a_cycle_matches_an_independent_deck`
records every deck and checks each written value against the arithmetic
of the rule and each holding edge against a hand-written cycle deck of its
own (the largest difference over the thirty-two holding edges is 0.0001 fJ).
It also compares the sum of the data-related entries for each data edge
against a hand-written deck with every output loaded. For the load
correction, a rising opening edge of LATH at 8 ps draws 9.0725 fJ
more at 8 fF than at 2 fF, against 6 fF × 1.2² = 8.64 fJ, and one of
LATL 8.9873 fJ; the internal energies are 3.4514 and 3.8839 fJ for LATH
and 25.2497 and 25.5969 fJ for LATL. The additional energy of an opening
edge is a few femtojoules in LATH, so the load-dependent part of it
weighs more than in a flip-flop's capture. To reproduce, with ngspice on
`PATH`:

```sh
cargo test -p chronos-char --test latch_ngspice mos_latch_power_reads_back -- --nocapture
```

`mos_latch_input_edges_match_hand_written_decks` compares every entry of
the data, clear and preset groups, and of the enable's groups under an
asserted pin, for LATH, LATL, LATHR and LATLRP with a hand-written deck of
its own, built from the group's pin, `when` and edge, with its own
timeline and its own rest current. The test allows 0.05 fJ; with
ngspice-47 on the host named [below](#reproduce-the-comparisons), the
largest difference was 0.019 fJ. The reset latches' energies include
static current where the data drives against an asserted pin through the
open latch, which the leakage of the rest removes.

```sh
cargo test -p chronos-char --test latch_ngspice mos_latch_input_edges -- --nocapture
```

The energies written at 8 ps and 2 fF on every output, in fJ:

| Cell | Group | Rise | Fall |
|---|---|---:|---:|
| LATH | E, `!IQ` | 0.2482 (opening) | 14.4570 (closing) |
| LATH | E, `IQ` | −3.5478 (opening) | 15.1231 (closing) |
| LATH | D, `!E&!IQ` | −1.1530 | 1.1519 |
| LATH | D, `!E&IQ` | −1.1524 | 1.1528 |
| LATH | Q, related to E | 3.2032 | 24.4033 |
| LATH | Q, related to D | 7.0975 | 19.4050 |
| LATL | E, `!IQ` | −5.4696 (closing) | 20.2681 (opening) |
| LATL | E, `IQ` | −3.1249 (closing) | 17.8242 (opening) |
| LATL | D, `E&!IQ` | −0.4791 | 0.4781 |
| LATL | D, `E&IQ` | −0.4786 | 0.4789 |
| LATL | Q, related to E | 2.4908 | 11.7562 |
| LATL | Q, related to D | 2.7809 | 14.0445 |
| LATL | QN, related to E | 11.7562 | 2.4908 |
| LATL | QN, related to D | 14.0445 | 2.7809 |

A closing edge of LATL, which opens while E is low, returns charge to the
supply through the enable inverter and the feedback gate, and so does the
opening edge of LATH onto a high bit; the values are negative and written
as measured. At 8 ps and 2 fF, a falling D on LATL costs 28.0890 fJ,
split equally between Q falling and QN rising. The independent deck gives
28.0897 fJ. With `OPENSTA_BIN`
naming a `sta` executable, the same test links a LATH with a 2 ns clock
at 8 ps slew and 2 fF on Q and checks `report_power`. The
[recorded run](tests/data/opensta/latch_power.txt), on the library the
`characterize` example writes, reads 6.57023520e-6 W with D held and Q at
zero activity, within 0.002 % of the mean of the two holding cycles the
test's tables give, 7.35260453e-6 and 5.78766013e-6 W; with D making one
transition per cycle, 6.57020928e-6 W, as a rise and a fall on D of the
closed latch nearly return each other's energy. With the rise tables of
the D pin's groups multiplied by 1000 that run reads -1.37414681e-4 W, so
the groups are read. With Q making one transition per cycle, it reads
1.34613665e-5 W, within 0.1 % of the 1.34717364e-5 W that the
enable-related groups alone give; with D making one as well,
1.33985159e-5 W; and with Q's energies related to D multiplied by 100 (D at
no stated activity), 4.49608779e-5 W. The same record holds OpenSTA loading
the two latches with a reset pin without a warning.

**Latches with a reset pin.** The [latch_reset.sp](tests/data/latch_reset.sp)
cells take the reset transistors of the reset flip-flops on their storage
loop: `LATHR` is `LATH` cleared while `RN` is low, and `LATLRP` is `LATL`
cleared while `RN` is low and preset while `P` is high, where the preset
dominates (`clear_preset_var1 : H`, `clear_preset_var2 : L`). The stand-in
tests ([latch.rs](tests/latch.rs)) check the decks, the recovery and
removal values found on the thresholds, the assertion arcs and the
both-asserted check with the two values equal, and time a design with each
library through `chronos::sta`, which reports both checks on each pin and
a path from each pin through its assertion arcs. The [live
test](tests/latch_ngspice.rs) confirms every recovery and removal point of
each pin against the closing edge with hand-written decks, compares every
assertion delay and transition of both pins on both outputs with a deck
of its own (the largest difference measured is 0.045 ps), reads both pins
of `LATLRP` asserted together through the backend and refuses a skeleton
stating the clear dominates. The record for ngspice-47 on the same host:

| Cell | Pin | Constraint | Release edge | 8 ps slews | 32 ps slews |
|---|---|---|---|---:|---:|
| LATHR | RN | recovery | rise | 32 ps | 37 ps |
| LATHR | RN | removal | rise | −31 ps | −36 ps |
| LATLRP | RN | recovery | rise | 46 ps | 58 ps |
| LATLRP | RN | removal | rise | −45 ps | −57 ps |
| LATLRP | P | recovery | fall | −12 ps | −29 ps |
| LATLRP | P | removal | fall | 13 ps | 30 ps |

The `RN` of `LATLRP` reads as the `RN` of `DFFRN`: the latch is that
flip-flop's master stage with the same clear transistors. The live test
checks ten leakage groups for LATHR and eighteen for LATLRP. Each
realizable combination of enable, data, reset pins and stored bit
selects one group, including an open latch held at the bit forced by an
asserted pin at either data level. It also checks that the enable groups
specify the inactive reset levels (`RN&!IQ` for LATHR, `RN&!P&!IQ` for
LATLRP), and that each output has a group related to data and one related
to enable.

Every state of LATHR leaks through gmin alone, 8.7 to 14.5 pW. With both
pins of LATLRP asserted, its preset fights the inverter of the loop,
drawing 545.7 µW with the latch closed, 254.1 µW with it open at D high,
and 428.8 µW with it open at D low. The open, D-low state also draws
428.8 µW with only preset asserted. The other states draw 10.1 to 15.9 pW.
The largest reading, 545.7 µW, is the cell's `cell_leakage_power`.
To reproduce, with ngspice on `PATH`:

```sh
cargo test -p chronos-char --test latch_ngspice mos_latches_with_reset_pins -- --nocapture
```

OpenSTA 3.1.0 reads both new libraries, `DFFRP` and the two latches, with
no warning or error, links them, reports the recovery and removal checks
against the clock or the enable and the power of `DFFRP`; the output is in
[tests/data/opensta/registers.txt](tests/data/opensta/registers.txt). Its
`report_power` for a LATH is recorded in
[tests/data/opensta/latch_power.txt](tests/data/opensta/latch_power.txt).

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
