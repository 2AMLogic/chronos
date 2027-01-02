//! Static timing analysis of a netlist: what [`analyze`] computes from a
//! linked [`Netlist`] and a [`TimingConstraints`], what [`analyze_with_spef`]
//! computes when it is also given the extracted parasitics of a [`Spef`], and
//! what [`analyze_with_options`] computes under any [`WireModel`] and the
//! thresholds of any library. Each of them builds the
//! [`TimingGraph`] it walks from the netlist and constraints with [`build_with_case`].
//!
//! # The model
//!
//! A net bit is one lumped capacitance: the capacitance of the pins that load
//! it, the wire capacitance stated for it, and the pin load of an output port
//! it reaches. Its fanout is its number of load terminals, an output port
//! included. Net bits that continuous assignments join are one wire: each of
//! them states the capacitance and the fanout of all of them, and the delay
//! arcs of their driver are read at that load. Constant pin connections, net
//! bits tied to constants and the pins that these or `set_case_analysis` fix
//! through the logic ([`build_with_case`]) contribute neither arrivals nor
//! transitions, and still load their nets.
//!
//! The capacitance of a pin is that of the edge its net switches to: the
//! `rise_capacitance` of an input pin while the net rises and its
//! `fall_capacitance` while it falls, or its `capacitance` where it states
//! none for the edge. So a driver reads the tables of its rising output at one
//! load and those of its falling output at another, and a wire with
//! parasitics delays the two edges differently. The nominal load, which
//! [`TimingResult::loads`] states, is that of `capacitance`, or of the larger
//! of the other two where a pin states only those.
//! Without parasitics the edge from a net bit's driver to a
//! load passes the arrival and the slew on unchanged.
//!
//! # Extracted parasitics
//!
//! [`analyze_with_spef`] reads the wire of a net bit from its `*D_NET` block
//! in a SPEF file, where it has one. The `*CAP` records of a block are wire
//! capacitance: the capacitance of a pin comes from the library and the pin
//! load of an output port from the constraints, as for any other net bit, and
//! a block does not restate them. A coupling capacitor counts at its full
//! value, as if its other terminal were held still.
//!
//! Net bits that continuous assignments join are one wire, so one block
//! annotates it, under any of their names, with the loads of all of them.
//!
//! * The load on the driver of an annotated net bit is the sum of its `*CAP`
//!   records, the capacitance of the pins that load it and the pin load of
//!   an output port it reaches. A delay arc reads its tables at that load,
//!   as it does at a lumped one: the resistance of the wire hides none of it
//!   from the driver, except under [`WireModel::EffectiveCapacitance`],
//!   [`WireModel::EffectiveCapacitanceRamp`] and
//!   [`WireModel::EffectiveCapacitanceRampWire`].
//! * The wire from the driver to a load delays the edge, after the
//!   [`WireModel`] of the analysis, which
//!   [`analyze_with_options`] states and the other entry points leave at its
//!   default:
//!   * [`WireModel::Elmore`], the default, by the Elmore delay of the load:
//!     each resistor on the way from the driver adds its resistance times all
//!     the capacitance beyond it, the capacitance of the pins and of the port
//!     at their nodes included
//!     ([`Net::elmore_delays_from_ps`](crate::spef::Net::elmore_delays_from_ps)).
//!     The slew passes through the wire unchanged.
//!   * [`WireModel::TwoMoment`] by the two-moment estimate of the 50 % delay
//!     of the step response of the load
//!     ([`Net::two_moment_delays_ps`](crate::spef::Net::two_moment_delays_ps)).
//!     The slew at the load is the slew at the driver combined with the
//!     10–90 % transition of that response
//!     ([`combine_slews_ps`](crate::spef::combine_slews_ps)): a wire slows
//!     an edge down.
//!   * [`WireModel::TwoMomentRamp`] by the delay of the response of the load
//!     to a ramp of the slew at its driver, which also gives the slew at the
//!     load ([`TreeDelay::ramp_response`](crate::spef::TreeDelay::ramp_response)).
//!     The slew at a driver is the worst of its edge and analysis, as a delay
//!     arc reads it, not necessarily that of the path that gave the arrival.
//!   * [`WireModel::EffectiveCapacitance`] as under [`WireModel::Elmore`],
//!     and the driver's tables are read at an effective capacitance: the net
//!     is reduced to the pi model of its driving-point admittance
//!     ([`Net::driving_point_pi`](crate::spef::Net::driving_point_pi)), and
//!     the delay and the transition table of each arc are read at the lumped
//!     capacitance a step driver fitted to the delay table would see of
//!     it, found by iteration and below the total for the delay. A net
//!     without resistance gives the total, exactly. A driver whose table
//!     gives the model no answer, or an iteration that does not settle, is
//!     timed at the total. A negative or non-finite output slew also triggers
//!     this fallback. If the total-load lookup gives an invalid slew, the
//!     analysis returns [`StaError::InvalidTransition`] for the arc.
//!   * [`WireModel::EffectiveCapacitanceRamp`] the same, with the step
//!     replaced by a ramp fitted to the delay and transition tables of the
//!     arc at the effective loads, so that the driver switches with its own
//!     transition: the driver sees more of a resistive net than a step does.
//!     Where the transition table gives no ramp longer than a step, or the
//!     arc states none, the source is a step. The failure policy is that of
//!     the step source.
//!   * [`WireModel::EffectiveCapacitanceRampWire`] reads the driver as
//!     [`WireModel::EffectiveCapacitanceRamp`] does and times the wire as
//!     [`WireModel::TwoMomentRamp`] does: the edge at the root of the wire
//!     is the slew the fitted model states at the driver, the transition
//!     table at its effective load, as a linear edge. Where the solve falls
//!     back to the total capacitance the net is timed as under
//!     [`WireModel::TwoMomentRamp`].
//! * An ideal clock ignores the wire of its network, its delay and its
//!   effect on the slew alike, as it ignores the delay of the cells in it. A
//!   propagated clock is delayed and slowed down by the wires on the way to
//!   a clock pin, which moves the launch and the capture alike.
//!
//! A net bit without a block keeps the lumped model above. A net bit with
//! both a block and a wire capacitance in the constraints is refused, so
//! that no wire is counted twice, and so is a block that does not fit the
//! netlist: an [`AnnotationError`] names it.
//!
//! Whatever load the tables of a driver are read at, the result states the
//! nominal total capacitance of every net bit ([`TimingResult::loads`]), and
//! for every reported pin that drives one ([`PathPoint::cap`]) the total of
//! the edge the path takes there.
//!
//! The connections of a block must be the terminals the netlist ties to the
//! net bit, each once: its driver (if any) and its loads. Its resistors must
//! form a connected tree over the local nodes, even on an undriven net.
//! The capacitance each load terminal adds at its node, that of a library
//! pin or the pin load of an output port, must be finite and not negative:
//! a negative one could have a load switch before its driver, so the block
//! is refused. Only a driven tree contributes wire delays. The netlist
//! identifies the driver. The analysis ignores the connection direction, its
//! `*L` load (Liberty supplies the pin capacitance), its `*S` slew, and the
//! total on the `*D_NET` line.
//!
//! A name of the file is read with the delimiters of its header, after the
//! name map is expanded. A backslash makes the character after it a
//! character of the name, whatever it is. A net is named as the netlist
//! spells the net bit: a name that ends in an index between the bus
//! delimiters of the header, such as `data[3]`, is that bit of a bus, and
//! any other name is a scalar net. A `*P` connection names a port the same
//! way. A `*I` connection is an instance and a pin either side of its last
//! pin delimiter, and a pin that is a member of a bus is named with its
//! index between the bus delimiters. In a netlist linked from one module
//! the hierarchy divider separates nothing: it is a character of the name
//! like any other, and `blk/u1:A` is the pin `A` of the instance the
//! netlist spells `\blk/u1`. In one that
//! [`link_design`](crate::netlist::link_design) made of several modules, the
//! divider of the header, where no backslash escapes it, stands between the
//! levels of a path: `u_sub/n` is the net `n` and `u_sub/u1:A` a pin of the
//! instance `u1` of the module instance `u_sub`. A wire that crosses a
//! module boundary is found by any of its names, where OpenSTA 3.1.0 takes
//! the one of the upper module alone.
//!
//! # Slews and the thresholds of the library
//!
//! The analysis carries a slew as the library states it. A transition read
//! from a `rise_transition` or `fall_transition` table is the time the edge
//! takes between the thresholds of the library
//! ([`SlewThresholds`](crate::liberty::SlewThresholds)), and a slew indexes
//! the `input_net_transition` axis of a table and the transition axes of a
//! check as it is. The transition of an [`InputConstraint`] is taken to be
//! measured between the same thresholds: it has no library of its own, and
//! the cells it reaches have no other. So a report states slews as the
//! library does, whatever the wire model.
//!
//! The step response of a wire is known at 10–90 %. A library that states a
//! `slew_derate_from_library` other than 1.0 has normalized its slews, so
//! that a table value is a 10–90 % transition, and nothing is converted.
//! Otherwise, under [`WireModel::TwoMoment`], the slew at the driver is put
//! on those thresholds before the two are combined, and the result is put
//! back: by 1 for the default thresholds and, for others, by
//! `ln 9 / |ln(a / b)|`, the ratio of the times the step response of one RC
//! section takes between the two pairs (`a` and `b`: the distances from the
//! level the edge ends at, at the library's thresholds). That response is
//! the one the two-moment slew is exact for. It is a model: the response of
//! a wire to a ramp, and the output of a cell, have tails it has not, and a
//! linear ramp would give another ratio, `80 / (upper − lower)`.
//!
//! Under [`WireModel::TwoMomentRamp`] nothing goes through 10–90 %. A slew
//! `s` at a driver is a linear edge that takes `s · derate · 100 /
//! |upper − lower|` over the whole swing, and the slew at a load is the time
//! its response takes between the same two thresholds, divided by the derate,
//! so that a slow edge arrives with the slew it left with. Behind a step it is
//! `σ · |ln(a / b)| / derate`, which equals the `ln 9 · σ` of
//! [`WireModel::TwoMoment`] where the derate is the one of an RC step
//! response or the thresholds are the default 10–90 % without one.
//!
//! The delay of an edge is whatever the library and the wire model state,
//! and the two-moment delay is the time between the 50 % crossings of a step
//! response. A library whose delay thresholds are not 50 % is analyzed as if
//! they were.
//!
//! # Driving cells
//!
//! A `set_driving_cell` on an input port states that a Liberty cell outside
//! the block drives it ([`InputConstraint::driving_cell`]). Where the port
//! has a driving cell for an edge under an analysis, the analysis reads the
//! delay and the transition of the cell's arc, from the input pin its
//! `from_pin` names to its output pin, as OpenSTA 3.1.0 does; where it has
//! none, it reads the transition of the constraint and adds no delay. Four
//! rules say how:
//!
//! * The load is that of the port's net bit: the capacitance of the pins
//!   that load it, its wire capacitance from `set_load` and from a SPEF file,
//!   read per edge as for any driver ([the model](self#the-model)), and
//!   under the effective-capacitance wire models at the effective
//!   capacitance, as for any driver.
//! * The transition at the input pin is the one the command states for the
//!   input edge that the sense of the arc launches the output edge with: the
//!   same edge for a `positive_unate` arc, the other one for a
//!   `negative_unate` or a `non_unate` arc. An arc that states no sense
//!   takes it from the `function` of its pin where that is the related pin
//!   alone, and turns the edge over otherwise. OpenSTA 3.1.0 reads the
//!   function of every arc that states no sense, so the two differ on an
//!   arc of several inputs whose function rises with its related pin.
//!   For a three-state control pin the last control group supplies the
//!   tables. A positive sense uses the rising input slew for either output
//!   edge, and a negative or non-unate sense uses the falling input slew.
//! * The transition at the port is that of the arc's transition table. The
//!   delay the arrival pays is what the load adds to the arc's delay table,
//!   its value at the load less its value at no load, so that the intrinsic
//!   delay of the cell stays out of the arrival.
//! * A propagated clock pays both, as any data path does, and its network
//!   carries them to the clock pins. An ideal clock keeps the time and the
//!   transition of its source edge, as it keeps the transition of the
//!   port's constraint out; a path that takes the clock as data pays the
//!   cell.
//!
//! The first point of a reported path states the delay of the driving cell
//! ([`PathPoint::delay`]). The cell may be one no instance names: it is read
//! from the library the netlist was linked against
//! ([`Netlist::library`](crate::netlist::Netlist::library)). A cell, a pin
//! or an arc that library does not have is a [`StaError::DrivingCell`] in
//! constraints built in Rust; the SDC reader refuses each at its command.
//!
//! Timing starts at an input port with an [`InputConstraint`] and at each
//! clock source port, where every edge of the clock's waveform arrives: with
//! the transition [`Clock::transition`] states for an ideal clock, zero unless
//! `set_clock_transition` states one, and with the transition of the port's
//! constraint, or of its driving cell, for a propagated clock. A clock timed
//! as data takes the latter either way. An input delay
//! there that names another clock also launches data from the port, counted
//! from that clock like any input delay, and leaves the clock's waveform
//! where it is; one that names the port's own clock launches nothing more, and
//! the SDC model ignores such a command on a port that has a delay against
//! another reference, so that it replaces none. A delay arc reads its
//! delay and its output transition from its tables, at the transition on its
//! related pin and the capacitance of the net that the pin it sits on drives.
//! Which input edges give which output edge follows the arc's `timing_sense`;
//! an ordinary delay arc with no sense is read as `non_unate`. A three-state
//! control arc can derive its sense from the high-impedance condition.
//! The clock-to-output arc of
//! a register, `rising_edge` or `falling_edge`, is a delay arc of the same
//! kind that the rising, or the falling, edge at the clock pin alone launches.
//! So is the `clear` or `preset` arc of a register, unless
//! [`AnalysisOptions::clear_preset_arcs`] leaves it out; the
//! [section below](#clear-and-preset-arcs) says which edges it carries.
//!
//! For each edge, a vertex keeps the earliest or latest arrival with its
//! predecessor and the smallest or largest transition, respectively. These
//! extrema are chosen independently. Each clock source edge keeps its own
//! arrival and transition for register clock pins. When timed as data, it
//! shares the data transition at a pin, including across exception states.
//! On equal arrivals within a state the last candidate wins, visiting fan-in
//! edges by index and the falling input edge before the rising one. A data
//! arrival is kept apart from another by the selectors the exceptions have
//! matched, by its launch phase, and, where the [clock reconvergence
//! pessimism](#clock-reconvergence-pessimism) can differ between them, by
//! the launching pin and the clock waveform that reached it.
//!
//! An endpoint is an output port with an [`OutputConstraint`] or a path
//! delay bound, or a pin with a setup, hold, recovery or removal check.
//! A check pairs the edge the path counts from, the launch edge, with an
//! edge of the capture clock. The two clocks need not share a period: over
//! their common period, the least time in which both repeat, setup and
//! recovery pair each launch edge with the first capture edge strictly
//! after it and keep the pair the closest, and hold and removal pair each
//! capture edge with the first launch edge at or after it and keep the pair
//! the closest. So a 60 ps clock launching into a 100 ps clock is captured
//! 20 ps after its edge at 180 ps, and holds against the edge at 0 ps, as
//! OpenSTA does; a clock of one period captures on the first edge after the
//! launch and holds on the edge of the capture's own cycle, as before.
//! The common period spans at most 1000 cycles of either clock; two clocks
//! with none within that, say of 1 ps and of π ps, are a
//! [`StaError::NoCommonPeriod`] naming the path, never a guess; waveforms so
//! far out that an `f64` cannot tell their edges apart are a
//! [`StaError::UnresolvedEdges`]. The edge
//! pairs depend on waveform phase, before network latency, and every edge
//! keeps the place in the cycle the waveform gives it: a clock of waveform
//! `{50 90}` rises at 50 ps and falls at 90 ps of every period, so a path
//! launched by a `{0 40}` clock is captured at 50 ps, not at the time zero
//! of its own clock. A physical capture uses the clock arrival at the
//! related pin under the opposite analysis. I/O delays count from the selected
//! edge of their clock with its reference latency, whatever the period of
//! that clock beside the one at the other end of the path. An explicit
//! input arrival without a named clock uses cycle zero for hold and cycle
//! one for setup at the endpoint.
//! The [`Adjustment`]s turn the capture time into the required time: the
//! external delay, a setup time and a recovery time come off it, a hold time
//! and a removal time add to it, and a check between two registers is given
//! the clock reconvergence pessimism of its clock paths back, as is an
//! output delay that counts from a propagated generated clock, where a
//! register launches the output, and a check on a path an input delay
//! launches from one
//! ([#Clock reconvergence pessimism](#clock-reconvergence-pessimism)). A
//! setup check and a recovery check are timed
//! under `Max`, a hold check and a removal check under `Min`. The clock edge
//! a check captures on is the one its `timing_type` names: the rising edge
//! at the related pin for a `*_rising` type, the falling one for a
//! `*_falling` type.
//!
//! # Three-state control and non-sequential checks
//!
//! A `three_state_enable` or `three_state_disable` arc can produce both
//! output transitions. A positive sense launches both from a rising control
//! edge, a negative sense from a falling edge, and a non-unate sense from
//! either edge. With no explicit sense, the `three_state` expression selects
//! the input edge that clears the high-impedance condition for enable or
//! sets it for disable. Without either attribute both input edges can launch.
//! A clock can traverse the control arc as data. Its waveform propagates
//! through the buffer's data arc only.
//!
//! A `non_seq_setup_rising` or `non_seq_hold_rising` check times the data
//! edges with constraint tables against a rising clock edge on the related
//! pin. With no such clock it contributes no check. As in OpenSTA 3.1.0,
//! the capture reference starts at zero plus clock latency for both checks.
//! The launch keeps its phase and an explicit multicycle exception moves
//! the capture reference by its usual offset.
//!
//! # Clear and preset arcs
//!
//! A `timing` group of `timing_type : clear` or `preset` is a delay arc from
//! the clear or the preset pin of a register to the output it sits on. A
//! `clear` arc drives that output low and a `preset` arc high, so the arc
//! gives one output edge alone: a falling one for `clear`, a rising one for
//! `preset`, whichever tables it states. Which edges of its related pin
//! launch that edge follows the arc's `timing_sense`, as for any other arc: a
//! `positive_unate` clear arc from an active-low reset pin carries the
//! falling edge of the pin alone, a `negative_unate` one the rising edge
//! alone, and an arc that states no sense both. The arc's `cell_fall` and
//! `fall_transition` tables, or `cell_rise` and `rise_transition`, are read
//! at the transition at the clear or preset pin and the load of the net the
//! output drives, as any delay arc's are; a wire with extracted parasitics
//! delays the edge on either side of it as it does any other, and the
//! exceptions of the constraints match the path by the pins it passes
//! through, the reset or set pin included.
//!
//! A path through the arc starts wherever the clear or preset pin is driven
//! from, at an input port or a register, and the pin's own recovery and
//! removal checks are timed as before: the pin is both an endpoint and a pin
//! the path goes on through, so its slack is the lesser of the two. The arc
//! states its falling delay alone in the [`Annotations`] under `clear`, its
//! rising delay alone under `preset`; the other edge is left empty.
//!
//! The arc needs the tables of the edge it drives: a path that reaches a
//! `clear` arc with no `cell_fall` or no `fall_transition` table is a
//! [`StaError::MissingTable`], never a path silently left out, and the same
//! for a `preset` arc and its rising tables. A `clear` arc that states its
//! rising tables too is timed through the falling edge alone; a `preset` arc
//! through the rising edge alone. Since the arc joins the output of a
//! register to a pin of its own cell, it can close a loop the rest of the
//! graph leaves open: a reset pin fed from logic that the register's own
//! output drives is a [`StaError::Graph`] naming the loop. With
//! [`AnalysisOptions::clear_preset_arcs`] off, the arcs are left out of the
//! graph altogether: no path goes through them, their tables are never read,
//! and such a netlist analyzes as it did before the arcs were read, which is
//! also what OpenSTA reports by default.
//!
//! `rise_constraint` and `fall_constraint` are read at the transition of the
//! clock edge and that of the data edge. The check with the least slack
//! across the data and capture edges is reported. A sequential setup or hold
//! check needs a table for each data edge. A recovery or removal check constrains one edge of its pin,
//! the one that ends or begins the reset, and a cell states its table alone:
//! a data edge without a table has no check, and that is not an error.
//!
//! An ideal clock carries the time and transition of the source edge
//! unchanged to register clock pins even when an arc inverts its polarity.
//! When the same signal reaches a data endpoint, it pays the physical wire
//! and cell delays along that path. A propagated clock
//! travels through its network, which delays its edges and degrades their
//! transitions.
//!
//! The slack of a path is its arrival less its required time under `Min` and
//! the reverse under `Max`, so that a negative slack fails under both. A path
//! a register launches lists the pins of its clock network first, from the
//! clock's source port, and starts at the register. A check reports the
//! capture clock network at the time of its selected edge.
//!
//! # Minimum pulse width and minimum period
//!
//! A pin of an instance may state the least time it has to stay high or low
//! and the least clock period it works at. [`TimingResult::clock_limits`]
//! checks them at every such pin a clock reaches, whatever else the pin is:
//! a register clock, a latch enable or a pin of a combinational cell.
//!
//! The limits are read from these forms (Liberty Reference Manual):
//!
//! | Form | Limit |
//! |---|---|
//! | pin attributes `min_pulse_width_high`, `min_pulse_width_low` | high, low pulse |
//! | pin attribute `min_period` | period |
//! | pin group `min_pulse_width`: `constraint_high`, `constraint_low` | high, low pulse |
//! | pin group `minimum_period`: `constraint` | period |
//! | timing group `min_pulse_width`: `rise_constraint`, `fall_constraint` | high, low pulse |
//! | timing group `minimum_period`: `rise_constraint`, `fall_constraint` | period |
//!
//! Where a pin states a limit in several forms, the largest applies, except
//! that a `minimum_period` group supersedes the `min_period` attribute, as
//! the manual says. A `when` condition is not evaluated: a conditional limit
//! applies always, so the largest over all conditions does. A table of a
//! timing group is read at the slew of the edge that opens the pulse, along
//! `related_pin_transition` or `constrained_pin_transition`, which both name
//! the pin itself; a `minimum_period` table at the late slew of each edge
//! from each edge of the clock's source, the largest requirement applying.
//! These are not supported, and the first two are listed as unchecked: a
//! table along any other variable; a timing group whose `related_pin` is
//! another pin; the `k_factor` scaling of the limits; and library-wide or
//! `operating_conditions` scaling of them.
//!
//! [`TimingConstraints::min_pulse_widths`], what SDC `set_min_pulse_width`
//! states, applies at the clock pins of sequential cells and the enables of
//! latches alone, whether or not the library states a limit there. Those are
//! the input pins that clocked timing groups count from, that the
//! `clocked_on` of an `ff` group or the `enable` of a `latch` group names,
//! directly or through the `function`s of internal pins, or that are declared
//! `clock : true` and have no enabled combinational arc counting from them (as
//! the input of a clock buffer has; `set_disable_timing` of the arc, by its
//! pins or with its instance, leaves the pin declared); and no pin of an integrated clock gate. For each
//! clock that reaches such a pin, and for the high and the low pulse
//! separately, the width is the first that is stated of: the pin's, its
//! instance's, the clock's, the design's and the library's. It replaces the
//! library's even where it is smaller. OpenSTA 3.1.0 differs where the most
//! specific scope states one level only: it takes the library's limit for the
//! other level, without looking at the scopes below.
//!
//! The width of a high pulse runs from the latest rising edge at the pin to
//! the earliest falling edge that the next edge of the clock's source gives,
//! a low pulse the other way round, from the arrivals of the clock at the
//! pin: the delays of its network, its source latency and, for an ideal
//! clock, its network latency in place of the network's delays. A network
//! that inverts the clock gives the high pulse at the pin the low phase of
//! the waveform. The minimum period is compared with the period of the clock.
//! A waveform whose two edges fall at the same point of the period has no
//! pulse to measure: its width limits are listed as unchecked.
//! Clock uncertainty and timing exceptions do not apply. Under
//! [`AnalysisOptions::clock_reconvergence`] the [clock reconvergence
//! pessimism](#clock-reconvergence-pessimism) of a propagated clock is added
//! to a width: the two edges' paths share the pin itself, so the credit is
//! the lesser of what the late and the early arrival of either edge differ
//! by there. A limit that no clock can be checked against is in
//! [`ClockLimits::unchecked`], never among the checks.
//!
//! # Latches and time borrowing
//!
//! A cell with a `latch` group is a transparent latch, which the graph reads
//! from its `enable` and `data_in` pins and the edge of the enable that
//! opens it ([`LatchPins`](crate::graph::LatchPins)). Its data pin is an
//! endpoint with a setup and a hold check against the *closing* edge of the
//! enable, as for a flip-flop, and its data-to-output arc is a delay arc
//! the data crosses when the latch is open: the model of Sakallah, Mudge and
//! Olukotun (K. A. Sakallah, T. N. Mudge and O. O. Olukotun, "Analysis and
//! design of latch-controlled synchronous digital circuits", ICCAD 1990).
//! The enable-to-output arc launches from the opening edge, as a clock.
//!
//! Data that reaches the data pin while the latch is shut waits for the
//! opening edge and launches there; data that reaches it while the latch is
//! open launches on arrival and *borrows* from the logic behind the latch
//! the time since the opening edge. Nothing appears at the output before
//! the launch from the opening edge. The data must reach the pin before the
//! closing edge less the setup time and the setup uncertainty. The analysis
//! applies the [reconvergence credit](#clock-reconvergence-pessimism) to
//! each edge separately. Borrowing starts at the credited opening and its
//! limit is the time until the credited closing less both margins. A
//! [`LatchBorrow`] on a [`Path`] states what each latch lent and the limit.
//! Under `Max` a path that ends at the data pin of a latch states the
//! borrow there last, after the latches it went through; a hold path states
//! none. The path beyond a latch is captured on the edge that follows from
//! that latch, not from the launch further back: its arrival times count
//! from the opening edge the data left on, and a reported path shifts the
//! pins before each latch by the whole periods that puts between them.
//!
//! A latch is timed within one period. The data at its pin must count from
//! a clock of the period of the one that enables the latch, or from no
//! clock: data from a clock of another period, at the data pin or on its
//! way through, is a [`StaError::LatchClockPeriod`], which names the latch
//! and the two clocks. What the data waits for and what it borrows are
//! counted in the cycles of one waveform, and two waveforms of two periods
//! have no such cycles.
//!
//! A chain of latches is swept once. A loop of latches has no order to
//! sweep once, as a loop of flip-flops has none either, since the data a
//! latch launches may depend on what reached its data pin a turn of the
//! loop before; the graph levels such a loop with the data-to-output arcs
//! left out of the ordering, and the analysis sweeps it again until a sweep
//! changes no arrival (T. G. Szymanski and N. Shenoy, "Verification of clock
//! schedules", ICCAD 1992), at most [`AnalysisOptions::max_latch_passes`]
//! times, and returns a [`StaError::UnsettledLatchLoop`] where the arrivals
//! still change: a loop whose latches borrow from each other with no fixed
//! schedule has none to be timed against. A loop through delay arcs alone,
//! with no latch in it, is a [`StaError::Graph`] naming it. A reported path
//! around a loop starts at the data pin of the first latch it went through,
//! counting back from its endpoint, so that it is not walked round.
//!
//! A latch the graph does not read, a cell whose `latch` group states a
//! `clear`, a `preset` or an `enable_also`, or an `enable` or `data_in` that
//! names more than one pin, keeps its arcs as it states them: its
//! data-to-output arc is a combinational arc, and a loop through it is a
//! [`StaError::Graph`]. OpenSTA states the required time at the data pin of
//! a latch as the opening edge plus the time borrowed, where the analysis
//! states the closing edge less the setup time; the two slacks differ by the
//! limit less the borrowed time, and `chronos-harness/tests/latches_sta.rs`
//! checks that relation against the oracle.
//!
//! # Clock gating
//!
//! A gate with two input pins gates a clock when a clock arrives at one
//! input, none at the other, the enable, and its output goes on to the clock
//! pin of a sequential cell or the source of a generated clock. The enable
//! gets a setup check ([`CheckKind::GatingSetup`], under [`Analysis::Max`])
//! and a hold check ([`CheckKind::GatingHold`], under [`Analysis::Min`])
//! against the clock at the other input. An AND or a NAND checks setup
//! against the rise of the clock there and hold against its fall, an OR or a
//! NOR the other way round, as the output function says. Setup is against the
//! next such edge after the launch. Hold covers the entire level during
//! which the enable can affect the output. A launch at the opening edge or
//! inside that level must hold past its closing edge, even when the level
//! spans the cycle boundary. A fall of the source waveform ends its high
//! level and a rise ends its low level, including when an inverter swaps
//! those edges on the way to the gate. A waveform that falls a whole
//! period after it rises is high for that period. Each output that
//! feeds clocking contributes its checks, and each analysis reports the
//! least slack at the enable. An output with a missing or ambiguous function
//! puts the gate in [`TimingResult::unchecked_gates`] unless
//! `set_clock_gating_check -high` or `-low` names the level. Outputs whose
//! levels are known still contribute checks. A gate whose output is data
//! alone, and one whose enable is constant or itself clocked, has no check.
//!
//! The margins come from [`TimingConstraints::clock_gating`], by check and by
//! the transition of the enable, from the first of these that states one: the
//! enable pin, the instance, the clock input pin, the capturing clock and the
//! design; otherwise zero. The level a `-high` or `-low` states is read from
//! the enable pin, the instance or the clock pin in that order, apart from
//! the margins: a margin stated on a pin does not undo the level stated on its
//! instance, as it does in OpenSTA 3.1.0. A setup margin is an
//! [`Adjustment::GatingSetup`], a hold margin an [`Adjustment::GatingHold`].
//! The checks otherwise take uncertainty, reconvergence credit and timing
//! exceptions as any check does, apart from a path delay bound. One that
//! applies takes the place of the inferred check: the path ends at the enable
//! with no [`Path::check`] and no capture clock, and the bound alone is its
//! required time. A false path to the capture clock cannot suppress such
//! a bound on the data path. The corner summary still counts its slack
//! under the kind of check it replaces.
//!
//! A latch-based integrated clock gate, a cell whose
//! `clock_gating_integrated_cell` begins with `latch`, gets no inferred pair.
//! The `setup_*` and `hold_*` groups of its `clock_gate_enable_pin` or
//! `clock_gate_test_pin` are timed as the library states them, against the
//! clock edge and with the table of the data transition, and are of the two
//! gating kinds. `set_clock_gating_check` does not apply to them.
//!
//! # The slack at a pin
//!
//! The result also states the least slack over the timed paths through each
//! pin ([`TimingResult::slacks`]), which is what tells how critical a net
//! is, including a net that is on no reported worst path. The paths through
//! a pin end at the endpoints behind it, each against the required time
//! the exceptions give its own state. A backward pass gives every arrival
//! its required time: at an endpoint, the tightest over the captures and
//! checks that time it; at any other pin, the tightest over the edges that
//! carry it on, of the required time of the state it gives at the next pin
//! less the delay the edge adds, read as the sweep read it. The slack of
//! an arrival against that time is the least over the paths through the pin
//! in its state, since the sweep kept the worst of the arrivals that share
//! it; a pin keeps the least over its arrivals. Slack from a register's
//! data path stops at its launching clock pin. A clock signal that itself
//! reaches a timed endpoint carries that endpoint's slack back to its source.
//! A pin with a check states the lesser of its check and the paths that go
//! on through its cell. The result states the largest slew at each pin
//! ([`TimingResult::slews`]) and the load of each net bit
//! ([`TimingResult::loads`]) as well.
//!
//! The result also holds what a back-annotation states ([`Annotations`]):
//! the delay of every cell arc and wire and the value of every check that an
//! arrival reaches, under both analyses. [`sdf::write`](crate::sdf::write)
//! writes them as an SDF file.
//!
//! Without delay bounds, a sequential check whose clock pin no clock reaches returns
//! [`StaError::NoCaptureClock`].
//!
//! # Clock groups and uncertainty between clocks
//!
//! No setup, hold, recovery, removal or output check is made between two
//! clocks that [`TimingConstraints::clock_groups`] separates, in either
//! direction, whatever their periods: two clocks with no common period are no
//! error across groups. The launch clock of a path is that of the register,
//! of the input delay, of the enable of a latch it passed, or of the clock
//! itself where its waveform is timed as data. The groups cut checks, not
//! the circuit: data from another group still passes a transparent latch, as
//! in OpenSTA 3.1.0, and counts from the enable from there on. Between clocks
//! of two periods it stops at the latch instead, which cannot time it. An
//! exception does not bring a suppressed check back: OpenSTA 3.1.0 agrees at a pin with checks, but still
//! times a `set_max_delay` across groups at an output port, which this
//! analysis does not.
//!
//! [`TimingConstraints::interclock_uncertainty`] states margins for one
//! launch and one capture clock, by the edge of each. A margin replaces the
//! capture clock's uncertainty, and that of its source port, under the
//! analyses it states, including with an explicit zero. Elsewhere the
//! ordinary margins stay. The edges are those of the waveforms: an inverter
//! on a clock network does not change which one launches or captures. An
//! input or output delay has the edge of its reference. At a latch the setup
//! check pays the margin to the edge that opens it, which takes the place of
//! the ordinary setup uncertainty in the borrow limit too, and the hold check
//! that to the closing edge.
//!
//! Arrivals that an endpoint would treat differently on either account are
//! kept apart, so of two launch clocks with one waveform that reconverge the
//! worse arrival of one cannot hide the check of the other.
//!
//! # Clock latency and uncertainty
//!
//! `set_clock_latency` states a clock's latency ([`Clock::latency`]) for
//! each analysis and each edge of the clock's source. The source latency
//! ([`ClockLatency::source`], `-source`) moves the clock's source port, and
//! with it every register clock pin and every input and output delay that
//! counts from the clock, under an ideal and a propagated clock alike. The
//! network latency ([`ClockLatency::network`], without `-source`) is what an
//! ideal clock pays for its network: the ideal network is crossed without
//! delay except where it first reaches the clock pin of a register: that hop
//! carries the latency ([`Analyzer::edge_timing`](Analyzer::edge_timing)),
//! so the source port does not move by it and the pins within the network
//! do not either. A propagated clock times its network instead and pays no
//! network latency. An input or an output delay counts from its reference edge
//! (rising by default, falling with `-clock_fall`) as the clock reaches it, under the analysis of the path
//! that launches it and under the opposite analysis where it captures, by
//! [`Clock::reference_latency`]: the source latency, and the network latency
//! of an ideal clock. So the source latency is counted once on each side of
//! a check, and an ideal network latency once on each path to a clock pin
//! and once at each I/O delay. The source latency of a generated clock is
//! the delay of its master's path to the pin it starts at, early and late
//! apart wherever that path is. An output delay that counts from a
//! propagated generated clock reads it under the opposite analysis, and is
//! given back what the register that launches the output shares of that
//! path ([Clock reconvergence pessimism](#clock-reconvergence-pessimism)).
//! An input delay that counts from one pays it under the analysis of its
//! path, and is given back what the clock that captures it shares of that
//! path.
//!
//! `set_clock_uncertainty` states the margin a check gives up on account of
//! the clock ([`Clock::uncertainty`]): the setup uncertainty (`-setup`,
//! [`Uncertainty::setup`]) lowers the required time of a setup check, of a
//! recovery check and of the late analysis of an output delay by
//! [`Adjustment::SetupUncertainty`], and the hold uncertainty (`-hold`,
//! [`Uncertainty::hold`]) raises that of a hold check, of a removal check
//! and of the early analysis of an output delay by
//! [`Adjustment::HoldUncertainty`]. The slack moves by the uncertainty and
//! the arrival does not: the other analysis is left alone. The uncertainty
//! of a check is that of the clock that captures it; the one of an output
//! delay is that of the clock it references. A command naming neither
//! `-setup` nor `-hold` states both. On a port, the command stands for the
//! clocks defined on the port. A latency belongs to the clock. A port
//! uncertainty overrides only the stated margins for checks captured from
//! that port ([`Clock::port_uncertainty`]). Each omitted margin and both
//! I/O margins come from the clock. OpenSTA 3.1.0 instead clears an omitted
//! port margin at register checks (see the mixed case in
//! `chronos-harness/tests/data/opensta/README.md`).
//! An uncertainty of zero adds no term. A path delay
//! bound keeps the capture latency and the uncertainty of its clock:
//! [`Adjustment::MaxDelay`] or [`Adjustment::MinDelay`] comes first, then
//! the uncertainty, then the check. At the enable of an inferred clock gate
//! the bound is the whole requirement ([Clock gating](#clock-gating)).
//!
//! OpenSTA 3.1.0 agrees with all of this on the cases of
//! `chronos-harness/tests/clocks_sta.rs`, within 1e-4 ps, except in that a
//! network latency stated on a port reaches the register clock pins alone
//! there, where it is the clock's own latency here.
//!
//! # Generated clocks
//!
//! A clock with a [`Clock::generated`] master, as SDC
//! `create_generated_clock` defines one, starts at a port or pin inside the
//! design. Incoming waveforms and data paths stop there. An input delay
//! referenced to another clock can launch its own data path at a generated
//! clock's input port. Where the master is propagated, the analysis computes
//! the source latency along the master's path through the named `-source`
//! terminal to the generated clock. An ideal generated clock uses its
//! stated clock transition, zero by default. A propagated generated clock
//! and a path that times the pin as data use the physical slew there. See
//! [`crate::sdc`] for the waveform rules and commands.
//!
//! `chronos-harness/tests/generated_clocks_sta.rs` compares the slack, the
//! arrival and the required time of every endpoint of a divided and an
//! inverted clock with OpenSTA 3.1.0 within 1e-4 ps.
//!
//! # Clock reconvergence pessimism
//!
//! A check between two registers is made against a clock that reaches the
//! launch clock pin and the capture clock pin through paths that share a
//! part of the clock network next to its source. The launch is read under
//! the analysis of the check and the capture under the opposite one, so on
//! the shared part the early and the late clock arrival are both counted,
//! once against the data and once for the capture: a pessimism no edge of a
//! clock has, since one edge reaches the last common pin at one time. What
//! the shared part costs beyond that is the clock reconvergence pessimism,
//! and [`AnalysisOptions::clock_reconvergence`], on by default, gives it
//! back to the check.
//!
//! Each data launch records its clock source, source edge, launch pin and
//! local clock edge: a register its clock pin, and an input delay counting
//! from a propagated generated clock the pin that clock starts at, where
//! its insertion path ends. Independent clocks that meet at a mux retain
//! separate source latencies. When both paths use the same generated clock,
//! they share its source pin even if the master reaches it from different
//! ports under the early and late analyses. The last common pin downstream
//! of or at the shared source determines the credit. The credit is the
//! lesser of two absolute differences at that pin: the spread between early
//! and late clock arrival on the edge the launch path has there, and on the
//! edge the capture path has. Where both pass the pin on one edge the two
//! are the same; where an inversion between the pin and one of the registers
//! makes the edges differ, the lesser one is given back, never more than
//! either path pays in common. The arrivals are those of the clock network
//! under `Min` and `Max`, so whatever moves the late arrival of the common
//! part away from its early one is credited, a source latency that differs
//! early from late or an arrival at the clock's source port that does. A
//! setup check, a recovery
//! check and the late analysis of a bounded path add the credit to their
//! required time by [`Adjustment::SetupReconvergence`]; a hold check, a
//! removal check and the early analysis of a bounded path take it off by
//! [`Adjustment::HoldReconvergence`]. The term follows the uncertainty of
//! the clock and precedes the check, and a zero credit states no term.
//!
//! An ideal clock contributes no shared network latency.
//! A branch derived through inversion still has the same source, and a
//! generated clock shares the source of its first master. As in OpenSTA 3.1.0, a shared segment
//! whose late arrival precedes its early arrival also earns the magnitude
//! of the spread.
//!
//! An output delay has a clock path of its own where it counts from a
//! propagated generated clock: the insertion path of its reference, from
//! the source of the master to the pin the generated clock starts at, read
//! under the opposite analysis as the capture of a check is. A register
//! clocked through that path launches the output late against a reference
//! read early, and early against one read late, so the output is given
//! back the lesser spread at the last pin its launch shares with the
//! insertion path, by the rule of a check: [`Adjustment::SetupReconvergence`]
//! under `Max` and [`Adjustment::HoldReconvergence`] under `Min`, after the
//! uncertainty of the reference and before the output delay. An output with
//! several references gives each its own credit before the worst of them is
//! kept, in the path reported and in the required times of the backward
//! pass alike. Where a generated clock launches a register and captures the
//! output it drives on the same edge, the credit is the whole spread of its
//! source latency on that edge.
//!
//! An input delay has a clock path of its own in the same case. It counts
//! from a propagated generated clock, whose insertion path its launch pays
//! as the source latency of the reference, read under the analysis of the
//! check as the launch of a register is. A capture on that clock, or on one
//! derived from it, reaches its clock pin through pins of that path, and
//! the check is given back the lesser spread at the last pin they share,
//! after the uncertainty of the capture and before the library check,
//! exactly as between two registers. A port with several input delays
//! gives each launch its own credit before the worst path to the endpoint
//! is chosen, in the path reported and in the required times of the
//! backward pass alike.
//!
//! When the last shared pin is a clock source port, both paths measure
//! the spread before the driving cell. This includes the source latency
//! and any explicit arrival at a primary clock port. A shared pin farther
//! downstream includes the cell's delay in its spread.
//!
//! A combinational path from an input to an output earns no credit, even
//! when both delays count from the same propagated generated clock. Only
//! a register or latch launch can earn credit at an output.
//!
//! Neither input nor output delays earn credit from a primary or virtual
//! reference, whose source latency is a stated number with no pins, or an
//! ideal generated clock, which times no network of its own. A path delay
//! bound at an output takes no latency from the reference and earns no
//! credit. A clock forwarded, divided or gated on its way to an output
//! pays the spread of the insertion it shares with its reference in full.
//! A register data pin the clock drives is a check between two clock paths
//! and receives its credit.
//!
//! At a latch the departure depends on both the data and the opening edge.
//! If data arrives between the early and late openings, both candidates
//! reach the endpoint. At a register setup check, transparent data starts
//! at D and only the departure waiting for the enable can earn credit.
//! At an output delay, both setup candidates use the opening clock's
//! shared insertion, even when the data controls the departure.
//! At a latch setup check, an input delay or a register launch can share
//! different amounts of delay with the opening and closing edges. The
//! closing credit moves the setup requirement. Both credits determine
//! [time borrowing](#latches-and-time-borrowing) at and through the latch.
//! Data crossing a previous latch already uses that latch's early opening
//! and earns no further credit at this check.
//! For hold, elapsed time since opening absorbs the same
//! amount of the opening edge's credit on the D-to-Q path. The enable-to-Q
//! arc launches directly on its clock edge.
//!
//! A path delay bound keeps the credit, capture latency and uncertainty.
//!
//! The worst path to an endpoint is chosen once the credit is paid. Where
//! two registers launch into one endpoint, the path that is the worse
//! before the credit may be the better one after it, so where the clock
//! network pays an arrival apart early from late at some pin, the arrivals
//! that distinct waveforms or clock pins launch are kept apart at every pin,
//! each with its own required time in the backward pass, and the least
//! slack at a pin is over all of them ([`TimingResult::slacks`]). Where no
//! pin does, every credit is zero and the arrivals are kept as they are
//! without the option. The option off, no path is credited and the report
//! is that of an analysis that does not model the credit.
//!
//! The results agree with OpenSTA 3.1.0 in
//! `chronos-harness/tests/clocks_sta.rs`,
//! `chronos-harness/tests/clock_tree_sta.rs`,
//! `chronos-harness/tests/output_reconvergence_sta.rs` and
//! `chronos-harness/tests/input_reconvergence_sta.rs` on the designs of
//! `fixtures/reg_to_reg/clocks/`, `fixtures/async_reset/clocks/`,
//! `chronos-harness/tests/data/opensta/clock_tree/`,
//! `chronos-harness/tests/data/opensta/output_reconvergence/` and
//! `chronos-harness/tests/data/opensta/input_reconvergence/`, within
//! 1e-4 ps. It
//! names the clock behind an inverter in a clock network after the clock it
//! inverts, `clk'`, a clock of its own; the analysis times that branch on
//! the other edge of the clock directly and names the clock.
//!
//! # Timing derates
//!
//! `set_timing_derate` states the factors of an on-chip variation margin
//! ([`TimingConstraints::derate`], read by the
//! [SDC model](crate::sdc::TimingDerate)): one for the early analysis and one
//! for the late, for the clock network (`-clock`) and for the data paths
//! (`-data`), and for the cell delays (`-cell_delay`) and the net delays
//! (`-net_delay`) of each. A factor no command states is 1.0. Under an
//! analysis, the sweep scales the delay of every arc and wire it crosses by
//! the factor of that analysis before it selects the arrivals at a pin, so
//! the worst path is found among the derated ones: the late factors scale
//! the launch clock and the data stages of a setup check and the early
//! factors its capture clock, and a hold check exchanges early and late. A
//! clock waveform reaching a data pin through combinational logic retains
//! its clock factors and can share a propagated clock segment with capture.
//! A register launches data at its output, with the data factor on the
//! clock-to-output arc and the logic behind it. The
//! edges of the clock waveform, the source latency, the network latency of
//! an ideal clock, the I/O delays, the uncertainty and the slews keep their
//! own semantics and are not scaled, as in OpenSTA 3.1.0. A net without extracted parasitics has no wire delay to scale. A
//! factor that is not a positive number is a [`StaError::InvalidDerate`].
//! An unrepresentable delay or arrival is a [`StaError::NonFinite`].
//!
//! `-cell_check` scales the value a library check states, once: a setup or a
//! recovery check by the late factor, a hold or a removal check by the early
//! one, and the setup time a latch holds back from what it can lend by the
//! late one. The margins of `set_clock_gating_check` are not library values
//! and are not scaled.
//!
//! Each cell arc or check takes the most specific factor set for its
//! analysis, path and kind. The sweep looks up the instance first, then
//! its qualified Liberty cell, then the design. Each extracted wire takes
//! its net factor if set and the design-wide wire factor otherwise.
//! In the `reg_to_reg/derates/lib_overlap.sdc` setup path, OpenSTA 3.1.0
//! scales the launch buffer `ckbuf1/Z` by its instance factor of 1.3
//! (29.5100 ps), the data buffer `ubuf/Z` by the BUF factor of 1.2
//! (25.8180 ps), and the inverter `u1/ZN` by the design factor of 1.1
//! (32.2300 ps). The early commands exercise the opposite scope order.
//!
//! A reported path states at each pin the factor that scaled its stage
//! ([`PathPoint::derate`]) beside the scaled increment
//! ([`PathPoint::delay`]), so that the reference terms, the increments and
//! the adjustments still reconstruct the arrival and the required times. It
//! states the factor of a scaled check value in [`Path::check_derate`].
//! Without a derate no stage states a factor, and the reports are those of
//! the analysis without one.
//!
//! OpenSTA 3.1.0 agrees with this on the cases of
//! `chronos-harness/tests/derates_sta.rs`, `clock_tree_sta.rs` and
//! `latches_sta.rs` within 1e-4 ps. It takes exactly
//! one of `-early` and `-late`, as the reader does.
//!
//! The clock arrivals that [clock reconvergence
//! pessimism](self#clock-reconvergence-pessimism) is read from are the
//! derated ones, so a clock derate moves the late arrival of a common part
//! of the clock network away from its early one, and the check is given that
//! difference back.
//!
//! An [`Annotations`] delay is the delay of the cell or the wire before any
//! derate, and an annotated check value is likewise the unscaled one.
//!
//! # Timing exceptions
//!
//! The analysis applies `set_false_path`, `set_multicycle_path`, `set_max_delay`
//! and `set_min_delay` to the paths they match. A path is matched by its
//! pins, from the pin it starts at, the clock pin of a register or an input
//! port, to the pin it ends at: `-from` matches the first, `-to` the last,
//! and each `-through` stage a later pin, in the order the command writes
//! them. A pin matches a selector that names its connection, its port, its
//! cell, or the net it is tied to; `-from` and `-to` can also name the clock
//! that launches or captures the path. The `-rise_` and `-fall_` forms
//! match the local edge of a pin selector or the source edge of a clock selector.
//! An internal pin in `-from` or `-to` cannot create a new start or end.
//! Use `-through` to select paths passing through it.
//!
//! * A false path is not timed. The worst arrival at a pin can lie on a false
//!   path, so a vertex keeps the arrivals of the paths that have matched
//!   different sets of selectors apart. Different launch edges also need
//!   separate arrivals to select the correct capture edge: a data arrival
//!   keeps the edge its path counts from, the period of its clock included,
//!   so data launched by clocks that share a phase but not a period never
//!   merges where they reconverge. Per launch edge the
//!   number of states is at most the product over the exceptions of their
//!   numbers of `-through` stages plus two for each distinct launch event.
//!   [Clock reconvergence pessimism](#clock-reconvergence-pessimism) can
//!   distinguish waveforms at the same pin and hold borrows at a latch. The
//!   selectors must fit a 64-bit word or the analysis
//!   returns [`StaError::ExceptionBudget`]. Data paths share the transition
//!   for an edge with other data paths that have the same eligibility for
//!   cycle checks.
//! * That product bounds the states a vertex *can* keep, not what a sweep
//!   can: where paths reconverge, the states a vertex keeps double with every
//!   `-through` exception the paths branch on. So a vertex keeps at most
//!   [`max_arrivals_per_vertex`](AnalysisOptions::max_arrivals_per_vertex)
//!   arrivals under each analysis, one per edge for each state, and a vertex
//!   that would keep more is a [`StaError::ArrivalBudget`], which names it.
//!   The limit refuses the netlist and drops no arrival: no path is left
//!   out without the error.
//! * A multicycle path shifts the selected capture edge. A setup multiplier
//!   of N adds N − 1 cycles to both the setup and hold capture edges. A hold
//!   multiplier of M subtracts M cycles from the hold capture edge. A command
//!   naming neither `-setup` nor `-hold` acts as `-setup` (Synopsys,
//!   *Timing Constraints and Optimization User Guide*, `set_multicycle_path`).
//!   Between clocks of two periods the cycles are those of the capture clock
//!   under `-end` and of the launch clock under `-start`, for a setup
//!   multiplier, and those of the launch clock for a hold multiplier unless
//!   `-end` is stated, as OpenSTA 3.1.0 counts them; a moved edge is then
//!   not always an edge of the capture clock, and the report states its time.
//! * A recovery check takes what a setup check takes and a removal check what
//!   a hold check takes: `-setup` moves the first and `-hold` the second.
//! * A false path wins over a delay bound, which wins over a multicycle
//!   path for the same analysis. Within a kind the more specific selectors
//!   win, in order of `-from`, `-to`, `-through`, launch clock, capture clock.
//!   Scores add. Among equally specific commands on different objects use
//!   the tightest bound or smallest multiplier. For delay bounds, a later
//!   command replaces an earlier one with the same qualified selectors on
//!   the collection members they share. The sequence of separate through
//!   stages is significant.
//!
//! ## Path delay bounds
//!
//! A bound B replaces the waveform edge relationship for one analysis.
//! Measure data arrival from the launch edge, retaining launch latency,
//! clock-to-Q and any input delay. Let L be capture latency under the
//! opposite analysis. The required time in ps is
//!
//! * `B + L − setup` (or recovery) for `set_max_delay`,
//! * `B + L + hold` (or removal) for `set_min_delay`,
//! * `B − output delay` at a port, using the signed output delay of that
//!   analysis or zero if absent. No latency of the output's clock moves it.
//!
//! The other analysis keeps its own requirement, including any multicycle
//! shift. The first [`Adjustment`] of a bounded path names the bound.
//! An input without an SDC input delay starts at zero time for matching
//! bounds. Its slew is the specified input transition, or zero by default.
//! A register that no clock reaches starts at its clock pin at zero time
//! with the slew propagated to that pin. Only a matching bound can time a
//! path from one of these starts or a path to an endpoint with no capture
//! clock.
//!
//! See the SDC commands in the [Libero Design Constraints User Guide](https://ww1.microchip.com/downloads/aemdocuments/documents/fpga/core-docs/Libero/11_8_4/Tool/des_constraints_ug.pdf#page=95)
//! for skew and I/O delays and [UG903, Exceptions Priority](https://docs.amd.com/r/2026.1-English/ug903-vivado-using-constraints/Exceptions-Priority)
//! for precedence. The harness checks the signs of the Liberty check terms
//! and selector priority against OpenSTA 3.1.0.
//!
//! An exception that matches no path is not an error: it is listed in
//! [`TimingResult::unmatched`]. Standalone `-rise` or `-fall`, `-through`
//! naming a clock, and `-from` or `-to` naming a net that is not a port
//! return [`StaError::UnsupportedException`].
//!
//! # Corners
//!
//! [`analyze_corners`] times one module under one set of constraints at
//! several corners, each with a Liberty library of its own and, optionally,
//! a SPEF file and analysis options ([`Corner`]). The module is linked
//! against each library (or an already linked netlist bound to each,
//! [`analyze_linked_corners`]); the timing graph is built and levelized once,
//! from the first corner. [`CornerGraph::rebind`](crate::graph::CornerGraph::rebind)
//! updates the arc references in place for each subsequent library. A
//! difference in pins, delay arcs, checks or `latch` groups produces a
//! [`CornerError`] naming the corner and the cell. The
//! tables, the capacitances and the order of declarations may differ.
//! [`AnalysisOptions::clear_preset_arcs`] may differ between corners only
//! where it leaves the graph as it is. The disabled arcs and case values of
//! the constraints hold at every corner, and a library under whose cell
//! functions or `when` conditions they leave another graph is refused.
//!
//! Each corner is analyzed as [`analyze_with_options`] analyzes it and its
//! [`TimingResult`] is the same. Beside the least-slack path of an analysis,
//! the analysis states the least slack of each kind of check
//! ([`CheckKind`], [`CheckSlack`]): a setup and a recovery check at one pin
//! are kept apart where one path is reported. The
//! [merged view](MergedView) takes the least of those over the corners for
//! every endpoint, kind of check and analysis, with the corner that gives
//! it, and breaks exact ties by the corner's name. Parallel corners are not
//! done.
//!
//! Nothing here panics on input. What cannot be analyzed is a [`StaError`],
//! and what cannot be analyzed at its corners is a [`CornerError`].

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::graph::{
    build_with_case, DisabledTiming, Edge, EdgeId, EdgeKind, GraphError, GraphOptions, LatchPins,
    Role, TimingCheck, TimingGraph, Vertex, VertexId,
};
use crate::liberty::{
    Direction, Expr, Pin, SlewThresholds, Table, TimingArc, TimingSense, TimingType, Variable,
};
use crate::netlist::{NetId, Netlist, Terminal};
use crate::sdc::{
    self, Bound as SdcBound, ClockGating, ClockGroups, DrivingCell, DrivingCells, Edge as SdcEdge,
    EdgeUncertainty, Exception, IoDelay, LocalDerate, ObjectDerate, RiseFall, SdcErrorKind,
    TimingDerate,
};
use crate::spef::{combine_slews_ps, PiModel, Spef};

mod ceff;
mod clock_gating;
mod clock_paths;
mod clock_relations;
mod corners;
mod driver_loads;
mod edges;
mod exceptions;
mod from_sdc;
mod generated;
mod limits;
mod parasitics;
mod slew;
use clock_gating::GatingCheck;
pub use clock_gating::UncheckedClockGate;
pub use corners::{
    analyze_corners, analyze_linked_corners, analyze_linked_corners_threaded, Corner, CornerError,
    CornerResult, MergedRow, MergedView, MultiCornerResult,
};
use driver_loads::ArcTiming;
pub use driver_loads::{
    driver_loads, DriverLoad, DriverTiming, EffectiveLoad, LoadFallback, TableSegment,
};
pub use from_sdc::SdcConversionError;
pub use limits::{
    ClockLimits, LimitCheck, LimitKind, LimitStatus, UncheckedLimit, UncheckedReason,
};
use parasitics::Wire;
pub use parasitics::{AnnotationError, WireModel};
use slew::SlewScale;

use clock_paths::ClockUses;
use clock_relations::ClockRelations;
use edges::{
    gate_hold_edges, high_time, low_time, paired_edges, unclocked_edges, ClockEdge, PairError,
    MAX_COMMON_CYCLES,
};
use exceptions::{Capture, Origin, Requirement, Tag};

/// Analyzes the timing of `netlist` under `constraints`.
///
/// The result holds the worst path to every endpoint that timing reaches,
/// under both analyses, and the [`Annotations`] a back-annotation states.
///
/// # Errors
///
/// Returns a [`StaError::NegativeCapacitance`] if a wire or a load terminal
/// contributes a negative capacitance to its net.
/// Returns a [`StaError::ConflictingWireLoads`] if aliases of one wire
/// specify different wire capacitances in `constraints`.
/// Returns a [`StaError::InvalidTransition`] if a cell transition table
/// gives a negative or non-finite output slew at total load.
///
/// Returns a [`StaError::Graph`] when the netlist has no timing graph, for
/// one because of a combinational loop, or a loop closed by a `clear` or
/// `preset` arc; a
/// [`StaError::NoCaptureClock`] when a sequential check has neither a
/// capture clock nor a delay bound, a
/// [`StaError::NoEdges`], a [`StaError::NonPositivePeriod`] or a
/// [`StaError::NonFinite`] when a constraint or a computed time is nonfinite, and a
/// [`StaError::InvalidDerate`] for a timing derate that is not positive, a
/// [`StaError::NegativePulseWidth`] for a minimum pulse width below zero; a
/// [`StaError::UnknownInputPort`], a
/// [`StaError::UnknownOutputPort`], a [`StaError::UnknownNet`] or a
/// [`StaError::UnknownClock`] when a constraint names what the design does not,
/// a [`StaError::DrivingCell`] when the driving cell of an input port names
/// a cell, a pin or an arc the library does not have, and the errors of the
/// tables of a driving cell ([`StaError::MissingTable`],
/// [`StaError::DelayVariable`], [`StaError::InvalidTransition`])
/// have; a [`StaError::UnknownClockSource`] or a
/// [`StaError::UnconstrainedClockSource`] when the source port of a clock is
/// not an input port with a constraint of its own; a [`StaError::MissingTable`] when an arc lacks a required table;
/// a [`StaError::DelayVariable`] or [`StaError::ConstraintVariable`] when
/// the analysis needs a table indexed by a quantity it cannot supply; a
/// [`StaError::UnsupportedException`] for a timing exception the analysis
/// does not apply; a [`StaError::ExceptionBudget`] when the exceptions
/// need more state than a sweep keeps apart; and a
/// [`StaError::ArrivalBudget`] when a vertex would keep more arrivals than
/// [`AnalysisOptions::max_arrivals_per_vertex`].
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::sta::{
///     analyze, Analysis, Adjustment, Clock, ClockPropagation, InputConstraint, InputReference,
///     OutputConstraint, TimingConstraints, Transition,
/// };
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     lu_table_template (t) {
///       variable_1 : input_net_transition;
///       index_1 ( "5.0, 50.0" );
///     }
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 2.0; }
///       pin (ZN) {
///         direction : output;
///         timing () {
///           related_pin : "A"; timing_sense : negative_unate;
///           cell_rise (t) { values ( "22.0, 40.0" ); }
///           cell_fall (t) { values ( "16.5, 30.0" ); }
///           rise_transition (t) { values ( "11.0, 20.0" ); }
///           fall_transition (t) { values ( "11.0, 20.0" ); }
///         }
///       }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src =
///     "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
///
/// let constraints = TimingConstraints {
///     clocks: [(
///         "vclk".to_owned(),
///         Clock {
///             period: 100.0,
///             waveform: vec![0.0, 50.0],
///             propagation: ClockPropagation::Ideal,
///             sources: Vec::new(),
///             ..Default::default()
///         },
///     )].into(),
///     inputs: [(
///         "a".to_owned(),
///         InputConstraint {
///             transition_rise: 10.0,
///             transition_fall: 10.0,
///             driving_cell: Default::default(),
///             reference: InputReference::Unclocked { min: 10.0, max: 10.0 },
///         },
///     )].into(),
///     outputs: [(
///         "b".to_owned(),
///         OutputConstraint::new("vclk", 1.0, 5.0, 3.0),
///     )].into(),
///     wire_caps: Default::default(),
///     clock_groups: Vec::new(),
///     interclock_uncertainty: Default::default(),
///     exceptions: Vec::new(),
///     derate: Default::default(),
///     disabled: Vec::new(),
///     case_values: Vec::new(),
///     clock_gating: Default::default(),
///     drive_limits: Default::default(),
///     min_pulse_widths: Default::default(),
/// };
/// let timing = analyze(&netlist, &constraints)?;
///
/// assert_eq!(timing.paths.len(), 2, "the earliest and the latest path to b");
/// let max = &timing.paths[1];
/// assert_eq!(
///     (max.analysis, max.startpoint.as_str(), max.endpoint.as_str()),
///     (Analysis::Max, "a", "b")
/// );
/// // A falling edge on a rises through the inverter: 20 + 0.40 * 10 = 24 ps after 10 ps.
/// assert!((max.arrival - 34.0).abs() < 1e-9);
/// // One period less the external delay.
/// assert!((max.required - 95.0).abs() < 1e-9);
/// assert_eq!(max.slack, max.required - max.arrival);
/// assert_eq!(max.capture, 100.0);
/// assert_eq!(max.adjustments, [Adjustment::OutputDelay(5.0)]);
/// let zn = &max.points[2];
/// assert_eq!((zn.pin.as_str(), zn.transition), ("u1/ZN", Transition::Rise));
/// assert!((zn.delay - 24.0).abs() < 1e-9 && (zn.slew - 12.0).abs() < 1e-9);
/// // b loads u1/ZN with its pin load.
/// assert_eq!((zn.cap, zn.fanout), (Some(3.0), Some(1)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
) -> Result<TimingResult, StaError> {
    analyze_with_options(netlist, constraints, None, &AnalysisOptions::default())
}

/// Analyzes the timing of `netlist` under `constraints`, with the wires that
/// `spef` holds extracted parasitics for.
///
/// A net bit with a `*D_NET` block in `spef` takes its wire capacitance and
/// its wire delay from that block, as the [module documentation](self)
/// describes: timed by its Elmore delay, which leaves the slew as it is,
/// which is [`WireModel::Elmore`] with the thresholds of a library that
/// states none. [`analyze_with_options`] analyzes with other options. Every
/// other net bit is the lumped capacitance [`analyze`] makes of it. A file
/// without such a block gives the result of [`analyze`].
///
/// # Errors
///
/// Returns the errors of [`analyze`], and a [`StaError::Annotation`] when
/// `spef` does not annotate the netlist: an [`AnnotationError`] names the
/// block and the connection at fault.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::spef;
/// use chronos::sta::{analyze, analyze_with_spef, InputConstraint, InputReference, TimingConstraints};
/// # use chronos::sta::{Clock, ClockPropagation, OutputConstraint};
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     lu_table_template (t) {
///       variable_1 : input_net_transition;
///       index_1 ( "5.0, 50.0" );
///     }
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 2.0; }
///       pin (ZN) {
///         direction : output;
///         timing () {
///           related_pin : "A"; timing_sense : negative_unate;
///           cell_rise (t) { values ( "22.0, 40.0" ); }
///           cell_fall (t) { values ( "16.5, 30.0" ); }
///           rise_transition (t) { values ( "11.0, 20.0" ); }
///           fall_transition (t) { values ( "11.0, 20.0" ); }
///         }
///       }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
/// # let constraints = TimingConstraints {
/// #     clock_groups: Vec::new(),
/// #     interclock_uncertainty: Default::default(),
/// #     exceptions: Vec::new(),
/// #     derate: Default::default(),
/// #     disabled: Vec::new(),
/// #     case_values: Vec::new(),
/// #     clock_gating: Default::default(),
/// #     drive_limits: Default::default(),
/// #     min_pulse_widths: Default::default(),
/// #     clocks: [(
/// #         "vclk".to_owned(),
/// #         Clock {
/// #             period: 100.0,
/// #             waveform: vec![0.0, 50.0],
/// #             propagation: ClockPropagation::Ideal,
/// #             sources: Vec::new(),
/// #             ..Default::default()
/// #         },
/// #     )].into(),
/// #     inputs: [(
/// #         "a".to_owned(),
/// #         InputConstraint {
/// #             transition_rise: 10.0,
/// #             transition_fall: 10.0,
/// #             driving_cell: Default::default(),
/// #             reference: InputReference::Unclocked { min: 10.0, max: 10.0 },
/// #         },
/// #     )].into(),
/// #     outputs: [(
/// #         "b".to_owned(),
/// #         OutputConstraint::new("vclk", 1.0, 5.0, 3.0),
/// #     )].into(),
/// #     wire_caps: Default::default(),
/// # };
///
/// // One 4 kilohm resistor from u1/ZN to u2/A, with 3 fF of wire at its far end.
/// let parasitics = spef::parse(
///     r#"*SPEF "IEEE 1481-1999"
/// *DESIGN "top"
/// *DIVIDER /
/// *DELIMITER :
/// *BUS_DELIMITER [ ]
/// *T_UNIT 1 PS
/// *C_UNIT 1 FF
/// *R_UNIT 1 KOHM
/// *L_UNIT 1 HENRY
/// *D_NET n 3
/// *CONN
/// *I u1:ZN O
/// *I u2:A I
/// *CAP
/// 1 u2:A 3
/// *RES
/// 1 u1:ZN u2:A 4
/// *END
/// "#,
/// )?;
/// let wired = analyze_with_spef(&netlist, &constraints, &parasitics)?;
///
/// let max = &wired.paths[1];
/// let (driver, receiver) = (&max.points[2], &max.points[3]);
/// assert_eq!((driver.pin.as_str(), receiver.pin.as_str()), ("u1/ZN", "u2/A"));
/// // u1 drives the 3 fF of the wire and the 2 fF of the pin u2/A.
/// assert_eq!(driver.cap, Some(5.0));
/// // The wire takes 4 kilohms * (3 fF + 2 fF) = 20 ps to charge them.
/// assert!((receiver.delay - 20.0).abs() < 1e-9);
/// assert!((receiver.arrival - driver.arrival - 20.0).abs() < 1e-9);
/// // Without the parasitics the path is that much shorter.
/// let lumped = analyze(&netlist, &constraints)?;
/// assert!((max.arrival - lumped.paths[1].arrival - 20.0).abs() < 1e-9);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze_with_spef(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: &Spef,
) -> Result<TimingResult, StaError> {
    analyze_with_options(
        netlist,
        constraints,
        Some(spef),
        &AnalysisOptions::default(),
    )
}

/// What an analysis takes beyond its constraints: how the wire of a net bit
/// with extracted parasitics acts on an edge, between which thresholds
/// the library measures a transition, how many arrivals a vertex may
/// keep, and whether the `clear` and `preset` arcs of the library are timed.
///
/// [`AnalysisOptions::default`] times a wire by its Elmore delay, takes
/// the thresholds of a library that states none, lets a vertex keep
/// [`DEFAULT_MAX_ARRIVALS_PER_VERTEX`](Self::DEFAULT_MAX_ARRIVALS_PER_VERTEX)
/// arrivals under each analysis, and times the `clear` and `preset` arcs,
/// which is what [`analyze`] and [`analyze_with_spef`] analyze with. A
/// library that states other thresholds matters under [`WireModel::TwoMoment`],
/// [`WireModel::TwoMomentRamp`], [`WireModel::EffectiveCapacitance`],
/// [`WireModel::EffectiveCapacitanceRamp`] and
/// [`WireModel::EffectiveCapacitanceRampWire`] alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnalysisOptions {
    /// How the wire of an annotated net bit delays an edge and changes its
    /// slew, and under [`WireModel::EffectiveCapacitance`],
    /// [`WireModel::EffectiveCapacitanceRamp`] and
    /// [`WireModel::EffectiveCapacitanceRampWire`] the load its driver reads
    /// its tables at.
    pub wire_model: WireModel,
    /// Whether the `clear` and `preset` arcs of the library are delay arcs
    /// the analysis propagates through, as the [module
    /// documentation](self#clear-and-preset-arcs) describes. On, which is
    /// the default, a path from a reset or a set pin through the output of
    /// its register is timed like any other, and the graph has an edge for
    /// the arc, so a loop closed by one is a [`StaError::Graph`]. Off, the
    /// arcs are left out of the graph, as OpenSTA does unless
    /// `sta_preset_clear_arcs_enabled` is set: a path through a reset or a
    /// set pin ends at the pin's recovery and removal checks, and the
    /// tables of the arcs are never read.
    pub clear_preset_arcs: bool,
    /// The thresholds between which the library measures a transition, and
    /// its slew derate:
    /// [`Library::slew_thresholds`](crate::liberty::Library::slew_thresholds)
    /// of the library the netlist was linked against.
    pub slew_thresholds: SlewThresholds,
    /// The most arrivals a vertex keeps under one analysis, counted over
    /// every edge and every state of the timing exceptions along the paths
    /// that reach it, as the [module documentation](self) describes: a
    /// vertex keeps at most one arrival per edge in each state. Where paths
    /// reconverge, the states a vertex keeps double with every `-through`
    /// exception the paths branch on, and grow with the launch events
    /// distinguished for clock reconvergence pessimism, so the
    /// analysis returns a [`StaError::ArrivalBudget`] for a vertex that
    /// would keep more. The error names the vertex; no arrival is dropped
    /// without it.
    pub max_arrivals_per_vertex: usize,
    /// The most times the arrival sweep is repeated over the latches of the
    /// graph, as the [module documentation](self#latches-and-time-borrowing)
    /// describes. A chain of latches settles in one sweep; a loop of latches
    /// needs one more per turn of the loop, and the arrival times of every
    /// latch are compared from one sweep to the next: the analysis stops at
    /// the first sweep that changes none, and returns a
    /// [`StaError::UnsettledLatchLoop`] when `max_latch_passes` sweeps have
    /// not settled one.
    pub max_latch_passes: usize,
    /// Whether a check between two registers, a path delay bound on one,
    /// an output delay that counts from a propagated generated clock,
    /// where a register launches the output, or an input delay that counts
    /// from one, gives back the clock reconvergence pessimism of its launch
    /// and capture clock paths, as the [module
    /// documentation](self#clock-reconvergence-pessimism) describes: the
    /// difference of the late and the early clock arrival at the last pin
    /// the two paths share, the lesser of what either path finds there. On,
    /// which is the default, the credit is a term of the path
    /// ([`Adjustment::SetupReconvergence`],
    /// [`Adjustment::HoldReconvergence`]) and the worst path to an endpoint
    /// is chosen once it is paid, so a vertex keeps the arrivals that
    /// different clock waveforms or pins launch apart where the network pays an
    /// arrival apart early from late, as one does whose clock states a
    /// source latency that differs early from late. Off, no path is
    /// credited, as before the credit was modeled.
    pub clock_reconvergence: bool,
}

impl AnalysisOptions {
    /// The most arrivals a vertex keeps under one analysis unless the
    /// options state another limit: 8192, both edges of 4096 states.
    pub const DEFAULT_MAX_ARRIVALS_PER_VERTEX: usize = 8192;
    /// The most sweeps over the latches unless the options state another
    /// limit.
    pub const DEFAULT_MAX_LATCH_PASSES: usize = 64;
}

impl Default for AnalysisOptions {
    /// The Elmore wire model, the thresholds of a library that states
    /// none: 10 and 90 %, and no derate; a vertex keeps
    /// [`DEFAULT_MAX_ARRIVALS_PER_VERTEX`](Self::DEFAULT_MAX_ARRIVALS_PER_VERTEX)
    /// arrivals under each analysis; the latches get at most
    /// [`DEFAULT_MAX_LATCH_PASSES`](Self::DEFAULT_MAX_LATCH_PASSES) sweeps;
    /// the `clear` and `preset` arcs are timed; and the clock reconvergence
    /// pessimism is given back.
    fn default() -> Self {
        Self {
            wire_model: WireModel::Elmore,
            clear_preset_arcs: true,
            slew_thresholds: SlewThresholds::default(),
            max_arrivals_per_vertex: Self::DEFAULT_MAX_ARRIVALS_PER_VERTEX,
            max_latch_passes: Self::DEFAULT_MAX_LATCH_PASSES,
            clock_reconvergence: true,
        }
    }
}

/// Analyzes the timing of `netlist` under `constraints`, with the wires that `spef` holds extracted parasitics for,
/// after `options`.
///
/// This is [`analyze_with_spef`] with the [`WireModel`] and the
/// [`SlewThresholds`] of `options`, or [`analyze`] when `spef` is `None`,
/// and a vertex keeps at most
/// [`max_arrivals_per_vertex`](AnalysisOptions::max_arrivals_per_vertex)
/// arrivals under each analysis.
/// The [module documentation](self) states what each wire model does and how
/// the slews of the library are put on the thresholds of a wire's step
/// response.
///
/// # Errors
///
/// Returns the errors of [`analyze`] and of [`analyze_with_spef`], and a
/// [`StaError::SlewThresholds`] when the thresholds of `options` are not,
/// for either edge, two distinct percentages strictly between 0 and 100, or
/// when their derate is not positive.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::spef;
/// use chronos::sta::{
///     analyze_with_options, AnalysisOptions, Clock, ClockPropagation, InputConstraint, InputReference,
///     OutputConstraint, TimingConstraints, WireModel,
/// };
///
/// // The library of the `analyze_with_spef` example, measured between 20 % and 80 %.
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     slew_lower_threshold_pct_rise : 20.0;
///     slew_upper_threshold_pct_rise : 80.0;
///     slew_lower_threshold_pct_fall : 20.0;
///     slew_upper_threshold_pct_fall : 80.0;
///     lu_table_template (t) {
///       variable_1 : input_net_transition;
///       index_1 ( "5.0, 50.0" );
///     }
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 2.0; }
///       pin (ZN) {
///         direction : output;
///         timing () {
///           related_pin : "A"; timing_sense : negative_unate;
///           cell_rise (t) { values ( "22.0, 40.0" ); }
///           cell_fall (t) { values ( "16.5, 30.0" ); }
///           rise_transition (t) { values ( "11.0, 20.0" ); }
///           fall_transition (t) { values ( "11.0, 20.0" ); }
///         }
///       }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
/// # let constraints = TimingConstraints {
/// #     clock_groups: Vec::new(),
/// #     interclock_uncertainty: Default::default(),
/// #     exceptions: Vec::new(),
/// #     derate: Default::default(),
/// #     disabled: Vec::new(),
/// #     case_values: Vec::new(),
/// #     clock_gating: Default::default(),
/// #     drive_limits: Default::default(),
/// #     min_pulse_widths: Default::default(),
/// #     clocks: [(
/// #         "vclk".to_owned(),
/// #         Clock {
/// #             period: 100.0,
/// #             waveform: vec![0.0, 50.0],
/// #             propagation: ClockPropagation::Ideal,
/// #             sources: Vec::new(),
/// #             ..Default::default()
/// #         },
/// #     )].into(),
/// #     inputs: [(
/// #         "a".to_owned(),
/// #         InputConstraint {
/// #             transition_rise: 10.0,
/// #             transition_fall: 10.0,
/// #             driving_cell: Default::default(),
/// #             reference: InputReference::clock("vclk", 10.0, 10.0),
/// #         },
/// #     )].into(),
/// #     outputs: [(
/// #         "b".to_owned(),
/// #         OutputConstraint::new("vclk", 1.0, 5.0, 3.0),
/// #     )].into(),
/// #     wire_caps: Default::default(),
/// # };
///
/// // One 4 kilohm resistor from u1/ZN to u2/A, with 3 fF of wire at its far end.
/// let parasitics = spef::parse(
///     r#"*SPEF "IEEE 1481-1999"
/// *DESIGN "top"
/// *DIVIDER /
/// *DELIMITER :
/// *BUS_DELIMITER [ ]
/// *T_UNIT 1 PS
/// *C_UNIT 1 FF
/// *R_UNIT 1 KOHM
/// *L_UNIT 1 HENRY
/// *D_NET n 3
/// *CONN
/// *I u1:ZN O
/// *I u2:A I
/// *CAP
/// 1 u2:A 3
/// *RES
/// 1 u1:ZN u2:A 4
/// *END
/// "#,
/// )?;
/// let options = AnalysisOptions {
///     wire_model: WireModel::TwoMoment,
///     slew_thresholds: library.slew_thresholds,
///     ..AnalysisOptions::default()
/// };
/// let wired = analyze_with_options(&netlist, &constraints, Some(&parasitics), &options)?;
///
/// let (driver, receiver) = (&wired.paths[1].points[2], &wired.paths[1].points[3]);
/// assert_eq!((driver.pin.as_str(), receiver.pin.as_str()), ("u1/ZN", "u2/A"));
/// // One section of 4 kilohms into 5 fF: its step response takes ln 2 * 20 ps
/// // to reach 50 %, ln 4 * 20 ps to go from 20 % to 80 %.
/// assert!((receiver.delay - std::f64::consts::LN_2 * 20.0).abs() < 1e-9);
/// // u1 switches in 12 ps. The wire adds its own 27.7 ps in quadrature.
/// assert!((driver.slew - 12.0).abs() < 1e-9);
/// let expected = (12.0_f64.powi(2) + (4.0_f64.ln() * 20.0).powi(2)).sqrt();
/// assert!((receiver.slew - expected).abs() < 1e-9);
///
/// // The default model keeps the Elmore delay and the slew of the driver.
/// let default = analyze_with_options(&netlist, &constraints, Some(&parasitics), &AnalysisOptions::default())?;
/// let receiver = &default.paths[1].points[3];
/// assert!((receiver.delay - 20.0).abs() < 1e-9);
/// assert_eq!(receiver.slew, 12.0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze_with_options(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: Option<&Spef>,
    options: &AnalysisOptions,
) -> Result<TimingResult, StaError> {
    analyze_and_build_graph(netlist, constraints, spef, options).map(|(result, _)| result)
}

/// Runs [`analyze_with_options`] and returns the graph used in the analysis,
/// including the effect of [`TimingConstraints::disabled`], for callers that
/// also report vertices and edges.
///
/// # Errors
///
/// Returns the errors of [`analyze_with_options`].
pub fn analyze_and_build_graph<'lib>(
    netlist: &Netlist<'lib>,
    constraints: &TimingConstraints,
    spef: Option<&Spef>,
    options: &AnalysisOptions,
) -> Result<(TimingResult, TimingGraph<'lib>), StaError> {
    let graph = build_with_case(
        netlist,
        &GraphOptions {
            clear_preset_arcs: options.clear_preset_arcs,
        },
        &constraints.disabled,
        &constraints.case_values,
    )?;
    let result = analyze_with_graph(netlist, &graph, constraints, spef, options, None)?;
    Ok((result, graph))
}

/// [`analyze_with_options`] on `graph`, the timing graph
/// [`build_with_case`] has already made of `netlist`, so that a caller that holds
/// the graph need not make it again. The graph is the caller's: the analysis
/// times the arcs it holds, whatever [`AnalysisOptions::clear_preset_arcs`]
/// of `options` says, which [`analyze_with_options`] reads when it makes
/// the graph itself.
///
/// A `checks` collector receives the least slack of each kind of check at each
/// endpoint ([`CheckSlack`]), which the result reduces to one path per endpoint
/// and analysis. Without one no rows are collected.
///
/// # Errors
///
/// Returns the errors of [`analyze_with_options`] and none of
/// [`build`](crate::graph::build): the
/// graph is the caller's.
pub(crate) fn analyze_with_graph<'a, 'lib>(
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &'a TimingConstraints,
    spef: Option<&'a Spef>,
    options: &AnalysisOptions,
    checks: Option<&mut Vec<CheckSlack>>,
) -> Result<TimingResult, StaError> {
    let constraints = generated::resolve(netlist, graph, constraints, spef, options)?;
    Analyzer::new(netlist, graph, &constraints, spef, options)?.run(checks)
}

/// Analyzes the timing of `netlist` as [`analyze_with_options`] does, and also
/// states the arrival and the slew of every edge at every vertex under each
/// analysis, as [`TimingDetail`] holds them.
///
/// A timing report states the worst path to an endpoint alone, and only for
/// the endpoints a path reaches. The detail also states what reaches every
/// port bit and instance pin, on each edge and under each analysis, whether
/// or not a reported path passes through it: [`VertexTiming::data`] for the
/// data arrivals and [`VertexTiming::clock`] for those of a clock network,
/// with [`None`] where nothing reaches an edge. The load of every net bit,
/// those no reported path drives included, is in [`TimingDetail::nets`], as
/// it is in [`TimingResult::loads`].
///
/// # Errors
///
/// Returns the errors of [`analyze_with_options`].
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::sta::{
///     analyze, analyze_detailed, AnalysisOptions, Clock, ClockPropagation, EdgeArrival,
///     InputConstraint, InputReference, OutputConstraint, TimingConstraints,
/// };
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     lu_table_template (t) {
///       variable_1 : input_net_transition;
///       index_1 ( "5.0, 50.0" );
///     }
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 2.0; }
///       pin (ZN) {
///         direction : output;
///         timing () {
///           related_pin : "A"; timing_sense : negative_unate;
///           cell_rise (t) { values ( "22.0, 40.0" ); }
///           cell_fall (t) { values ( "16.5, 30.0" ); }
///           rise_transition (t) { values ( "11.0, 20.0" ); }
///           fall_transition (t) { values ( "11.0, 20.0" ); }
///         }
///       }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src =
///     "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
///
/// let constraints = TimingConstraints {
///     clocks: [(
///         "vclk".to_owned(),
///         Clock {
///             period: 100.0,
///             waveform: vec![0.0, 50.0],
///             propagation: ClockPropagation::Ideal,
///             sources: Vec::new(),
///             ..Default::default()
///         },
///     )].into(),
///     inputs: [(
///         "a".to_owned(),
///         InputConstraint {
///             transition_rise: 10.0,
///             transition_fall: 10.0,
///             driving_cell: Default::default(),
///             reference: InputReference::Unclocked { min: 10.0, max: 10.0 },
///         },
///     )].into(),
///     outputs: [(
///         "b".to_owned(),
///         OutputConstraint::new("vclk", 1.0, 5.0, 3.0),
///     )].into(),
///     wire_caps: Default::default(),
///     clock_groups: Vec::new(),
///     interclock_uncertainty: Default::default(),
///     exceptions: Vec::new(),
///     derate: Default::default(),
///     disabled: Vec::new(),
///     case_values: Vec::new(),
///     clock_gating: Default::default(),
///     drive_limits: Default::default(),
///     min_pulse_widths: Default::default(),
/// };
/// let detail = analyze_detailed(&netlist, &constraints, None, &AnalysisOptions::default())?;
///
/// // The analysis is the one `analyze` returns, and the loads are its own.
/// assert_eq!(detail.result, analyze(&netlist, &constraints)?);
/// assert_eq!(detail.nets, detail.result.loads);
/// // The input loads its driver with u1/A, and the output with its pin load.
/// assert_eq!(detail.nets.iter().map(|net| net.cap_ff).collect::<Vec<_>>(), [2.0, 3.0]);
///
/// // What reaches every vertex, in the order of the graph's vertices: the
/// // arrival and the slew of each edge under each analysis.
/// let at = |pin: &str| {
///     detail
///         .vertices
///         .iter()
///         .find(|vertex| netlist.report_name(vertex.terminal) == pin)
///         .expect("a pin of the netlist")
/// };
/// let arrival = |time: f64, slew: f64| Some(EdgeArrival { time, slew });
/// assert_eq!(at("a").data.max.rise, arrival(10.0, 10.0));
/// assert_eq!(at("a").data.min.fall, arrival(10.0, 10.0));
/// // The latest path to b rises at 34 ps behind a transition of 12 ps. The
/// // falling edge reaches b too, at 28 ps: it is no reported path.
/// assert_eq!(at("u1/ZN").data.max.rise, arrival(34.0, 12.0));
/// assert_eq!(at("b").data.max.fall, arrival(28.0, 12.0));
/// // The clock is virtual: no clock network reaches a pin.
/// assert_eq!(at("b").clock.max.rise, None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze_detailed(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: Option<&Spef>,
    options: &AnalysisOptions,
) -> Result<TimingDetail, StaError> {
    let graph = build_with_case(
        netlist,
        &GraphOptions {
            clear_preset_arcs: options.clear_preset_arcs,
        },
        &constraints.disabled,
        &constraints.case_values,
    )?;
    let constraints = generated::resolve(netlist, &graph, constraints, spef, options)?;
    let mut analyzer = Analyzer::new(netlist, &graph, &constraints, spef, options)?;
    let result = analyzer.run(None)?;
    Ok(TimingDetail {
        nets: result.loads.clone(),
        result,
        vertices: analyzer.vertex_timing(),
    })
}

/// What [`analyze_detailed`] states: the result of the analysis, the load of
/// every net bit, and what reaches every vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingDetail {
    /// The analysis, as [`analyze_with_options`] returns it.
    pub result: TimingResult,
    /// The load of each net bit, by [`NetId`].
    pub nets: Vec<NetLoad>,
    /// What reaches each vertex, in the order of [`TimingGraph::vertices`].
    pub vertices: Vec<VertexTiming>,
}

/// The load on the driver of a net bit.
#[derive(Debug, Clone, PartialEq)]
pub struct NetLoad {
    /// The Verilog spelling of the net bit.
    pub name: String,
    /// The total capacitance in fF of the net bit: its wire capacitance, the
    /// capacitance of the pins that load it and the pin load of an output
    /// port it reaches, as the [module documentation](self) describes.
    pub cap_ff: f64,
    /// The number of load terminals of the net bit, an output port included.
    pub fanout: u32,
}

/// The arrival and the slew of one edge at one vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeArrival {
    /// The arrival time in ps.
    pub time: f64,
    /// The slew in ps.
    pub slew: f64,
}

/// The arrival of each edge at one vertex under one analysis: `None` where
/// nothing reaches the edge.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeArrivals {
    /// The rising edge.
    pub rise: Option<EdgeArrival>,
    /// The falling edge.
    pub fall: Option<EdgeArrival>,
}

/// The arrivals of each analysis at one vertex.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AnalysisArrivals {
    /// Under `Min`.
    pub min: EdgeArrivals,
    /// Under `Max`.
    pub max: EdgeArrivals,
}

/// What reaches one vertex: a port bit or an instance pin.
///
/// The analysis keeps clock-network arrivals separate from data arrivals.
/// For a clock that also drives a timed data path, [`clock`](Self::clock)
/// describes its network waveform and [`data`](Self::data) its physical
/// arrival on the data path. Each view takes the worst time and slew of
/// each edge over its timing-exception states, independently.
#[derive(Debug, Clone, PartialEq)]
pub struct VertexTiming {
    /// The port bit or the pin.
    pub terminal: Terminal,
    /// The arrival of each data edge, under each analysis.
    pub data: AnalysisArrivals,
    /// The arrival of each edge of a clock that reaches the vertex, under
    /// each analysis.
    pub clock: AnalysisArrivals,
}

/// The timing constraints of a design. Construct them directly or use
/// `TimingConstraints::try_from(&parsed)` with [parsed SDC](crate::sdc::Constraints).
/// Times are in picoseconds, capacitances in femtofarads, and port and net
/// names use their Verilog spelling.
///
/// The timing exceptions name their objects as the SDC model does, by their
/// place in the netlist: a [`Terminal`], a [`NetId`], or the index of an
/// instance in [`Netlist::instances`]. Build them with the
/// [SDC model](crate::sdc) or convert them from a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimingConstraints {
    /// SDC electrical rules checked by guidance after timing analysis.
    pub drive_limits: crate::sdc::DriveLimits,
    /// The clocks, by name.
    pub clocks: BTreeMap<String, Clock>,
    /// The input ports timing starts at, by port name.
    pub inputs: BTreeMap<String, InputConstraint>,
    /// The output ports that are checked, by port name.
    pub outputs: BTreeMap<String, OutputConstraint>,
    /// The wire capacitance in fF, by any name of the wire. If more than
    /// one alias is present, their capacitances must agree.
    pub wire_caps: BTreeMap<String, f64>,
    /// What `set_clock_groups` states: no check is made between two clocks
    /// that any entry [separates](ClockGroups::separates). The [module
    /// documentation](self#clock-groups-and-uncertainty-between-clocks) says
    /// which paths that leaves out. A name that is no clock selects nothing.
    pub clock_groups: Vec<ClockGroups>,
    /// What `set_clock_uncertainty -from -to` states, by the launch and the
    /// capture clock and their waveform edges: the setup uncertainty in `max`
    /// and the hold uncertainty in `min`. A stated one replaces the capture
    /// clock's own,
    /// or that of its source port, for that pair; `None` leaves it in place.
    pub interclock_uncertainty: BTreeMap<(String, String), EdgeUncertainty>,
    /// The four SDC timing exceptions in command order. Unsupported
    /// selectors return [`StaError::UnsupportedException`].
    pub exceptions: Vec<Exception>,
    /// What `set_timing_derate` states for the design: the factors the
    /// delays are scaled by, 1.0 where no command stated one. The
    /// [module documentation](self#timing-derates) says which delays each
    /// factor scales.
    pub derate: TimingDerate,
    /// The timing that `set_disable_timing` leaves out of the graph the
    /// analysis builds. A check whose clock it cuts off is not made. An
    /// entry that selects nothing in the netlist has no effect.
    pub disabled: Vec<DisabledTiming>,
    /// The port bits and pins that `set_case_analysis` fixes to a logic value,
    /// which [`build_with_case`] propagates; a later entry for one of them
    /// replaces an earlier one.
    pub case_values: Vec<(Terminal, bool)>,
    /// What `set_clock_gating_check` states for the checks inferred at the
    /// enables of clock gates; [`ClockGating::default`] states nothing.
    pub clock_gating: ClockGating,
    /// What `set_min_pulse_width` states, which the [pulse width
    /// checks](self#minimum-pulse-width-and-minimum-period) apply in place
    /// of the library's limits.
    pub min_pulse_widths: crate::sdc::MinPulseWidths,
}

impl TimingConstraints {
    fn delay_clock(&self, port: &str, clock: &str) -> Result<&Clock, StaError> {
        self.clocks
            .get(clock)
            .ok_or_else(|| StaError::UnknownClock {
                port: port.to_owned(),
                clock: clock.to_owned(),
            })
    }

    fn has_delay_bounds(&self) -> bool {
        self.exceptions
            .iter()
            .any(|exception| matches!(exception, Exception::MinDelay(_) | Exception::MaxDelay(_)))
    }
}

/// A clock of the design. The [default](Clock::default) is an ideal
/// virtual clock of 100 ps with a 50 % duty cycle and no latency and no
/// uncertainty.
#[derive(Debug, Clone, PartialEq)]
pub struct Clock {
    /// The period in ps.
    pub period: f64,
    /// The edge times of the first period in ps, counted from the time the
    /// first rising edge of the waveform is at: a rising edge followed by a
    /// falling edge for a clock with a 50 % duty cycle. The first edge is
    /// where the cycle of the clock starts, and an edge keeps its place in
    /// the cycle whatever the waveform states: a `{50 90}` waveform rises at
    /// 50 ps and falls at 90 ps of every period.
    pub waveform: Vec<f64>,
    /// How the clock reaches the clock pins its network leads to.
    pub propagation: ClockPropagation,
    /// The input ports the clock is defined on, by name; empty for a virtual
    /// clock.
    pub sources: Vec<String>,
    /// What `set_clock_latency` states for the clock.
    pub latency: ClockLatency,
    /// The transition of an ideal clock at the pins its network reaches, in
    /// ps, as `set_clock_transition` states it: zero unless stated. The
    /// transition of the source port's [`InputConstraint`] does not reach
    /// them. A propagated clock takes no notice: its network is timed from
    /// that port.
    pub transition: Latency,
    /// What `set_clock_uncertainty` states on the clock: the margin its
    /// checks give up.
    pub uncertainty: Uncertainty,
    /// Effective setup and hold margins by source port. SDC conversion
    /// fills each omitted margin from [`Clock::uncertainty`] and preserves
    /// explicit zeroes. I/O references use the clock's own margins.
    pub port_uncertainty: BTreeMap<String, Uncertainty>,
    /// For a generated clock, what derives it from its master. Its
    /// [`Clock::period`] and [`Clock::waveform`] are the derived ones, and
    /// its one source is the port or `instance/pin` it starts at.
    pub generated: Option<GeneratedSource>,
}

/// The master of a generated clock, as SDC `create_generated_clock` relates
/// them. The analysis computes the source latency of the generated clock:
/// the delay of the master's path to its source, where the master is
/// propagated.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedSource {
    /// The name of the master clock.
    pub master: String,
    /// The port or `instance/pin` named by `-source`. The master's path to
    /// the generated clock's origin must pass through this terminal.
    pub source: String,
    /// The source latency `set_clock_latency -source` states on the
    /// generated clock. Each value stated here replaces the computed one.
    pub stated_latency: crate::sdc::Latency,
    /// The selected master transitions for the generated rise and fall.
    /// Explicit edges and undivided combinational clocks select an edge.
    /// With `None`, any master edge that reaches the target can contribute.
    pub master_edges: Option<[Transition; 2]>,
    /// Whether `-edges` selected the waveform. Only this form anchors a
    /// falling transition in the cycle that starts at the selected rise.
    pub explicit_edges: bool,
    /// `-combinational` of `create_generated_clock`: the path from `source`
    /// to the clock's pin passes through combinational arcs alone, and the
    /// clock-to-output arc of a register on it is left out of the latency.
    pub combinational: bool,
}

impl TimingConstraints {
    /// An edge of `clock`, one of these constraints' clocks: the phase it
    /// is paired and reported on, and the phase its arrivals are propagated
    /// from.
    ///
    /// A primary clock that masters no generated clock keeps the phase its
    /// waveform states. A generated clock and its primary master are timed
    /// together, so their edges are brought toward the first period. A
    /// primary master still propagates from its stated phase, so declaring
    /// a generated clock leaves what is measured in that frame alone, such
    /// as a non-sequential check: [`ClockEdge::translation`] moves a paired
    /// path onto the reported cycle. A generated clock propagates from the
    /// phase it is reported on. For explicit edges the selected rise anchors the whole waveform,
    /// including a fall that extends into the following period.
    fn timing_edge(&self, clock: &Clock, edge: Transition) -> Option<ClockEdge> {
        let stated = *clock.waveform.get(edge.index())?;
        let masters_one = || {
            self.clocks
                .values()
                .filter_map(|other| other.generated.as_ref())
                .any(|source| {
                    self.clocks
                        .get(&source.master)
                        .is_some_and(|master| std::ptr::eq(master, clock))
                })
        };
        if clock.generated.is_none() && !masters_one() {
            return Some(ClockEdge::new(stated, clock.period));
        }
        let selected_rise = clock
            .generated
            .as_ref()
            .filter(|source| source.explicit_edges)
            .map(|_| clock.waveform[0]);
        let phase = if stated >= clock.period && selected_rise.unwrap_or(stated) >= clock.period {
            stated - clock.period
        } else if stated < 0.0 {
            stated + clock.period
        } else {
            stated
        };
        Some(ClockEdge {
            phase,
            propagated: if clock.generated.is_some() {
                phase
            } else {
                stated
            },
            period: clock.period,
            late: phase >= clock.period,
            hold_start: selected_rise
                .filter(|rise| *rise >= clock.period)
                .map(|rise| rise - clock.period),
        })
    }

    /// An I/O delay references the falling phase in the first period,
    /// even when an explicit -edges waveform propagates its fall in the
    /// next cycle. The physical start at the generated pin keeps that cycle.
    fn io_edge(&self, clock: &Clock, edge: Transition) -> Option<ClockEdge> {
        let mut at = self.timing_edge(clock, edge)?;
        if edge == Transition::Fall && at.late && clock.waveform[0] < clock.period {
            at.phase -= at.period;
            at.propagated = at.phase;
            at.late = at.phase >= at.period;
        }
        Some(at)
    }

    /// The phase the arrivals of an edge are propagated from.
    fn clock_edge(&self, clock: &Clock, edge: Transition) -> Option<f64> {
        self.timing_edge(clock, edge).map(|edge| edge.propagated)
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            period: 100.0,
            waveform: vec![0.0, 50.0],
            propagation: ClockPropagation::Ideal,
            sources: Vec::new(),
            latency: ClockLatency::default(),
            transition: Latency::default(),
            uncertainty: Uncertainty::default(),
            port_uncertainty: BTreeMap::new(),
            generated: None,
        }
    }
}

impl Clock {
    /// The latency in ps of the edge `edge` under `analysis` where the clock
    /// is defined: the source latency.
    fn source_latency(&self, analysis: Analysis, edge: Transition) -> f64 {
        self.latency.source.get(analysis, edge)
    }

    /// The latency in ps of the edge `edge` under `analysis` that an input
    /// or an output delay counting from the clock pays: the source latency,
    /// and the network latency of an ideal clock, which has no network of
    /// its own to time. A propagated clock pays the source latency alone.
    fn reference_latency(&self, analysis: Analysis, edge: Transition) -> f64 {
        self.source_latency(analysis, edge)
            + match self.propagation {
                ClockPropagation::Ideal => self.latency.network.get(analysis, edge),
                ClockPropagation::Propagated => 0.0,
            }
    }
}

/// A clock latency in ps for each analysis and each edge of the clock's
/// source; zero where no command stated one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Latency {
    /// The early latency, which `-min` states.
    pub min: RiseFall<f64>,
    /// The late latency, which `-max` states.
    pub max: RiseFall<f64>,
}

impl Latency {
    /// The latency under `analysis` of the edge `edge`.
    pub fn get(self, analysis: Analysis, edge: Transition) -> f64 {
        let values = match analysis {
            Analysis::Min => self.min,
            Analysis::Max => self.max,
        };
        match edge {
            Transition::Rise => values.rise,
            Transition::Fall => values.fall,
        }
    }
}

/// What `set_clock_latency` states for a clock.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockLatency {
    /// `-source`: the latency from the clock's source to where the clock is
    /// defined, which moves the clock's source port. Every clock pays it.
    pub source: Latency,
    /// Without `-source`: the latency of the clock network. An ideal clock
    /// pays it at its registers' clock pins, in place of the delay of its
    /// network; a propagated clock does not, since its network is timed.
    pub network: Latency,
}

/// The clock uncertainty in ps: the margin a check gives up on account of
/// the clock, which reduces its slack.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Uncertainty {
    /// `-setup`: what a setup or a recovery check, and the late analysis of
    /// an output delay, pay.
    pub setup: f64,
    /// `-hold`: what a hold or a removal check, and the early analysis of an
    /// output delay, pay.
    pub hold: f64,
}

impl Uncertainty {
    /// The uncertainty under `analysis`: `setup` under `Max` and `hold`
    /// under `Min`.
    pub fn get(self, analysis: Analysis) -> f64 {
        match analysis {
            Analysis::Min => self.hold,
            Analysis::Max => self.setup,
        }
    }

    /// The term the uncertainty adds to the required time under `analysis`,
    /// or `None` when there is none.
    fn adjustment(self, analysis: Analysis) -> Option<Adjustment> {
        let value = self.get(analysis);
        (value != 0.0).then_some(match analysis {
            Analysis::Min => Adjustment::HoldUncertainty(value),
            Analysis::Max => Adjustment::SetupUncertainty(value),
        })
    }
}

/// How a clock reaches the clock pins its network leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClockPropagation {
    /// An ideal clock keeps the time and transition of the source edge
    /// throughout its network.
    #[default]
    Ideal,
    /// A propagated clock: its edges travel through the network, which delays
    /// them and degrades their transitions.
    Propagated,
}

/// What constrains an input port: when its signal arrives, how fast it
/// switches, and which reference each analysis uses.
///
/// The transitions are measured between the thresholds of the library the
/// netlist was linked against, as the transitions of its cells are: a
/// constraint has no thresholds of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct InputConstraint {
    /// The transition of the rising edge in ps, where no driving cell
    /// drives that edge under the analysis.
    pub transition_rise: f64,
    /// The transition of the falling edge in ps, where no driving cell
    /// drives that edge under the analysis.
    pub transition_fall: f64,
    /// What `set_driving_cell` states: the Liberty cell that drives the port,
    /// for each edge and each analysis. Where the port has one, the analysis
    /// reads the delay and the transition of its arc at the load of the
    /// port's net bit in place of `transition_rise` and `transition_fall`
    /// ([driving cells](self#driving-cells)).
    pub driving_cell: DrivingCells,
    /// The launch reference for paths starting at this input.
    pub reference: InputReference,
}

/// How an input arrival is timed.
#[derive(Debug, Clone, PartialEq)]
pub enum InputReference {
    /// Explicit arrivals in ps with no named clock. At a physical clock
    /// source these delay the clock waveform itself.
    Unclocked { min: f64, max: f64 },
    /// External data launches, one per reference clock edge.
    Clocked(Vec<IoDelay>),
    /// Only a matching path delay bound can time this input.
    PathDelayOnly,
}

impl InputReference {
    /// Launch both data transitions from the rising edge of one clock.
    pub fn clock(name: impl Into<String>, min: f64, max: f64) -> Self {
        Self::Clocked(vec![IoDelay::both(name.into(), min, max)])
    }

    fn clock_port_delays(&self) -> [f64; 2] {
        match *self {
            Self::Unclocked { min, max } => [min, max],
            _ => [0.0; 2],
        }
    }
}

/// What constrains an output port and the load it drives.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputConstraint {
    /// External delays, one per reference clock edge.
    pub delays: Vec<IoDelay>,
    /// The capacitance in fF of the pin the port drives.
    pub pin_load: f64,
}

impl OutputConstraint {
    /// Check both data transitions against the rising edge of one clock.
    pub fn new(clock: impl Into<String>, min: f64, max: f64, pin_load: f64) -> Self {
        Self {
            delays: vec![IoDelay::both(clock.into(), min, max)],
            pin_load,
        }
    }
}

/// A `set_case_analysis` value that differs from the one the logic before it
/// gives the same pin, which OpenSTA 3.1.0 warns of. The stated value holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseWarning {
    /// The port bit or the pin, as a report names it.
    pub pin: String,
    /// The value the constraint states.
    pub value: bool,
    /// The value that the netlist and the other constraints give it.
    pub propagated: bool,
}

/// The result of [`analyze`].
#[derive(Debug, Clone, PartialEq)]
pub struct TimingResult {
    /// The case values that the logic before them contradicts.
    pub case_conflicts: Vec<CaseWarning>,
    /// The worst timed path to each endpoint that timing reaches, under each
    /// analysis: by endpoint name, the earliest paths before the latest ones.
    /// An endpoint is a pin with a check or an output with an output delay
    /// or path delay bound. An endpoint with no timed path is omitted.
    pub paths: Vec<Path>,
    /// Each endpoint and analysis with no entry in [`paths`](Self::paths),
    /// by pin name, `Min` before `Max`. Here an endpoint is a pin with a
    /// timing check, or an output or bidirectional port, whether or not the
    /// constraints give it an output delay.
    pub untimed: Vec<UntimedEndpoint>,
    /// The clock gates with at least one clocking output whose active level
    /// could not be determined, sorted by enable pin.
    pub unchecked_gates: Vec<UncheckedClockGate>,
    /// The delay of every arc and wire and the value of every check that an
    /// arrival reaches, under both analyses: what a back-annotation states.
    pub annotations: Annotations,
    /// The timing exceptions that match no path, in the order of the
    /// constraints. Empty without exceptions, or when each matches a path.
    pub unmatched: Vec<UnmatchedException>,
    /// The least slack over the timed paths through each pin, under each
    /// analysis: by pin name, the earliest paths before the latest ones. A
    /// pin no timed path passes is left out.
    pub slacks: Vec<PinSlack>,
    /// The largest slew at each pin over physical transitions and timed
    /// arrivals, on both edges and under both analyses, by pin name.
    /// Pins with no transition, including constant ties, are omitted.
    pub slews: Vec<PinSlew>,
    /// The load of every net bit, in the order of [`Netlist::nets`]: its
    /// nominal capacitance and its number of load terminals. The tables of a
    /// driver are read at the capacitance of the edge
    /// ([the model](self#the-model)).
    pub loads: Vec<NetLoad>,
    /// The minimum pulse width and minimum period checks of the pins of the
    /// design that have such a limit, as the [module
    /// documentation](self#minimum-pulse-width-and-minimum-period)
    /// describes. Their slacks are not part of the slacks of the paths.
    pub clock_limits: ClockLimits,
}

/// An endpoint that no path is timed to under one analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntimedEndpoint {
    /// The port, or `instance/pin`.
    pub pin: String,
    /// The analysis without a path.
    pub analysis: Analysis,
}

/// The largest slew at one pin over its physical transitions and timed arrivals.
#[derive(Debug, Clone, PartialEq)]
pub struct PinSlew {
    /// The port, or `instance/pin`, as a timing report writes it.
    pub pin: String,
    /// The largest transition in ps at the pin, over both edges and both
    /// analyses.
    pub slew: f64,
}

/// The least slack over the timed paths through one pin under one analysis.
///
/// The slack of a path that passes through a pin is its slack where it ends;
/// a pin keeps the least over the timed paths through it, with the arrival
/// and the required time of that path at the pin. Both times are on the
/// launch waveform used by the forward sweep. A reported path may shift
/// both times to the cycle of its check or the origin of a delay bound.
#[derive(Debug, Clone, PartialEq)]
pub struct PinSlack {
    /// The port, or `instance/pin`, as a timing report writes it.
    pub pin: String,
    /// The analysis the paths were timed with.
    pub analysis: Analysis,
    /// The arrival time at the pin in ps on the worst path through it.
    pub arrival: f64,
    /// The required time at the pin in ps on that path.
    pub required: f64,
    /// The slack in ps; negative when the worst path through the pin fails.
    pub slack: f64,
}

/// A timing exception that matches no path of the design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmatchedException {
    /// Where the exception is in [`TimingConstraints::exceptions`], from zero.
    pub index: usize,
    /// Its command with the objects by name, as `set_false_path -setup -from
    /// ff1/CK -to ff2/D` is written.
    pub command: String,
}

/// A delay under each analysis. A field is `None` where no arrival under that
/// analysis gives one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MinMax {
    /// The delay under `Analysis::Min`.
    pub min: Option<f64>,
    /// The delay under `Analysis::Max`.
    pub max: Option<f64>,
}

impl MinMax {
    /// Whether either analysis gives a delay.
    pub fn is_stated(self) -> bool {
        self.min.is_some() || self.max.is_some()
    }
}

/// What a back-annotation of an analysis states: the delay of every cell arc
/// and every wire, and the value of every check, that an arrival reaches.
/// [`sdf::write`](crate::sdf::write) turns it into an SDF file.
///
/// # Cell arcs
///
/// The arcs from one pin of an instance to another are stated together, as
/// one entry, whether the cell states them in one `timing()` group or in
/// several: a condition on an arc (`when`) is neither read nor written. For
/// each output edge, the delay is read from the table of an arc at the
/// transition the analysis kept at the pin the arc starts from, for the
/// input edge that gives the output, and at the load of the net the arc
/// ends in. Under `Min` the tables are read at the transitions of the `Min`
/// analysis, under `Max` at those of the `Max` analysis. Under
/// [`WireModel::EffectiveCapacitance`],
/// [`WireModel::EffectiveCapacitanceRamp`] and
/// [`WireModel::EffectiveCapacitanceRampWire`] the load of a net bit with
/// extracted parasitics is the effective capacitance the forward sweep timed
/// the arc at, so the two agree.
///
/// * **One input edge per output edge.** A `positive_unate` or
///   `negative_unate` arc gives each output edge from one input edge alone,
///   and so does a `combinational_rise` or `combinational_fall` arc, which
///   gives one output edge alone.
/// * **Several input edges for one output edge.** A `non_unate` arc, and an
///   arc that states no `timing_sense`, gives each output edge from both
///   input edges, at the transition each of them has kept. The delay stated
///   is the one on the arrival the analysis keeps at the pin: the earliest
///   under `Min` and the latest under `Max`, and of two that arrive equally
///   late the one visited last, a rising input edge before a falling one is
///   visited, so the rising one is kept. The same choice is made over the
///   arcs of several `timing()` groups between the same two pins. A delay
///   so stated is the delay of that arc on the path a timing report lists.
/// * Three-state enable and disable arcs are omitted. The two output delays
///   in an [`ArcDelays`] cannot distinguish transitions to and from high impedance.
/// * **One output edge alone, by its type.** A `clear` arc gives a falling
///   output edge alone and a `preset` arc a rising one, from the input edges
///   its `timing_sense` names. Its other output edge is left empty under
///   that analysis: `None` here, `()` in the file.
/// * **Several arrivals on one input edge.** When clocks meet at a pin,
///   each brings its own slew. Each eligible arrival is timed through the
///   arc before choosing the earliest or latest arrival at the output,
///   keeping the last visited on a tie.
/// * **An arc that no arrival reaches** has no transition to read its tables
///   at. It is left out, and so is an instance left with neither an arc nor
///   a check. Where only one output edge of an arc is reached, the other is
///   left empty under that analysis: `None` here, an empty triple `()` in
///   the file, which annotates nothing. No value is invented for either.
/// * **An ideal clock network** is stated with the table delays of its cells
///   and the wire delays of its nets, although the analysis lets the clock
///   through them unchanged. Each pin of such a network keeps the transition
///   of the clock's source port. The delay table is read at that transition
///   and, under [`WireModel::EffectiveCapacitance`],
///   [`WireModel::EffectiveCapacitanceRamp`] and
///   [`WireModel::EffectiveCapacitanceRampWire`], at the effective delay load;
///   under the latter two the transition table is read too, where the arc
///   states one, to fit the source, and without it the source is a step. An
///   arc of the network without a delay table is left empty.
///
/// # Wires
///
/// A net bit with extracted parasitics states the delay from its driver to
/// each of its loads after the [`WireModel`] of the analysis, whether the net
/// carries data or an ideal clock. The Elmore delay and the two-moment 50 %
/// delay of a step response are the same for both edges and under both
/// analyses. Under [`WireModel::TwoMomentRamp`] and
/// [`WireModel::EffectiveCapacitanceRampWire`] each is the delay behind the
/// slew of that edge at the driver under that analysis, the one its arrivals
/// used; where no arrival reaches the driver the end is `None`, and a wire
/// with no end stated is left out. A net bit without parasitics
/// delays nothing and states nothing. A wire's effect on the slew is not
/// stated by itself: it is in the delays and check values that the tables
/// give at the slew it leaves at a load.
///
/// # Checks
///
/// A check states a value for a rising and for a falling data edge that an
/// arrival reaches and whose table the check states, which a recovery or
/// removal check does for one edge alone. Each end of the two is read from
/// the tables of the check the way the analysis reads them for a reported
/// path: at the transition of the data edge under one analysis and at the
/// transition of the clock edge under the other, the earliest clock with the
/// latest data. The min end is the `Min` analysis, and the max end the `Max`
/// analysis. So the setup time or the recovery time of a reported path is
/// the max end of its check, and the hold time or the removal time of a
/// reported path its min end. An end is `None` when no arrival reaches the
/// data edge under its analysis, or the clock pin under the other. A check
/// the cell states twice is stated twice.
///
/// Nothing here is read from a file. [`Annotations`] follows the netlist it
/// was computed from: it names instances and pins by their indices in it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Annotations {
    /// Each instance with an arc or a check that an arrival reaches, in the
    /// order of [`Netlist::instances`].
    pub cells: Vec<CellAnnotations>,
    /// Each wire an extracted net bit delays, in the order of the graph's
    /// net edges.
    pub wires: Vec<WireDelay>,
}

/// The arcs and the checks of one instance that an arrival reaches.
#[derive(Debug, Clone, PartialEq)]
pub struct CellAnnotations {
    /// The instance, as an index into [`Netlist::instances`].
    pub instance: usize,
    /// The delay arcs from one pin of the instance to another, in the order
    /// the cell first states each pair of pins.
    pub arcs: Vec<ArcDelays>,
    /// The checks on its pins, in the order the cell states them.
    pub checks: Vec<CheckValues>,
}

/// The delay of the arcs from one pin of an instance to another, for each
/// output edge and under each analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct ArcDelays {
    /// The pin the arcs start from, as an index into the instance's `pins`.
    pub from: usize,
    /// The pin they end at, likewise.
    pub to: usize,
    /// The delay to a rising edge at the pin the arcs end at.
    pub rise: MinMax,
    /// The delay to a falling edge there.
    pub fall: MinMax,
}

/// The value of one timing check for each data edge and under each
/// analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckValues {
    /// The checked pin, as an index into the instance's `pins`.
    pub pin: usize,
    /// The related pin of the check, likewise.
    pub related: usize,
    /// Which check it is: [`TimingType::SetupRising`], [`TimingType::SetupFalling`],
    /// [`TimingType::HoldRising`], [`TimingType::HoldFalling`],
    /// [`TimingType::RecoveryRising`], [`TimingType::RecoveryFalling`],
    /// [`TimingType::RemovalRising`], [`TimingType::RemovalFalling`],
    /// [`TimingType::NonSeqSetupRising`] or [`TimingType::NonSeqHoldRising`].
    pub timing_type: TimingType,
    /// The value for a rising data edge.
    pub rise: MinMax,
    /// The value for a falling data edge.
    pub fall: MinMax,
}

/// The delay of the wire of an extracted net bit from its driver to one of
/// its loads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireDelay {
    /// The net bit whose wire delays.
    pub net: NetId,
    /// The terminal that drives the net bit.
    pub driver: Terminal,
    /// The load terminal the wire reaches.
    pub load: Terminal,
    /// The delay in ps of a rising edge, under the [`WireModel`] of the
    /// analysis.
    pub rise: MinMax,
    /// The delay in ps of a falling edge.
    pub fall: MinMax,
}

impl TimingResult {
    /// The least slack over the paths in ps, or zero when none is negative.
    pub fn worst_negative_slack(&self) -> f64 {
        self.negative_slacks().fold(0.0, f64::min)
    }

    /// The sum of the negative slacks in ps, or zero when none is negative.
    pub fn total_negative_slack(&self) -> f64 {
        self.negative_slacks().sum()
    }

    fn negative_slacks(&self) -> impl Iterator<Item = f64> + '_ {
        self.paths
            .iter()
            .map(|path| path.slack)
            .filter(|&slack| slack < 0.0)
    }
}

/// The worst path to one endpoint under one analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// The analysis the path was timed with.
    pub analysis: Analysis,
    /// The kind of the check the path is timed against:
    /// [`CheckKind::Output`] at an output port, and `None` at a pin that
    /// only a path delay bound of no kind times, such as the enable of an
    /// inferred clock gate.
    pub check: Option<CheckKind>,
    /// Where the path starts: an input port, or the instance that launches it
    /// through a clock-to-output arc.
    pub startpoint: String,
    /// The output port, or `instance/pin`, the path ends at.
    pub endpoint: String,
    /// Name of the capture clock. Empty when only a delay bound applies
    /// and the endpoint has no capture clock.
    pub clock: String,
    /// The arrival time at the endpoint in ps.
    pub arrival: f64,
    /// The required time at the endpoint in ps.
    pub required: f64,
    /// The slack in ps; negative when the check fails.
    pub slack: f64,
    /// Capture time before adjustments in ps. For a bounded path this is
    /// the capture latency alone. Adding the signed adjustments gives the
    /// required time.
    pub capture: f64,
    /// What turns the capture time into the required time.
    pub adjustments: Vec<Adjustment>,
    /// The factor `set_timing_derate -cell_check` scaled the library check
    /// value of this path by, where a factor other than 1.0 did. The check's
    /// term in [`adjustments`](Self::adjustments) is the scaled value.
    pub check_derate: Option<f64>,
    /// The time at the launch port before the first pin or arc delay.
    /// Absent when the trace begins at an internal pin without a clock.
    pub launch_reference: Option<PathReference>,
    /// The time at the capture clock's source port, or the reference for
    /// an output delay. Absent for a check without a capture clock.
    pub capture_reference: Option<PathReference>,
    /// The pins from the startpoint to the endpoint. A register launch puts
    /// the pins of its clock network first, from the clock's source port.
    pub points: Vec<PathPoint>,
    /// The pins of the capture clock network, from the clock's source port to
    /// the capture pin. For a bounded path the network starts at the bound.
    /// Empty at an output or without a clock.
    pub capture_points: Vec<PathPoint>,
    /// What the path borrows from each latch it goes through, and from the
    /// latch it ends at when it ends at the data pin of one, in the order a
    /// signal travels them. Empty for a path through no latch, and for every
    /// hold path.
    pub borrows: Vec<LatchBorrow>,
}

/// What a path borrows from a latch: the time its data arrived after the
/// edge that opened the latch, which the path takes from the logic behind
/// the latch.
#[derive(Debug, Clone, PartialEq)]
pub struct LatchBorrow {
    /// The data pin of the latch, as `instance.pin`.
    pub pin: String,
    /// The time in ps the data borrowed: how long after the opening edge of
    /// the latch it reached the data pin, or zero where it arrived before
    /// that edge and waited for it.
    pub borrowed: f64,
    /// The most the latch can lend in ps: the time it is open, from the
    /// opening edge to the closing edge, less the setup time the path reads
    /// and the setup uncertainty of the capturing clock.
    pub limit: f64,
}

/// The kind of a timing check: what a path at an endpoint is timed against.
///
/// The order is the one reports list the checks of an endpoint in: setup,
/// hold, recovery, removal, then the external delay of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckKind {
    /// A setup check, timed under [`Analysis::Max`].
    Setup,
    /// A hold check, timed under [`Analysis::Min`].
    Hold,
    /// A recovery check, timed under [`Analysis::Max`].
    Recovery,
    /// A removal check, timed under [`Analysis::Min`].
    Removal,
    /// The external delay of an output port, timed under both analyses.
    Output,
    /// The setup check of a clock gate's enable, timed under
    /// [`Analysis::Max`].
    GatingSetup,
    /// The hold check of a clock gate's enable, timed under
    /// [`Analysis::Min`].
    GatingHold,
}

impl CheckKind {
    /// The kind of a check of `timing_type`: `None` for a `timing_type`
    /// that is no setup, hold, recovery or removal check, which no check of
    /// a graph is.
    fn of(timing_type: TimingType) -> Option<Self> {
        match timing_type {
            TimingType::SetupRising | TimingType::SetupFalling | TimingType::NonSeqSetupRising => {
                Some(Self::Setup)
            }
            TimingType::HoldRising | TimingType::HoldFalling | TimingType::NonSeqHoldRising => {
                Some(Self::Hold)
            }
            TimingType::RecoveryRising | TimingType::RecoveryFalling => Some(Self::Recovery),
            TimingType::RemovalRising | TimingType::RemovalFalling => Some(Self::Removal),
            _ => None,
        }
    }
}

impl fmt::Display for CheckKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Setup => "setup",
            Self::Hold => "hold",
            Self::Recovery => "recovery",
            Self::Removal => "removal",
            Self::Output => "output",
            Self::GatingSetup => "gating setup",
            Self::GatingHold => "gating hold",
        })
    }
}

/// The least slack at one endpoint under one kind of check and one analysis.
///
/// A [`Path`] is the worst path to an endpoint under an analysis, whatever
/// its check: at a pin with a setup and a recovery check, one of the two
/// is kept under [`Analysis::Max`]. This keeps each kind apart, so that
/// every check an endpoint has is stated, and a corner that fails one but
/// not the other is seen to. A path delay bound times the check of the pin
/// it ends at under the kind of that check.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckSlack {
    /// The port, or `instance/pin`, as a timing report writes it.
    pub endpoint: String,
    /// The kind of the check.
    pub check: CheckKind,
    /// The analysis the check is timed under.
    pub analysis: Analysis,
    /// The least slack in ps over the timed paths of the check; negative
    /// when the worst of them fails.
    pub slack: f64,
}

/// The terms before the pins of a launch or capture trace, in ps.
/// Their sum is the time at the first port or the reference for an output
/// delay, on the cycle of the trace.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PathReference {
    /// Waveform edge on the cycle shown by the trace. A bounded capture
    /// trace starts at the path delay bound. An unclocked input starts at zero.
    pub edge: f64,
    /// Source latency at a physical clock port. At an I/O reference this
    /// also includes the network latency of an ideal clock.
    pub latency: f64,
    /// External input delay, including any explicit arrival at a clock port.
    /// Zero for an output capture.
    pub input_delay: f64,
}

impl PathReference {
    fn io(
        constraints: &TimingConstraints,
        clock: &Clock,
        edge: Transition,
        analysis: Analysis,
        input_delay: f64,
    ) -> Option<Self> {
        Some(Self {
            edge: constraints.io_edge(clock, edge)?.propagated,
            latency: clock.reference_latency(analysis, edge),
            input_delay,
        })
    }

    fn time(self) -> f64 {
        self.edge + self.latency + self.input_delay
    }

    fn shifted(self, shift: f64) -> Self {
        Self {
            edge: self.edge + shift,
            ..self
        }
    }
}

/// A term between the capture time and the required time of a [`Path`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Adjustment {
    /// The explicit setup or recovery requirement in ps.
    MaxDelay(f64),
    /// The explicit hold or removal requirement in ps.
    MinDelay(f64),
    /// The external delay of an output port in ps, which comes off the
    /// capture time.
    OutputDelay(f64),
    /// The setup time of a check in ps, which comes off the capture time.
    Setup(f64),
    /// The hold time of a check in ps, which adds to the capture time.
    Hold(f64),
    /// The setup margin between two cell pins, relative to a zero-cycle reference.
    NonSeqSetup(f64),
    /// The hold margin between two cell pins, relative to a zero-cycle reference.
    NonSeqHold(f64),
    /// The recovery time of a check in ps, which comes off the capture time.
    Recovery(f64),
    /// The removal time of a check in ps, which adds to the capture time.
    Removal(f64),
    /// The setup margin of an inferred clock gating check in ps, which comes
    /// off the capture time.
    GatingSetup(f64),
    /// The hold margin of an inferred clock gating check in ps, which adds to
    /// the capture time.
    GatingHold(f64),
    /// The setup clock uncertainty in ps, which comes off the capture time
    /// of a setup or a recovery check and of the late analysis of an output.
    SetupUncertainty(f64),
    /// The hold clock uncertainty in ps, which adds to the capture time of a
    /// hold or a removal check and of the early analysis of an output.
    HoldUncertainty(f64),
    /// The clock reconvergence pessimism given back to a setup or a
    /// recovery check, to the late analysis of a bounded path, or to that
    /// of an output delay that counts from a propagated generated clock,
    /// in ps: no more than the early and the late clock arrival at the last
    /// pin its launch and capture clock paths share differ by. It adds to
    /// the required time, after the uncertainty of the clock.
    SetupReconvergence(f64),
    /// The clock reconvergence pessimism given back to a hold or a removal
    /// check, to the early analysis of a bounded path, or to that of an
    /// output delay that counts from a propagated generated clock, in ps.
    /// It comes off the required time, after the uncertainty of the clock.
    HoldReconvergence(f64),
}

impl Adjustment {
    /// The term in ps as it enters the required time.
    pub fn signed(self) -> f64 {
        match self {
            Self::OutputDelay(delay)
            | Self::NonSeqSetup(delay)
            | Self::Setup(delay)
            | Self::Recovery(delay)
            | Self::GatingSetup(delay)
            | Self::SetupUncertainty(delay)
            | Self::HoldReconvergence(delay) => -delay,
            Self::MaxDelay(delay)
            | Self::MinDelay(delay)
            | Self::NonSeqHold(delay)
            | Self::Hold(delay)
            | Self::Removal(delay)
            | Self::GatingHold(delay)
            | Self::HoldUncertainty(delay)
            | Self::SetupReconvergence(delay) => delay,
        }
    }
}

/// One pin along a [`Path`].
#[derive(Debug, Clone, PartialEq)]
pub struct PathPoint {
    /// The port, or `instance/pin` as a timing report writes it. A diagnostic
    /// names the same pin `instance.pin`, as [`Netlist::name`] does.
    pub pin: String,
    /// The edge of the signal at the pin.
    pub transition: Transition,
    /// The arrival time at the pin in ps.
    pub arrival: f64,
    /// The delay in ps of what produced the edge: of the arc of a cell, or
    /// of the wire of a net bit with extracted parasitics. Zero at the
    /// startpoint, unless a driving cell drives its port
    /// ([driving cells](self#driving-cells)), and at a pin that receives a
    /// net bit without parasitics or ideal clock latency.
    pub delay: f64,
    /// The part of `delay` in ps that no arc or wire produced: the network
    /// latency of an ideal clock ([`ClockLatency::network`]), at the pin
    /// where the clock pays it. Zero elsewhere.
    pub clock_latency: f64,
    /// What the signal took to reach the pin from the point before it.
    pub source: PointSource,
    /// The part of `delay` in ps that data waited at a latch for its
    /// opening edge. Zero except across the data-to-output arc of a latch.
    pub latch_wait: f64,
    /// The factor `set_timing_derate` scaled the arc or wire delay of this
    /// stage by, where a factor other than 1.0 did; `None` elsewhere. `delay`
    /// is the scaled increment.
    pub derate: Option<f64>,
    /// The slew at the pin in ps.
    pub slew: f64,
    /// The capacitance in fF of the net the pin drives, if it drives one,
    /// while the net switches to [`transition`](Self::transition).
    pub cap: Option<f64>,
    /// The number of load terminals of the net the pin drives, if it drives
    /// one.
    pub fanout: Option<u32>,
}

/// How a signal reaches a [`PathPoint`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointSource {
    /// The first point of the trace.
    Start,
    /// Along a net, from the point before.
    Wire,
    /// Through a delay arc of the cell, from the point before.
    Arc {
        /// Whether the arc launches data from a clock (or latch enable) pin.
        clock_to_output: bool,
    },
}

/// The edge of a signal at a pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Transition {
    /// Logic 0 to 1.
    Rise,
    /// Logic 1 to 0.
    Fall,
}

impl Transition {
    fn index(self) -> usize {
        match self {
            Self::Rise => 0,
            Self::Fall => 1,
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::Rise => Self::Fall,
            Self::Fall => Self::Rise,
        }
    }
}

impl fmt::Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rise => "rise",
            Self::Fall => "fall",
        })
    }
}

/// The error of a check at `pin` whose two clocks pair no edges.
fn pair_error(
    error: PairError,
    pin: String,
    launch: ClockEdge,
    capture_name: &str,
    capture: ClockEdge,
) -> StaError {
    let name = capture_name.to_owned();
    match error {
        PairError::NoCommonPeriod => StaError::NoCommonPeriod {
            pin,
            launch_period: launch.period,
            capture: name,
            capture_period: capture.period,
            limit: MAX_COMMON_CYCLES,
        },
        PairError::Unresolved => StaError::UnresolvedEdges {
            pin,
            launch_phase: launch.phase,
            capture: name,
            capture_phase: capture.phase,
        },
    }
}

/// The edges in the order the analysis visits them. Among candidates that
/// bring the same arrival the one visited last is kept, so a rising edge wins
/// over a falling one.
const EDGES: [Transition; 2] = [Transition::Fall, Transition::Rise];

/// The edges by [`Transition::index`].
const EDGES_BY_INDEX: [Transition; 2] = [Transition::Rise, Transition::Fall];

/// The delay flavour a path is timed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Analysis {
    /// Earliest arrivals: the hold (min-delay) analysis.
    Min,
    /// Latest arrivals: the setup (max-delay) analysis.
    Max,
}

impl Analysis {
    fn index(self) -> usize {
        match self {
            Self::Min => 0,
            Self::Max => 1,
        }
    }

    /// The analysis the capture clock of a check timed under this one is
    /// read from: the earliest one under `Max`, the latest one under `Min`.
    fn opposite(self) -> Self {
        match self {
            Self::Min => Self::Max,
            Self::Max => Self::Min,
        }
    }

    /// The one of two times this analysis keeps: the smaller under `Min`, the
    /// larger under `Max`.
    fn worst(self, a: f64, b: f64) -> f64 {
        match self {
            Self::Min => a.min(b),
            Self::Max => a.max(b),
        }
    }

    /// Whether `a` is the worse arrival of the two under this analysis.
    fn is_worse(self, a: f64, b: f64) -> bool {
        match self {
            Self::Min => a < b,
            Self::Max => a > b,
        }
    }

    /// The slack of a path, which passes when its slack is not negative.
    fn slack(self, arrival: f64, required: f64) -> f64 {
        match self {
            Self::Min => arrival - required,
            Self::Max => required - arrival,
        }
    }
}

impl fmt::Display for Analysis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Min => "min",
            Self::Max => "max",
        })
    }
}

const ANALYSES: [Analysis; 2] = [Analysis::Min, Analysis::Max];

/// Why a netlist could not be analyzed.
#[derive(Debug, Clone, PartialEq)]
pub enum StaError {
    /// A generated clock derives from a clock the constraints do not have.
    UnknownMasterClock { clock: String, master: String },
    /// A generated clock's selected master terminal is absent from the netlist.
    UnknownGeneratedMasterSource { clock: String, pin: String },
    /// A generated clock derives from itself, through its masters.
    GeneratedClockLoop { clock: String },
    /// A generated clock starts at exactly one port or pin.
    GeneratedClockSources { clock: String },
    /// The netlist has no timing graph: [`build`](crate::graph::build)
    /// refused it.
    Graph(GraphError),
    /// A sequential check has no clock edge to capture on.
    NoCaptureClock {
        /// The checked pin, as `instance.pin`.
        pin: String,
        /// The clock pin of the check, as `instance.pin`.
        clock_pin: String,
    },
    /// A clock states no edges.
    NoEdges {
        /// The name of the clock.
        clock: String,
    },
    /// The period of a clock is zero or negative.
    NonPositivePeriod {
        /// The name of the clock.
        clock: String,
    },
    /// A path counts from an edge of a clock whose period has no common
    /// period with that of its capture clock within the limit: the edges
    /// the check pairs cannot be found, and the analysis refuses to guess.
    NoCommonPeriod {
        /// The endpoint of the path, as a port or `instance.pin`.
        pin: String,
        /// The period in ps of the clock the path counts from.
        launch_period: f64,
        /// The clock that captures the path.
        capture: String,
        /// The period in ps of the capture clock.
        capture_period: f64,
        /// The most cycles of either clock a common period may span.
        limit: usize,
    },
    /// The waveforms of a launch and a capture clock are so far from zero,
    /// or from each other, that their adjacent edges cannot be told apart.
    UnresolvedEdges {
        /// The pin the check is at.
        pin: String,
        /// The time of the launch edge in ps.
        launch_phase: f64,
        /// The name of the capture clock.
        capture: String,
        /// The time of the capture edge in ps.
        capture_phase: f64,
    },
    /// Data that counts from an edge of a clock reaches a latch enabled by
    /// a clock of another period. A latch is timed within one period: its
    /// data waits for the opening edge of the cycle it arrives in, and
    /// borrows from the time since that edge.
    LatchClockPeriod {
        /// The data pin of the latch, as `instance.pin`.
        pin: String,
        /// The period in ps of the clock the data counts from.
        launch_period: f64,
        /// The clock that enables the latch.
        enable: String,
        /// The period in ps of that clock.
        enable_period: f64,
    },
    /// A constraint or computed timing value is NaN or infinite.
    NonFinite {
        /// What the number is, for example `period of clock "vclk"`.
        what: String,
    },
    /// A scope of [`TimingConstraints::min_pulse_widths`] names a clock the
    /// constraints do not have, or an instance or leaf pin the netlist does
    /// not have.
    UnknownPulseScope {
        /// The scope that selects nothing.
        scope: crate::sdc::PulseScope,
    },
    /// A width of [`TimingConstraints::min_pulse_widths`] is negative.
    NegativePulseWidth {
        /// What states the width.
        scope: crate::sdc::PulseScope,
        /// The width in ps.
        value: f64,
    },
    /// A factor of [`TimingConstraints::derate`] is not a positive number.
    InvalidDerate {
        /// What the factor is, for example `late clock cell delay derate`.
        what: String,
        /// The factor.
        value: f64,
    },
    /// A wire or load terminal contributes a negative capacitance to its net.
    NegativeCapacitance {
        /// The wire or pin load and its location.
        what: String,
        /// The offending capacitance in fF.
        value: f64,
    },
    /// Aliases of the same wire specify different wire capacitances.
    ConflictingWireLoads {
        /// The first net bit of the wire, by name.
        wire: String,
        /// One alias's capacitance in fF.
        first: f64,
        /// Another alias's capacitance in fF.
        second: f64,
    },
    /// An input constraint names a port that is not an input port of the
    /// module.
    UnknownInputPort {
        /// The name of the port.
        port: String,
    },
    /// The driving cell of an input port names a cell, a pin or an arc the
    /// library does not have. The SDC reader refuses each at its command;
    /// this is for constraints built in Rust.
    DrivingCell {
        /// The name of the port.
        port: String,
        /// What the library lacks.
        problem: SdcErrorKind,
    },
    /// An output constraint names a port that is not an output port of the
    /// module.
    UnknownOutputPort {
        /// The name of the port.
        port: String,
    },
    /// A wire capacitance names a net bit the module does not have.
    UnknownNet {
        /// The name of the net bit.
        net: String,
    },
    /// A port delay names a clock that is not defined.
    UnknownClock {
        /// The name of the port the constraint is on.
        port: String,
        /// The name of the clock.
        clock: String,
    },
    /// A clock is defined on a port that is not an input port of the module.
    UnknownClockSource {
        /// The name of the clock.
        clock: String,
        /// The name of the port.
        port: String,
    },
    /// A clock is defined on a port without an input constraint, so the
    /// clock has no transition to launch with.
    UnconstrainedClockSource {
        /// The name of the clock.
        clock: String,
        /// The name of the port.
        port: String,
    },
    /// A path or a check needs a table an arc does not state.
    MissingTable {
        /// The name of the cell.
        cell: String,
        /// The pin the arc sits on, as `instance.pin`.
        pin: String,
        /// The related pin of the arc, as the library names it.
        related_pin: String,
        /// The missing table: `cell_rise`, `cell_fall`, `rise_transition`,
        /// `fall_constraint`, `rise_constraint` or `fall_transition`.
        table: &'static str,
    },
    /// A cell transition table gave a negative or non-finite output slew
    /// even at the total capacitance of the driven net.
    InvalidTransition {
        /// The name of the cell.
        cell: String,
        /// The output pin, as `instance.pin`.
        pin: String,
        /// The related pin of the arc, as the library names it.
        related_pin: String,
        /// The output edge being timed.
        edge: Transition,
        /// The output slew in ps at total load.
        value: f64,
    },
    /// A delay or output transition table requires a coordinate other than
    /// the input transition or the total output net capacitance.
    DelayVariable {
        /// The name of the cell.
        cell: String,
        /// The output pin, as `instance.pin`.
        pin: String,
        /// The related pin of the arc.
        related_pin: String,
        /// The delay or transition table being read.
        table: &'static str,
        /// The axis of the template, `variable_1` or `variable_2`.
        axis: &'static str,
        /// What the axis holds.
        variable: Variable,
    },
    /// A constraint table of a check is indexed by something other than the
    /// transition at the clock pin or at the checked pin.
    ConstraintVariable {
        /// The name of the cell.
        cell: String,
        /// The pin the arc sits on, as `instance.pin`.
        pin: String,
        /// The related pin of the arc, as the library names it.
        related_pin: String,
        /// The table: `rise_constraint` or `fall_constraint`.
        table: &'static str,
        /// The axis of the template: `variable_1` or `variable_2`.
        axis: &'static str,
        /// What the axis holds.
        variable: Variable,
    },
    /// The SPEF file given to [`analyze_with_spef`] does not annotate the
    /// netlist.
    Annotation(AnnotationError),
    /// An exception uses standalone `-rise` or `-fall`, `-through` naming a
    /// clock, or `-from` or `-to` naming a net that is not a port.
    UnsupportedException {
        /// The command that stated the exception.
        command: &'static str,
        /// What is not applied, as `-from naming net "n1"` or `the -rise flag`.
        what: String,
    },
    /// The `-from` and `-through` selectors of the exceptions need more
    /// state along a path than a sweep keeps apart.
    ExceptionBudget {
        /// The bits of state the exceptions need; 64 are kept.
        needed: usize,
    },
    /// A vertex would keep more arrivals under one analysis than
    /// [`AnalysisOptions::max_arrivals_per_vertex`] allows: the states of
    /// the timing exceptions along the paths that reach it, each with its
    /// edges, are too many. The analysis returns the error rather than drop
    /// an arrival, so no path is lost without it.
    ArrivalBudget {
        /// The vertex, as a port or `instance.pin`.
        pin: String,
        /// The analysis that keeps the arrivals.
        analysis: Analysis,
        /// How many arrivals reach the vertex under `analysis` when the
        /// limit is reached: the limit, and the one more that is refused.
        arrivals: usize,
        /// The most arrivals a vertex may keep, as the analysis options
        /// state.
        limit: usize,
    },
    /// The slew thresholds of the [`AnalysisOptions`] are not, for either
    /// edge, two distinct percentages strictly between 0 and 100, or their
    /// derate is not a positive number.
    SlewThresholds {
        /// What is wrong, for example `slew_derate_from_library of the
        /// analysis options is 0`.
        what: String,
    },
    /// The arrivals around a loop of latches did not settle within
    /// [`AnalysisOptions::max_latch_passes`] sweeps under one analysis: the
    /// data goes around the loop through latches that are open when it
    /// reaches them, and the time each borrows keeps changing from one sweep
    /// to the next. Such a loop has no fixed schedule to time against. A
    /// loop through delay arcs alone, with no latch in it, is a
    /// [`StaError::Graph`] naming it.
    UnsettledLatchLoop {
        /// The analysis whose sweep did not settle.
        analysis: Analysis,
        /// The sweeps that were made, the limit the options state.
        limit: usize,
        /// The outputs of the latches whose arrival time still changed, as
        /// `instance.pin`.
        pins: Vec<String>,
    },
}

impl fmt::Display for StaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownMasterClock { clock, master } => write!(
                f,
                "generated clock {clock:?} derives from undefined clock {master:?}"
            ),
            Self::UnknownGeneratedMasterSource { clock, pin } => write!(
                f,
                "generated clock {clock:?} names unknown master source {pin:?}"
            ),
            Self::GeneratedClockLoop { clock } => {
                write!(f, "generated clock {clock:?} is in a loop of generated clocks")
            }
            Self::GeneratedClockSources { clock } => {
                write!(f, "generated clock {clock:?} needs exactly one port or pin")
            }
            Self::Graph(error) => error.fmt(f),
            Self::NoCaptureClock { pin, clock_pin } => write!(
                f,
                "no clock reaches {clock_pin:?}, the clock pin of the check at {pin:?}"
            ),
            Self::NoEdges { clock } => write!(f, "clock {clock:?} states no edges"),
            Self::NonPositivePeriod { clock } => {
                write!(f, "the period of clock {clock:?} is not positive")
            }
            Self::NoCommonPeriod {
                pin,
                launch_period,
                capture,
                capture_period,
                limit,
            } => write!(
                f,
                "the path to {pin:?} counts from a clock of period {launch_period} ps and is captured by clock {capture:?} of period {capture_period} ps, which have no common period within {limit} cycles of either"
            ),
            Self::UnresolvedEdges {
                pin,
                launch_phase,
                capture,
                capture_phase,
            } => write!(
                f,
                "the path to {pin:?} counts from an edge at {launch_phase} ps and is captured by clock {capture:?} with an edge at {capture_phase} ps: their adjacent edges cannot be told apart"
            ),
            Self::LatchClockPeriod {
                pin,
                launch_period,
                enable,
                enable_period,
            } => write!(
                f,
                "the path to {pin:?} counts from a clock of period {launch_period} ps and crosses a latch enabled by clock {enable:?} of period {enable_period} ps: a latch is timed within one period"
            ),
            Self::NonFinite { what } => write!(f, "{what} is not a finite number"),
            Self::UnknownPulseScope { scope } => {
                write!(f, "a minimum pulse width names {scope:?}, which does not exist")
            }
            Self::NegativePulseWidth { scope, value } => {
                write!(f, "the minimum pulse width {value} of {scope:?} is negative")
            }
            Self::InvalidDerate { what, value } => {
                write!(f, "{what} is {value}, not a positive number")
            }
            Self::NegativeCapacitance { what, value } => write!(f, "{what} is negative ({value} fF)"),
            Self::ConflictingWireLoads {
                wire,
                first,
                second,
            } => write!(
                f,
                "aliases of wire {wire:?} specify different capacitances ({first} and {second} fF)"
            ),
            Self::UnknownInputPort { port } => {
                write!(f, "no input port {port:?} for an input constraint")
            }
            Self::DrivingCell { port, problem } => {
                write!(f, "the driving cell of input port {port:?}: {problem}")
            }
            Self::UnknownOutputPort { port } => {
                write!(f, "no output port {port:?} for an output constraint")
            }
            Self::UnknownNet { net } => {
                write!(f, "no net {net:?} for a wire capacitance")
            }
            Self::UnknownClock { port, clock } => write!(
                f,
                "the constraint of port {port:?} names clock {clock:?}, which is not defined"
            ),
            Self::UnknownClockSource { clock, port } => write!(
                f,
                "clock {clock:?} is defined on {port:?}, which is not an input port"
            ),
            Self::UnconstrainedClockSource { clock, port } => write!(
                f,
                "clock {clock:?} is defined on {port:?}, which has no input constraint for its transition"
            ),
            Self::MissingTable {
                cell,
                pin,
                related_pin,
                table,
            } => write!(
                f,
                "the arc from {related_pin:?} to {pin:?} of cell {cell:?} has no {table} table"
            ),
            Self::InvalidTransition { cell, pin, related_pin, edge, value } => write!(
                f,
                "the arc from {related_pin:?} to {pin:?} of cell {cell:?} gives an invalid {edge} transition of {value} ps at total load"
            ),
            Self::DelayVariable { cell, pin, related_pin, table, axis, variable } => write!(
                f,
                "the {table} table of the arc from {related_pin:?} to {pin:?} of cell {cell:?} requires {variable:?} along {axis}, where STA can supply only input transition or output load"
            ),
            Self::ConstraintVariable {
                cell,
                pin,
                related_pin,
                table,
                axis,
                variable,
            } => write!(
                f,
                "the {table} table of the arc from {related_pin:?} to {pin:?} of cell {cell:?} is indexed by {variable:?} along {axis}, not a pin transition"
            ),
            Self::Annotation(error) => error.fmt(f),
            Self::UnsupportedException { command, what } => {
                write!(f, "the analysis cannot apply {what} of {command}")
            }
            Self::ExceptionBudget { needed } => {
                write!(f, "the timing exceptions need {needed} bits of state along a path, and 64 are kept")
            }
            Self::ArrivalBudget {
                pin,
                analysis,
                arrivals,
                limit,
            } => write!(
                f,
                "{arrivals} arrivals reach {pin:?} under {analysis}, and a vertex may keep at most {limit}"
            ),
            Self::SlewThresholds { what } => write!(
                f,
                "{what}: the thresholds of a transition must differ and lie strictly between \
                 0 and 100 %, and the derate must be a positive number"
            ),
            Self::UnsettledLatchLoop {
                analysis,
                limit,
                pins,
            } => write!(
                f,
                "the arrivals at {} under {analysis} still change after {limit} sweeps over the latches",
                pins.join(", ")
            ),
        }
    }
}

impl std::error::Error for StaError {}

impl From<GraphError> for StaError {
    fn from(error: GraphError) -> Self {
        Self::Graph(error)
    }
}

impl From<AnnotationError> for StaError {
    fn from(error: AnnotationError) -> Self {
        Self::Annotation(error)
    }
}

/// The origin of a data path determines its eligibility for timing checks
/// and, at a clock port, the branches on which it is timed as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataOrigin {
    ClockPort,
    Constrained,
    /// Only a matching path delay bound can time this arrival.
    BoundOnly,
}

/// The clock waveform and local edge that determined a data arrival. This
/// identifies an arrival in either clock sweep, even when several clocks
/// reach one register pin with the same phase.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LaunchEvent {
    pin: VertexId,
    edge: Transition,
    source: usize,
    source_edge: Transition,
    kind: LaunchKind,
}

/// Which clock paths can share delay depends on what launched the data.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LaunchKind {
    /// An input delay or a clock waveform used as data. Neither earns
    /// credit at an output until a register or latch launches a new path.
    Port,
    Register,
    /// On hold, elapsed time since opening absorbs that much credit.
    LatchOpening {
        borrow: f64,
    },
    Transparent,
}

/// Clock network waveforms keep their source edge through inversion and
/// reconvergence. A data arrival carries the selectors matched since its
/// own start, the clock edge its path counts from, which the endpoint
/// requirements pair with a capture edge, and the launch event when the
/// reconvergence credit can differ.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ArrivalTag {
    Clock {
        launch: usize,
        source_edge: Transition,
    },
    Data {
        origin: DataOrigin,
        selectors: Tag,
        /// The edge the path counts from: `None` for an explicit arrival
        /// that names no clock.
        counts_from: Option<ClockEdge>,
        /// The origin selected for macro characterization.
        selected: bool,
        launch: Option<LaunchEvent>,
        /// The class of the launching clock under [`ClockRelations`], which
        /// keeps apart data that endpoints treat differently.
        relation: usize,
    },
}

impl ArrivalTag {
    fn is_clock_network(self) -> bool {
        matches!(self, Self::Clock { .. })
    }

    /// The waveform a register can launch or capture on at this pin.
    fn clock(self) -> Option<(usize, Transition)> {
        match self {
            Self::Clock {
                launch,
                source_edge,
            } => Some((launch, source_edge)),
            Self::Data { .. } => None,
        }
    }
}

/// The arrival and the slew at one vertex for one edge.
#[derive(Debug, Clone, Copy)]
struct Arrival {
    /// Index of the winning launch at a start vertex, used when tracing its reference.
    start_index: usize,
    /// The arrival time in ps.
    time: f64,
    /// The worst slew of the clock edge or the data arrivals it represents.
    slew: f64,
    /// How the arrival reached the vertex; `None` where timing starts.
    via: Option<Via>,
    /// The ideal network latency in ps already in `time`: a clock waveform
    /// pays it at the first register clock pin it reaches, and does not pay
    /// it again at the ones behind that pin.
    network: f64,
    tag: ArrivalTag,
}

/// The transition of each edge of a pin under one analysis.
type PhysicalSlew = [Option<f64>; 2];

/// How an arrival reached a vertex.
#[derive(Debug, Clone, Copy)]
struct Via {
    /// The edge of the graph the arrival came along.
    edge: EdgeId,
    /// The edge at the vertex the edge starts from.
    from: Transition,
    /// The delay the edge added: zero for a net bit without parasitics.
    /// Through the data-to-output arc of a latch, the time the data waited
    /// for the opening edge and the delay of the arc.
    delay: f64,
    /// The ideal clock network latency in ps within `delay`.
    latency: f64,
    /// The time within `delay` that data waited at a latch.
    wait: f64,
    /// The factor [`TimingConstraints::derate`] states for the delay the
    /// edge added: 1.0 where none scaled it.
    derate: f64,
    /// How many periods earlier in ps the edge made the path start, so that
    /// a loop of latches settles: the data leaving a latch counts from the
    /// opening edge it left on, which is a period or more after the one the
    /// data arrived in. Zero along any other edge.
    rebase: f64,
    /// The state of the exceptions along the path at the vertex it starts
    /// from.
    tag: ArrivalTag,
}

/// A clock leaving one of its source ports.
#[derive(Debug, Clone, Copy)]
struct Launch<'a> {
    /// The input port that supplies this waveform.
    port: VertexId,
    /// The name of the clock.
    name: &'a str,
    /// The clock.
    clock: &'a Clock,
    /// The setup and hold margins on captures from this source port.
    uncertainty: Uncertainty,
}

/// What a port launches, or the pin of a generated clock, before applying
/// its clock reference.
#[derive(Debug, Clone, Copy)]
struct Start<'a> {
    slew: [f64; 2],
    source: StartSource<'a>,
}

#[derive(Debug, Clone, Copy)]
enum StartSource<'a> {
    Clock(usize, [f64; 2]),
    Delay(&'a IoDelay, &'a Clock),
    Unclocked([f64; 2]),
    PathDelayOnly,
}

/// What the driving cell of an input port gives each edge under each
/// analysis: the delay the arrival at the port pays, and the transition.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Driver {
    /// By [`Analysis::index`] and [`Transition::index`]: the delay and the
    /// transition in ps, or `None` where no driving cell drives that edge
    /// under that analysis.
    timing: [[Option<(f64, f64)>; 2]; 2],
}

/// The arrivals at one vertex under one analysis: one per edge for each state
/// of the exceptions along the paths that reach it, and the transition of an
/// edge over all of them.
#[derive(Debug, Clone, Default)]
struct Arrivals {
    /// By the state of the exceptions along the paths.
    states: Vec<(ArrivalTag, [Option<Arrival>; 2])>,
    /// How many arrivals `states` holds: what
    /// [`AnalysisOptions::max_arrivals_per_vertex`] limits.
    kept: usize,
    /// The sweep restarts timing here for a bounded path launched without
    /// a clock waveform. Incoming edges contribute only slew.
    starts_unclocked_register: bool,
}

impl Arrivals {
    fn has_clock(&self) -> bool {
        self.states.iter().any(|(tag, _)| tag.is_clock_network())
    }

    /// The arrival of the edge `edge` in the state `tag`.
    fn get(&self, tag: ArrivalTag, edge: Transition) -> Option<Arrival> {
        self.states
            .iter()
            .find(|&&(state, _)| state == tag)
            .and_then(|&(_, slots)| slots[edge.index()])
    }

    /// Where the state `tag` is kept, if it is.
    fn index(&self, tag: ArrivalTag) -> Option<usize> {
        self.states.iter().position(|&(state, _)| state == tag)
    }

    fn on_edge(&self, edge: Transition) -> impl Iterator<Item = Arrival> + '_ {
        self.states
            .iter()
            .filter_map(move |(_, slots)| slots[edge.index()])
    }

    /// The clock that opens a latch in the data sweep, with its arrival.
    fn opening_clock(&self, opens: Transition, analysis: Analysis) -> Option<(usize, Arrival)> {
        let opening = worst_arrival(
            self.on_edge(opens).filter(|at| at.tag.is_clock_network()),
            analysis,
        )?;
        Some((opening.tag.clock()?.0, opening))
    }

    /// Arrival of a particular clock at this pin, retaining its identity
    /// when looking up its opposite edge or switching sweeps for a check.
    fn clock_from(&self, launch: usize, edge: Transition, analysis: Analysis) -> Option<Arrival> {
        worst_arrival(
            self.on_edge(edge)
                .filter(|at| at.tag.clock().is_some_and(|(id, _)| id == launch)),
            analysis,
        )
    }

    /// The worst arrival of the edge over all states.
    fn worst(&self, analysis: Analysis, edge: Transition) -> Option<Arrival> {
        worst_arrival(self.on_edge(edge), analysis)
    }

    /// Whether `other` keeps the same arrivals as this one, state by state
    /// and edge by edge, by time: whether a sweep changed anything.
    fn same_times(&self, other: &Arrivals) -> bool {
        self.kept == other.kept
            && self.states.len() == other.states.len()
            && self
                .states
                .iter()
                .zip(&other.states)
                .all(|((tag, slots), (other_tag, other))| {
                    tag == other_tag
                        && slots.iter().zip(other).all(|(a, b)| match (a, b) {
                            (None, None) => true,
                            (Some(a), Some(b)) => a.time == b.time,
                            _ => false,
                        })
                })
    }
}

fn worst_arrival(arrivals: impl Iterator<Item = Arrival>, analysis: Analysis) -> Option<Arrival> {
    arrivals.reduce(|kept, next| {
        if analysis.is_worse(kept.time, next.time) {
            kept
        } else {
            next
        }
    })
}

/// The early open interval of a latch and the corrections for one data path.
#[derive(Debug, Clone, Copy)]
struct LatchWindow {
    width: f64,
    uncertainty: Uncertainty,
    opening_credit: f64,
    closing_credit: f64,
}

impl LatchWindow {
    /// Measure from the credited opening to the arrival and to the latest
    /// legal arrival. The two credits need not move the edges equally.
    fn borrow(self, arrival: f64, capture: f64, setup: f64) -> (f64, f64) {
        let opening = capture - self.width + self.opening_credit;
        let limit =
            self.width + self.closing_credit - self.opening_credit - setup - self.uncertainty.setup;
        ((arrival - opening).max(0.0), limit)
    }
}

/// An endpoint: an output port that is checked, or a pin with checks.
struct Endpoint<'a> {
    /// The port, or `instance/pin`.
    pin: String,
    vertex: VertexId,
    kind: End<'a>,
}

enum End<'a> {
    /// An output with its external delay and its clock, or neither when only
    /// a path delay can constrain it.
    Output(&'a [IoDelay]),
    /// A pin with timing checks.
    Checks,
}

/// A check a capture edge is for: one the library states on the pin, or the
/// one inferred at the enable of a clock gate.
#[derive(Debug, Clone, Copy)]
enum Checked<'a, 'lib> {
    Library {
        check: &'a TimingCheck<'lib>,
        /// Whether it is the check of an integrated clock gate's enable.
        gating: bool,
    },
    Gating {
        /// The clock input of the gate.
        clock: VertexId,
        instance: usize,
        analysis: Analysis,
    },
}

impl Checked<'_, '_> {
    /// The pin the capturing clock is read at.
    fn related(self) -> VertexId {
        match self {
            Self::Library { check, .. } => check.related,
            Self::Gating { clock, .. } => clock,
        }
    }

    fn kind(self) -> Option<CheckKind> {
        match self {
            Self::Library { check, gating } => {
                CheckKind::of(check.timing_type).map(|kind| match kind {
                    CheckKind::Setup if gating => CheckKind::GatingSetup,
                    CheckKind::Hold if gating => CheckKind::GatingHold,
                    kind => kind,
                })
            }
            Self::Gating { analysis, .. } => Some(match analysis {
                Analysis::Max => CheckKind::GatingSetup,
                Analysis::Min => CheckKind::GatingHold,
            }),
        }
    }

    /// The term the check of `value` ps adds to the required time.
    fn adjustment(self, value: f64) -> Adjustment {
        match self {
            Self::Library { check, .. } => check_adjustment(check.timing_type, value),
            Self::Gating {
                analysis: Analysis::Max,
                ..
            } => Adjustment::GatingSetup(value),
            Self::Gating {
                analysis: Analysis::Min,
                ..
            } => Adjustment::GatingHold(value),
        }
    }
}

/// A capture clock edge a check on a pin is made against: the check, the
/// edge of the clock, the arrival of the clock at the related pin with its
/// clock and source edge, and the transition the check's tables read. Where
/// this is a latch setup check, `latch` identifies the enable whose window
/// depends on the data launch. Only a delay bound times the check where no
/// clock reaches the pin.
#[derive(Debug, Clone, Copy)]
struct CaptureEdge<'a, 'lib> {
    check: Checked<'a, 'lib>,
    clock_edge: Transition,
    clock: Option<(Arrival, Launch<'a>, Transition)>,
    latch: Option<LatchPins>,
    slew: f64,
}

/// The clock edge a path is captured by, as [`Analyzer::times`] pairs it
/// with the edge the path counts from.
#[derive(Debug, Clone, Copy)]
struct CaptureClock<'a> {
    /// The time in ps the capture counts from at the clock pin: the arrival
    /// of the edge there under the opposite analysis, or the place of the
    /// edge in the waveform alone where a path delay bound is the
    /// requirement.
    time: f64,
    /// The name of the clock.
    name: &'a str,
    /// The clock.
    clock: &'a Clock,
    /// The edge of the clock's waveform captured on.
    edge: Transition,
    /// The edge as timed at a clock pin or referenced by an output delay.
    waveform: ClockEdge,
    /// How long in ps the level the edge closes lasts, for the hold check
    /// inferred at a clock gate that covers all of it
    /// ([`held_level`]).
    level: Option<f64>,
}

/// The adjustments that turn the capture time of a path into its required
/// time besides a path delay bound: the uncertainty of its clock, where it
/// pays one, then the clock reconvergence pessimism it is given back, where
/// there is any, then its check or its output delay.
#[derive(Debug, Clone, Copy)]
struct Terms {
    uncertainty: Option<Adjustment>,
    /// The clock reconvergence pessimism given back in ps, zero where none is.
    reconvergence: f64,
    /// `None` where a path delay bound is the whole requirement.
    check: Option<Adjustment>,
}

/// One timing state carried across a graph edge. At a latch the reported
/// delay includes the wait for its enable, and the sweep rebases onto the
/// cycle in which the data leaves.
#[derive(Clone, Copy)]
struct Step {
    tag: ArrivalTag,
    slew: f64,
    delay: f64,
    rebase: f64,
    /// The time within `delay` that data waited at a latch.
    wait: f64,
}

/// When a path arrives at its endpoint and when it is required there, with
/// what puts its pins on the clock cycle they are reported on.
#[derive(Debug, Clone)]
struct Times {
    /// The arrival time at the endpoint in ps.
    arrival: f64,
    /// The required time at the endpoint in ps.
    required: f64,
    /// The checked setup or hold slack used to select this path, in ps.
    slack: f64,
    /// The capture time in ps, before the adjustments.
    capture: f64,
    /// How much later in ps the pins of the data path are reported.
    data_shift: f64,
    /// How much later in ps the pins of the capture clock network are
    /// reported.
    capture_shift: f64,
    /// What turns the capture time into the required time.
    adjustments: Vec<Adjustment>,
    /// At the data pin of a latch under `Max`, the time the data borrowed
    /// from the latch and the most the latch can lend, in ps.
    borrow: Option<(f64, f64)>,
    /// The factor other than 1.0 that scaled the library check value.
    check_derate: Option<f64>,
    /// The kind of the library or clock gating check the path is timed
    /// against. `None` where a path delay bound is the whole requirement.
    check: Option<CheckKind>,
}

/// The pins of a path from its start to its endpoint, each with the edge of
/// the signal there and the arrival it reaches it with.
type Trace = Vec<(VertexId, Transition, Arrival)>;

/// The required time of every arrival under one analysis: for each vertex,
/// in the order of the states it keeps there, the required time of each of
/// its edges.
type Required = Vec<Vec<[RequiredTime; 2]>>;

#[derive(Clone, Copy, Default)]
struct RequiredTime {
    /// A requirement that can pass back through this pin.
    through: Option<f64>,
    /// A requirement from a data path launched at this clock pin.
    launch: Option<f64>,
}

/// The graph edges that carry the delay arcs from one pin of an instance to
/// another, as [`Analyzer::annotations`] groups them.
#[derive(Debug, Clone)]
struct ArcEdges {
    /// The pin the arcs start from, as an index into the instance's `pins`.
    from: usize,
    /// The pin they end at, likewise.
    to: usize,
    /// The edges, in the order of the graph's edges.
    edges: Vec<EdgeId>,
}

fn tighten(analysis: Analysis, kept: Option<f64>, value: f64) -> f64 {
    kept.map_or(value, |kept| analysis.opposite().worst(kept, value))
}

/// The data path origins sampled together during macro characterization.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataSource {
    Input(VertexId),
    Registers,
}

pub(crate) struct Analyzer<'a, 'lib> {
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &'a TimingConstraints,
    /// The clock each source port launches.
    launches: Vec<Launch<'a>>,
    /// Launches at each vertex. A clock waveform, when present, is first.
    starts: Vec<Vec<Start<'a>>>,
    /// Which clock waveforms and clock-origin data paths each vertex carries.
    clock_uses: Vec<[ClockUses; 2]>,
    /// The clock edges that would reach each vertex with no timing disabled.
    /// Empty where nothing is left out of the graph.
    uncut_clocks: Vec<[bool; 2]>,
    /// The net bit each vertex drives, if it is the driver of one.
    driven: Vec<Option<NetId>>,
    /// The lumped capacitance in fF of each net bit.
    caps: Vec<f64>,
    /// The load of each net bit while its driver switches to each edge, by
    /// [`Transition::index`].
    edge_caps: [Vec<f64>; 2],
    /// The load terminals of each net bit.
    fanout: Vec<u32>,
    /// What the driving cell of each input port gives each edge under each
    /// analysis, by vertex: `None` at a port that states none.
    drivers: Vec<Option<Driver>>,
    /// For each analysis, the arrivals at every vertex.
    arrivals: Vec<Vec<Arrivals>>,
    /// By analysis and vertex: see [`Analyzer::physical_slew`].
    physical_slews: Vec<Vec<PhysicalSlew>>,
    /// The timing exceptions, laid out for matching.
    exceptions: exceptions::Exceptions,
    has_delay_bounds: bool,
    /// The clock groups and the uncertainties between clocks.
    relations: ClockRelations,
    /// The extracted parasitics, if the analysis was given any.
    spef: Option<&'a Spef>,
    /// How the wire of an annotated net bit acts on an edge.
    wire_model: WireModel,
    /// The wire response at each receiver vertex, by transition. Empty
    /// without parasitics.
    wire_to: Vec<[Option<Wire>; 2]>,
    /// Under [`WireModel::EffectiveCapacitance`],
    /// [`WireModel::EffectiveCapacitanceRamp`] and
    /// [`WireModel::EffectiveCapacitanceRampWire`], the pi model of the
    /// admittance each annotated net bit with a driver presents at its
    /// driver, indexed by [`NetId`]. Empty when there are no pi models.
    pi: [Vec<Option<PiModel>>; 2],
    /// Puts the slew of each edge on the 10–90 % thresholds and back.
    slews: SlewScale,
    /// The most arrivals a vertex keeps under one analysis.
    max_arrivals_per_vertex: usize,
    /// The most sweeps over the latches of the graph under one analysis.
    max_latch_passes: usize,
    /// The inferred clock gating checks of each enable pin, once the clock
    /// network has been swept.
    gating: BTreeMap<VertexId, GatingCheck>,
    /// Whether a check gives back the clock reconvergence pessimism of its
    /// clock paths ([`AnalysisOptions::clock_reconvergence`]).
    clock_reconvergence: bool,
    /// Track launch events when the constraints or the swept clock network
    /// show that a propagated clock has distinct early and late arrivals.
    separate_launches: bool,
    /// By launch, the master's path to the source of a generated clock.
    source_paths: Vec<generated::SourcePath>,
}

impl<'a, 'lib> Analyzer<'a, 'lib> {
    fn new(
        netlist: &'a Netlist<'lib>,
        graph: &'a TimingGraph<'lib>,
        constraints: &'a TimingConstraints,
        spef: Option<&'a Spef>,
        options: &AnalysisOptions,
    ) -> Result<Self, StaError> {
        let terminals = graph
            .vertices
            .iter()
            .map(|vertex| vertex.terminal)
            .collect::<Vec<_>>();
        // A propagated clock whose source latency, or the arrival at its
        // source port, differs early from late makes its network pay an
        // arrival apart: the launches are kept apart from the first sweep
        // on. Whether any other network does is read once it is swept, in
        // `propagate`.
        let separate_launches = options.clock_reconvergence
            && constraints.clocks.values().any(|clock| {
                clock.propagation == ClockPropagation::Propagated
                    && (clock.latency.source.min != clock.latency.source.max
                        || clock.sources.iter().any(|port| {
                            constraints
                                .inputs
                                .get(port)
                                .is_some_and(|input| matches!(input.reference, InputReference::Unclocked { min, max } if min != max))
                        }))
            });
        Ok(Self {
            exceptions: exceptions::Exceptions::new(&constraints.exceptions, netlist, &terminals)?,
            has_delay_bounds: constraints.has_delay_bounds(),
            relations: ClockRelations::new(constraints),
            netlist,
            graph,
            constraints,
            launches: Vec::new(),
            starts: Vec::new(),
            clock_uses: Vec::new(),
            uncut_clocks: Vec::new(),
            driven: Vec::new(),
            caps: Vec::new(),
            edge_caps: Default::default(),
            fanout: Vec::new(),
            drivers: Vec::new(),
            arrivals: Vec::new(),
            physical_slews: Vec::new(),
            spef,
            wire_model: options.wire_model,
            wire_to: Vec::new(),
            pi: Default::default(),
            slews: SlewScale::new(&options.slew_thresholds)?,
            max_arrivals_per_vertex: options.max_arrivals_per_vertex,
            max_latch_passes: options.max_latch_passes,
            gating: BTreeMap::new(),
            clock_reconvergence: options.clock_reconvergence,
            separate_launches,
            source_paths: Vec::new(),
        })
    }

    /// Propagates every source so that all data paths contribute to the slew
    /// extrema. Keeps the selected source's arrival time in its own state,
    /// where a competing source cannot replace it.
    pub(crate) fn sample(
        netlist: &'a Netlist<'lib>,
        graph: &'a TimingGraph<'lib>,
        constraints: &'a TimingConstraints,
        spef: Option<&'a Spef>,
        options: &AnalysisOptions,
        source: DataSource,
    ) -> Result<Self, StaError> {
        let mut analyzer = Self::new(netlist, graph, constraints, spef, options)?;
        analyzer.check_numbers()?;
        analyzer.starts = analyzer.find_starts()?;
        let endpoints = analyzer.endpoints()?;
        analyzer.propagate(&endpoints, Some(source))?;
        Ok(analyzer)
    }

    /// The worst arrival time from the selected source, with the slew shared
    /// across data paths at this vertex.
    pub(crate) fn sampled_arrival(
        &self,
        vertex: VertexId,
        analysis: Analysis,
        edge: Transition,
    ) -> Option<EdgeArrival> {
        worst_arrival(
            self.arrivals[analysis.index()][vertex.0]
                .on_edge(edge)
                .filter(|arrival| matches!(arrival.tag, ArrivalTag::Data { selected: true, .. })),
            analysis,
        )
        .map(|arrival| EdgeArrival {
            time: arrival.time,
            slew: arrival.slew,
        })
    }

    /// The setup or hold value of a selected data path as seen from the
    /// block boundary. The sample starts the data port and capture clock at
    /// zero, relative to the clock's waveform.
    pub(crate) fn sampled_constraint(
        &self,
        pin: VertexId,
        check: &TimingCheck<'lib>,
        analysis: Analysis,
        edge: Transition,
        data: EdgeArrival,
    ) -> Result<f64, StaError> {
        let opposite = analysis.opposite();
        let capture = &self.arrivals[opposite.index()][check.related.0];
        let clock = worst_arrival(
            capture
                .on_edge(clock_edge_of(check.timing_type))
                .filter(|arrival| arrival.tag.is_clock_network()),
            opposite,
        )
        .ok_or_else(|| self.no_capture_clock(pin, check))?;
        let latency = clock.time - self.phase(clock.tag).unwrap_or_default();
        let value = self
            .constraint(pin, check, edge, clock.slew, data.slew)?
            .ok_or_else(|| self.missing_table(pin, check.arc, constraint_name(edge)))?;
        Ok(match analysis {
            Analysis::Min => value + latency - data.time,
            Analysis::Max => value + data.time - latency,
        })
    }

    /// A register with a clock launches only its network arrival. On other
    /// edges keep each clock arrival on the branches that consume it.
    fn accepts(&self, v: VertexId, to: Transition, tag: ArrivalTag, clock_launch: bool) -> bool {
        if clock_launch {
            return tag.is_clock_network();
        }
        match tag {
            ArrivalTag::Clock { launch, .. } => {
                self.launches[launch].clock.propagation == ClockPropagation::Propagated
                    || self.clock_uses[v.0][to.index()].network
            }
            ArrivalTag::Data {
                origin: DataOrigin::ClockPort,
                ..
            } => self.clock_uses[v.0][to.index()].data,
            _ => true,
        }
    }

    fn propagate(
        &mut self,
        endpoints: &[Endpoint<'_>],
        source: Option<DataSource>,
    ) -> Result<(), StaError> {
        if !self.launches.is_empty() {
            self.clock_uses = self.clock_uses(endpoints);
            if !self.graph.removed.is_empty() {
                self.uncut_clocks = self.uncut_clocks();
            }
        }
        self.annotate_nets()?;
        self.find_drivers()?;
        let latched = self
            .graph
            .vertices
            .iter()
            .any(|vertex| vertex.latch.is_some());
        self.sweep_all(source, latched)?;
        // The clock network is swept with the data and does not depend on
        // the launches being kept apart, so its arrivals are final here.
        // Where it pays an arrival early and late apart somewhere and the
        // constraint files did not say so, the paths different registers
        // launch are kept apart after all, and the data is swept again.
        if self.clock_reconvergence && !self.separate_launches && self.clock_differs() {
            self.separate_launches = true;
            self.sweep_all(source, latched)?;
        }
        Ok(())
    }

    /// Finds the net each vertex drives, its wires and its loads.
    fn annotate_nets(&mut self) -> Result<(), StaError> {
        let mut wire = self.wire()?;
        self.find_driven();
        if let Some(spef) = self.spef {
            let annotation = parasitics::annotate(
                self.netlist,
                self.graph,
                spef,
                wire,
                |load, to| self.terminal_cap(load, Some(to)),
                self.wire_model,
            )?;
            wire = annotation.caps;
            self.wire_to = annotation.wire_to;
            self.pi = annotation.pi;
        }
        self.find_loads(&wire)
    }

    /// Sweeps each analysis in turn into [`Analyzer::arrivals`] and
    /// [`Analyzer::physical_slews`], replacing what was there.
    fn sweep_all(&mut self, source: Option<DataSource>, latched: bool) -> Result<(), StaError> {
        self.arrivals = Vec::new();
        self.physical_slews = Vec::new();
        for analysis in ANALYSES {
            let (arrivals, slews) = self.settled(analysis, source, latched)?;
            self.arrivals.push(arrivals);
            self.physical_slews.push(slews);
        }
        Ok(())
    }

    /// Whether a propagated waveform differs between the two sweeps on the
    /// same pin and transition. Such a difference can affect path selection.
    fn clock_differs(&self) -> bool {
        let early = &self.arrivals[Analysis::Min.index()];
        let propagated = |tag: ArrivalTag| {
            tag.clock().is_some_and(|(launch, _)| {
                self.launches[launch].clock.propagation == ClockPropagation::Propagated
            })
        };
        self.arrivals[Analysis::Max.index()]
            .iter()
            .zip(early)
            .any(|(late, early)| {
                late.states.iter().any(|&(tag, slots)| {
                    propagated(tag)
                        && slots.iter().zip(EDGES_BY_INDEX).any(|(slot, edge)| {
                            slot.is_some_and(|late| {
                                early
                                    .get(tag, edge)
                                    .is_some_and(|early| late.time != early.time)
                            })
                        })
                })
            })
    }

    /// The arrivals of one analysis, swept once where the graph has no latch
    /// (`latched`) and otherwise swept again until a sweep changes no
    /// arrival. A loop of latches has no order to sweep once: the data a
    /// latch launches depends on what reached its data pin, which may depend
    /// on what the same latch launched a turn of the loop before (T. G.
    /// Szymanski and N. Shenoy, "Verification of clock schedules", ICCAD
    /// 1992). The arrivals behind a latch are stated from its opening edge,
    /// so a loop that has a schedule reaches a fixed point in a few sweeps.
    fn settled(
        &self,
        analysis: Analysis,
        source: Option<DataSource>,
        latched: bool,
    ) -> Result<(Vec<Arrivals>, Vec<PhysicalSlew>), StaError> {
        let swept = self.sweep(analysis, source, None)?;
        if !latched {
            return Ok(swept);
        }
        let (mut arrivals, _) = swept;
        for _ in 1..self.max_latch_passes.max(1) {
            let (next, slews) = self.sweep(analysis, source, Some(&arrivals))?;
            let settled = next.iter().zip(&arrivals).all(|(a, b)| a.same_times(b));
            if settled {
                return Ok((next, slews));
            }
            arrivals = next;
        }
        // Sweep once more to name the latches whose launch still moves.
        let (next, _) = self.sweep(analysis, source, Some(&arrivals))?;
        let pins = self
            .graph
            .vertices
            .iter()
            .zip(&next)
            .zip(&arrivals)
            .filter(|((vertex, _), _)| vertex.latch.is_some())
            .filter(|((_, a), b)| !a.same_times(b))
            .map(|((vertex, _), _)| self.netlist.report_name(vertex.terminal))
            .collect();
        Err(StaError::UnsettledLatchLoop {
            analysis,
            limit: self.max_latch_passes,
            pins,
        })
    }

    /// Times every endpoint. A `checks` collector receives the least slack at
    /// each endpoint under each kind of check and each analysis.
    fn run(&mut self, mut checks: Option<&mut Vec<CheckSlack>>) -> Result<TimingResult, StaError> {
        self.check_numbers()?;
        self.starts = self.find_starts()?;
        let mut endpoints = self.endpoints()?;
        self.propagate(&endpoints, None)?;
        endpoints.retain(|ep| self.active_endpoint(ep, &self.clock_uses));
        let unchecked_gates = self.infer_gating(&mut endpoints);
        self.source_paths = self.source_paths()?;
        let mut paths = Vec::new();
        let mut seen = vec![false; self.constraints.exceptions.len()];
        let mut untimed = Vec::new();
        for endpoint in &endpoints {
            for analysis in ANALYSES {
                match self.path(endpoint, analysis, &mut seen, checks.as_deref_mut())? {
                    Some(path) => paths.push(path),
                    None => untimed.push(UntimedEndpoint {
                        pin: endpoint.pin.clone(),
                        analysis,
                    }),
                }
            }
        }
        // An output port without an output delay or a delay bound is not in
        // `endpoints`; it is an endpoint all the same, and nothing times it.
        for vertex in &self.graph.vertices {
            if !vertex.is_port() || vertex.direction == Direction::Input {
                continue;
            }
            let pin = self.netlist.report_name(vertex.terminal);
            if endpoints.iter().all(|endpoint| endpoint.pin != pin) {
                untimed.extend(ANALYSES.map(|analysis| UntimedEndpoint {
                    pin: pin.clone(),
                    analysis,
                }));
            }
        }
        untimed.sort_by(|a, b| a.pin.cmp(&b.pin).then(a.analysis.cmp(&b.analysis)));
        let unmatched = self
            .constraints
            .exceptions
            .iter()
            .enumerate()
            .filter(|(index, _)| !seen[*index])
            .map(|(index, exception)| UnmatchedException {
                index,
                command: exceptions::describe(self.netlist, exception),
            })
            .collect();
        let annotations = self.annotations()?;
        let mut slacks = Vec::new();
        for analysis in ANALYSES {
            let required = self.required(analysis, &endpoints)?;
            slacks.extend(self.pin_slacks(analysis, &required)?);
        }
        slacks.sort_by(|a, b| a.pin.cmp(&b.pin).then(a.analysis.cmp(&b.analysis)));
        let slews = self.pin_slews();
        let loads = self
            .netlist
            .nets
            .iter()
            .zip(&self.caps)
            .zip(&self.fanout)
            .map(|((bit, &cap_ff), &fanout)| NetLoad {
                name: bit.name.clone(),
                cap_ff,
                fanout,
            })
            .collect();
        let clock_limits = self.clock_limits();
        Ok(TimingResult {
            clock_limits,
            case_conflicts: self
                .graph
                .case_conflicts
                .iter()
                .map(|conflict| CaseWarning {
                    pin: self.netlist.report_name(conflict.terminal),
                    value: conflict.value,
                    propagated: conflict.propagated,
                })
                .collect(),
            paths,
            untimed,
            unchecked_gates,
            unmatched,
            annotations,
            slacks,
            slews,
            loads,
        })
    }

    /// The largest slew at each vertex over its physical transitions and
    /// every arrival that reaches it, under both analyses, in the order of the graph's vertices.
    fn pin_slews(&self) -> Vec<PinSlew> {
        let mut slews = vec![None; self.graph.vertices.len()];
        let keep = |slew: &mut Option<f64>, value: f64| {
            *slew = Some(slew.map_or(value, |kept: f64| kept.max(value)));
        };
        for (arrivals, physical) in self.arrivals.iter().zip(&self.physical_slews) {
            for ((slew, at), edges) in slews.iter_mut().zip(arrivals).zip(physical) {
                for arrival in at.states.iter().flat_map(|(_, slots)| slots).flatten() {
                    keep(slew, arrival.slew);
                }
                for &value in edges.iter().flatten() {
                    keep(slew, value);
                }
            }
        }
        slews
            .into_iter()
            .enumerate()
            .filter_map(|(v, slew)| {
                slew.map(|slew| PinSlew {
                    pin: self.netlist.report_name(self.graph.vertices[v].terminal),
                    slew,
                })
            })
            .collect()
    }

    /// What reaches each vertex once both analyses have propagated.
    fn vertex_timing(&self) -> Vec<VertexTiming> {
        // The worse of two arrivals of one edge under one analysis: the
        // worse time and the worse slew, each on its own.
        let worse = |analysis: Analysis, kept: EdgeArrival, next: EdgeArrival| EdgeArrival {
            time: analysis.worst(kept.time, next.time),
            slew: analysis.worst(kept.slew, next.slew),
        };
        let gather = |analysis: Analysis, arrivals: &Arrivals, clock: bool| {
            let mut edges: [Option<EdgeArrival>; 2] = [None; 2];
            for (tag, slots) in &arrivals.states {
                if tag.is_clock_network() != clock {
                    continue;
                }
                for (kept, arrival) in edges.iter_mut().zip(slots) {
                    let Some(arrival) = arrival else { continue };
                    let next = EdgeArrival {
                        time: arrival.time,
                        slew: arrival.slew,
                    };
                    *kept = Some(match *kept {
                        None => next,
                        Some(kept) => worse(analysis, kept, next),
                    });
                }
            }
            EdgeArrivals {
                rise: edges[0],
                fall: edges[1],
            }
        };
        (0..self.graph.vertices.len())
            .map(|v| {
                let min = &self.arrivals[Analysis::Min.index()][v];
                let max = &self.arrivals[Analysis::Max.index()][v];
                VertexTiming {
                    terminal: self.graph.vertices[v].terminal,
                    data: AnalysisArrivals {
                        min: gather(Analysis::Min, min, false),
                        max: gather(Analysis::Max, max, false),
                    },
                    clock: AnalysisArrivals {
                        min: gather(Analysis::Min, min, true),
                        max: gather(Analysis::Max, max, true),
                    },
                }
            })
            .collect()
    }

    /// What a back-annotation of the delays and the checks states, once the
    /// arrivals of both analyses are known: [`Annotations`].
    fn annotations(&self) -> Result<Annotations, StaError> {
        let instances = self.netlist.instances.len();
        // The graph edges that carry the arcs from one pin to another of each
        // instance, in the order the cell first states each pair of pins.
        let mut groups: Vec<Vec<ArcEdges>> = vec![Vec::new(); instances];
        for (e, edge) in self.graph.edges.iter().enumerate() {
            if !matches!(edge.kind, EdgeKind::Arc { .. }) || edge.is_three_state_control() {
                continue;
            }
            let (instance, from, to) = match (self.terminal(edge.from.0), self.terminal(edge.to.0))
            {
                (Terminal::Pin { pin: from, .. }, Terminal::Pin { instance, pin: to }) => {
                    (instance, from, to)
                }
                // A delay arc joins two pins of one instance.
                _ => continue,
            };
            let at = groups[instance]
                .iter()
                .position(|group| group.from == from && group.to == to)
                .unwrap_or_else(|| {
                    groups[instance].push(ArcEdges {
                        from,
                        to,
                        edges: Vec::new(),
                    });
                    groups[instance].len() - 1
                });
            groups[instance][at].edges.push(EdgeId(e));
        }
        let mut cells: Vec<CellAnnotations> = Vec::with_capacity(instances);
        for (instance, groups) in groups.into_iter().enumerate() {
            let mut arcs = Vec::new();
            for group in groups {
                let rise = self.arc_delays(&group.edges, Transition::Rise)?;
                let fall = self.arc_delays(&group.edges, Transition::Fall)?;
                // An arc that no arrival reaches on either output edge is left
                // out.
                if rise.is_stated() || fall.is_stated() {
                    arcs.push(ArcDelays {
                        from: group.from,
                        to: group.to,
                        rise,
                        fall,
                    });
                }
            }
            cells.push(CellAnnotations {
                instance,
                arcs,
                checks: Vec::new(),
            });
        }

        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            let Terminal::Pin { instance, pin } = vertex.terminal else {
                continue;
            };
            for check in &vertex.checks {
                let Terminal::Pin { pin: related, .. } = self.terminal(check.related.0) else {
                    continue;
                };
                let mut values = CheckValues {
                    pin,
                    related,
                    timing_type: check.timing_type,
                    rise: MinMax::default(),
                    fall: MinMax::default(),
                };
                for edge in EDGES_BY_INDEX {
                    let value = self.check_values(VertexId(v), check, edge)?;
                    match edge {
                        Transition::Rise => values.rise = value,
                        Transition::Fall => values.fall = value,
                    }
                }
                // A check that no data edge reaches under either analysis is
                // left out too.
                if values.rise.is_stated() || values.fall.is_stated() {
                    cells[instance].checks.push(values);
                }
            }
        }
        // And so is an instance left with neither an arc nor a check.
        let cells = cells
            .into_iter()
            .filter(|cell| !cell.arcs.is_empty() || !cell.checks.is_empty())
            .collect();
        if self.wire_to.is_empty() {
            return Ok(Annotations {
                cells,
                wires: Vec::new(),
            });
        }
        let wires = self
            .graph
            .edges
            .iter()
            .filter_map(|edge| {
                let EdgeKind::Net(net) = edge.kind else {
                    return None;
                };
                let delays = |to: Transition| {
                    self.wire_to[edge.to.0][to.index()]
                        .map_or_else(MinMax::default, |wire| self.wire_delays(wire, edge, to))
                };
                let (rise, fall) = (delays(Transition::Rise), delays(Transition::Fall));
                (rise.is_stated() || fall.is_stated()).then(|| WireDelay {
                    net,
                    driver: self.terminal(edge.from.0),
                    load: self.terminal(edge.to.0),
                    rise,
                    fall,
                })
            })
            .collect();
        Ok(Annotations { cells, wires })
    }

    /// The terminal of the vertex `v`.
    fn terminal(&self, v: usize) -> Terminal {
        self.graph.vertices[v].terminal
    }

    /// The input states that traverse this edge in the forward sweep.
    fn annotation_sources<'s>(
        &'s self,
        edge: &'s Edge<'_>,
        from: Transition,
        to: Transition,
        analysis: Analysis,
    ) -> impl Iterator<Item = Arrival> + 's {
        let at = &self.arrivals[analysis.index()][edge.from.0];
        let clock_launch = clock_to_output(edge) && at.has_clock();
        at.on_edge(from)
            .filter(move |arrival| self.accepts(edge.to, to, arrival.tag, clock_launch))
    }

    /// The delay of the annotated wire on `edge` for each analysis.
    fn wire_delays(&self, wire: Wire, edge: &Edge<'_>, to: Transition) -> MinMax {
        let under = |analysis: Analysis| {
            let slew = match wire {
                // Only a ramp makes the delay depend on the arrivals.
                Wire::Ramp(_) => {
                    worst_arrival(self.annotation_sources(edge, to, to, analysis), analysis)?.slew
                }
                Wire::Elmore(_) | Wire::Step(_) => 0.0,
            };
            Some(self.through(wire, slew, to).0)
        };
        MinMax {
            min: under(Analysis::Min),
            max: under(Analysis::Max),
        }
    }

    /// The delays the arcs carried by the graph edges `edges` give the output
    /// edge `to` of their pin, under each analysis: among the input edges
    /// that reach it, the one on the arrival the analysis keeps at the pin,
    /// as [`offer`] keeps it.
    fn arc_delays(&self, edges: &[EdgeId], to: Transition) -> Result<MinMax, StaError> {
        let mut values = MinMax::default();
        for analysis in ANALYSES {
            let mut kept: Option<(f64, f64)> = None;
            for &e in edges {
                let edge = &self.graph.edges[e.0];
                let EdgeKind::Arc { sense, arc } = &edge.kind else {
                    continue;
                };
                for from in EDGES {
                    if !propagates(*sense, arc.timing_type, from, to) {
                        continue;
                    }
                    // Different clock slews can reverse the arrival order
                    // across this arc. Compare at the output, as in the sweep.
                    for source in self.annotation_sources(edge, from, to, analysis) {
                        let Some(candidate) = self.carried(e, source, to, analysis)? else {
                            continue;
                        };
                        if kept.is_none_or(|(_, time)| !analysis.is_worse(time, candidate.1)) {
                            kept = Some(candidate);
                        }
                    }
                }
            }
            match (analysis, kept) {
                (Analysis::Min, Some((delay, _))) => values.min = Some(delay),
                (Analysis::Max, Some((delay, _))) => values.max = Some(delay),
                _ => {}
            }
        }
        Ok(values)
    }

    /// The delay stated by arc `e` and the arrival it gives the output
    /// edge `to` from `source`. An ideal clock can traverse an arc without
    /// a delay table, in which case there is no delay to state.
    ///
    /// A pin that an edge is timed through gets the delay the forward sweep
    /// gave it ([`Analyzer::physical_timing`]), so that a back-annotation and
    /// a report agree under every wire model. An ideal clock skips the arc,
    /// and states the delay of its table alone at the load the driver sees:
    /// the sweep never reads the transition table, so none is needed.
    fn carried(
        &self,
        e: EdgeId,
        source: Arrival,
        to: Transition,
        analysis: Analysis,
    ) -> Result<Option<(f64, f64)>, StaError> {
        let edge = &self.graph.edges[e.0];
        let EdgeKind::Arc { arc, .. } = &edge.kind else {
            return Ok(None);
        };
        let ideal = self.ideal_edge(source.tag, edge);
        let delay = if ideal {
            let lookup = |transition| {
                allow_missing_table(self.table(edge.to, arc, to, transition, source.slew))
            };
            let Some(table) = lookup(false)? else {
                return Ok(None);
            };
            // The transition table is read where the wire model fits a ramp
            // to it; an arc without one is annotated behind a step.
            let load = self
                .effective_loads(edge.to, table, || lookup(true), to)?
                .map_or_else(|| self.load(edge.to, to), |loads| loads.delay_ff);
            table.at_load(load)
        } else {
            self.physical_timing(edge, source.slew, to)?.0
        };
        let time = if ideal {
            source.time
        } else {
            // Select by the same derated increment as the forward sweep.
            // The annotation itself carries the nominal delay.
            let scaled = self.scaled_delay(e, &source, analysis, delay)?;
            self.finite_at(edge.to, "arrival", source.time + scaled)?
        };
        Ok(Some((delay, time)))
    }

    /// The value of `check` on `v` for the data edge `edge` under each
    /// analysis: its table at the transition of the data edge under that
    /// analysis and at the transition of the clock edge under the other. A
    /// recovery, removal or non-sequential check states a value only for a
    /// data edge with a constraint table.
    fn check_values(
        &self,
        v: VertexId,
        check: &TimingCheck<'lib>,
        edge: Transition,
    ) -> Result<MinMax, StaError> {
        let clock_edge = clock_edge_of(check.timing_type);
        let mut values = MinMax::default();
        for analysis in ANALYSES {
            let opposite = analysis.opposite();
            let capture = &self.arrivals[opposite.index()][check.related.0];
            let clock = worst_arrival(
                capture
                    .on_edge(clock_edge)
                    .filter(|arrival| arrival.tag.is_clock_network()),
                opposite,
            )
            .or_else(|| {
                if check.timing_type.is_non_sequential() {
                    None
                } else {
                    capture.worst(opposite, clock_edge)
                }
            });
            let data = self.arrivals[analysis.index()][v.0]
                .on_edge(edge)
                .filter(|arrival| !arrival.tag.is_clock_network());
            let (Some(data), Some(clock)) = (worst_arrival(data, analysis), clock) else {
                continue;
            };
            let Some(value) = self.constraint(v, check, edge, clock.slew, data.slew)? else {
                continue;
            };
            match analysis {
                Analysis::Min => values.min = Some(value),
                Analysis::Max => values.max = Some(value),
            }
        }
        Ok(values)
    }

    /// Checks the factors stated on instances, library cells and nets.
    fn check_object_derates(&self) -> Result<(), StaError> {
        let derate = &self.constraints.derate;
        let cells = derate
            .instances
            .iter()
            .map(|(cell, object)| (format!("instance #{cell}"), object));
        let nets = derate
            .nets
            .iter()
            .map(|(net, object)| (format!("net bit #{}", net.0), object));
        let lib_cells = derate.lib_cells.iter().flat_map(|(library, cells)| {
            cells
                .iter()
                .map(move |(cell, object)| (format!("library cell {library}/{cell}"), object))
        });
        for (name, object) in cells.chain(lib_cells).chain(nets) {
            for analysis in ANALYSES {
                let local = object_analysis(object, analysis);
                for factor in [local.clock, local.data, local.check].into_iter().flatten() {
                    positive_derate(format!("{analysis} derate of {name}"), factor)?;
                }
            }
        }
        Ok(())
    }

    /// Whether the design has what `scope` names.
    fn has_pulse_scope(&self, scope: &crate::sdc::PulseScope) -> bool {
        use crate::sdc::PulseScope;
        match scope {
            PulseScope::Global => true,
            PulseScope::Clock(name) => self.constraints.clocks.contains_key(name),
            PulseScope::Instance(instance) => *instance < self.netlist.instances.len(),
            PulseScope::Pin(Terminal::Port(_)) => false,
            PulseScope::Pin(Terminal::Pin { instance, pin }) => self
                .netlist
                .instances
                .get(*instance)
                .is_some_and(|instance| *pin < instance.pins.len()),
        }
    }

    /// Checks that every clock has a positive period and an edge and that
    /// every number of the constraints is finite.
    fn check_numbers(&self) -> Result<(), StaError> {
        for (scope, widths) in self.constraints.min_pulse_widths.iter() {
            if !self.has_pulse_scope(scope) {
                return Err(StaError::UnknownPulseScope {
                    scope: scope.clone(),
                });
            }
            for (level, width) in [("high", widths.high), ("low", widths.low)] {
                let Some(width) = width else {
                    continue;
                };
                let what = format!("minimum {level} pulse width of {scope:?}");
                if finite(width, &what)? < 0.0 {
                    return Err(StaError::NegativePulseWidth {
                        scope: scope.clone(),
                        value: width,
                    });
                }
            }
        }
        for (name, clock) in &self.constraints.clocks {
            if finite(clock.period, &format!("period of clock {name:?}"))? <= 0.0 {
                return Err(StaError::NonPositivePeriod {
                    clock: name.clone(),
                });
            }
            if clock.waveform.is_empty() {
                return Err(StaError::NoEdges {
                    clock: name.clone(),
                });
            }
            for (index, edge) in clock.waveform.iter().enumerate() {
                finite(*edge, &format!("edge {index} of clock {name:?}"))?;
            }
            for analysis in ANALYSES {
                for edge in EDGES {
                    for (kind, latency) in [
                        ("source", clock.latency.source),
                        ("network", clock.latency.network),
                    ] {
                        finite(
                            latency.get(analysis, edge),
                            &format!("{analysis} {edge} {kind} latency of clock {name:?}"),
                        )?;
                    }
                }
                for edge in EDGES {
                    finite(
                        clock.transition.get(analysis, edge),
                        &format!("{analysis} {edge} transition of clock {name:?}"),
                    )?;
                }
                finite(
                    clock.uncertainty.get(analysis),
                    &format!("{analysis} uncertainty of clock {name:?}"),
                )?;
                for (port, uncertainty) in &clock.port_uncertainty {
                    finite(
                        uncertainty.get(analysis),
                        &format!("{analysis} uncertainty of port {port:?} of clock {name:?}"),
                    )?;
                }
            }
        }
        for (name, input) in &self.constraints.inputs {
            let what = |field: &str| format!("{field} of input port {name:?}");
            match &input.reference {
                InputReference::Unclocked { min, max } => {
                    finite(*min, &what("arrival_min"))?;
                    finite(*max, &what("arrival_max"))?;
                }
                InputReference::Clocked(delays) => check_io_delays(delays, name)?,
                InputReference::PathDelayOnly => {}
            }
            finite(input.transition_rise, &what("transition_rise"))?;
            finite(input.transition_fall, &what("transition_fall"))?;
        }
        for (name, output) in &self.constraints.outputs {
            let what = |field: &str| format!("{field} of output port {name:?}");
            check_io_delays(&output.delays, name)?;
            finite(output.pin_load, &what("pin_load"))?;
        }
        for (name, cap) in &self.constraints.wire_caps {
            finite(*cap, &format!("wire capacitance of net {name:?}"))?;
        }
        let derate = &self.constraints.derate;
        for (analysis, paths) in [
            (Analysis::Min, &derate.early),
            (Analysis::Max, &derate.late),
        ] {
            positive_derate(format!("{analysis} cell check derate"), paths.check)?;
            for (path, delays) in [("clock", &paths.clock), ("data", &paths.data)] {
                for (delay, factor) in [("cell delay", delays.cell), ("net delay", delays.net)] {
                    positive_derate(format!("{analysis} {path} {delay} derate"), factor)?;
                }
            }
        }
        self.check_object_derates()?;
        for ((from, to), stated) in &self.constraints.interclock_uncertainty {
            let edges = [SdcEdge::Rise, SdcEdge::Fall];
            for margins in edges
                .into_iter()
                .flat_map(|launch| edges.map(|capture| stated.get(launch, capture)))
            {
                for (value, analysis) in [(margins.max, "setup"), (margins.min, "hold")] {
                    if let Some(value) = value {
                        finite(
                            value,
                            &format!("{analysis} uncertainty from clock {from:?} to clock {to:?}"),
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The vertex of the port bit or the `instance/pin` called `name`.
    fn pin_or_port(&self, name: &str) -> Option<VertexId> {
        self.port(name).map(|(vertex, _)| vertex).or_else(|| {
            self.graph
                .vertices
                .iter()
                .position(|vertex| self.netlist.report_name(vertex.terminal) == name)
                .map(VertexId)
        })
    }

    /// The port bit called `name`: the vertex of the port and its direction.
    fn port(&self, name: &str) -> Option<(VertexId, Direction)> {
        let (net, bit) = self
            .netlist
            .nets
            .iter()
            .enumerate()
            .find(|(_, bit)| bit.name == name)?;
        let direction = bit.port?;
        let terminal = Terminal::Port(NetId(net));
        let vertex = self
            .graph
            .vertices
            .iter()
            .position(|vertex| vertex.terminal == terminal)?;
        Some((VertexId(vertex), direction))
    }

    /// What each vertex launches, at the ports of the clocks and of the input
    /// constraints.
    fn find_starts(&mut self) -> Result<Vec<Vec<Start<'a>>>, StaError> {
        let constraints = self.constraints;
        let mut starts = vec![Vec::new(); self.graph.vertices.len()];
        // The launches of the clocks each vertex starts: several with `-add`.
        let mut sources: BTreeMap<VertexId, Vec<usize>> = BTreeMap::new();
        for (name, clock) in &constraints.clocks {
            for port in &clock.sources {
                let unknown = || StaError::UnknownClockSource {
                    clock: name.clone(),
                    port: port.clone(),
                };
                // A generated clock may start inside the design. At an
                // input port, an input transition supplies the physical slew.
                let (vertex, input_delay, slew) = if clock.generated.is_some() {
                    let vertex = self.pin_or_port(port).ok_or_else(unknown)?;
                    let slew = constraints.inputs.get(port).map_or([0.0; 2], |input| {
                        [input.transition_rise, input.transition_fall]
                    });
                    (vertex, [0.0; 2], slew)
                } else {
                    let (vertex, _) = self
                        .port(port)
                        .filter(|(_, direction)| *direction != Direction::Output)
                        .ok_or_else(unknown)?;
                    let input = constraints.inputs.get(port).ok_or_else(|| {
                        StaError::UnconstrainedClockSource {
                            clock: name.clone(),
                            port: port.clone(),
                        }
                    })?;
                    // An input delay that names a clock is a data launch of
                    // its own, and leaves the clock's waveform where it is.
                    let input_delay = input.reference.clock_port_delays();
                    let slew = [input.transition_rise, input.transition_fall];
                    (vertex, input_delay, slew)
                };
                sources.entry(vertex).or_default().push(self.launches.len());
                starts[vertex.0].push(Start {
                    slew,
                    source: StartSource::Clock(self.launches.len(), input_delay),
                });
                self.launches.push(Launch {
                    port: vertex,
                    name,
                    clock,
                    uncertainty: clock
                        .port_uncertainty
                        .get(port)
                        .copied()
                        .unwrap_or(clock.uncertainty),
                });
            }
        }
        for (name, input) in &constraints.inputs {
            let Some((vertex, _)) = self
                .port(name)
                .filter(|(_, direction)| *direction != Direction::Output)
            else {
                return Err(StaError::UnknownInputPort { port: name.clone() });
            };
            let slew = [input.transition_rise, input.transition_fall];
            let at = &mut starts[vertex.0];
            match &input.reference {
                InputReference::Clocked(delays) => {
                    for delay in delays {
                        let clock = constraints.delay_clock(name, &delay.clock)?;
                        let sourced = sources.get(&vertex).is_some_and(|launches| {
                            launches
                                .iter()
                                .any(|&launch| self.launches[launch].name == delay.clock)
                        });
                        if !sourced {
                            at.push(Start {
                                slew,
                                source: StartSource::Delay(delay, clock),
                            });
                        }
                    }
                }
                _ if !at.is_empty() => {}
                InputReference::Unclocked { min, max } => at.push(Start {
                    slew,
                    source: StartSource::Unclocked([*min, *max]),
                }),
                InputReference::PathDelayOnly => at.push(Start {
                    slew,
                    source: StartSource::PathDelayOnly,
                }),
            }
        }
        if self.has_delay_bounds {
            for (v, vertex) in self.graph.vertices.iter().enumerate() {
                if matches!(vertex.terminal, Terminal::Port(_))
                    && vertex.direction != Direction::Output
                    && starts[v].is_empty()
                {
                    starts[v].push(Start {
                        slew: [0.0; 2],
                        source: StartSource::PathDelayOnly,
                    });
                }
            }
        }
        Ok(starts)
    }

    /// The network latency of an ideal clock that starts on the clock pin
    /// of a register, as a generated clock can: no edge enters the pin to
    /// charge it ([`Analyzer::network_latency`]).
    fn start_network_latency(&self, launch: usize, analysis: Analysis, edge: Transition) -> f64 {
        let at = &self.launches[launch];
        if at.clock.propagation == ClockPropagation::Ideal
            && self.graph.vertices[at.port.0].takes_clock(edge)
        {
            at.clock.latency.network.get(analysis, edge)
        } else {
            0.0
        }
    }

    fn start_reference(
        &self,
        start: Start<'_>,
        analysis: Analysis,
        edge: Transition,
    ) -> Option<PathReference> {
        match start.source {
            StartSource::Clock(launch, delays) => {
                let clock = self.launches[launch].clock;
                Some(PathReference {
                    edge: self.constraints.clock_edge(clock, edge)?,
                    latency: clock.source_latency(analysis, edge)
                        + self.start_network_latency(launch, analysis, edge),
                    input_delay: delays[analysis.index()],
                })
            }
            StartSource::Delay(delay, clock) => {
                let value = delay.value(sdc_edge(edge), sdc_bound(analysis))?;
                PathReference::io(
                    self.constraints,
                    clock,
                    delay.clock_edge.into(),
                    analysis,
                    value,
                )
            }
            StartSource::Unclocked(delays) => Some(PathReference {
                input_delay: delays[analysis.index()],
                ..Default::default()
            }),
            StartSource::PathDelayOnly => Some(PathReference::default()),
        }
    }

    /// Whether a generated clock starts at the vertex `v`.
    fn generated_at(&self, v: VertexId) -> bool {
        self.starts
            .get(v.0)
            .is_some_and(|starts| starts.iter().any(|&start| self.is_generated(v, start)))
    }

    /// Whether `start`, one of the starts of the vertex `v`, launches a
    /// generated clock there.
    fn is_generated(&self, v: VertexId, start: Start<'a>) -> bool {
        match start.source {
            StartSource::Clock(launch, _) => {
                self.launches[launch].port == v && self.launches[launch].clock.generated.is_some()
            }
            _ => false,
        }
    }

    /// The endpoints by name: the constrained output ports, and the pins
    /// with a check.
    fn endpoints(&self) -> Result<Vec<Endpoint<'a>>, StaError> {
        let mut endpoints = BTreeMap::new();
        for (name, constraint) in &self.constraints.outputs {
            let Some((vertex, _)) = self
                .port(name)
                .filter(|(_, direction)| *direction != Direction::Input)
            else {
                return Err(StaError::UnknownOutputPort { port: name.clone() });
            };
            for delay in &constraint.delays {
                self.constraints.delay_clock(name, &delay.clock)?;
            }
            endpoints.insert(
                name.clone(),
                Endpoint {
                    pin: name.clone(),
                    vertex,
                    kind: End::Output(&constraint.delays),
                },
            );
        }
        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            let kind = match vertex.terminal {
                Terminal::Port(_)
                    if self.has_delay_bounds && vertex.direction != Direction::Input =>
                {
                    End::Output(&[])
                }
                _ if !vertex.checks.is_empty() => End::Checks,
                _ => continue,
            };
            let pin = self.netlist.report_name(vertex.terminal);
            endpoints.entry(pin.clone()).or_insert(Endpoint {
                pin,
                vertex: VertexId(v),
                kind,
            });
        }
        Ok(endpoints.into_values().collect())
    }

    /// Whether `terminal` is tied to a constant, on its connection or by an
    /// assignment to its wire: it then never switches and launches nothing.
    fn tied_to_constant(&self, terminal: Terminal) -> bool {
        let net = match terminal {
            Terminal::Port(net) => Some(net),
            Terminal::Pin { instance, pin } => {
                let pin = &self.netlist.instances[instance].pins[pin];
                if pin.constant.is_some() {
                    return true;
                }
                pin.net
            }
        };
        net.is_some_and(|net| self.netlist.nets[net.0].constant.is_some())
    }

    /// Floating pins and input ports seed a physical transition even without
    /// a timing constraint. A terminal tied to a constant never switches, and
    /// a load whose driver is disabled has no transition of its own.
    fn delay_root(&self, vertex: &Vertex<'_>) -> bool {
        (vertex.fanin.is_empty() || (vertex.is_port() && vertex.direction != Direction::Output))
            && !vertex.cut
            && !self.is_constant(vertex)
    }

    /// Whether the vertex never switches: case analysis or the netlist gives it
    /// a value, or it is tied to a constant that states none, `x` or `z`.
    fn is_constant(&self, vertex: &Vertex<'_>) -> bool {
        vertex.constant.is_some() || self.tied_to_constant(vertex.terminal)
    }

    /// The explicit capacitance of each wire, at its first bit.
    fn wire(&self) -> Result<Vec<Option<f64>>, StaError> {
        let mut wire = vec![None; self.netlist.nets.len()];
        for (name, cap) in &self.constraints.wire_caps {
            let head = self
                .netlist
                .nets
                .iter()
                .position(|bit| bit.name == name.as_str())
                .and_then(|net| self.netlist.wire_head(NetId(net)))
                .ok_or_else(|| StaError::UnknownNet { net: name.clone() })?;
            if let Some(first) = wire[head.0].replace(*cap).filter(|first| first != cap) {
                return Err(StaError::ConflictingWireLoads {
                    wire: self.netlist.nets[head.0].name.clone(),
                    first,
                    second: *cap,
                });
            }
        }
        Ok(wire)
    }

    /// Finds the net bit each vertex drives.
    fn find_driven(&mut self) {
        let netlist = self.netlist;
        self.driven = self
            .graph
            .vertices
            .iter()
            .map(|vertex| {
                let terminal = vertex.terminal;
                let net = match terminal {
                    Terminal::Port(net) => Some(net),
                    Terminal::Pin { instance, pin } => netlist.instances[instance].pins[pin].net,
                };
                net.filter(|net| netlist.nets[net.0].driver == Some(terminal))
            })
            .collect();
    }

    /// Finds the capacitance and the fanout of every net bit: the wire
    /// capacitance `wire` of each, and the capacitance of its load terminals.
    /// Net bits that assignments join are one wire, so each of them then
    /// states the total of all of them.
    fn find_loads(&mut self, wire: &[Option<f64>]) -> Result<(), StaError> {
        let netlist = self.netlist;
        for (bit, wire) in netlist.nets.iter().zip(wire) {
            let wire = wire.unwrap_or_default();
            if wire < 0.0 {
                return Err(StaError::NegativeCapacitance {
                    what: format!("wire capacitance of net {:?}", bit.name),
                    value: wire,
                });
            }
            // The nominal load, then that of a rising and of a falling edge.
            let mut caps = [wire; 3];
            let mut fanout = 0;
            let mut seen = HashSet::new();
            for &load in &bit.loads {
                if bit.loads.len() > 1 && !seen.insert(load) {
                    continue;
                }
                fanout += 1;
                let edges = [None, Some(Transition::Rise), Some(Transition::Fall)];
                for (cap, edge) in caps.iter_mut().zip(edges) {
                    let pin_load = self.terminal_cap(load, edge);
                    if pin_load < 0.0 {
                        return Err(StaError::NegativeCapacitance {
                            what: format!("pin load at {:?}", netlist.report_name(load)),
                            value: pin_load,
                        });
                    }
                    *cap += pin_load;
                }
            }
            let [nominal, rise, fall] = caps;
            self.caps.push(nominal);
            self.edge_caps[Transition::Rise.index()].push(rise);
            self.edge_caps[Transition::Fall.index()].push(fall);
            self.fanout.push(fanout);
        }
        // Net bits that assignments join are one wire: each states the
        // capacitance and the fanout of all of them, which its driver reads.
        for aliases in netlist.wires().filter(|aliases| aliases.len() > 1) {
            let fanout = aliases.iter().map(|net| self.fanout[net.0]).sum();
            for net in aliases {
                self.fanout[net.0] = fanout;
            }
            let [rise, fall] = &mut self.edge_caps;
            for caps in [&mut self.caps, rise, fall] {
                let cap = aliases.iter().map(|net| caps[net.0]).sum();
                for net in aliases {
                    caps[net.0] = cap;
                }
            }
        }
        Ok(())
    }

    /// The capacitance in fF a load terminal charges its net bit with while
    /// the net switches to `edge`, or the nominal one: that of an input pin,
    /// or the pin load of a constrained output port.
    fn terminal_cap(&self, load: Terminal, edge: Option<Transition>) -> f64 {
        match load {
            Terminal::Pin { instance, pin } => {
                pin_cap(self.netlist.instances[instance].pins[pin].pin, edge)
            }
            Terminal::Port(net) => self
                .constraints
                .outputs
                .get(&self.netlist.nets[net.0].name)
                .map_or(0.0, |output| output.pin_load),
        }
    }

    /// What `wire` does to the edge `to` that leaves its driver with the slew
    /// `slew`: the delay, and the slew at the load where it changes.
    ///
    /// The step model puts the slew at the driver on the 10–90 % thresholds,
    /// combines it there with the step response of the wire, and puts the
    /// result back on the thresholds of the library. The ramp model drives the
    /// wire with the linear edge that has that slew between them.
    fn through(&self, wire: Wire, slew: f64, to: Transition) -> (f64, Option<f64>) {
        match wire {
            Wire::Elmore(delay) => (delay, None),
            // A wire without a time constant leaves the slew as it is.
            Wire::Step(step) if step.slew_ps <= 0.0 => (step.delay_ps, None),
            Wire::Ramp(step) if step.slew_ps <= 0.0 => (step.delay_ps, None),
            Wire::Step(step) => {
                let driver = self.slews.on_10_90(to, slew);
                let load = combine_slews_ps(driver, step.slew_ps);
                (step.delay_ps, Some(self.slews.on_library(to, load)))
            }
            Wire::Ramp(step) => {
                let (lower, upper) = self.slews.levels(to);
                let ramp = self.slews.ramp_ps(to, slew);
                let load = step.behind_ramp(ramp, lower, upper);
                (load.delay_ps, Some(self.slews.stated(load.transition_ps)))
            }
        }
    }

    /// The physical delay and slew at this receiver, including its wire when annotated.
    fn wire_timing(&self, load: VertexId, slew: f64, to: Transition) -> (f64, f64) {
        let Some(wire) = self.wire_to.get(load.0).and_then(|edges| edges[to.index()]) else {
            return (0.0, slew);
        };
        let (delay, out) = self.through(wire, slew, to);
        (delay, out.unwrap_or(slew))
    }

    /// The capacitance in fF of the net bit `v` drives, if it drives one,
    /// while it switches to `to`.
    fn load(&self, v: VertexId, to: Transition) -> f64 {
        self.driven[v.0].map_or(0.0, |net| self.edge_caps[to.index()][net.0])
    }

    /// Reads the driving cell of every input port that states one: what its
    /// arc gives each edge under each analysis at the load of the port's net
    /// bit ([`Analyzer::driver_timing`]). An edge under an analysis the
    /// constraints leave without a driving cell gets none.
    fn find_drivers(&mut self) -> Result<(), StaError> {
        self.drivers = vec![None; self.graph.vertices.len()];
        for (name, input) in &self.constraints.inputs {
            if !input.driving_cell.is_set() {
                continue;
            }
            let (v, _) = self
                .port(name)
                .ok_or_else(|| StaError::UnknownInputPort { port: name.clone() })?;
            let mut timing = [[None; 2]; 2];
            for analysis in ANALYSES {
                for edge in EDGES {
                    if let Some(cell) = input.driving_cell.get(sdc_edge(edge), sdc_bound(analysis))
                    {
                        timing[analysis.index()][edge.index()] =
                            Some(self.driver_timing(v, name, cell, edge)?);
                    }
                }
            }
            self.drivers[v.0] = Some(Driver { timing });
        }
        Ok(())
    }

    /// The delay and the transition the driving cell `cell` of the port
    /// `name`, at the vertex `v`, gives its edge `to`: its arc read at the
    /// load of the port's net bit while it switches to `to` and at the
    /// transition at the input pin of the arc, the edge there being the one
    /// the arc's sense launches `to` with ([`inverts`]). The transition is
    /// that of the arc's table; the delay is what the load adds to the arc's
    /// delay table, its value at the load less its value at no load, so that
    /// the intrinsic delay of the cell stays out of the arrival, as
    /// OpenSTA 3.1.0 reads it. Under the effective-capacitance wire models
    /// the tables are read as any driver's are ([`Analyzer::effective_loads`]).
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::DrivingCell`] for a cell, a pin or an arc the
    /// library does not have, the errors of a table of an arc for one the
    /// arc does not state or cannot read, a [`StaError::InvalidTransition`]
    /// for a transition table that gives a negative or non-finite slew, and
    /// a [`StaError::NonFinite`] for a delay that is not finite.
    fn driver_timing(
        &self,
        v: VertexId,
        name: &str,
        cell: &DrivingCell,
        to: Transition,
    ) -> Result<(f64, f64), StaError> {
        let problem = |problem| StaError::DrivingCell {
            port: name.to_owned(),
            problem,
        };
        let (pin, _, arc) = sdc::driving_arc(
            self.netlist.library,
            &cell.lib_cell,
            Some(&cell.pin),
            Some(&cell.from_pin),
        )
        .map_err(problem)?;
        let site = (
            cell.lib_cell.as_str(),
            cell.pin.as_str(),
            cell.from_pin.as_str(),
        );
        let from = if arc
            .timing_type
            .is_some_and(TimingType::is_three_state_control)
        {
            match pin.arc_sense(arc).flatten() {
                Some(TimingSense::PositiveUnate) => Transition::Rise,
                _ => Transition::Fall,
            }
        } else if inverts(arc.timing_sense, pin.function.as_ref(), &cell.from_pin) {
            to.opposite()
        } else {
            to
        };
        let input = match from {
            Transition::Rise => cell.input_transition.rise,
            Transition::Fall => cell.input_transition.fall,
        };
        let table = self.driver_table(site, arc, to, false, input)?;
        let transition = self.driver_table(site, arc, to, true, input)?;
        let timing_at = |loads: ceff::Loads| {
            let out = transition.at_load(loads.slew_ff);
            if out.is_finite() && out >= 0.0 {
                Ok((table.at_load(loads.delay_ff), out))
            } else {
                Err(out)
            }
        };
        let invalid = |value| StaError::InvalidTransition {
            cell: cell.lib_cell.clone(),
            pin: cell.pin.clone(),
            related_pin: cell.from_pin.clone(),
            edge: to,
            value,
        };
        let (delay, slew) = match self
            .effective_loads(v, table, || Ok(Some(transition)), to)?
            .and_then(|loads| timing_at(loads).ok())
        {
            Some(timing) => timing,
            None => timing_at(ceff::Loads::lumped(self.load(v, to))).map_err(invalid)?,
        };
        let what = |quantity: String| format!("{quantity} of the driving cell of port {name:?}");
        Ok((
            finite(delay - table.at_load(0.0), &what(format!("{to} delay")))?,
            finite(slew, &what(format!("{to} transition")))?,
        ))
    }

    /// The delay table, or with `transition` the transition table, of the
    /// arc of a driving cell for its `to` edge at the input transition
    /// `slew`: as [`Analyzer::table`] reads one of the graph, with the errors
    /// naming the cell, its pin and its related pin as the command did.
    fn driver_table<'arc>(
        &self,
        site: (&str, &str, &str),
        arc: &'arc TimingArc,
        to: Transition,
        transition: bool,
        slew: f64,
    ) -> Result<GateTable<'arc>, StaError> {
        let (table, name) = match (to, transition) {
            (Transition::Rise, false) => (&arc.cell_rise, "cell_rise"),
            (Transition::Fall, false) => (&arc.cell_fall, "cell_fall"),
            (Transition::Rise, true) => (&arc.rise_transition, "rise_transition"),
            (Transition::Fall, true) => (&arc.fall_transition, "fall_transition"),
        };
        let (cell, pin, related_pin) = site;
        let table = table.as_ref().ok_or_else(|| StaError::MissingTable {
            cell: cell.to_owned(),
            pin: pin.to_owned(),
            related_pin: related_pin.to_owned(),
            table: name,
        })?;
        let is_load = |variable, axis| {
            delay_axis_is_load(variable).map_err(|variable| StaError::DelayVariable {
                cell: cell.to_owned(),
                pin: pin.to_owned(),
                related_pin: related_pin.to_owned(),
                table: name,
                axis,
                variable,
            })
        };
        Ok(GateTable {
            table,
            slew,
            x_is_load: is_load(table.variable_1(), "variable_1")?,
            y_is_load: is_load(table.variable_2(), "variable_2")?,
        })
    }

    /// The transition at the port `v` on `edge` under `analysis`: that of
    /// its driving cell where it has one there, else that of its constraint.
    fn start_slew(&self, v: VertexId, analysis: Analysis, edge: Transition) -> f64 {
        self.drivers[v.0]
            .as_ref()
            .and_then(|driver| driver.timing[analysis.index()][edge.index()])
            .map_or_else(
                || {
                    self.starts[v.0]
                        .first()
                        .map_or(0.0, |start| start.slew[edge.index()])
                },
                |(_, slew)| slew,
            )
    }

    /// The delay the driving cell of the port `v` adds on `edge` under
    /// `analysis`: zero where it has none there, or where `v` is no port
    /// with a driving cell.
    fn start_delay(&self, v: VertexId, analysis: Analysis, edge: Transition) -> f64 {
        self.drivers[v.0]
            .as_ref()
            .and_then(|driver| driver.timing[analysis.index()][edge.index()])
            .map_or(0.0, |(delay, _)| delay)
    }

    /// Propagates the arrivals of one analysis along the order of the graph,
    /// keeping apart the paths that have matched different sets of selectors.
    /// Where several paths reach a pin in one state, the worst of them is
    /// kept. All data states at a pin share its physical slew
    /// ([`Analyzer::physical_slew`]), whatever constraints time them,
    /// including clock-origin data. Register clock waveforms keep their own
    /// slew. Returns the arrivals and the physical slews.
    #[allow(clippy::too_many_arguments)]
    fn sweep(
        &self,
        analysis: Analysis,
        selected_source: Option<DataSource>,
        previous: Option<&[Arrivals]>,
    ) -> Result<(Vec<Arrivals>, Vec<PhysicalSlew>), StaError> {
        let mut arrivals: Vec<Arrivals> = vec![Arrivals::default(); self.graph.vertices.len()];
        let mut physical = vec![PhysicalSlew::default(); arrivals.len()];
        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            if self.delay_root(vertex) {
                physical[v] =
                    EDGES_BY_INDEX.map(|edge| Some(self.start_slew(VertexId(v), analysis, edge)));
            }
        }
        let bounds = self.has_delay_bounds;
        for (v, starts) in self.starts.iter().enumerate() {
            for (index, &start) in starts.iter().enumerate() {
                if self.is_generated(VertexId(v), start) {
                    continue;
                }
                self.offer_start(
                    VertexId(v),
                    index,
                    start,
                    &mut arrivals[v],
                    analysis,
                    selected_source,
                )?;
            }
        }
        for &v in &self.graph.order {
            let mut candidates = Vec::new();
            for &e in &self.graph.vertices[v.0].fanin {
                let edge = &self.graph.edges[e.0];
                let latch = self.graph.latch_arc(edge);
                // Around a loop of latches the data pin of a latch comes
                // after its output in the order: the data it reached the pin
                // with is the one the sweep before found.
                let behind = latch.is_some()
                    && previous.is_some_and(|_| {
                        self.graph.vertices[edge.from.0].level >= self.graph.vertices[v.0].level
                    });
                let inputs = match previous.filter(|_| behind) {
                    Some(previous) => &previous[edge.from.0],
                    None => &arrivals[edge.from.0],
                };
                let has_clock = clock_to_output(edge) && inputs.has_clock();
                for &(_, slots) in &inputs.states {
                    for to in EDGES {
                        for from in EDGES {
                            let Some(source) = slots[from.index()] else {
                                continue;
                            };
                            let steps = self.crossed(
                                e,
                                has_clock,
                                source,
                                (from, to),
                                analysis,
                                selected_source,
                                &arrivals,
                            )?;
                            for step in steps.into_iter().flatten() {
                                let latency = self.network_latency(e, &source, to, analysis);
                                let derate = self.derate(e, &source, analysis);
                                candidates.push((
                                    to,
                                    Arrival {
                                        start_index: 0,
                                        network: source.network + latency,
                                        tag: step.tag,
                                        time: source.time + (step.delay - step.rebase),
                                        slew: step.slew,
                                        via: Some(Via {
                                            edge: e,
                                            from,
                                            delay: step.delay,
                                            latency,
                                            wait: step.wait,
                                            derate,
                                            rebase: step.rebase,
                                            tag: source.tag,
                                        }),
                                    },
                                ));
                            }
                        }
                    }
                }
            }
            // Nothing passes the source of a generated clock: neither its
            // master nor data. The generated clocks start here.
            let generated = |start: &Start<'a>| self.is_generated(v, *start);
            if self.starts[v.0].iter().any(generated) {
                candidates.clear();
            }
            let unclocked_pin = bounds
                && !self.starts[v.0].iter().any(generated)
                && self.graph.vertices[v.0].clock
                && !self.is_constant(&self.graph.vertices[v.0])
                && !candidates
                    .iter()
                    .any(|(_, arrival)| arrival.tag.is_clock_network());
            if unclocked_pin {
                arrivals[v.0].starts_unclocked_register = true;
                let tag = ArrivalTag::Data {
                    selectors: 0,
                    counts_from: None,
                    origin: DataOrigin::BoundOnly,
                    selected: false,
                    launch: None,
                    relation: self.relations.class(None),
                };
                if candidates.is_empty() {
                    // Nothing drives the clock pin: the path starts with no slew.
                    let start = Arrival {
                        start_index: 0,
                        tag,
                        time: 0.0,
                        slew: 0.0,
                        via: None,
                        network: 0.0,
                    };
                    candidates.extend(EDGES.map(|edge| (edge, start)));
                }
                // The bounded path starts at this pin with the incoming slew.
                for (_, candidate) in &mut candidates {
                    candidate.time = 0.0;
                    candidate.via = None;
                    candidate.network = 0.0;
                    candidate.tag = tag;
                }
            }
            for to in EDGES_BY_INDEX {
                if let Some(slew) = self.physical_slew(v, to, analysis, &arrivals, &physical)? {
                    physical[v.0][to.index()] = Some(slew);
                }
            }
            for (index, &start) in self.starts[v.0].iter().enumerate() {
                if !self.is_generated(v, start) {
                    continue;
                }
                let mut start = start;
                start.slew = physical[v.0].map(|slew| slew.unwrap_or(0.0));
                self.offer_start(
                    v,
                    index,
                    start,
                    &mut arrivals[v.0],
                    analysis,
                    selected_source,
                )?;
            }
            for (edge, mut candidate) in candidates {
                // A clock keeps the slew of its own branch, except at a pin
                // where the constants cut a branch off: its transition is
                // merged into the pin's, whichever clock it carried.
                let merged = !self.graph.vertices[v.0].slew_arcs.is_empty()
                    && candidate.tag.clock().is_some_and(|(launch, _)| {
                        self.launches[launch].clock.propagation == ClockPropagation::Propagated
                    });
                if !candidate.tag.is_clock_network() || merged {
                    candidate.slew = physical[v.0][edge.index()].unwrap_or(candidate.slew);
                }
                self.offer(v, &mut arrivals[v.0], analysis, edge, candidate)?;
            }
        }
        Ok((arrivals, physical))
    }

    /// Offers to `arrivals`, those of the vertex `v`, what `start` launches
    /// there. An ideal waveform uses the stated clock transition. A
    /// propagated waveform and a data launch use the physical transition.
    fn offer_start(
        &self,
        v: VertexId,
        start_index: usize,
        start: Start<'_>,
        arrivals: &mut Arrivals,
        analysis: Analysis,
        selected_source: Option<DataSource>,
    ) -> Result<(), StaError> {
        let terminal = self.graph.vertices[v.0].terminal;
        // An input delay counting from a propagated generated clock
        // launches through the insertion path of that clock, which its
        // capture can share.
        let input_launch = match start.source {
            StartSource::Delay(delay, _) => self
                .launches
                .iter()
                .position(|at| at.name == delay.clock)
                .and_then(|launch| self.input_launch(launch, Transition::from(delay.clock_edge))),
            _ => None,
        };
        for edge in EDGES_BY_INDEX {
            let Some(reference) = self.start_reference(start, analysis, edge) else {
                continue;
            };
            // The driving cell of the port delays the edge and gives it its
            // transition; the clock network of an ideal clock pays neither.
            let driven = reference.time() + self.start_delay(v, analysis, edge);
            // A generated clock starts at a pin with the physical slew its
            // caller states; a port with the transition of its driving cell.
            let slew = self.drivers[v.0]
                .as_ref()
                .and_then(|driver| driver.timing[analysis.index()][edge.index()])
                .map_or(start.slew[edge.index()], |(_, slew)| slew);
            let network_latency = match start.source {
                StartSource::Clock(launch, _) => self.start_network_latency(launch, analysis, edge),
                _ => 0.0,
            };
            // A clock source and an input port each launch a path that
            // starts at the port. What the clock network matched stops
            // at a register, where the data path starts anew.
            let mut offer = |tag, slew, time| {
                self.offer(
                    v,
                    arrivals,
                    analysis,
                    edge,
                    Arrival {
                        start_index,
                        tag,
                        time,
                        slew,
                        via: None,
                        network: network_latency,
                    },
                )
            };
            match start.source {
                StartSource::Clock(launch, _) => {
                    let waveform = self.launches[launch];
                    let network = ArrivalTag::Clock {
                        launch,
                        source_edge: edge,
                    };
                    if self.accepts(v, edge, network, false) {
                        let (time, waveform_slew) = match waveform.clock.propagation {
                            ClockPropagation::Ideal => (
                                reference.time(),
                                waveform.clock.transition.get(analysis, edge),
                            ),
                            ClockPropagation::Propagated => (driven, slew),
                        };
                        offer(network, waveform_slew, time)?;
                    }
                    if self.clock_uses[v.0][edge.index()].data {
                        let origin = Origin::new(terminal, edge, Some((waveform.name, edge)));
                        let event = self.launch_event(network, v, edge, LaunchKind::Port);
                        let tag = ArrivalTag::Data {
                            origin: DataOrigin::ClockPort,
                            selectors: self.exceptions.at_start(self.netlist, v.0, &origin),
                            counts_from: self.constraints.timing_edge(waveform.clock, edge),
                            selected: false,
                            launch: event,
                            relation: self.relations.class(Some((waveform.name, edge))),
                        };
                        offer(tag, slew, driven)?;
                    }
                }
                source => {
                    let (launch, counts_from) = match source {
                        StartSource::Delay(delay, clock) => (
                            Some((delay.clock.as_str(), Transition::from(delay.clock_edge))),
                            self.constraints
                                .io_edge(clock, Transition::from(delay.clock_edge)),
                        ),
                        _ => (None, None),
                    };
                    let origin = Origin::new(terminal, edge, launch);
                    let tag = ArrivalTag::Data {
                        selectors: self.exceptions.at_start(self.netlist, v.0, &origin),
                        counts_from,
                        origin: if matches!(source, StartSource::PathDelayOnly) {
                            DataOrigin::BoundOnly
                        } else {
                            DataOrigin::Constrained
                        },
                        selected: selected_source == Some(DataSource::Input(v)),
                        launch: input_launch,
                        relation: self.relations.class(launch),
                    };
                    offer(tag, slew, driven)?;
                }
            }
        }
        Ok(())
    }

    /// The transition on the edge `to` of the pin `v`, from the transitions
    /// of the pins before it: the worst under `analysis` over every arc and
    /// net that reaches it. It does not depend on which paths are timed, so
    /// no exception or delay bound elsewhere changes it. A branch of an ideal
    /// clock uses physical slews if it contributes to data delay calculation.
    /// The clock waveform still supplies clock-to-output arcs. `None` for a
    /// pin that nothing drives through an edge of the graph.
    fn physical_slew(
        &self,
        v: VertexId,
        to: Transition,
        analysis: Analysis,
        arrivals: &[Arrivals],
        physical: &[PhysicalSlew],
    ) -> Result<Option<f64>, StaError> {
        let vertex = &self.graph.vertices[v.0];
        let carried = vertex.fanin.iter().map(|e| &self.graph.edges[e.0]);
        let uncrossed = vertex.slew_arcs.iter().map(|&e| &self.graph.slew_edges[e]);
        let fanin = carried.chain(uncrossed).flat_map(|edge| {
            EDGES_BY_INDEX
                .into_iter()
                .filter(move |&from| carries(edge, from, to))
                .map(move |from| (edge, from))
        });
        let demand = self
            .clock_uses
            .get(v.0)
            .map_or_else(ClockUses::default, |uses| uses[to.index()]);
        let mut worst: Option<f64> = None;
        let mut keep = |slew: f64| {
            worst = Some(worst.map_or(slew, |kept| analysis.worst(kept, slew)));
        };
        // An arc with no table for this transition gives none; a path
        // timed through it reports the missing table.
        let through = |edge, slew| {
            allow_missing_table(self.physical_timing(edge, slew, to).map(|(_, out)| out))
        };
        // A disabled pin still hands its transition to the loads of its net.
        if let Some(from) = self.graph.vertices[v.0].slew_from {
            if let Some(slew) = physical[from.0][to.index()] {
                keep(self.wire_timing(v, slew, to).1);
            }
        }
        for (edge, from) in fanin {
            // Use the clock waveform for clock-to-output arcs and branches
            // serving only the clock network.
            let mut waveform = false;
            if !edge.is_three_state_control()
                && (clock_to_output(edge) || !(demand.data || demand.physical))
            {
                for &(tag, slots) in &arrivals[edge.from.0].states {
                    let Some(source) = slots[from.index()].filter(|_| tag.is_clock_network())
                    else {
                        continue;
                    };
                    waveform = true;
                    let slew = if self.ideal_edge(tag, edge) {
                        Some(source.slew)
                    } else {
                        through(edge, source.slew)?
                    };
                    if let Some(slew) = slew {
                        keep(slew);
                    }
                }
            }
            if !waveform {
                // Both edges start with physical slew at roots. On a clock
                // branch, use it for a waveform edge timed as data or for
                // either polarity when the branch meets ordinary data.
                if self.clock_uses.get(edge.from.0).is_some_and(|uses| {
                    let source = uses[from.index()];
                    source.clock_branch && !(demand.physical || (demand.data && source.clock_data))
                }) {
                    continue;
                }
                let Some(input) = physical[edge.from.0][from.index()] else {
                    continue;
                };
                if let Some(out) = through(edge, input)? {
                    keep(out);
                }
            }
        }
        Ok(worst)
    }

    /// Merges a candidate into the arrivals of the vertex `v` under
    /// `analysis`, in the state of the exceptions along its path: among the
    /// paths in one state it replaces the kept arrival of its edge unless
    /// that is strictly worse, and the kept slew unless that is worse.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::ArrivalBudget`] when the candidate would make
    /// `v` keep more arrivals than [`Analyzer::max_arrivals_per_vertex`]:
    /// nothing is merged then. The limit never drops an arrival instead.
    fn offer(
        &self,
        v: VertexId,
        arrivals: &mut Arrivals,
        analysis: Analysis,
        edge: Transition,
        candidate: Arrival,
    ) -> Result<(), StaError> {
        self.finite_at(v, "arrival", candidate.time)?;
        let tag = candidate.tag;
        let at = arrivals.states.iter().position(|&(state, _)| state == tag);
        // The candidate adds an arrival where its state keeps none for its
        // edge; into a kept arrival it merges.
        if at.is_none_or(|at| arrivals.states[at].1[edge.index()].is_none())
            && arrivals.kept >= self.max_arrivals_per_vertex
        {
            return Err(StaError::ArrivalBudget {
                pin: self.netlist.report_name(self.graph.vertices[v.0].terminal),
                analysis,
                arrivals: arrivals.kept + 1,
                limit: self.max_arrivals_per_vertex,
            });
        }
        let at = at.unwrap_or_else(|| {
            arrivals.states.push((tag, [None, None]));
            arrivals.states.len() - 1
        });
        let slot = &mut arrivals.states[at].1[edge.index()];
        match slot {
            None => {
                arrivals.kept += 1;
                *slot = Some(candidate);
            }
            Some(kept) => {
                let slew = analysis.worst(kept.slew, candidate.slew);
                if !analysis.is_worse(kept.time, candidate.time) {
                    *kept = candidate;
                }
                kept.slew = slew;
            }
        }
        Ok(())
    }

    /// Identify the launch only where the clock can give a credit.
    fn launch_event(
        &self,
        tag: ArrivalTag,
        pin: VertexId,
        edge: Transition,
        kind: LaunchKind,
    ) -> Option<LaunchEvent> {
        if !self.separate_launches {
            return None;
        }
        let (source, source_edge) = tag.clock()?;
        (self.launches[source].clock.propagation == ClockPropagation::Propagated).then_some(
            LaunchEvent {
                pin,
                edge,
                source,
                source_edge,
                kind,
            },
        )
    }

    /// Only a propagated generated reference has an insertion path to
    /// share. The source pin identifies the waveform, and `whole_clock_path`
    /// reads its spread before the port driver.
    fn input_launch(&self, launch: usize, edge: Transition) -> Option<LaunchEvent> {
        let at = &self.launches[launch];
        at.clock
            .generated
            .is_some()
            .then_some(ArrivalTag::Clock {
                launch,
                source_edge: edge,
            })
            .and_then(|tag| self.launch_event(tag, at.port, edge, LaunchKind::Port))
    }

    /// Propagate one arrival over this edge. The forward sweep offers each
    /// resulting state and the backward pass looks up the same state and
    /// subtracts the same delay. A latch may admit two setup candidates.
    #[allow(clippy::too_many_arguments)]
    fn crossed(
        &self,
        e: EdgeId,
        has_clock: bool,
        source: Arrival,
        (from, to): (Transition, Transition),
        analysis: Analysis,
        selected_source: Option<DataSource>,
        arrivals: &[Arrivals],
    ) -> Result<[Option<Step>; 2], StaError> {
        let source_tag = source.tag;
        let edge = &self.graph.edges[e.0];
        let launches_data = clock_to_output(edge);
        if !carries(edge, from, to)
            || (source_tag.is_clock_network() && edge.is_three_state_control())
            || !self.accepts(edge.to, to, source_tag, has_clock)
        {
            return Ok([None, None]);
        }
        let mut tag = if launches_data {
            let clock = source_tag
                .clock()
                .map(|(launch, source_edge)| (self.launches[launch].name, source_edge));
            let clock_pin = self.graph.vertices[edge.from.0].terminal;
            let origin = Origin::new(clock_pin, from, clock);
            ArrivalTag::Data {
                selectors: self.exceptions.at_start(self.netlist, edge.from.0, &origin),
                counts_from: self.launch_edge(source_tag),
                // A register no clock reaches is timed by a bound alone.
                origin: if clock.is_none() {
                    DataOrigin::BoundOnly
                } else {
                    DataOrigin::Constrained
                },
                selected: selected_source == Some(DataSource::Registers),
                launch: self.launch_event(source_tag, edge.from, from, LaunchKind::Register),
                relation: self.relations.class(clock),
            }
        } else {
            source_tag
        };
        if let ArrivalTag::Data { selectors, .. } = &mut tag {
            *selectors = self.exceptions.advance(*selectors, edge.to.0, to);
        }
        if let Some(latch) = self.graph.latch_arc(edge) {
            return self.latch_crossing(
                latch,
                e,
                Arrival { tag, ..source },
                to,
                analysis,
                arrivals,
            );
        }
        let (delay, slew) = self.edge_timing(e, &source, to, analysis)?;
        Ok([
            Some(Step {
                tag,
                slew,
                delay,
                wait: 0.0,
                rebase: 0.0,
            }),
            None,
        ])
    }

    /// How the arrival `source` at the data pin of the latch `latch` crosses
    /// the latch's data-to-output arc `e` to its output edge `to`, as the
    /// clock reaches the latch's enable under `analysis`. No step where no
    /// clock reaches the enable on both of its edges, or where `source` is
    /// itself a clock waveform rather than data.
    ///
    /// The data waits for the opening edge of the latch when it arrives
    /// while the latch is shut, and goes through as it arrives while the
    /// latch is open, borrowing the time since the opening edge (K. A.
    /// Sakallah, T. N. Mudge and O. O. Olukotun, "Analysis and design of
    /// latch-controlled synchronous digital circuits", ICCAD 1990). The path
    /// behind the latch then counts from that opening edge, so the arrival
    /// it states is the launch less the whole periods between the opening
    /// edge of the clock's first cycle and the one the data left on.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::LatchClockPeriod`] where the data counts from
    /// a clock of another period than the one that enables the latch: a
    /// latch is timed within one period.
    fn latch_crossing(
        &self,
        latch: LatchPins,
        e: EdgeId,
        source: Arrival,
        to: Transition,
        analysis: Analysis,
        arrivals: &[Arrivals],
    ) -> Result<[Option<Step>; 2], StaError> {
        let ArrivalTag::Data {
            origin,
            selectors,
            selected,
            relation,
            ..
        } = source.tag
        else {
            return Ok([None, None]);
        };
        let at_enable = &arrivals[latch.enable.0];
        let Some((enabling, opening)) = at_enable.opening_clock(latch.opens, analysis) else {
            return Ok([None, None]);
        };
        let Some(closing) = at_enable.clock_from(enabling, latch.opens.opposite(), analysis) else {
            return Ok([None, None]);
        };
        let enable = &self.launches[enabling];
        let period = enable.clock.period;
        if let Some(data) = self
            .launch_edge(source.tag)
            .filter(|data| data.period != period)
        {
            // Data from a clock in another group is checked against nothing
            // here, so periods that cannot be timed are no error: it stops.
            if self.relations.suppressed(relation, enable.name) {
                return Ok([None, None]);
            }
            return Err(StaError::LatchClockPeriod {
                pin: self
                    .netlist
                    .report_name(self.graph.vertices[latch.data.0].terminal),
                launch_period: data.period,
                enable: enable.name.to_owned(),
                enable_period: period,
            });
        }
        let width = (closing.time - opening.time).rem_euclid(period);
        // The data and the enable may be propagated a cycle apart from the
        // one they are paired on: bring the opening into the data's frame.
        let translation = |tag| self.launch_edge(tag).map_or(0.0, |edge| edge.translation());
        let frame = translation(opening.tag) - translation(source.tag);
        // The opening edge whose open time holds the arrival, or the next
        // one where the latch is shut: the first whose closing edge, an open
        // time after it, is after the data.
        let cycles = ((source.time - opening.time - frame - width) / period).ceil();
        let opens_at = opening.time + frame + cycles * period;
        let (delay, slew) = self.edge_timing(e, &source, to, analysis)?;
        // Both departures count from this opening. Keep its identity even
        // for transparent data, since an output reference can share it.
        let counts_from = self.launch_edge(opening.tag);
        let departs = opening.tag.clock().map(|(_, edge)| (enable.name, edge));
        let rebase = frame + cycles * period;
        let step = |launch, wait: f64| Step {
            tag: ArrivalTag::Data {
                // The latch launches a new data path even if its D pin
                // was driven directly by the clock waveform.
                origin: if origin == DataOrigin::ClockPort {
                    DataOrigin::Constrained
                } else {
                    origin
                },
                selectors,
                selected,
                counts_from,
                launch,
                relation: self.relations.class(departs),
            },
            slew,
            delay: delay + wait,
            wait,
            rebase,
        };
        let launch = |kind| self.launch_event(opening.tag, latch.enable, latch.opens, kind);
        let data = step(launch(LaunchKind::Transparent), 0.0);
        let borrow = (source.time - opens_at).max(0.0);
        if analysis == Analysis::Max && borrow > 0.0 {
            return Ok([Some(data), None]);
        }

        // On hold, the data cannot leave before the correlated opening.
        // Elapsed borrow already covers part or all of that lower bound.
        let event = launch(LaunchKind::LatchOpening { borrow });
        let gated = step(event, (opens_at - source.time).max(0.0));
        // When data arrives between the early and late openings, a setup
        // check may give back enough clock delay for the data to determine
        // the departure. Keep both causes until the capture is known.
        let may_pass = event.is_some()
            && analysis == Analysis::Max
            && self.arrivals[Analysis::Min.index()][latch.enable.0]
                .get(opening.tag, latch.opens)
                .is_some_and(|early| source.time > early.time + data.rebase);
        Ok([Some(gated), may_pass.then_some(data)])
    }

    /// The opening edge paired with this setup capture must belong to the
    /// same clock, under the same (early) sweep as its closing edge.
    fn latch_window(
        &self,
        latch: LatchPins,
        closing: Arrival,
        data: ArrivalTag,
        launch: Option<&(LaunchEvent, Trace)>,
    ) -> Option<LatchWindow> {
        let (enable, _) = closing.tag.clock()?;
        let capture = Analysis::Min;
        let opening = self.arrivals[capture.index()][latch.enable.0].clock_from(
            enable,
            latch.opens,
            capture,
        )?;
        let clock = self.launches[enable];
        let uncertainty = self.relations.uncertainty(
            data,
            (clock.name, opening.tag.clock()?.1),
            Analysis::Max,
            clock.uncertainty,
        );
        // A launching latch already uses its early opening for this
        // check. Neither of its data departures earns another credit.
        let credit = |edge, at| match launch {
            Some(launch) if matches!(launch.0.kind, LaunchKind::Port | LaunchKind::Register) => {
                self.shared_spread(launch, (latch.enable, edge, at), Analysis::Max)
            }
            _ => 0.0,
        };
        Some(LatchWindow {
            width: (closing.time - opening.time).rem_euclid(clock.clock.period),
            uncertainty,
            opening_credit: credit(latch.opens, opening),
            closing_credit: credit(latch.opens.opposite(), closing),
        })
    }

    /// The closing edge a setup check at a latch captures on, in the frame of
    /// a path that counts from the launch edge `launch`: the capture edge
    /// [`Analyzer::times`] pairs with it for the clock that enables the
    /// latch, and the closing edge of its first cycle where the path counts
    /// from no clock.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::NoCommonPeriod`] where the two periods have no
    /// common period within the limit; the sweep refuses a latch between
    /// clocks of two periods before, so this guards the pairing alone.
    fn latch_capture(
        &self,
        latch: LatchPins,
        closing: &Arrival,
        launch: Option<ClockEdge>,
    ) -> Result<f64, StaError> {
        let Some((enable, _)) = closing.tag.clock() else {
            return Ok(closing.time);
        };
        let enable = &self.launches[enable];
        let closing_edge = self
            .launch_edge(closing.tag)
            .unwrap_or_else(|| ClockEdge::new(0.0, enable.clock.period));
        let (launch_shift, capture_cycles) = match launch {
            Some(launch) => {
                let (i, j) =
                    paired_edges(launch, closing_edge, Analysis::Max).map_err(|error| {
                        pair_error(
                            error,
                            self.netlist
                                .report_name(self.graph.vertices[latch.data.0].terminal),
                            launch,
                            enable.name,
                            closing_edge,
                        )
                    })?;
                (i * launch.period + launch.translation(), j)
            }
            None => (0.0, unclocked_edges(Analysis::Max).1),
        };
        // In the frame of the data, which is not yet on its launch cycle.
        Ok(
            closing.time + capture_cycles * enable.clock.period + closing_edge.translation()
                - launch_shift,
        )
    }

    /// What the path `data` borrows from each latch it goes through, in the
    /// order a signal travels them. The data sweep selects the clock that
    /// opened each latch. Its setup capture in the opposite sweep limits
    /// the time the latch can lend, just as at a latch endpoint.
    fn crossed_borrows(
        &self,
        analysis: Analysis,
        data: &Trace,
    ) -> Result<Vec<LatchBorrow>, StaError> {
        let mut borrows = Vec::new();
        if analysis != Analysis::Max {
            return Ok(borrows);
        }
        for &(_, _, arrival) in data {
            let Some(via) = arrival.via else {
                continue;
            };
            let edge = &self.graph.edges[via.edge.0];
            let Some(latch) = self.graph.latch_arc(edge) else {
                continue;
            };
            let Some(source) = self.arrivals[analysis.index()][edge.from.0].get(via.tag, via.from)
            else {
                continue;
            };
            let enable = latch.enable.0;
            let Some((launch, _)) =
                self.arrivals[analysis.index()][enable].opening_clock(latch.opens, analysis)
            else {
                continue;
            };
            let capture = analysis.opposite();
            let Some(closing) = self.arrivals[capture.index()][enable].clock_from(
                launch,
                latch.opens.opposite(),
                capture,
            ) else {
                continue;
            };
            let data_launch = self.launch_clock(analysis, latch.data, via.from, source);
            let Some(window) = self.latch_window(latch, closing, source.tag, data_launch.as_ref())
            else {
                continue;
            };
            let setup = self.setup_time(latch, via.from, &closing, &source)?;
            let capture_time = self.latch_capture(latch, &closing, self.launch_edge(source.tag))?;
            let (borrowed, limit) = window.borrow(source.time, capture_time, setup);
            borrows.push(LatchBorrow {
                pin: self
                    .netlist
                    .report_name(self.graph.vertices[latch.data.0].terminal),
                borrowed,
                limit,
            });
        }
        Ok(borrows)
    }

    /// The setup time the cell states at the data pin of `latch`
    /// against the closing edge of its enable, for the data edge `edge` and
    /// the slews of the data and of the closing edge; zero where the cell
    /// states no such check.
    fn setup_time(
        &self,
        latch: LatchPins,
        edge: Transition,
        closing: &Arrival,
        source: &Arrival,
    ) -> Result<f64, StaError> {
        let Some(check) = self.graph.vertices[latch.data.0]
            .checks
            .iter()
            .find(|check| {
                check.related == latch.enable
                    && !check.timing_type.is_non_sequential()
                    && timed_under(check.timing_type, Analysis::Max)
                    && clock_edge_of(check.timing_type) == latch.opens.opposite()
            })
        else {
            return Ok(0.0);
        };
        let value = self
            .constraint(latch.data, check, edge, closing.slew, source.slew)?
            .unwrap_or(0.0);
        self.finite_at(
            latch.data,
            "scaled setup time",
            value * self.check_derate(latch.data, Analysis::Max),
        )
    }

    /// Only a waveform on an ideal network bypasses the physical delay.
    fn ideal_edge(&self, tag: ArrivalTag, edge: &Edge<'_>) -> bool {
        matches!(tag, ArrivalTag::Clock { launch, .. } if self.launches[launch].clock.propagation == ClockPropagation::Ideal)
            && !clock_to_output(edge)
    }

    /// The delay and outgoing slew of a transition admitted by `crossed`.
    /// Both timing passes use the same input slew and electrical model. An
    /// ideal clock crosses its network without delay, except where it first
    /// reaches the clock pin of a register: that hop carries the network
    /// latency the clock states in place of the delay of its network
    /// ([`Analyzer::network_latency`]). Any other delay is scaled by the
    /// factor `set_timing_derate` states for it ([`Analyzer::derate`]).
    fn edge_timing(
        &self,
        e: EdgeId,
        source: &Arrival,
        to: Transition,
        analysis: Analysis,
    ) -> Result<(f64, f64), StaError> {
        let edge = &self.graph.edges[e.0];
        if self.ideal_edge(source.tag, edge) {
            return Ok((self.network_latency(e, source, to, analysis), source.slew));
        }
        let (delay, slew) = self.physical_timing(edge, source.slew, to)?;
        Ok((self.scaled_delay(e, source, analysis, delay)?, slew))
    }

    fn scaled_delay(
        &self,
        e: EdgeId,
        source: &Arrival,
        analysis: Analysis,
        delay: f64,
    ) -> Result<f64, StaError> {
        self.finite_at(
            self.graph.edges[e.0].to,
            "scaled delay",
            delay * self.derate(e, source, analysis),
        )
    }

    fn finite_at(&self, pin: VertexId, quantity: &str, value: f64) -> Result<f64, StaError> {
        if value.is_finite() {
            Ok(value)
        } else {
            let pin = self
                .netlist
                .report_name(self.graph.vertices[pin.0].terminal);
            Err(StaError::NonFinite {
                what: format!("{quantity} at {pin:?}"),
            })
        }
    }

    /// Both a clock network arrival and its copy timed at a data endpoint
    /// carry the clock waveform up to a register or latch launch. A net
    /// without extracted parasitics and an ideal clock crossing its network
    /// have no physical delay to scale.
    fn derate(&self, e: EdgeId, source: &Arrival, analysis: Analysis) -> f64 {
        let edge = &self.graph.edges[e.0];
        if self.ideal_edge(source.tag, edge) {
            return 1.0;
        }
        let waveform = matches!(
            source.tag,
            ArrivalTag::Clock { .. }
                | ArrivalTag::Data {
                    origin: DataOrigin::ClockPort,
                    ..
                }
        );
        let clock = waveform && !clock_to_output(edge) && self.graph.latch_arc(edge).is_none();
        self.path_derate(e, analysis, clock)
    }

    /// The factor on the delay of the edge `e` for a clock path, where
    /// `clock`, and otherwise for a data path.
    fn path_derate(&self, e: EdgeId, analysis: Analysis, clock: bool) -> f64 {
        let edge = &self.graph.edges[e.0];
        let derate = &self.constraints.derate;
        let paths = match analysis {
            Analysis::Min => &derate.early,
            Analysis::Max => &derate.late,
        };
        let paths = if clock { &paths.clock } else { &paths.data };
        let path_factor = |local: &LocalDerate| {
            if clock {
                local.clock
            } else {
                local.data
            }
        };
        match &edge.kind {
            EdgeKind::Net(net) => match self.wire_to.get(edge.to.0) {
                Some(wire) if wire.iter().any(Option::is_some) => derate
                    .nets
                    .get(net)
                    .and_then(|object| path_factor(object_analysis(object, analysis)))
                    .unwrap_or(paths.net),
                _ => 1.0,
            },
            EdgeKind::Arc { .. } => self
                .cell_derate(edge.to, analysis, path_factor)
                .unwrap_or(paths.cell),
        }
    }

    /// Looks up one factor at a time so an instance can override its library
    /// cell on one path or check and inherit the other settings.
    fn cell_derate(
        &self,
        pin: VertexId,
        analysis: Analysis,
        select: impl Fn(&LocalDerate) -> Option<f64>,
    ) -> Option<f64> {
        let Terminal::Pin { instance, .. } = self.terminal(pin.0) else {
            return None;
        };
        let derate = &self.constraints.derate;
        let factor = |object: &ObjectDerate| select(object_analysis(object, analysis));
        derate
            .instances
            .get(&instance)
            .and_then(factor)
            .or_else(|| {
                derate
                    .lib_cells
                    .get(&self.netlist.library.name)?
                    .get(&self.netlist.instances[instance].cell.name)
                    .and_then(factor)
            })
    }

    /// The factor on the library check values of the pin `v` under
    /// `analysis`: a setup or a recovery check takes the late factor, a hold
    /// or a removal check the early one.
    fn check_derate(&self, v: VertexId, analysis: Analysis) -> f64 {
        let derate = &self.constraints.derate;
        self.cell_derate(v, analysis, |local| local.check)
            .unwrap_or(match analysis {
                Analysis::Min => derate.early.check,
                Analysis::Max => derate.late.check,
            })
    }

    /// The ideal network latency the waveform `source` pays on the edge `e`:
    /// the clock's, on the first hop into a checked clock pin, and zero on
    /// every other. A gate that checks its enable against its clock input
    /// and passes the clock on pays it there, not again at the flip-flop
    /// behind it.
    fn network_latency(
        &self,
        e: EdgeId,
        source: &Arrival,
        to: Transition,
        analysis: Analysis,
    ) -> f64 {
        let edge = &self.graph.edges[e.0];
        match source.tag {
            ArrivalTag::Clock {
                launch,
                source_edge,
            } if self.ideal_edge(source.tag, edge)
                && self.graph.vertices[edge.to.0].takes_clock(to)
                && source.network == 0.0 =>
            {
                self.launches[launch]
                    .clock
                    .latency
                    .network
                    .get(analysis, source_edge)
            }
            _ => 0.0,
        }
    }

    /// The delay and outgoing slew of the edge `e` for the input slew `slew`.
    fn physical_timing(
        &self,
        edge: &Edge<'_>,
        slew: f64,
        to: Transition,
    ) -> Result<(f64, f64), StaError> {
        match &edge.kind {
            EdgeKind::Net(_) => Ok(self.wire_timing(edge.to, slew, to)),
            EdgeKind::Arc { arc, .. } => {
                let delay = self.table(edge.to, arc, to, false, slew)?;
                let transition = self.table(edge.to, arc, to, true, slew)?;
                self.arc_timing(edge.to, arc, delay, transition, to)
                    .map(|timing| (timing.delay, timing.slew))
            }
        }
    }

    /// What the delay and transition tables of `arc` give the edge `to` at
    /// the pin `v` it ends at, at the loads the wire model solves for, or at
    /// the total load where it solves for none.
    fn arc_timing(
        &self,
        v: VertexId,
        arc: &TimingArc,
        delay: GateTable<'lib>,
        transition: GateTable<'lib>,
        to: Transition,
    ) -> Result<ArcTiming, StaError> {
        let timing_at = |loads: ceff::Loads| {
            let out = transition.at_load(loads.slew_ff);
            if out.is_finite() && out >= 0.0 {
                Ok((delay.at_load(loads.delay_ff), out))
            } else {
                Err(out)
            }
        };
        let solved = self.solve_driver(v, delay, || Ok(Some(transition)), to)?;
        let fallback = match solved {
            Ok(Some(fit)) => match timing_at(fit.loads) {
                Ok((delay, slew)) => {
                    return Ok(ArcTiming {
                        delay,
                        slew,
                        load: DriverLoad::Effective(fit.into()),
                    })
                }
                Err(_) => DriverLoad::Fallback(LoadFallback::Transition),
            },
            Ok(None) => DriverLoad::Total,
            Err(error) => DriverLoad::Fallback(error.into()),
        };
        match timing_at(ceff::Loads::lumped(self.load(v, to))) {
            Ok((delay, slew)) => Ok(ArcTiming {
                delay,
                slew,
                load: fallback,
            }),
            Err(value) => {
                let (cell, pin, related_pin) = self.site(v, arc);
                Err(StaError::InvalidTransition {
                    cell,
                    pin,
                    related_pin,
                    edge: to,
                    value,
                })
            }
        }
    }

    /// The effective loads in fF seen at `v`, or `None` when the driver
    /// reads the STA net load ([`Analyzer::solve_driver`]).
    fn effective_loads(
        &self,
        v: VertexId,
        delay: GateTable<'lib>,
        transition: impl FnOnce() -> Result<Option<GateTable<'lib>>, StaError>,
        to: Transition,
    ) -> Result<Option<ceff::Loads>, StaError> {
        Ok(self
            .solve_driver(v, delay, transition, to)?
            .ok()
            .flatten()
            .map(|fit| fit.loads))
    }

    /// The source and the effective loads of the driver at `v`; `None` when
    /// its net is a lump or the wire model solves for none, and the reason
    /// when the solve fails. The delay table `delay` supplies the driver
    /// resistance for both loads, at the input transition of the edge
    /// `to`; under [`WireModel::EffectiveCapacitanceRamp`] and
    /// [`WireModel::EffectiveCapacitanceRampWire`] the transition table
    /// `transition`, where the arc states one, also fits the ramp of the
    /// source, and without one the source is a step.
    fn solve_driver(
        &self,
        v: VertexId,
        delay: GateTable<'lib>,
        transition: impl FnOnce() -> Result<Option<GateTable<'lib>>, StaError>,
        to: Transition,
    ) -> Result<Result<Option<ceff::Fit>, ceff::SolveError>, StaError> {
        let Some(pi) = self.driver_pi(v, to) else {
            return Ok(Ok(None));
        };
        Ok(match self.wire_model {
            WireModel::EffectiveCapacitance => {
                ceff::try_stepped(pi, self.slews.levels(to), |load| {
                    delay.driver_resistance(load)
                })
            }
            WireModel::EffectiveCapacitanceRamp | WireModel::EffectiveCapacitanceRampWire => {
                // A lump needs no fit. A driver without a usable resistance
                // also falls back to total load before reading a transition.
                if pi.far_ff == 0.0 || pi.ohms == 0.0 {
                    return Ok(Ok(None));
                }
                let rd = delay.driver_resistance(pi.total_ff());
                if !(rd.is_finite() && rd > 0.0) {
                    return Ok(Err(ceff::SolveError::Resistance));
                }
                self.fitted_driver(pi, delay, transition()?, to)
            }
            _ => Ok(None),
        })
    }

    /// The pi model of the net the driver at `v` sees on its edge `to`, if
    /// the wire model forms one.
    fn driver_pi(&self, v: VertexId, to: Transition) -> Option<&PiModel> {
        self.driven[v.0]
            .and_then(|net| self.pi[to.index()].get(net.0))
            .and_then(Option::as_ref)
    }

    fn fitted_driver(
        &self,
        pi: &PiModel,
        delay: GateTable<'_>,
        transition: Option<GateTable<'_>>,
        to: Transition,
    ) -> Result<Option<ceff::Fit>, ceff::SolveError> {
        let transition = transition.map(|table| move |load| table.at_load(load));
        ceff::try_fitted(
            pi,
            self.slews.levels(to),
            self.slews.derate(),
            &ceff::Tables {
                delay: &|load| delay.at_load(load),
                transition: transition
                    .as_ref()
                    .map(|table| table as &dyn Fn(f64) -> f64),
                resistance: &|load| delay.driver_resistance(load),
            },
        )
    }

    /// The clock edge a path that reaches a pin in the state `tag` counts
    /// from: the source edge of a clock waveform, or the launch of a data
    /// path; `None` where the path counts from no clock.
    fn launch_edge(&self, tag: ArrivalTag) -> Option<ClockEdge> {
        match tag {
            ArrivalTag::Clock {
                launch,
                source_edge,
            } => self
                .constraints
                .timing_edge(self.launches[launch].clock, source_edge),
            ArrivalTag::Data { counts_from, .. } => counts_from,
        }
    }

    /// The time the arrivals of a path are propagated from, if it counts
    /// from a clock edge.
    fn phase(&self, tag: ArrivalTag) -> Option<f64> {
        self.launch_edge(tag).map(|edge| edge.propagated)
    }

    /// The delay table, or with `transition` the transition table, of `arc`
    /// for its `to` edge at the given input slew. The arc ends at `v`.
    fn table(
        &self,
        v: VertexId,
        arc: &'lib TimingArc,
        to: Transition,
        transition: bool,
        slew: f64,
    ) -> Result<GateTable<'lib>, StaError> {
        let (table, name) = match (to, transition) {
            (Transition::Rise, false) => (&arc.cell_rise, "cell_rise"),
            (Transition::Fall, false) => (&arc.cell_fall, "cell_fall"),
            (Transition::Rise, true) => (&arc.rise_transition, "rise_transition"),
            (Transition::Fall, true) => (&arc.fall_transition, "fall_transition"),
        };
        let table = table
            .as_ref()
            .ok_or_else(|| self.missing_table(v, arc, name))?;
        let is_load = |variable, axis| {
            delay_axis_is_load(variable).map_err(|variable| {
                let (cell, pin, related_pin) = self.site(v, arc);
                StaError::DelayVariable {
                    cell,
                    pin,
                    related_pin,
                    table: name,
                    axis,
                    variable,
                }
            })
        };
        Ok(GateTable {
            table,
            slew,
            x_is_load: is_load(table.variable_1(), "variable_1")?,
            y_is_load: is_load(table.variable_2(), "variable_2")?,
        })
    }

    /// The constraint of the check `check` on `v` for the data edge `edge`:
    /// its table at the transition `clock` of the clock edge and the
    /// transition `data` of the data edge, each along the axis that holds it.
    /// Recovery, removal and non-sequential checks use only the data edges
    /// with constraint tables.
    fn constraint(
        &self,
        v: VertexId,
        check: &TimingCheck<'lib>,
        edge: Transition,
        clock: f64,
        data: f64,
    ) -> Result<Option<f64>, StaError> {
        let arc = check.arc;
        let name = constraint_name(edge);
        let table = match edge {
            Transition::Rise => &arc.rise_constraint,
            Transition::Fall => &arc.fall_constraint,
        };
        let Some(table) = table else {
            if is_recovery_or_removal(check.timing_type) || check.timing_type.is_non_sequential() {
                return Ok(None);
            }
            return Err(self.missing_table(v, arc, name));
        };
        let along = |variable: Variable, axis: &'static str| {
            constraint_axis_is_data(variable)
                .map(|is_data| if is_data { data } else { clock })
                .map_err(|variable| {
                    let (cell, pin, related_pin) = self.site(v, arc);
                    StaError::ConstraintVariable {
                        cell,
                        pin,
                        related_pin,
                        table: name,
                        axis,
                        variable,
                    }
                })
        };
        let x = table
            .variable_1()
            .map_or(Ok(0.0), |variable| along(variable, "variable_1"))?;
        let y = table
            .variable_2()
            .map_or(Ok(0.0), |variable| along(variable, "variable_2"))?;
        Ok(Some(table.eval(x, y)))
    }

    /// The error for the table `table` that the arc `arc` on `v` lacks.
    fn missing_table(&self, v: VertexId, arc: &TimingArc, table: &'static str) -> StaError {
        let (cell, pin, related_pin) = self.site(v, arc);
        StaError::MissingTable {
            cell,
            pin,
            related_pin,
            table,
        }
    }

    /// The error for the check `check` on `v` whose clock pin no clock
    /// reaches.
    fn no_capture_clock(&self, v: VertexId, check: &TimingCheck) -> StaError {
        StaError::NoCaptureClock {
            pin: self.netlist.name(self.graph.vertices[v.0].terminal),
            clock_pin: self
                .netlist
                .name(self.graph.vertices[check.related.0].terminal),
        }
    }

    /// Where the arc `arc` on `v` sits, as the errors name it: its cell, the
    /// pin as `instance.pin`, and its related pin.
    fn site(&self, v: VertexId, arc: &TimingArc) -> (String, String, String) {
        let cell = match self.graph.vertices[v.0].terminal {
            Terminal::Pin { instance, .. } => self.netlist.instances[instance].cell.name.clone(),
            Terminal::Port(_) => String::new(),
        };
        (
            cell,
            self.netlist.name(self.graph.vertices[v.0].terminal),
            arc.related_pin.clone().unwrap_or_default(),
        )
    }

    /// The worst path to `endpoint` under `analysis`, or `None` when nothing
    /// reaches it. A `checks` collector receives the least slack of each kind
    /// of check the paths belong to, before the worst of them is kept.
    fn path(
        &self,
        endpoint: &Endpoint<'_>,
        analysis: Analysis,
        seen: &mut [bool],
        checks: Option<&mut Vec<CheckSlack>>,
    ) -> Result<Option<Path>, StaError> {
        match endpoint.kind {
            End::Output(output) => self.output_path(endpoint, output, analysis, seen, checks),
            End::Checks => self.check_path(endpoint, analysis, seen, checks),
        }
    }

    /// The least slack at an output, including the external delay when
    /// present. Without an output constraint only a matched bound can time it.
    fn output_path(
        &self,
        endpoint: &Endpoint<'_>,
        output: &'a [IoDelay],
        analysis: Analysis,
        seen: &mut [bool],
        checks: Option<&mut Vec<CheckSlack>>,
    ) -> Result<Option<Path>, StaError> {
        let mut worst: Option<(Trace, Times, Option<CaptureClock<'_>>)> = None;
        self.output_times(
            endpoint,
            output,
            analysis,
            seen,
            |_, edge, arrival, clock, times| {
                let Some(data) = self.trace(analysis, endpoint.vertex, edge, arrival) else {
                    return;
                };
                // The last of equal slacks is kept, so a rising edge wins
                // over a falling one.
                if worst
                    .as_ref()
                    .is_none_or(|kept| kept.1.slack >= times.slack)
                {
                    worst = Some((data, times, clock));
                }
            },
        )?;
        let Some((data, times, clock)) = worst else {
            return Ok(None);
        };
        let clock = clock.map(|capture| (capture.name, capture.edge));
        let borrows = self.crossed_borrows(analysis, &data)?;
        let path = self.assemble(
            endpoint,
            analysis,
            Some(CheckKind::Output),
            clock,
            data,
            Vec::new(),
            times,
            borrows,
        );
        if let (Some(checks), Some(path)) = (checks, &path) {
            checks.push(CheckSlack {
                endpoint: path.endpoint.clone(),
                check: CheckKind::Output,
                analysis,
                slack: path.slack,
            });
        }
        Ok(path)
    }

    /// The arrival and the required time of every timed path to the output
    /// `endpoint` under `analysis`: for each arrival at the port that no
    /// exception takes away, captured as [`output_path`] captures it. Each
    /// reference of the output is given back what that arrival's launch
    /// shares with it before [`Analyzer::output_path`] and
    /// [`Analyzer::required`] compare them.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Analyzer::times`].
    fn output_times(
        &self,
        endpoint: &Endpoint<'_>,
        output: &'a [IoDelay],
        analysis: Analysis,
        seen: &mut [bool],
        mut visit: impl FnMut(ArrivalTag, Transition, Arrival, Option<CaptureClock<'a>>, Times),
    ) -> Result<(), StaError> {
        let terminal = self.graph.vertices[endpoint.vertex.0].terminal;
        // An output without a delay can still end a bounded path.
        for delay in output
            .iter()
            .map(Some)
            .chain(output.is_empty().then_some(None))
        {
            let reference = if let Some(delay) = delay {
                let clock = self.constraints.delay_clock(&endpoint.pin, &delay.clock)?;
                let edge = Transition::from(delay.clock_edge);
                let Some(waveform) = self.constraints.io_edge(clock, edge) else {
                    continue;
                };
                Some(CaptureClock {
                    time: waveform.propagated + clock.reference_latency(analysis.opposite(), edge),
                    name: &delay.clock,
                    clock,
                    edge,
                    waveform,
                    level: None,
                })
            } else {
                None
            };
            let capture_clock = reference.map(|r| Capture::new(r.name, r.edge));
            let insertion = reference.and_then(|r| self.reference_insertion(&r, analysis));
            for &(tag, slots) in &self.arrivals[analysis.index()][endpoint.vertex.0].states {
                for edge in EDGES {
                    let Some(arrival) = slots[edge.index()] else {
                        continue;
                    };
                    let Some(output_delay) =
                        delay.map_or(Some(0.0), |d| d.value(sdc_edge(edge), sdc_bound(analysis)))
                    else {
                        continue;
                    };
                    let Some(requirement) =
                        self.applied(terminal, edge, tag, capture_clock.as_ref(), analysis, seen)
                    else {
                        continue;
                    };
                    if reference.is_some_and(|to| self.relations.separates(tag, to.name)) {
                        continue;
                    }
                    let uncertainty = reference.and_then(|r| {
                        self.relations
                            .uncertainty(tag, (r.name, r.edge), analysis, r.clock.uncertainty)
                            .adjustment(analysis)
                    });
                    // A path delay bound at a port is the requirement itself:
                    // no latency of the output's reference moves it.
                    let capture = match requirement {
                        Requirement::Delay(_) => reference.map(|mut capture| {
                            capture.time = capture.waveform.propagated;
                            capture
                        }),
                        Requirement::CycleOffset(_) => reference,
                    };
                    // The reference of an output delay has a clock path
                    // only where it is a propagated generated clock: the
                    // insertion path from its master, which the launch can
                    // share. A bound keeps none of that latency. OpenSTA
                    // credits only register and latch launches here, even
                    // when a port launch earns credit at a register pin.
                    let from_port = matches!(tag, ArrivalTag::Data { launch: Some(event), .. }
                        if event.kind == LaunchKind::Port);
                    let reconvergence = match (requirement, insertion) {
                        (Requirement::CycleOffset(_), Some(insertion)) if !from_port => self
                            .launch_clock(analysis, endpoint.vertex, edge, arrival)
                            .map_or(0.0, |launch| {
                                self.shared_spread(&launch, insertion, analysis)
                            }),
                        _ => 0.0,
                    };
                    let times = self.times(
                        analysis,
                        &endpoint.pin,
                        arrival,
                        capture,
                        requirement,
                        Terms {
                            uncertainty,
                            reconvergence,
                            check: Some(Adjustment::OutputDelay(output_delay)),
                        },
                    )?;
                    visit(tag, edge, arrival, reference, times);
                }
            }
        }
        Ok(())
    }

    /// What the exceptions do to the path that ends at `terminal` with the
    /// edge `edge` in the state `tag`, captured as `capture` says: `None`
    /// when a false path applies to the check under `analysis`, else the
    /// requirement for the check. Count matches even when another
    /// exception wins or another path has worse slack.
    fn applied(
        &self,
        terminal: Terminal,
        edge: Transition,
        tag: ArrivalTag,
        capture: Option<&Capture<'_>>,
        analysis: Analysis,
        seen: &mut [bool],
    ) -> Option<Requirement> {
        let ArrivalTag::Data {
            selectors, origin, ..
        } = tag
        else {
            return None;
        };
        let matched =
            self.exceptions
                .matched(self.netlist, selectors, terminal, edge, capture, analysis);
        self.exceptions.applied(
            &matched,
            analysis,
            origin == DataOrigin::BoundOnly || capture.is_none(),
            seen,
        )
    }

    /// The paths to a pin with checks: for each of its data edges in each
    /// state of the exceptions and each check the analysis times, the path
    /// with the least slack, against each capture clock edge under the other
    /// analysis, subject to any timing exceptions. Recovery, removal and
    /// non-sequential checks cover the data edges with constraint tables.
    ///
    /// A `checks` collector receives the least slack of each kind of check
    /// among these paths, so that a setup and a recovery check at one pin,
    /// which this keeps one path for, each keep their own.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::NoCaptureClock`] for a sequential check with
    /// neither a capture clock nor a delay bound, even if its data pin is idle.
    fn check_path(
        &self,
        endpoint: &Endpoint<'_>,
        analysis: Analysis,
        seen: &mut [bool],
        checks: Option<&mut Vec<CheckSlack>>,
    ) -> Result<Option<Path>, StaError> {
        type Kept<'a> = (Trace, Trace, Option<(&'a str, Transition)>, Times);
        let mut worst: Option<Kept<'_>> = None;
        let mut by_kind: BTreeMap<CheckKind, f64> = BTreeMap::new();
        let collect = checks.is_some();
        self.check_times(
            endpoint,
            analysis,
            seen,
            |_, edge, arrival, capture, times| {
                let Some(data) = self.trace(analysis, endpoint.vertex, edge, arrival) else {
                    return;
                };
                let capture_points = match capture.clock {
                    Some((clock, _, _)) => {
                        let Some(points) = self.trace(
                            analysis.opposite(),
                            capture.check.related(),
                            capture.clock_edge,
                            clock,
                        ) else {
                            return;
                        };
                        points
                    }
                    None => Vec::new(),
                };
                let clock = capture.clock.map(|(_, launch, edge)| (launch.name, edge));
                // A bound can replace an inferred check on just one data
                // edge. Both edges compete under the pin's check kind even
                // when the bounded path itself has no check.
                let slack = times.slack;
                if let Some(kind) = capture.check.kind().filter(|_| collect) {
                    by_kind
                        .entry(kind)
                        .and_modify(|kept| *kept = kept.min(slack))
                        .or_insert(slack);
                }
                // The last of equal slacks is kept, so a rising edge wins
                // over a falling one.
                if worst
                    .as_ref()
                    .is_none_or(|kept| kept.3.slack >= times.slack)
                {
                    worst = Some((data, capture_points, clock, times));
                }
            },
        )?;
        let Some((data, capture_points, clock, times)) = worst else {
            return Ok(None);
        };
        if let Some(checks) = checks {
            checks.extend(by_kind.into_iter().map(|(check, slack)| CheckSlack {
                endpoint: endpoint.pin.clone(),
                check,
                analysis,
                slack,
            }));
        }
        // The latch the path ends at borrows last, after the ones it goes
        // through.
        let mut borrows = self.crossed_borrows(analysis, &data)?;
        if let Some((borrowed, limit)) = times.borrow {
            borrows.push(LatchBorrow {
                pin: endpoint.pin.clone(),
                borrowed,
                limit,
            });
        }
        Ok(self.assemble(
            endpoint,
            analysis,
            times.check,
            clock,
            data,
            capture_points,
            times,
            borrows,
        ))
    }

    /// The capture clock edges the checks on `v` are made against under
    /// `analysis`: for each check the analysis times, every clock that
    /// reaches its related pin on the capture edge. Without a clock, only a
    /// sequential check under a delay bound can be timed. That check takes
    /// the worst transition at the pin.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::NoCaptureClock`] for a sequential check with
    /// neither a capture clock nor a delay bound.
    fn captures(
        &self,
        v: VertexId,
        analysis: Analysis,
    ) -> Result<Vec<CaptureEdge<'a, 'lib>>, StaError> {
        let capture = &self.arrivals[analysis.opposite().index()];
        // The capture of each check is found before the data is looked at,
        // since the checked pin may be reached by nothing.
        let mut captures = Vec::new();
        for check in &self.graph.vertices[v.0].checks {
            if !timed_under(check.timing_type, analysis) {
                continue;
            }
            let clock_edge = clock_edge_of(check.timing_type);
            let at_pin = &capture[check.related.0];
            let before = captures.len();
            let gating = !check.timing_type.is_non_sequential() && self.is_gate_enable(v);
            let checked = Checked::Library { check, gating };
            for clock in at_pin.on_edge(clock_edge) {
                if let Some((launch, source_edge)) = clock.tag.clock() {
                    // The data pin of a latch captures on its closing edge;
                    // the opening edge before it says how late the data
                    // came, and how late it may come.
                    let latch = self.graph.vertices[v.0].latch.filter(|latch| {
                        !gating
                            && analysis == Analysis::Max
                            && check.related == latch.enable
                            && !check.timing_type.is_non_sequential()
                            && clock_edge == latch.opens.opposite()
                    });
                    captures.push(CaptureEdge {
                        check: checked,
                        clock_edge,
                        clock: Some((clock, self.launches[launch], source_edge)),
                        latch,
                        slew: clock.slew,
                    });
                }
            }
            if captures.len() == before {
                if check.timing_type.is_non_sequential() {
                    continue;
                }
                // Disabled timing took the clock edge away: the check is not
                // made.
                let cut = self
                    .uncut_clocks
                    .get(check.related.0)
                    .is_some_and(|edges| edges[clock_edge.index()]);
                if !self.has_delay_bounds && cut {
                    continue;
                }
                if !self.has_delay_bounds {
                    return Err(self.no_capture_clock(v, check));
                }
                let slew = at_pin
                    .worst(analysis.opposite(), clock_edge)
                    .map_or(0.0, |at| at.slew);
                captures.push(CaptureEdge {
                    check: checked,
                    clock_edge,
                    clock: None,
                    latch: None,
                    slew,
                });
            }
        }
        self.gating_captures(v, analysis, &mut captures);
        Ok(captures)
    }

    /// The arrival and the required time of every timed path to the pin
    /// `endpoint` under `analysis`, as [`check_path`] finds the least of
    /// them.
    fn check_times(
        &self,
        endpoint: &Endpoint<'_>,
        analysis: Analysis,
        seen: &mut [bool],
        mut visit: impl FnMut(ArrivalTag, Transition, Arrival, CaptureEdge<'a, 'lib>, Times),
    ) -> Result<(), StaError> {
        let captures = self.captures(endpoint.vertex, analysis)?;
        let terminal = self.graph.vertices[endpoint.vertex.0].terminal;
        for &(tag, slots) in &self.arrivals[analysis.index()][endpoint.vertex.0].states {
            for edge in EDGES {
                let Some(data) = slots[edge.index()] else {
                    continue;
                };
                let launch = self.launch_clock(analysis, endpoint.vertex, edge, data);
                for &capture in &captures {
                    let mut check_derate = 1.0;
                    let value = match capture.check {
                        Checked::Library { check, .. } => {
                            check_derate = self.check_derate(endpoint.vertex, analysis);
                            self.constraint(endpoint.vertex, check, edge, capture.slew, data.slew)?
                                .map(|value| {
                                    self.finite_at(
                                        endpoint.vertex,
                                        "scaled check value",
                                        value * check_derate,
                                    )
                                })
                                .transpose()?
                        }
                        Checked::Gating {
                            clock,
                            instance,
                            analysis,
                        } => Some(self.gating_margin(
                            endpoint.vertex,
                            clock,
                            instance,
                            capture.clock.map(|(_, to, _)| to.name),
                            analysis,
                            edge,
                        )),
                    };
                    let Some(value) = value else {
                        continue;
                    };
                    let capture_clock = capture
                        .clock
                        .map(|(_, launch, source_edge)| Capture::new(launch.name, source_edge));
                    // A bound on the enable itself ends the path there.
                    // Match it without the gate's clock first, so an
                    // exception to that clock cannot cut the bounded path.
                    let mut apply =
                        |clock| self.applied(terminal, edge, tag, clock, analysis, seen);
                    let bound = match capture.check {
                        Checked::Gating { .. } => apply(None),
                        Checked::Library { .. } => None,
                    };
                    let Some(requirement) = bound.or_else(|| apply(capture_clock.as_ref())) else {
                        continue;
                    };
                    // A path delay bound takes the place of an inferred
                    // check: the path ends at the enable, with neither a
                    // capture clock, whose groups could leave it out, nor a
                    // margin. A check of the library keeps both.
                    let (capture, check) = match (capture.check, requirement) {
                        (Checked::Gating { .. }, Requirement::Delay(_)) => (
                            CaptureEdge {
                                clock: None,
                                ..capture
                            },
                            None,
                        ),
                        (check, _) => (capture, Some(check)),
                    };
                    // A false path, a multicycle path or a delay bound that
                    // matches is counted above all the same.
                    if capture
                        .clock
                        .is_some_and(|(_, to, _)| self.relations.separates(data.tag, to.name))
                    {
                        continue;
                    }
                    let capture_clock =
                        capture.clock.map(|(at, launch, source_edge)| CaptureClock {
                            time: at.time,
                            name: launch.name,
                            clock: launch.clock,
                            edge: source_edge,
                            waveform: self
                                .constraints
                                .timing_edge(launch.clock, source_edge)
                                .unwrap_or_else(|| ClockEdge::new(0.0, launch.clock.period)),
                            level: match capture.check {
                                Checked::Gating {
                                    analysis: Analysis::Min,
                                    ..
                                } => held_level(launch.clock, source_edge),
                                _ => None,
                            },
                        });
                    // The data pin of a latch is timed within the period of
                    // the clock that enables it, as the way through it is.
                    let window = match (capture.latch, capture.clock) {
                        (Some(latch), Some((at, _, _))) => {
                            self.latch_window(latch, at, data.tag, launch.as_ref())
                        }
                        _ => None,
                    };
                    if let (Some(launch), Some(enable)) =
                        (self.launch_edge(data.tag), window.and(capture_clock))
                    {
                        if launch.period != enable.clock.period {
                            return Err(StaError::LatchClockPeriod {
                                pin: endpoint.pin.clone(),
                                launch_period: launch.period,
                                enable: enable.name.to_owned(),
                                enable_period: enable.clock.period,
                            });
                        }
                    }
                    // The capturing clock pays its uncertainty, or the one
                    // stated on its source port, unless one is stated between
                    // the launching clock and it.
                    // A latch's setup check pays the margin to the edge that
                    // opens it, its hold check that to the closing edge.
                    let (uncertainty, reconvergence) = if let Some(window) = window {
                        (
                            window.uncertainty.adjustment(analysis),
                            window.closing_credit,
                        )
                    } else {
                        let uncertainty = capture.clock.and_then(|(_, to, edge)| {
                            self.relations
                                .uncertainty(data.tag, (to.name, edge), analysis, to.uncertainty)
                                .adjustment(analysis)
                        });
                        (
                            uncertainty,
                            self.reconvergence(launch.as_ref(), &capture, analysis),
                        )
                    };
                    let mut times = self.times(
                        analysis,
                        &endpoint.pin,
                        data,
                        capture_clock,
                        requirement,
                        Terms {
                            uncertainty,
                            reconvergence,
                            check: check.map(|check| check.adjustment(value)),
                        },
                    )?;
                    // Under a delay bound both the arrival and the capture
                    // count without their waveform phases, and the bound is
                    // the time the latch closes at, less its latency.
                    let bound = match requirement {
                        Requirement::Delay(bound) => bound,
                        Requirement::CycleOffset(_) => 0.0,
                    };
                    times.borrow = window
                        .map(|window| window.borrow(times.arrival, times.capture + bound, value));
                    times.check = check.and_then(Checked::kind);
                    times.check_derate = (check_derate != 1.0).then_some(check_derate);
                    visit(tag, edge, data, capture, times);
                }
            }
        }
        Ok(())
    }

    /// When the path that reaches its endpoint `pin` with the arrival `data`
    /// arrives and is required there under `analysis`: against the edge of
    /// the capture clock [`paired_edges`] pairs with the edge the path
    /// counts from, when it has one, and its [`Requirement`] and its
    /// [`Terms`]. The pins of the path are reported with the shifts that
    /// put them on the cycle of its capture edge.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::NoCommonPeriod`] where the launch and the
    /// capture clock have no common period within the limit.
    fn times(
        &self,
        analysis: Analysis,
        pin: &str,
        data: Arrival,
        capture: Option<CaptureClock<'_>>,
        requirement: Requirement,
        Terms {
            uncertainty,
            reconvergence,
            check,
        }: Terms,
    ) -> Result<Times, StaError> {
        let launch = self.launch_edge(data.tag);
        let (clock_time, capture_phase, capture_translation, period) = capture
            .map(|capture| {
                let edge = capture.waveform;
                (
                    capture.time,
                    edge.propagated,
                    edge.translation(),
                    capture.clock.period,
                )
            })
            .unwrap_or_default();
        let launch_period = launch.map_or(period, |launch| launch.period);
        let mut adjustments = Vec::new();
        let (data_shift, capture, capture_shift) = match requirement {
            Requirement::CycleOffset(offset) => {
                // The edges module pairs the launch edge with the closest
                // capture edge after it for setup, and the capture edge with
                // the closest launch edge at or after it for hold, over the
                // common period of the two clocks. The pins of the path are
                // reported on the cycles of that pair.
                let (data_shift, capture_shift) = match (check, capture, launch) {
                    // The non-sequential check measures separation from a zero
                    // reference, retaining the latency to the related pin.
                    (Some(Adjustment::NonSeqSetup(_) | Adjustment::NonSeqHold(_)), _, _) => {
                        (0.0, -capture_phase)
                    }
                    (_, Some(capture), Some(launch)) => {
                        let (i, j) = match capture.level {
                            Some(level) => gate_hold_edges(launch, capture.waveform, level),
                            None => paired_edges(launch, capture.waveform, analysis),
                        }
                        .map_err(|error| {
                            pair_error(
                                error,
                                pin.to_owned(),
                                launch,
                                capture.name,
                                capture.waveform,
                            )
                        })?;
                        (
                            i * launch_period + launch.translation(),
                            j * period + capture_translation,
                        )
                    }
                    // An explicit arrival that names no clock.
                    _ => (0.0, unclocked_edges(analysis).1 * period),
                };
                // A multicycle path counts its setup cycles, which move the
                // hold check too, in one clock and its hold cycles in
                // another: the exceptions module says which.
                let setup = f64::from(offset.setup)
                    * if offset.setup_start {
                        launch_period
                    } else {
                        period
                    };
                let multicycle = match analysis {
                    Analysis::Max => setup,
                    Analysis::Min => {
                        setup
                            - f64::from(offset.hold)
                                * if offset.hold_end {
                                    period
                                } else {
                                    launch_period
                                }
                    }
                };
                let shift = capture_shift + multicycle;
                (data_shift, clock_time + shift, shift)
            }
            Requirement::Delay(bound) => {
                // Remove waveform phase on both sides, keeping latency.
                // The expanded capture trace starts at the bound.
                adjustments.push(match analysis {
                    Analysis::Max => Adjustment::MaxDelay(bound),
                    Analysis::Min => Adjustment::MinDelay(bound),
                });
                (
                    -launch.map_or(0.0, |launch| launch.propagated),
                    clock_time - capture_phase,
                    bound - capture_phase,
                )
            }
        };
        // The bound of a path, then the uncertainty of its clock, then the
        // clock reconvergence pessimism it gives back, then its check: the
        // order a timing report states them in. A zero credit adds no term.
        adjustments.extend(uncertainty);
        if reconvergence > 0.0 {
            adjustments.push(match analysis {
                Analysis::Max => Adjustment::SetupReconvergence(reconvergence),
                Analysis::Min => Adjustment::HoldReconvergence(reconvergence),
            });
        }
        adjustments.extend(check);
        let arrival = data.time + data_shift;
        let required = capture
            + adjustments
                .iter()
                .map(|adjustment| adjustment.signed())
                .sum::<f64>();
        // Even finite propagated times can overflow when shifted onto the
        // capture cycle or combined with a large requirement. Check before
        // comparing endpoints in either the forward or the backward pass.
        let slack = finite(analysis.slack(arrival, required), "endpoint slack")?;
        Ok(Times {
            arrival,
            required,
            slack,
            capture,
            data_shift,
            capture_shift,
            adjustments,
            borrow: None,
            check_derate: None,
            check: None,
        })
    }

    /// The pins of the clock network from the clock's source port to `pin`,
    /// in the order a signal travels them, with the edge of the waveform
    /// and its arrival at each: the path of the clock arrival `at` at `pin`
    /// on `edge` under `analysis`. `None` where it starts at no port, as
    /// the clock pin of a register no clock reaches does, or goes round a
    /// loop.
    fn clock_chain(
        &self,
        analysis: Analysis,
        mut at: (VertexId, Transition, Arrival),
    ) -> Option<Trace> {
        let arrivals = &self.arrivals[analysis.index()];
        let mut chain = Vec::new();
        // A clock path crosses a pin once; the bound is for a network that
        // loops, which has no source port to start at.
        for _ in 0..self.graph.vertices.len() {
            chain.push(at);
            let Some(via) = at.2.via else {
                chain.reverse();
                return Some(chain);
            };
            let edge = &self.graph.edges[via.edge.0];
            at = (
                edge.from,
                via.from,
                arrivals[edge.from.0].get(via.tag, via.from)?,
            );
        }
        None
    }

    /// Look up the clock path directly from the launch event retained by
    /// the data sweep. No retained event means no credit.
    fn launch_clock(
        &self,
        analysis: Analysis,
        pin: VertexId,
        edge: Transition,
        data: Arrival,
    ) -> Option<(LaunchEvent, Trace)> {
        let ArrivalTag::Data {
            launch: Some(event),
            origin,
            ..
        } = data.tag
        else {
            return None;
        };
        let end = if origin == DataOrigin::ClockPort {
            // The data path itself carries the waveform up to this pin.
            // Follow its predecessors, including any exception selectors.
            (pin, edge, data)
        } else {
            let tag = ArrivalTag::Clock {
                launch: event.source,
                source_edge: event.source_edge,
            };
            let clock = self.arrivals[analysis.index()][event.pin.0].get(tag, event.edge)?;
            (event.pin, event.edge, clock)
        };
        Some((event, self.clock_chain(analysis, end)?))
    }

    /// The credit in ps a check gives back: what its launch shares with the
    /// clock path to its capture pin.
    fn reconvergence(
        &self,
        launch: Option<&(LaunchEvent, Trace)>,
        capture: &CaptureEdge<'_, 'lib>,
        analysis: Analysis,
    ) -> f64 {
        let (Some(launch), Some((at, _, _))) = (launch, capture.clock) else {
            return 0.0;
        };
        // At a register, transparent setup data starts at D with no clock path.
        if launch.0.kind == LaunchKind::Transparent {
            return 0.0;
        }
        self.shared_spread(
            launch,
            (capture.check.related(), capture.clock_edge, at),
            analysis,
        )
    }

    /// Where the reference of an output delay ends the clock path a launch
    /// can share: the source pin of a propagated generated clock, which the
    /// master reaches by the insertion path, on the reference edge as the
    /// opposite analysis times it. `None` for any other reference: the
    /// source latency of a primary or a virtual clock is a stated number
    /// with no pins, and an ideal generated clock gives nothing back.
    fn reference_insertion(
        &self,
        reference: &CaptureClock<'_>,
        analysis: Analysis,
    ) -> Option<(VertexId, Transition, Arrival)> {
        if reference.clock.generated.is_none()
            || reference.clock.propagation != ClockPropagation::Propagated
        {
            return None;
        }
        let launch = self
            .launches
            .iter()
            .position(|launch| launch.name == reference.name)?;
        let source = self.launches[launch].port;
        let tag = ArrivalTag::Clock {
            launch,
            source_edge: reference.edge,
        };
        let at = self.arrivals[analysis.opposite().index()][source.0].get(tag, reference.edge)?;
        Some((source, reference.edge, at))
    }

    /// The credit in ps at the last pin shared by the launch and the clock
    /// path that ends with the arrival `capture`, read under the opposite
    /// analysis. Each path contributes its own edge at that pin, including
    /// through inversion. Only the lesser early/late spread is common to
    /// both paths.
    fn shared_spread(
        &self,
        (event, launch_path): &(LaunchEvent, Trace),
        capture: (VertexId, Transition, Arrival),
        analysis: Analysis,
    ) -> f64 {
        let Some((capture_launch, _)) = capture.2.tag.clock() else {
            return 0.0;
        };
        let clock = self.launches[capture_launch];
        // Two independent sources can meet at a mux. Their upstream
        // latencies remain independent even on its common output wire. A
        // generated clock shares the source of its first master.
        if clock.clock.propagation != ClockPropagation::Propagated {
            return 0.0;
        }
        let derived = |at: usize| self.launches[at].clock.generated.is_some();
        if self.launches[event.source].port != clock.port
            && !derived(event.source)
            && !derived(capture_launch)
        {
            return 0.0;
        }
        // The capture clock is read under the opposite analysis. The last
        // pin the two paths share, counting from the source port, is the
        // first on the capture path, counting back from its pin, that the
        // launch path crosses too.
        let Some(capture_chain) = self.clock_chain(analysis.opposite(), capture) else {
            return 0.0;
        };
        let launch_path =
            self.whole_clock_path(analysis, event.source, capture_launch, launch_path);
        let capture_path = self.whole_clock_path(
            analysis.opposite(),
            capture_launch,
            event.source,
            &capture_chain,
        );
        let root = |path: &[(VertexId, f64)]| path.first().map(|at| at.0);
        // One generated waveform has a common source pin even when its
        // early and late insertion paths start at different master ports.
        // Distinct launches still need a common physical root.
        if event.source != capture_launch && root(&launch_path) != root(&capture_path) {
            return 0.0;
        }
        let Some((launch_spread, capture_spread)) =
            capture_path.iter().rev().find_map(|capture_at| {
                launch_path
                    .iter()
                    .find(|launch_at| launch_at.0 == capture_at.0)
                    .map(|launch_at| (launch_at.1, capture_at.1))
            })
        else {
            return 0.0;
        };
        let common = launch_spread.min(capture_spread);
        match event.kind {
            LaunchKind::LatchOpening { borrow } => (common - borrow).max(0.0),
            _ => common,
        }
    }

    /// The required time of every arrival under `analysis`: for each
    /// vertex, in the order of the states it keeps there, the required time
    /// of each of its edges, or `None` where no timed path goes on from it.
    ///
    /// A path ends at an endpoint, where [`output_times`] and
    /// [`check_times`] give the required time of each of its arrivals. At
    /// any other pin the required time of an arrival is the tightest over
    /// the edges that carry it on, of the required time of the state it
    /// gives at the next pin less the delay the edge adds there, the delay
    /// read as the sweep read it, at the transition the analysis keeps.
    /// So the slack of an arrival against its required time is the least
    /// over every timed path through the pin that shares the arrival's
    /// state, and the sweep kept the worst of those arrivals. The vertices
    /// are walked against the order of the graph, so the required time at
    /// the next pin is known when the edge is looked at.
    ///
    /// A clock arrival can carry an endpoint's requirement through the
    /// clock network. A requirement from a clock-to-output arc contributes
    /// slack at the launching clock pin and stops there. A bounded path that
    /// starts at a register pin without a clock waveform also stops there.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`check_path`].
    fn required(
        &self,
        analysis: Analysis,
        endpoints: &[Endpoint<'_>],
    ) -> Result<Required, StaError> {
        let arrivals = &self.arrivals[analysis.index()];
        let mut required: Required = arrivals
            .iter()
            .map(|at| vec![[RequiredTime::default(); 2]; at.states.len()])
            .collect();
        let mut seen = vec![false; self.constraints.exceptions.len()];
        for endpoint in endpoints {
            let v = endpoint.vertex.0;
            // Of several captures the one with the least slack is kept,
            // which is the least required time under `Max` and the greatest
            // under `Min`.
            let mut keep = |tag: ArrivalTag, edge: Transition, times: &Times| {
                let Some(index) = arrivals[v].index(tag) else {
                    return;
                };
                let slot = &mut required[v][index][edge.index()].through;
                // The sweep stores the original data arrival. Express each
                // capture's requirement in that frame before comparing it.
                let value = times.required - times.data_shift;
                *slot = Some(tighten(analysis, *slot, value));
            };
            match endpoint.kind {
                End::Output(output) => self.output_times(
                    endpoint,
                    output,
                    analysis,
                    &mut seen,
                    |tag, edge, _, _, times| keep(tag, edge, &times),
                )?,
                End::Checks => {
                    self.check_times(endpoint, analysis, &mut seen, |tag, edge, _, _, times| {
                        keep(tag, edge, &times)
                    })?
                }
            }
        }
        for &v in self.graph.order.iter().rev() {
            let mut at_source = std::mem::take(&mut required[v.0]);
            for &g in &self.graph.vertices[v.0].fanout {
                let arc_edge = &self.graph.edges[g.0];
                let w = arc_edge.to.0;
                if arrivals[w].starts_unclocked_register {
                    continue;
                }
                let launches_data = clock_to_output(arc_edge);
                let has_clock = launches_data && arrivals[v.0].has_clock();
                for (&(tag, slots), at_source) in arrivals[v.0].states.iter().zip(&mut at_source) {
                    for from in EDGES_BY_INDEX {
                        let Some(source) = slots[from.index()] else {
                            continue;
                        };
                        let at_source = &mut at_source[from.index()];
                        let slot = if launches_data && tag.is_clock_network() {
                            &mut at_source.launch
                        } else {
                            &mut at_source.through
                        };
                        for to in EDGES_BY_INDEX {
                            let steps = self.crossed(
                                g,
                                has_clock,
                                source,
                                (from, to),
                                analysis,
                                None,
                                arrivals,
                            )?;
                            for step in steps.into_iter().flatten() {
                                let Some(at) = arrivals[w].index(step.tag) else {
                                    continue;
                                };
                                let Some(required_w) = required[w][at][to.index()].through else {
                                    continue;
                                };
                                let required = self.finite_at(
                                    v,
                                    "required time",
                                    required_w - (step.delay - step.rebase),
                                )?;
                                *slot = Some(tighten(analysis, *slot, required));
                            }
                        }
                    }
                }
            }
            required[v.0] = at_source;
        }
        Ok(required)
    }

    /// The least slack at every vertex under `analysis` over the arrivals
    /// it keeps, with the arrival and the required time that give it, in the
    /// order of the graph's vertices. A vertex no timed path passes is left
    /// out.
    fn pin_slacks(
        &self,
        analysis: Analysis,
        required: &Required,
    ) -> Result<Vec<PinSlack>, StaError> {
        let mut slacks = Vec::new();
        for (v, arrivals) in self.arrivals[analysis.index()].iter().enumerate() {
            let mut worst: Option<PinSlack> = None;
            for (&(_, slots), at_pin) in arrivals.states.iter().zip(&required[v]) {
                for (source, required) in slots.into_iter().zip(at_pin) {
                    let required = required
                        .launch
                        .map(|value| tighten(analysis, required.through, value))
                        .or(required.through);
                    let (Some(source), Some(required)) = (source, required) else {
                        continue;
                    };
                    let slack = self.finite_at(
                        VertexId(v),
                        "slack",
                        analysis.slack(source.time, required),
                    )?;
                    if worst.as_ref().is_none_or(|kept| slack < kept.slack) {
                        worst = Some(PinSlack {
                            pin: self.netlist.report_name(self.graph.vertices[v].terminal),
                            analysis,
                            arrival: source.time,
                            required,
                            slack,
                        });
                    }
                }
            }
            slacks.extend(worst);
        }
        Ok(slacks)
    }

    /// The pins from where the arrival at `v` on `edge` starts down to `v`,
    /// in the order a signal travels them. Around a loop of latches the
    /// arrivals cycle, so the path is started at the data pin of the first
    /// latch it went through, counting back from `v`: a latch is where the
    /// data is captured and launched anew.
    fn trace(
        &self,
        analysis: Analysis,
        v: VertexId,
        edge: Transition,
        arrival: Arrival,
    ) -> Option<Trace> {
        let arrivals = &self.arrivals[analysis.index()];
        let mut points: Trace = Vec::new();
        let mut seen = vec![false; self.graph.vertices.len()];
        let mut at = (v, edge, arrival);
        loop {
            seen[at.0 .0] = true;
            points.push(at);
            let Some(via) = at.2.via else {
                break;
            };
            let from = self.graph.edges[via.edge.0].from;
            if seen[from.0] {
                // The path starts at the data pin of the first latch it went
                // through: the data pin already on the path, or the one it
                // came round to.
                let cut = points.iter().position(|&at| {
                    at.2.via.is_some_and(|via| {
                        self.graph
                            .latch_arc(&self.graph.edges[via.edge.0])
                            .is_some()
                    })
                })?;
                let (data, edge, arrival) = match points.get(cut + 1) {
                    Some(&(data, edge, arrival)) => (data, edge, arrival),
                    None => (from, via.from, arrivals[from.0].get(via.tag, via.from)?),
                };
                points.truncate(cut + 1);
                points.push((
                    data,
                    edge,
                    Arrival {
                        via: None,
                        ..arrival
                    },
                ));
                break;
            }
            at = (from, via.from, arrivals[from.0].get(via.tag, via.from)?);
        }
        points.reverse();
        Some(points)
    }

    /// Where a path starts: the instance that launches it through a
    /// clock-to-output arc, the last one along it, or else its first pin.
    fn startpoint(&self, data: &Trace) -> String {
        let launch = data.iter().rev().find_map(|&(_, _, arrival)| {
            let edge = &self.graph.edges[arrival.via?.edge.0];
            if !clock_to_output(edge) {
                return None;
            }
            match self.graph.vertices[edge.from.0].terminal {
                Terminal::Pin { instance, .. } => {
                    Some(self.netlist.instances[instance].name.to_owned())
                }
                Terminal::Port(_) => None,
            }
        });
        launch.unwrap_or_else(|| {
            data.first().map_or_else(String::new, |&(v, _, _)| {
                self.netlist.report_name(self.graph.vertices[v.0].terminal)
            })
        })
    }

    /// The reported path to `endpoint` under `analysis` whose pins are
    /// `data` and `capture`, in the order a signal travels them, and whose
    /// endpoint [`times`] states.
    #[allow(clippy::too_many_arguments)]
    fn assemble(
        &self,
        endpoint: &Endpoint<'_>,
        analysis: Analysis,
        check: Option<CheckKind>,
        clock: Option<(&str, Transition)>,
        data: Trace,
        capture: Trace,
        times: Times,
        borrows: Vec<LatchBorrow>,
    ) -> Option<Path> {
        // Behind a latch the path was timed from an earlier cycle than the
        // one it is reported on: each pin before a latch moves by the whole
        // periods the latch made the path start earlier.
        let mut later = 0.0;
        let points = data
            .iter()
            .rev()
            .map(|&at| {
                let point = self.point(at, times.data_shift - later, analysis);
                later += at.2.via.map_or(0.0, |via| via.rebase);
                point
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let at_port = |&(v, edge, arrival): &(VertexId, Transition, Arrival), analysis, shift| {
            self.start_reference(*self.starts[v.0].get(arrival.start_index)?, analysis, edge)
                .map(|r| r.shifted(shift))
        };
        let launch_reference = at_port(data.first()?, analysis, times.data_shift - later);
        let capture_reference = match capture.first() {
            Some(root) => at_port(root, analysis.opposite(), times.capture_shift),
            None => clock.and_then(|(name, edge)| {
                let mut reference = PathReference::io(
                    self.constraints,
                    self.constraints.clocks.get(name)?,
                    edge,
                    analysis.opposite(),
                    0.0,
                )?;
                // As in the required time of a bounded output.
                if matches!(
                    times.adjustments.first(),
                    Some(Adjustment::MaxDelay(_) | Adjustment::MinDelay(_))
                ) {
                    reference.latency = 0.0;
                }
                Some(reference.shifted(times.capture_shift))
            }),
        };
        Some(Path {
            analysis,
            check,
            startpoint: self.startpoint(&data),
            endpoint: endpoint.pin.clone(),
            clock: clock.map_or("", |(name, _)| name).to_owned(),
            arrival: times.arrival,
            required: times.required,
            slack: times.slack,
            capture: times.capture,
            adjustments: times.adjustments,
            check_derate: times.check_derate,
            launch_reference,
            capture_reference,
            points,
            capture_points: capture
                .iter()
                .map(|&at| self.point(at, times.capture_shift, analysis.opposite()))
                .collect(),
            borrows,
        })
    }

    /// The point of a path at `v`, which it reaches with `edge` by `arrival`
    /// under `analysis`, reported `shift` ps later. The first point of a
    /// path states the delay of the driving cell of its port, unless it is
    /// the source of an ideal clock, which pays none.
    fn point(
        &self,
        (v, edge, arrival): (VertexId, Transition, Arrival),
        shift: f64,
        analysis: Analysis,
    ) -> PathPoint {
        let net = self.driven[v.0];
        let ideal_clock = matches!(arrival.tag, ArrivalTag::Clock { launch, .. }
            if self.launches[launch].clock.propagation == ClockPropagation::Ideal);
        PathPoint {
            pin: self.netlist.report_name(self.graph.vertices[v.0].terminal),
            transition: edge,
            arrival: arrival.time + shift,
            delay: arrival.via.map_or_else(
                || {
                    if ideal_clock {
                        0.0
                    } else {
                        self.start_delay(v, analysis, edge)
                    }
                },
                |via| via.delay,
            ),
            clock_latency: arrival.via.map_or(0.0, |via| via.latency),
            source: arrival.via.map_or(PointSource::Start, |via| {
                let edge = &self.graph.edges[via.edge.0];
                match edge.kind {
                    EdgeKind::Net(_) => PointSource::Wire,
                    EdgeKind::Arc { .. } => PointSource::Arc {
                        clock_to_output: clock_to_output(edge),
                    },
                }
            }),
            latch_wait: arrival.via.map_or(0.0, |via| via.wait),
            derate: arrival
                .via
                .and_then(|via| (via.derate != 1.0).then_some(via.derate)),
            slew: arrival.slew,
            cap: net.map(|net| self.edge_caps[edge.index()][net.0]),
            fanout: net.map(|net| self.fanout[net.0]),
        }
    }
}

/// Duration in ps of the level closed by an inferred gate's hold edge.
/// The local closing edge selects the clock arrival. Its source edge
/// identifies the level on the waveform, accounting for any inversion.
///
/// It is read from the waveform as stated: the phases of
/// [`TimingConstraints::timing_edge`] do not tell a clock that is high for
/// its whole period from one whose two edges coincide.
fn held_level(clock: &Clock, source: Transition) -> Option<f64> {
    let &[rise, fall, ..] = clock.waveform.as_slice() else {
        return None;
    };
    let level = match source {
        Transition::Fall => high_time,
        Transition::Rise => low_time,
    };
    Some(level(rise, fall, clock.period))
}

/// The edge of the SDC model that `edge` names.
fn sdc_edge(edge: Transition) -> SdcEdge {
    match edge {
        Transition::Rise => SdcEdge::Rise,
        Transition::Fall => SdcEdge::Fall,
    }
}

impl From<SdcEdge> for Transition {
    fn from(edge: SdcEdge) -> Self {
        match edge {
            SdcEdge::Rise => Self::Rise,
            SdcEdge::Fall => Self::Fall,
        }
    }
}

fn check_io_delays(delays: &[IoDelay], port: &str) -> Result<(), StaError> {
    for delay in delays {
        for edge in EDGES {
            for analysis in [Analysis::Min, Analysis::Max] {
                if let Some(value) = delay.value(sdc_edge(edge), sdc_bound(analysis)) {
                    finite(value, &format!("{analysis} {edge} delay of port {port:?}"))?;
                }
            }
        }
    }
    Ok(())
}

/// The bound of the SDC model that `analysis` times.
fn sdc_bound(analysis: Analysis) -> SdcBound {
    match analysis {
        Analysis::Min => SdcBound::Min,
        Analysis::Max => SdcBound::Max,
    }
}

/// Whether the arc of a driving cell turns the edge at its input pin over:
/// a `negative_unate` arc, and a `non_unate` one, as OpenSTA 3.1.0 reads the
/// transition at that pin for each edge of the output. An arc that states no
/// sense takes it from the `function` of its pin where that is the related
/// pin alone, which it does not turn over, or its complement, which it does;
/// from any other function it is turned over.
fn inverts(sense: Option<TimingSense>, function: Option<&Expr>, from_pin: &str) -> bool {
    match sense {
        Some(TimingSense::PositiveUnate) => false,
        Some(TimingSense::NegativeUnate | TimingSense::NonUnate) => true,
        None => match function {
            Some(Expr::Var(name)) => name != from_pin,
            Some(Expr::Not(inner)) => {
                !matches!(inner.as_ref(), Expr::Var(name) if name == from_pin)
            }
            _ => true,
        },
    }
}

/// Whether a timing graph edge carries this pair of transitions.
fn carries(edge: &Edge<'_>, from: Transition, to: Transition) -> bool {
    match &edge.kind {
        EdgeKind::Net(_) => from == to,
        EdgeKind::Arc { sense, arc } => propagates(*sense, arc.timing_type, from, to),
    }
}

/// Whether an arc with `sense` and `timing_type` carries the edge `from` at
/// its related pin to the edge `to` at the pin it sits on.
fn propagates(
    sense: Option<TimingSense>,
    timing_type: Option<TimingType>,
    from: Transition,
    to: Transition,
) -> bool {
    if timing_type.is_some_and(TimingType::is_three_state_control) {
        return match sense {
            Some(TimingSense::PositiveUnate) => from == Transition::Rise,
            Some(TimingSense::NegativeUnate) => from == Transition::Fall,
            Some(TimingSense::NonUnate) | None => true,
        };
    }
    // A clear arc drives its pin low and a preset arc high, so each gives
    // one output edge alone; which input edges launch it is its sense's to
    // say, as for any other arc.
    let launched = match timing_type {
        Some(TimingType::CombinationalRise | TimingType::Preset) => to == Transition::Rise,
        Some(TimingType::CombinationalFall | TimingType::Clear) => to == Transition::Fall,
        Some(TimingType::RisingEdge) => from == Transition::Rise,
        Some(TimingType::FallingEdge) => from == Transition::Fall,
        _ => true,
    };
    let sensed = match sense {
        Some(TimingSense::PositiveUnate) => from == to,
        Some(TimingSense::NegativeUnate) => from != to,
        Some(TimingSense::NonUnate) | None => true,
    };
    launched && sensed
}

/// Whether this graph edge launches data from a register clock pin.
fn clock_to_output(edge: &Edge<'_>) -> bool {
    let EdgeKind::Arc { arc, .. } = &edge.kind else {
        return false;
    };
    matches!(
        arc.timing_type,
        Some(TimingType::RisingEdge | TimingType::FallingEdge)
    )
}

/// Whether a check of this type is timed under `analysis`: a setup or a
/// recovery check under `Max`, a hold or a removal check under `Min`.
pub(crate) fn timed_under(timing_type: TimingType, analysis: Analysis) -> bool {
    matches!(
        (CheckKind::of(timing_type), analysis),
        (Some(CheckKind::Setup | CheckKind::Recovery), Analysis::Max)
            | (Some(CheckKind::Hold | CheckKind::Removal), Analysis::Min)
    )
}

/// Whether a check of this type is a recovery or a removal check.
fn is_recovery_or_removal(timing_type: TimingType) -> bool {
    matches!(
        timing_type,
        TimingType::RecoveryRising
            | TimingType::RecoveryFalling
            | TimingType::RemovalRising
            | TimingType::RemovalFalling
    )
}

/// The clock edge a check of this type captures on: the one its name ends
/// with, the falling edge for a `_falling` type and the rising one otherwise.
pub(crate) fn clock_edge_of(timing_type: TimingType) -> Transition {
    match timing_type {
        TimingType::SetupFalling
        | TimingType::HoldFalling
        | TimingType::RecoveryFalling
        | TimingType::RemovalFalling => Transition::Fall,
        _ => Transition::Rise,
    }
}

/// Refuses a derate factor that is not a positive number.
fn positive_derate(what: String, value: f64) -> Result<(), StaError> {
    if finite(value, &what)? <= 0.0 {
        return Err(StaError::InvalidDerate { what, value });
    }
    Ok(())
}

/// What a derate stated on one object says of `analysis`.
fn object_analysis(object: &ObjectDerate, analysis: Analysis) -> &LocalDerate {
    match analysis {
        Analysis::Min => &object.early,
        Analysis::Max => &object.late,
    }
}

/// The required-time adjustment for a timed check.
fn check_adjustment(timing_type: TimingType, value: f64) -> Adjustment {
    match timing_type {
        TimingType::NonSeqSetupRising => Adjustment::NonSeqSetup(value),
        TimingType::NonSeqHoldRising => Adjustment::NonSeqHold(value),
        TimingType::SetupRising | TimingType::SetupFalling => Adjustment::Setup(value),
        TimingType::RecoveryRising | TimingType::RecoveryFalling => Adjustment::Recovery(value),
        TimingType::HoldRising | TimingType::HoldFalling => Adjustment::Hold(value),
        _ => Adjustment::Removal(value),
    }
}

/// The constraint table a check reads for the data edge `edge`.
fn constraint_name(edge: Transition) -> &'static str {
    match edge {
        Transition::Rise => "rise_constraint",
        Transition::Fall => "fall_constraint",
    }
}

/// Whether an axis of a delay or transition table varies with the load rather
/// than holding the input slew (or being absent). The error is a variable the
/// analysis has no value for.
fn delay_axis_is_load(variable: Option<Variable>) -> Result<bool, Variable> {
    match variable {
        None | Some(Variable::InputNetTransition) => Ok(false),
        Some(Variable::TotalOutputNetCapacitance) => Ok(true),
        Some(variable) => Err(variable),
    }
}

/// Whether an axis of a constraint table holds the transition of the data pin
/// rather than that of the clock pin. The error is a variable the analysis has
/// no value for.
fn constraint_axis_is_data(variable: Variable) -> Result<bool, Variable> {
    match variable {
        Variable::RelatedPinTransition => Ok(false),
        Variable::ConstrainedPinTransition => Ok(true),
        variable => Err(variable),
    }
}

/// Whether the analysis has a value for every axis of the tables it reads from
/// `arc`, with the `clear` and `preset` arcs timed. An arc the timing graph
/// passes over asks for none.
pub(crate) fn supports_coordinates(arc: &TimingArc) -> bool {
    let supported = |tables: &[&Option<Table>], axis: fn(Variable) -> bool| {
        tables.iter().copied().flatten().all(|table| {
            [table.variable_1(), table.variable_2()]
                .into_iter()
                .flatten()
                .all(axis)
        })
    };
    match Role::of(arc.timing_type, true) {
        None => true,
        Some(Role::Check(_)) => {
            supported(&[&arc.rise_constraint, &arc.fall_constraint], |variable| {
                constraint_axis_is_data(variable).is_ok()
            })
        }
        Some(_) => supported(
            &[
                &arc.cell_rise,
                &arc.cell_fall,
                &arc.rise_transition,
                &arc.fall_transition,
            ],
            |variable| delay_axis_is_load(Some(variable)).is_ok(),
        ),
    }
}

/// A delay or transition table at a given input slew. A coordinate is fixed
/// to that slew (or unused for a missing axis) unless it varies with load.
#[derive(Clone, Copy)]
struct GateTable<'a> {
    table: &'a Table,
    slew: f64,
    x_is_load: bool,
    y_is_load: bool,
}

impl GateTable<'_> {
    fn at_load(self, load: f64) -> f64 {
        let x = if self.x_is_load { load } else { self.slew };
        let y = if self.y_is_load { load } else { self.slew };
        self.table.eval(x, y)
    }

    /// The points in fF of the axis that varies with load, if one does.
    fn load_axis(&self) -> Option<&[f64]> {
        match (self.x_is_load, self.y_is_load) {
            (true, false) => Some(self.table.axis1()),
            (false, true) => self.table.axis2(),
            _ => None,
        }
    }

    /// Driver resistance in kΩ from the local load slope of the delay table.
    /// At the 50% crossing, dt/dC = Rd ln 2.
    fn driver_resistance(self, load: f64) -> f64 {
        let Some(axis) = self.load_axis() else {
            return 0.0;
        };
        let (i, _) = crate::nldm::bracket(axis, load);
        let (lo, hi) = (axis[i], axis[i + 1]);
        (self.at_load(hi) - self.at_load(lo)) / (hi - lo) / std::f64::consts::LN_2
    }
}

/// A missing table is permitted in some clock and slew lookups. A table
/// that was found but could not be evaluated still reports its error.
fn allow_missing_table<T>(result: Result<T, StaError>) -> Result<Option<T>, StaError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(StaError::MissingTable { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The capacitance in fF an input pin loads its net with while the net
/// switches to `edge`: `rise_capacitance` or `fall_capacitance`, and
/// `capacitance` where the pin states none for the edge. The nominal load, for
/// no edge, is `capacitance`, or the larger of the two when the library states
/// only those.
fn pin_cap(pin: &Pin, edge: Option<Transition>) -> f64 {
    let stated = match edge {
        Some(Transition::Rise) => pin.rise_capacitance,
        Some(Transition::Fall) => pin.fall_capacitance,
        None => None,
    };
    stated
        .or(pin.capacitance)
        .or(match (pin.rise_capacitance, pin.fall_capacitance) {
            (Some(rise), Some(fall)) => Some(rise.max(fall)),
            (rise, fall) => rise.or(fall),
        })
        .unwrap_or(0.0)
}

/// `value` when it is a finite number, or the error that names it.
fn finite(value: f64, what: &str) -> Result<f64, StaError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(StaError::NonFinite {
            what: what.to_owned(),
        })
    }
}

#[cfg(test)]
#[path = "../tests/common/rc_pipeline_drivers.rs"]
mod rc_pipeline_drivers;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{build, TopologyError};
    use crate::liberty::{parse as parse_library, Library};
    use crate::netlist::{link, parse, LinkError};
    use crate::sdc;
    use crate::sdc::{Checks, Exception, MulticyclePath};
    use crate::test_ngspice::{ngspice_on_path, no_ngspice};

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    const TOL: f64 = 1e-9;
    const UNITS: &str = "time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\n    current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";";

    /// A library of `cells` over `t`, a template whose axis is the input
    /// transition from 5 to 50 ps.
    fn library(cells: &str) -> R<Library> {
        let src = format!(
            "library (synthetic) {{\n    {UNITS}\n    lu_table_template (t) {{\n      variable_1 : input_net_transition;\n      index_1 ( \"5.0, 50.0\" );\n    }}\n{cells}  }}\n"
        );
        Ok(Library::from_ast(&parse_library(&src)?)?)
    }

    /// A library header with the templates `templates` in place of `t`.
    fn library_with(templates: &str, cells: &str) -> R<Library> {
        let src = format!("library (synthetic) {{\n    {UNITS}\n{templates}{cells}  }}\n");
        Ok(Library::from_ast(&parse_library(&src)?)?)
    }

    fn input_pin(name: &str, capacitance: &str) -> String {
        format!("    pin ({name}) {{ direction : input; {capacitance} }}\n")
    }

    /// A cell `name` with the `inputs`, the output `ZN`, and on it one arc per
    /// pair of related pin and `timing_sense`. Its delay is `20 + 0.4 * s` ps
    /// to a rising and `15 + 0.3 * s` ps to a falling output, and its output
    /// transition `10 + 0.2 * s` ps, for an input transition `s`.
    fn cell(name: &str, inputs: &str, timing: &[(&str, &str)]) -> String {
        let table = |kind: &str, a: f64, b: f64| {
            format!(
                "{kind} (t) {{ values ( \"{}, {}\" ); }}",
                a + b * 5.0,
                a + b * 50.0
            )
        };
        let arcs: String = timing
            .iter()
            .map(|(related, sense)| {
                format!(
                    "      timing () {{\n        related_pin : \"{related}\";\n        timing_sense : {sense};\n        {}\n        {}\n        {}\n        {}\n      }}\n",
                    table("cell_rise", 20.0, 0.4),
                    table("cell_fall", 15.0, 0.3),
                    table("rise_transition", 10.0, 0.2),
                    table("fall_transition", 10.0, 0.2),
                )
            })
            .collect();
        format!("  cell ({name}) {{\n{inputs}    pin (ZN) {{\n      direction : output;\n{arcs}    }}\n  }}\n")
    }

    fn inverter() -> String {
        cell(
            "INV",
            &input_pin("A", "capacitance : 2.0;"),
            &[("A", "negative_unate")],
        )
    }

    /// Every input port arrives at 10 ps with a 10 ps transition on either edge
    /// and in either analysis; every output port is checked against `vclk` with
    /// 1 ps and 5 ps of external delay and drives 3 fF.
    fn constrained(inputs: &[&str], outputs: &[&str]) -> TimingConstraints {
        let input = InputConstraint {
            transition_rise: 10.0,
            transition_fall: 10.0,
            driving_cell: Default::default(),
            reference: InputReference::clock("vclk", 10.0, 10.0),
        };
        let output = OutputConstraint::new("vclk", 1.0, 5.0, 3.0);
        TimingConstraints {
            clocks: [(
                "vclk".to_owned(),
                Clock {
                    period: 100.0,
                    waveform: vec![0.0, 50.0],
                    propagation: ClockPropagation::Ideal,
                    sources: Vec::new(),
                    ..Default::default()
                },
            )]
            .into(),
            inputs: inputs
                .iter()
                .map(|&name| (name.to_owned(), input.clone()))
                .collect(),
            outputs: outputs
                .iter()
                .map(|&name| (name.to_owned(), output.clone()))
                .collect(),
            wire_caps: BTreeMap::new(),
            clock_groups: Vec::new(),
            interclock_uncertainty: Default::default(),
            exceptions: Vec::new(),
            derate: Default::default(),
            disabled: Vec::new(),
            case_values: Vec::new(),
            clock_gating: Default::default(),
            drive_limits: Default::default(),
            min_pulse_widths: Default::default(),
        }
    }

    /// The linked netlist of the one module of `src`.
    fn design<'a>(src: &str, library: &'a Library) -> R<Netlist<'a>> {
        Ok(link(&parse(src)?.modules[0], library)?)
    }

    /// The ports, or `instance.pin`, along `path`.
    fn pins(path: &Path) -> Vec<&str> {
        path.points.iter().map(|point| point.pin.as_str()).collect()
    }

    /// The edges along `path`.
    fn edges(path: &Path) -> Vec<Transition> {
        path.points.iter().map(|point| point.transition).collect()
    }

    #[track_caller]
    fn near(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < TOL,
            "{actual} is not {expected}"
        );
    }

    /// Checks the arrival, the required time and the slack of `path` in ps.
    #[track_caller]
    fn check(path: &Path, arrival: f64, required: f64, slack: f64) {
        near(path.arrival, arrival);
        near(path.required, required);
        near(path.slack, slack);
    }

    /// On an unbranched data path, every pin from launch to capture has the endpoint slack.
    fn check_pin_slacks(timing: &TimingResult, path: &Path, launch_pin: &str) {
        let launch = path
            .points
            .iter()
            .position(|p| p.pin == launch_pin)
            .unwrap();
        for point in &path.points[launch..] {
            let pin = timing
                .slacks
                .iter()
                .find(|p| p.pin == point.pin && p.analysis == path.analysis)
                .unwrap_or_else(|| panic!("missing {:?} slack at {}", path.analysis, point.pin));
            near(pin.slack, path.slack);
            near(path.analysis.slack(pin.arrival, pin.required), path.slack);
        }
    }

    fn vclk(constraints: &mut TimingConstraints) -> &mut Clock {
        constraints
            .clocks
            .get_mut("vclk")
            .expect("the clock of every constraint")
    }

    /// The template `t` of every library; a constraint table over the clock
    /// and the data transition (`c`), one with the two axes swapped (`s`),
    /// one over the data transition alone (`d`), and one over an input
    /// transition and an output load (`x`).
    const CONSTRAINT_TEMPLATES: &str = "    lu_table_template (t) {\n      variable_1 : input_net_transition;\n      index_1 ( \"5.0, 50.0\" );\n    }\n    lu_table_template (c) {\n      variable_1 : related_pin_transition;\n      variable_2 : constrained_pin_transition;\n      index_1 ( \"5.0, 50.0\" );\n      index_2 ( \"5.0, 50.0\" );\n    }\n    lu_table_template (s) {\n      variable_1 : constrained_pin_transition;\n      variable_2 : related_pin_transition;\n      index_1 ( \"5.0, 50.0\" );\n      index_2 ( \"5.0, 50.0\" );\n    }\n    lu_table_template (d) {\n      variable_1 : constrained_pin_transition;\n      index_1 ( \"5.0, 50.0\" );\n    }\n    lu_table_template (x) {\n      variable_1 : input_net_transition;\n      variable_2 : total_output_net_capacitance;\n      index_1 ( \"5.0, 50.0\" );\n      index_2 ( \"1.0, 20.0\" );\n    }\n";

    /// A constraint table of the flip-flops: over the template `template`,
    /// `a + on_data * d + on_clock * ck` ps for a data transition `d` and a
    /// clock transition `ck`. The template `c` has the clock along its first
    /// axis and the data along its second, the template `s` the two the other
    /// way round, and the template `d` drops the clock term.
    fn constraint_table(template: &str, kind: &str, a: f64, on_data: f64, on_clock: f64) -> String {
        let at = |data: f64, clock: f64| a + on_data * data + on_clock * clock;
        match template {
            "c" => format!(
                "{kind} ({template}) {{ values ( \"{}, {}\", \"{}, {}\" ); }}",
                at(5.0, 5.0),
                at(50.0, 5.0),
                at(5.0, 50.0),
                at(50.0, 50.0)
            ),
            "d" => format!(
                "{kind} ({template}) {{ values ( \"{}, {}\" ); }}",
                at(5.0, 0.0),
                at(50.0, 0.0)
            ),
            _ => format!(
                "{kind} ({template}) {{ values ( \"{}, {}\", \"{}, {}\" ); }}",
                at(5.0, 5.0),
                at(5.0, 50.0),
                at(50.0, 5.0),
                at(50.0, 50.0)
            ),
        }
    }

    /// A flip-flop `name`: `CK` launches `Q` on `launch`, and a `setup` and
    /// a `hold` check time `D` against `CK`. Its delay is `20 + 0.4 s` ps to
    /// a rising and `15 + 0.3 s` ps to a falling output, and its output
    /// transition `10 + 0.2 s` ps, for a clock transition `s`. Over the
    /// template `template`, its setup time is `8 + 0.25 d + 0.1 ck` ps for a
    /// rising and `6 + 0.2 d + 0.1 ck` ps for a falling data edge, and its
    /// hold time `3 + 0.1 d + 0.05 ck` ps and `2 + 0.1 d + 0.05 ck` ps, for
    /// a data transition `d` and a clock transition `ck`; the template `d`
    /// drops the clock term.
    fn flipflop(name: &str, launch: &str, setup: &str, hold: &str, template: &str) -> String {
        let table = |kind: &str, a: f64, on_data: f64, on_clock: f64| {
            constraint_table(template, kind, a, on_data, on_clock)
        };
        format!(
            "  cell ({name}) {{\n    pin (CK) {{ direction : input; capacitance : 1.5; }}\n    pin (D) {{\n      direction : input; capacitance : 2.0;\n      timing () {{\n        related_pin : \"CK\"; timing_type : {setup};\n        {}\n        {}\n      }}\n      timing () {{\n        related_pin : \"CK\"; timing_type : {hold};\n        {}\n        {}\n      }}\n    }}\n    pin (Q) {{\n      direction : output;\n      timing () {{\n        related_pin : \"CK\"; timing_type : {launch}; timing_sense : non_unate;\n        cell_rise (t) {{ values ( \"22.0, 40.0\" ); }}\n        cell_fall (t) {{ values ( \"16.5, 30.0\" ); }}\n        rise_transition (t) {{ values ( \"11.0, 20.0\" ); }}\n        fall_transition (t) {{ values ( \"11.0, 20.0\" ); }}\n      }}\n    }}\n  }}\n",
            table("rise_constraint", 8.0, 0.25, 0.1),
            table("fall_constraint", 6.0, 0.2, 0.1),
            table("rise_constraint", 3.0, 0.1, 0.05),
            table("fall_constraint", 2.0, 0.1, 0.05),
        )
    }

    /// The reset pin `RN` of a flip-flop: a `recovery` and a `removal` check
    /// against `CK`, the two over the template `template`. Each check states
    /// the table of the one edge of `RN` it constrains, the rising edge that
    /// ends the reset for recovery and the falling edge that begins it for
    /// removal. The recovery time is `9 + 0.2 d + 0.05 ck` ps and the removal
    /// time `4 + 0.1 d + 0.05 ck` ps, for a transition `d` at `RN` and `ck`
    /// at `CK`.
    fn reset_pin(recovery: &str, removal: &str, template: &str) -> String {
        format!(
            "    pin (RN) {{\n      direction : input; capacitance : 2.0;\n      timing () {{\n        related_pin : \"CK\"; timing_type : {recovery};\n        {}\n      }}\n      timing () {{\n        related_pin : \"CK\"; timing_type : {removal};\n        {}\n      }}\n    }}\n",
            constraint_table(template, "rise_constraint", 9.0, 0.2, 0.05),
            constraint_table(template, "fall_constraint", 4.0, 0.1, 0.05),
        )
    }

    /// `pin`, the reset pin of a flip-flop, with each of its checks stating
    /// a table for its other data edge too, of the same formula.
    fn both_edges(pin: &str, template: &str) -> String {
        pin.replacen(
            "fall_constraint",
            &format!(
                "{}\n        fall_constraint",
                constraint_table(template, "rise_constraint", 4.0, 0.1, 0.05)
            ),
            1,
        )
        .replacen(
            "rise_constraint",
            &format!(
                "{}\n        rise_constraint",
                constraint_table(template, "fall_constraint", 9.0, 0.2, 0.05)
            ),
            1,
        )
    }

    /// The flip-flop `cells` with `groups` as further timing groups of its
    /// pin `D`, and `pin` as a pin of its own, before `Q`. A group of `groups`
    /// ends with a newline, as `pin` does.
    fn with_reset(cells: &str, pin: &str, groups: &str) -> String {
        cells.replacen(
            "    }\n    pin (Q) {",
            &format!("{groups}    }}\n{pin}    pin (Q) {{"),
            1,
        )
    }

    /// The constraints of `sequential`, with the input port `rn` of the reset
    /// tests: it arrives at `arrival` ps under either analysis, with a `rise`
    /// ps transition on its rising and a `fall` ps transition on its falling
    /// edge.
    fn with_rn(
        constraints: TimingConstraints,
        arrival: f64,
        rise: f64,
        fall: f64,
    ) -> TimingConstraints {
        with_port(constraints, "rn", arrival, rise, fall)
    }

    /// `constraints` with an input port `port` that arrives at `arrival` ps
    /// under either analysis, with a `rise` ps transition on its rising and a
    /// `fall` ps transition on its falling edge, in place of one it may have.
    fn with_port(
        mut constraints: TimingConstraints,
        port: &str,
        arrival: f64,
        rise: f64,
        fall: f64,
    ) -> TimingConstraints {
        constraints.inputs.insert(
            port.to_owned(),
            InputConstraint {
                transition_rise: rise,
                transition_fall: fall,
                driving_cell: Default::default(),
                reference: InputReference::Unclocked {
                    min: arrival,
                    max: arrival,
                },
            },
        );
        constraints
    }

    /// The constraints of the sequential tests: `clk` on port `clk`, 100 ps
    /// period, `propagation`, launched with a 20 ps transition; `din` at
    /// 10 ps with a 10 ps transition; `dout` against `clk` with 1 ps and 5 ps
    /// of external delay and 3 fF.
    fn sequential(propagation: ClockPropagation) -> TimingConstraints {
        let edge = |arrival| InputConstraint {
            transition_rise: 20.0,
            transition_fall: 20.0,
            driving_cell: Default::default(),
            reference: InputReference::clock("clk", arrival, arrival),
        };
        TimingConstraints {
            clocks: [(
                "clk".to_owned(),
                Clock {
                    period: 100.0,
                    waveform: vec![0.0, 50.0],
                    propagation,
                    sources: vec!["clk".to_owned()],
                    // The transition of the clock at the pins of an ideal
                    // network; a propagated one takes that of the port.
                    transition: Latency {
                        min: RiseFall {
                            rise: 20.0,
                            fall: 20.0,
                        },
                        max: RiseFall {
                            rise: 20.0,
                            fall: 20.0,
                        },
                    },
                    ..Default::default()
                },
            )]
            .into(),
            inputs: [
                (
                    "clk".to_owned(),
                    InputConstraint {
                        reference: InputReference::Unclocked { min: 0.0, max: 0.0 },
                        ..edge(0.0)
                    },
                ),
                (
                    "din".to_owned(),
                    InputConstraint {
                        transition_rise: 10.0,
                        transition_fall: 10.0,
                        driving_cell: Default::default(),
                        ..edge(10.0)
                    },
                ),
            ]
            .into(),
            outputs: [(
                "dout".to_owned(),
                OutputConstraint::new("clk", 1.0, 5.0, 3.0),
            )]
            .into(),
            wire_caps: BTreeMap::new(),
            clock_groups: Vec::new(),
            interclock_uncertainty: Default::default(),
            exceptions: Vec::new(),
            derate: Default::default(),
            disabled: Vec::new(),
            case_values: Vec::new(),
            clock_gating: Default::default(),
            drive_limits: Default::default(),
            min_pulse_widths: Default::default(),
        }
    }

    /// A buffer that clocks two flip-flops: `ff1` takes `din`, and `ff2`
    /// takes what `ff1` launches and drives `dout`.
    const PIPELINE: &str = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  wire c1, q;\n  BUF ckbuf (.A(clk), .ZN(c1));\n  DFF ff1 (.CK(c1), .D(din), .Q(q));\n  DFF ff2 (.CK(c1), .D(q), .Q(dout));\nendmodule\n";

    /// One flip-flop, clocked by the port and driving `dout`.
    const ONE_FLOP: &str = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  DFF ff1 (.CK(clk), .D(din), .Q(dout));\nendmodule\n";

    /// One flip-flop with an asynchronous reset `rn`, clocked by the port.
    const ONE_RESET_FLOP: &str = "module top (clk, rn, din, dout);\n  input clk, rn, din;\n  output dout;\n  DFF ff1 (.CK(clk), .D(din), .RN(rn), .Q(dout));\nendmodule\n";

    /// One flip-flop with an asynchronous reset `rn`, behind a buffer on
    /// the clock.
    const BUFFERED_RESET_FLOP: &str = "module top (clk, rn, din, dout);\n  input clk, rn, din;\n  output dout;\n  wire c1;\n  BUF ckbuf (.A(clk), .ZN(c1));\n  DFF ff1 (.CK(c1), .D(din), .RN(rn), .Q(dout));\nendmodule\n";

    /// A flip-flop with the pins `CK`, `D` and `Q` of the test flops and a
    /// reset pin `RN`, clocked on `edge`, the four checks of `flipflop` on
    /// `D` and a recovery and a removal check on `RN`, all against the `edge`
    /// edge of `CK`: the recovery check with its rise table alone and the
    /// removal check with its fall table alone, over the template `template`.
    fn reset_flipflop(edge: &str, template: &str) -> String {
        with_reset(
            &flipflop(
                "DFF",
                &format!("{edge}_edge"),
                &format!("setup_{edge}"),
                &format!("hold_{edge}"),
                template,
            ),
            &reset_pin(
                &format!("recovery_{edge}"),
                &format!("removal_{edge}"),
                template,
            ),
            "",
        )
    }

    /// Checks that `path` has the one adjustment of the kind of `kind`, of
    /// `value` ps as it enters the required time.
    #[track_caller]
    fn adjusted(path: &Path, kind: Adjustment, value: f64) {
        let [adjustment] = path.adjustments.as_slice() else {
            panic!("one adjustment, not {}", path.adjustments.len())
        };
        assert_eq!(
            std::mem::discriminant(adjustment),
            std::mem::discriminant(&kind)
        );
        near(adjustment.signed(), value);
    }

    /// The endpoints of the paths of `timing`, in order.
    fn summary(timing: &TimingResult) -> Vec<(&str, Analysis)> {
        timing
            .paths
            .iter()
            .map(|path| (path.endpoint.as_str(), path.analysis))
            .collect()
    }

    /// The path of `timing` to `endpoint` under `analysis`.
    fn path<'t>(timing: &'t TimingResult, endpoint: &str, analysis: Analysis) -> &'t Path {
        timing
            .paths
            .iter()
            .find(|path| path.endpoint == endpoint && path.analysis == analysis)
            .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
    }

    /// Adds to `constraints` the timing exceptions of `commands`, written
    /// as SDC against `netlist`, in place of any it has.
    fn exceptions(
        constraints: &mut TimingConstraints,
        netlist: &Netlist<'_>,
        library: &Library,
        commands: &str,
    ) -> R<()> {
        let parsed = sdc::parse(commands, netlist, library)?;
        constraints.exceptions = parsed.exceptions.clone();
        Ok(())
    }

    /// The capture clock network of `path`: each pin, and when the capture
    /// edge reaches it.
    fn capture(path: &Path) -> Vec<(&str, f64)> {
        path.capture_points
            .iter()
            .map(|point| (point.pin.as_str(), point.arrival))
            .collect()
    }

    #[test]
    fn an_inverter_passes_its_arrival_its_slew_and_its_load() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let timing = analyze(&netlist, &constrained(&["a"], &["b"]))?;

        assert_eq!(timing.paths.len(), 2);
        let [min, max] = timing.paths.as_slice() else {
            panic!("the earliest and the latest path")
        };
        for path in [min, max] {
            assert_eq!(pins(path), ["a", "u1/A", "u1/ZN", "b"]);
            assert_eq!(
                (path.startpoint.as_str(), path.clock.as_str()),
                ("a", "vclk")
            );
        }
        assert_eq!(min.analysis, Analysis::Min);
        assert_eq!(
            edges(min),
            [
                Transition::Rise,
                Transition::Rise,
                Transition::Fall,
                Transition::Fall
            ]
        );
        near(min.arrival, 28.0);
        near(min.required, -1.0);
        near(min.slack, 29.0);
        assert_eq!(max.analysis, Analysis::Max);
        assert_eq!(
            edges(max),
            [
                Transition::Fall,
                Transition::Fall,
                Transition::Rise,
                Transition::Rise
            ]
        );
        near(max.arrival, 34.0);
        near(max.required, 95.0);
        near(max.slack, 61.0);
        near(timing.worst_negative_slack(), 0.0);
        near(timing.total_negative_slack(), 0.0);

        let [a, a_pin, zn, b] = min.points.as_slice() else {
            panic!("four points")
        };
        assert_eq!((a.pin.as_str(), a.arrival, a.delay), ("a", 10.0, 0.0));
        assert_eq!(a.slew, 10.0);
        assert_eq!((a.cap, a.fanout), (Some(2.0), Some(1)), "a loads u1/A");
        assert_eq!(
            (a_pin.pin.as_str(), a_pin.delay, a_pin.cap, a_pin.fanout),
            ("u1/A", 0.0, None, None)
        );
        near(zn.arrival, 28.0);
        near(zn.delay, 18.0);
        near(zn.slew, 12.0);
        assert_eq!(
            (zn.cap, zn.fanout),
            (Some(3.0), Some(1)),
            "the pin load of b"
        );
        assert_eq!((b.pin.as_str(), b.delay, b.cap), ("b", 0.0, None));
        near(b.slew, 12.0);
        Ok(())
    }

    #[test]
    fn a_scalar_table_is_read_at_its_one_value_whatever_the_inputs() -> R<()> {
        // The inverter with every table a `scalar` one: 25 ps of delay to a
        // rising output, 17 ps to a falling one, and a 13 ps transition.
        let scalar_inverter = format!(
            "  cell (INV) {{\n{}\n    pin (ZN) {{\n      direction : output;\n      timing () {{\n        related_pin : \"A\";\n        timing_sense : negative_unate;\n        cell_rise (scalar) {{ values ( \"25.0\" ); }}\n        cell_fall (scalar) {{ values ( \"17.0\" ); }}\n        rise_transition (scalar) {{ values ( \"13.0\" ); }}\n        fall_transition (scalar) {{ values ( \"13.0\" ); }}\n      }}\n    }}\n  }}\n",
            input_pin("A", "capacitance : 2.0;")
        );
        let cells = library(&scalar_inverter)?;
        let netlist = design(
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n",
            &cells,
        )?;
        // The delay and the transition are the same at a slow input edge as
        // at a fast one: neither is an input to the table.
        for slew in [10.0, 40.0] {
            let mut constraints = constrained(&["a"], &["b"]);
            let input = constraints.inputs.get_mut("a").ok_or("no input a")?;
            input.transition_rise = slew;
            input.transition_fall = slew;
            let timing = analyze(&netlist, &constraints)?;
            // The rising input edge gives the falling output: 10 + 17 ps.
            let min = path(&timing, "b", Analysis::Min);
            check(min, 27.0, -1.0, 28.0);
            near(min.points[2].delay, 17.0);
            // The falling input edge gives the rising output: 10 + 25 ps.
            let max = path(&timing, "b", Analysis::Max);
            check(max, 35.0, 95.0, 60.0);
            near(max.points[2].delay, 25.0);
            for point in [
                &min.points[2],
                &min.points[3],
                &max.points[2],
                &max.points[3],
            ] {
                near(point.slew, 13.0);
            }
        }

        // A `scalar` constraint is the setup or hold time itself, whatever
        // the data and clock transitions: 12 ps of setup and 5 ps of hold.
        let scalar_flop = "  cell (DFF) {\n    pin (CK) { direction : input; capacitance : 1.5; }\n    pin (D) {\n      direction : input; capacitance : 2.0;\n      timing () {\n        related_pin : \"CK\"; timing_type : setup_rising;\n        rise_constraint (scalar) { values ( \"12.0\" ); }\n        fall_constraint (scalar) { values ( \"12.0\" ); }\n      }\n      timing () {\n        related_pin : \"CK\"; timing_type : hold_rising;\n        rise_constraint (scalar) { values ( \"5.0\" ); }\n        fall_constraint (scalar) { values ( \"5.0\" ); }\n      }\n    }\n    pin (Q) {\n      direction : output;\n      timing () {\n        related_pin : \"CK\"; timing_type : rising_edge; timing_sense : non_unate;\n        cell_rise (t) { values ( \"22.0, 40.0\" ); }\n        cell_fall (t) { values ( \"16.5, 30.0\" ); }\n        rise_transition (t) { values ( \"11.0, 20.0\" ); }\n        fall_transition (t) { values ( \"11.0, 20.0\" ); }\n      }\n    }\n  }\n";
        let flop_cells = library(scalar_flop)?;
        let netlist = design(ONE_FLOP, &flop_cells)?;
        let timing = analyze(&netlist, &sequential(ClockPropagation::Ideal))?;
        // The capture edge at 100 ps less 12 ps of setup, and the launch
        // edge plus 5 ps of hold.
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 10.0, 88.0, 78.0);
        adjusted(setup, Adjustment::Setup(0.0), -12.0);
        let hold = path(&timing, "ff1/D", Analysis::Min);
        check(hold, 10.0, 5.0, 5.0);
        adjusted(hold, Adjustment::Hold(0.0), 5.0);
        // The clock-to-output arc keeps its tables over `t`.
        check(path(&timing, "dout", Analysis::Max), 28.0, 95.0, 67.0);
        Ok(())
    }

    #[test]
    fn a_wire_capacitance_adds_to_the_pin_capacitances() -> R<()> {
        let library = library(&inverter())?;
        let src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        constraints.wire_caps.insert("n".to_owned(), 4.0);
        let timing = analyze(&netlist, &constraints)?;

        let min = &timing.paths[0];
        assert_eq!(pins(min), ["a", "u1/A", "u1/ZN", "u2/A", "u2/ZN", "b"]);
        let n = &min.points[2];
        assert_eq!(
            (n.cap, n.fanout),
            (Some(6.0), Some(1)),
            "2 fF of u2/A and 4 fF of wire"
        );
        let b = &min.points[4];
        assert_eq!(
            (b.cap, b.fanout),
            (Some(3.0), Some(1)),
            "the pin load of the output port"
        );
        assert_eq!((min.points[5].cap, min.points[5].fanout), (None, None));
        Ok(())
    }

    #[test]
    fn a_positive_net_total_cannot_hide_a_negative_port_or_wire_load() -> R<()> {
        let library = library(&inverter())?;
        let netlist = design(
            "module top(input a, output b); INV u1(.A(a), .ZN(b)); endmodule",
            &library,
        )?;
        for (port, wire, what) in [
            (-1.0, 2.0, "pin load at \"b\""),
            (2.0, -1.0, "wire capacitance of net \"b\""),
        ] {
            let mut constraints = constrained(&["a"], &["b"]);
            constraints.outputs.get_mut("b").unwrap().pin_load = port;
            constraints.wire_caps.insert("b".into(), wire);
            assert_eq!(
                analyze(&netlist, &constraints),
                Err(StaError::NegativeCapacitance {
                    what: what.into(),
                    value: -1.0
                })
            );
        }
        Ok(())
    }

    #[test]
    fn only_the_effective_receiver_pin_capacitance_is_checked() -> R<()> {
        let mut constraints = constrained(&["a"], &["b"]);
        constraints.wire_caps.insert("a".into(), 2.0);
        for (attributes, effective) in [
            ("capacitance : -1; rise_capacitance : 3;", -1.0),
            ("rise_capacitance : -2; fall_capacitance : -1;", -1.0),
            ("rise_capacitance : -1; fall_capacitance : 3;", -1.0),
            ("rise_capacitance : 3; fall_capacitance : 3;", 3.0),
        ] {
            let library = library(&cell(
                "INV",
                &input_pin("A", attributes),
                &[("A", "negative_unate")],
            ))?;
            let netlist = design(
                "module top(input a, output b); INV u1(.A(a), .ZN(b)); endmodule",
                &library,
            )?;
            let result = analyze(&netlist, &constraints);
            if effective < 0.0 {
                assert_eq!(
                    result,
                    Err(StaError::NegativeCapacitance {
                        what: "pin load at \"u1/A\"".into(),
                        value: effective
                    })
                );
            } else {
                assert_eq!(result?.paths[0].points[0].cap, Some(2.0 + effective));
            }
        }
        Ok(())
    }

    #[test]
    fn a_bidirectional_terminal_loads_the_net_it_drives() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, b);\n  inout a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        let mut port = constraints.outputs["b"].clone();
        port.pin_load = 7.0;
        constraints.outputs.insert("a".to_owned(), port);
        let timing = analyze(&netlist, &constraints)?;

        let a = &timing.paths[0].points[0];
        assert_eq!(a.pin, "a");
        assert_eq!(
            (a.cap, a.fanout),
            (Some(9.0), Some(2)),
            "7 fF external load on the port and 2 fF of u1/A"
        );
        Ok(())
    }

    #[test]
    fn repeated_load_entries_count_once_per_terminal() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, b);\n  inout a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let mut netlist = link(&parse(src)?.modules[0], &library)?;
        // Repeat both the bidirectional port and the input pin after their first entries.
        netlist.nets[0].loads.extend_from_within(..);
        let timing = analyze(&netlist, &constrained(&["a"], &["a", "b"]))?;
        let a = &timing.paths[0].points[0];
        assert_eq!(a.pin, "a");
        assert_eq!((a.cap, a.fanout), (Some(5.0), Some(2)));
        Ok(())
    }

    #[test]
    fn equal_arrivals_keep_the_later_arc_and_the_rising_edge() -> R<()> {
        let inputs = format!(
            "{}{}",
            input_pin("A", "capacitance : 2.0;"),
            input_pin("B", "capacitance : 2.0;")
        );
        let cells = format!(
            "{}{}",
            cell(
                "TWO",
                &inputs,
                &[("A", "negative_unate"), ("B", "negative_unate")]
            ),
            cell(
                "SEL",
                &input_pin("S", "capacitance : 2.0;"),
                &[("S", "non_unate")]
            )
        );
        let library = library(&cells)?;

        let netlist = design(
            "module top (s, z);\n  input s;\n  output z;\n  TWO u (.A(s), .B(s), .ZN(z));\nendmodule\n",
            &library,
        )?;
        let timing = analyze(&netlist, &constrained(&["s"], &["z"]))?;
        assert_eq!(timing.paths.len(), 2);
        for path in &timing.paths {
            assert_eq!(
                pins(path),
                ["s", "u/B", "u/ZN", "z"],
                "the later of two equal arcs"
            );
        }

        let netlist = design(
            "module top (s, z);\n  input s;\n  output z;\n  SEL u (.S(s), .ZN(z));\nendmodule\n",
            &library,
        )?;
        let timing = analyze(&netlist, &constrained(&["s"], &["z"]))?;
        assert_eq!(timing.paths.len(), 2);
        for path in &timing.paths {
            assert_eq!(pins(path), ["s", "u/S", "u/ZN", "z"]);
            assert_eq!(
                path.points[0].transition,
                Transition::Rise,
                "the rising of two equal input edges"
            );
        }
        Ok(())
    }

    #[test]
    fn a_combinational_rise_arc_carries_the_rising_edge_only() -> R<()> {
        let cells = r#"
  cell (INV) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (ZN) {
      direction : output;
      timing () {
        related_pin : "A";
        timing_sense : positive_unate;
        timing_type : combinational_rise;
        cell_rise (t) { values ( "22.0, 40.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
      }
    }
  }
"#;
        let library = library(cells)?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let timing = analyze(&netlist, &constrained(&["a"], &["b"]))?;

        assert_eq!(timing.paths.len(), 2);
        for path in &timing.paths {
            assert_eq!(edges(path), [Transition::Rise; 4]);
            near(path.arrival, 34.0);
        }
        Ok(())
    }

    #[test]
    fn a_negative_unate_half_arc_follows_its_output_edge() -> R<()> {
        let cells = r#"
  cell (INV) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (ZN) {
      direction : output;
      timing () {
        related_pin : "A";
        timing_sense : negative_unate;
        timing_type : combinational_rise;
        cell_rise (t) { values ( "22.0, 40.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
      }
    }
  }
"#;
        let library = library(cells)?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let timing = analyze(&netlist, &constrained(&["a"], &["b"]))?;

        assert_eq!(timing.paths.len(), 2);
        for path in &timing.paths {
            assert_eq!(
                edges(path),
                [
                    Transition::Fall,
                    Transition::Fall,
                    Transition::Rise,
                    Transition::Rise
                ]
            );
            near(path.arrival, 34.0);
        }
        Ok(())
    }

    #[test]
    fn each_input_slew_launches_its_own_edge() -> R<()> {
        let cells = r#"
  cell (INV) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (ZN) {
      direction : output;
      timing () {
        related_pin : "A";
        timing_sense : negative_unate;
        cell_rise (t) { values ( "20.0, 60.0" ); }
        cell_fall (t) { values ( "30.0, 90.0" ); }
        rise_transition (t) { values ( "10.0, 10.0" ); }
        fall_transition (t) { values ( "10.0, 10.0" ); }
      }
    }
  }
"#;
        let library = library(cells)?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        let input = constraints.inputs.get_mut("a").expect("input a");
        input.transition_rise = 5.0;
        input.transition_fall = 50.0;
        let timing = analyze(&netlist, &constraints)?;

        let [min, max] = timing.paths.as_slice() else {
            panic!("the earliest and the latest path")
        };
        // A rising input (5 ps) gives a falling output: 10 + 30. A falling
        // input (50 ps) gives a rising output: 10 + 60.
        near(min.arrival, 40.0);
        near(max.arrival, 70.0);
        assert_eq!(edges(min)[3], Transition::Fall);
        assert_eq!(edges(max)[3], Transition::Rise);
        Ok(())
    }

    #[test]
    fn a_clock_keeps_its_edges_where_the_waveform_puts_them() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        vclk(&mut constraints).waveform = vec![10.0, 60.0];
        let timing = analyze(&netlist, &constraints)?;

        // The input counts from the rising edge at 10 ps, so it arrives at
        // 20 ps; the output is captured at the next rising edge at 110 ps
        // under `Max` and at the one at 10 ps under `Min`.
        let [min, max] = timing.paths.as_slice() else {
            panic!("the earliest and the latest path")
        };
        near(min.arrival, 38.0);
        near(min.required, 9.0);
        near(max.arrival, 44.0);
        near(max.required, 105.0);

        // Latency shifts both I/O references without changing their cycles.
        vclk(&mut constraints).latency.source.max.rise = 3.0;
        let shifted = analyze(&netlist, &constraints)?;
        let setup = path(&shifted, "b", Analysis::Max);
        near(setup.arrival, 44.0 + 3.0);
        near(setup.required, 105.0);
        near(setup.launch_reference.unwrap().edge, 10.0);
        near(setup.capture_reference.unwrap().edge, 110.0);
        let hold = path(&shifted, "b", Analysis::Min);
        near(hold.arrival, 38.0);
        near(hold.required, 9.0 + 3.0);
        Ok(())
    }

    #[test]
    fn a_netlist_with_a_combinational_loop_returns_the_graph_error() -> R<()> {
        let library = library(&inverter())?;
        let netlist = design(
            "module top (b);\n  output b;\n  INV u1 (.A(n), .ZN(b));\n  INV u2 (.A(b), .ZN(n));\nendmodule\n",
            &library,
        )?;
        let expected = build(&netlist).expect_err("the netlist is a loop");
        assert!(matches!(expected, GraphError::Loop { .. }));

        let error = analyze(&netlist, &constrained(&[], &["b"])).unwrap_err();
        assert_eq!(error.to_string(), expected.to_string());
        assert_eq!(error, StaError::Graph(expected));
        Ok(())
    }

    #[test]
    fn tables_are_read_along_the_variable_of_each_axis() -> R<()> {
        // The delay is 10 + 0.5 * s + c ps and the transition 10 + 0.2 * s + 0.5 * c ps, for an
        // input transition s and a load c, with the load along the first axis.
        let templates = r#"    lu_table_template (rev) {
      variable_1 : total_output_net_capacitance;
      variable_2 : input_net_transition;
      index_1 ( "1.0, 20.0" );
      index_2 ( "5.0, 50.0" );
    }
"#;
        let delay = "values ( \"13.5, 36.0\", \"32.5, 55.0\" );";
        let transition = "values ( \"11.5, 20.5\", \"21.0, 30.0\" );";
        let cells = format!(
            r#"  cell (BUF) {{
    pin (A) {{ direction : input; rise_capacitance : 2.0; fall_capacitance : 3.0; }}
    pin (Z) {{
      direction : output;
      timing () {{
        related_pin : "A";
        timing_sense : positive_unate;
        cell_rise (rev) {{ {delay} }}
        cell_fall (rev) {{ {delay} }}
        rise_transition (rev) {{ {transition} }}
        fall_transition (rev) {{ {transition} }}
      }}
    }}
  }}
"#
        );
        let library = library_with(templates, &cells)?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  BUF u1 (.A(a), .Z(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let timing = analyze(&netlist, &constrained(&["a"], &["b"]))?;

        let [min, max] = timing.paths.as_slice() else {
            panic!("the earliest and the latest path")
        };
        // 10 + 0.5 * 10 + 3.0 = 18 ps of delay at a 10 ps transition and a 3 fF load.
        near(max.arrival, 28.0);
        near(max.points[2].slew, 13.5);
        near(min.arrival, 28.0);
        // A point states the capacitance its own edge loads the net with,
        // and the net the larger of the two.
        for point in [&min.points[0], &max.points[0]] {
            let cap = match point.transition {
                Transition::Rise => 2.0,
                Transition::Fall => 3.0,
            };
            assert_eq!((point.cap, point.fanout), (Some(cap), Some(1)));
        }
        let a = timing.loads.iter().find(|net| net.name == "a");
        assert_eq!(a.map(|net| net.cap_ff), Some(3.0));
        Ok(())
    }

    #[test]
    fn a_missing_table_is_an_error_once_a_path_needs_it() -> R<()> {
        let cells = r#"
  cell (INV) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (ZN) {
      direction : output;
      timing () {
        related_pin : "A";
        timing_sense : negative_unate;
        cell_rise (t) { values ( "22.0, 40.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
        fall_transition (t) { values ( "11.0, 20.0" ); }
      }
    }
  }
"#;
        let library = library(cells)?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let netlist = design(src, &library)?;
        let error = analyze(&netlist, &constrained(&["a"], &["b"]))
            .expect_err("the falling output of u1 has no delay");
        assert_eq!(
            error,
            StaError::MissingTable {
                cell: "INV".to_owned(),
                pin: "u1.ZN".to_owned(),
                related_pin: "A".to_owned(),
                table: "cell_fall",
            }
        );
        assert_eq!(
            error.to_string(),
            "the arc from \"A\" to \"u1.ZN\" of cell \"INV\" has no cell_fall table"
        );
        Ok(())
    }

    #[test]
    fn a_recovery_check_is_timed_under_max_and_a_removal_check_under_min() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &reset_flipflop("rising", "c"))?;
        let netlist = design(ONE_RESET_FLOP, &library)?;
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff1/RN", Analysis::Min),
                ("ff1/RN", Analysis::Max)
            ]
        );

        // The rising edge of rn ends the reset. A period after the clock
        // edge, less a recovery time of 9 + 0.2 * 10 + 0.05 * 20 ps, it has
        // to have arrived.
        let recovery = path(&timing, "ff1/RN", Analysis::Max);
        check(recovery, 80.0, 88.0, 8.0);
        assert_eq!(
            (recovery.startpoint.as_str(), recovery.clock.as_str()),
            ("rn", "clk")
        );
        near(recovery.capture, 100.0);
        adjusted(recovery, Adjustment::Recovery(0.0), -12.0);
        assert_eq!(pins(recovery), ["rn", "ff1/RN"]);
        let rising = [Transition::Rise; 2];
        assert_eq!(edges(recovery), rising);
        assert_eq!(capture(recovery), [("clk", 100.0), ("ff1/CK", 100.0)]);
        assert_eq!(
            recovery
                .capture_points
                .iter()
                .map(|point| point.transition)
                .collect::<Vec<_>>(),
            rising
        );

        // The falling edge of rn begins the reset. The clock edge itself,
        // plus a removal time of 4 + 0.1 * 50 + 0.05 * 20 ps, is when it may
        // arrive.
        let removal = path(&timing, "ff1/RN", Analysis::Min);
        check(removal, 80.0, 10.0, 70.0);
        near(removal.capture, 0.0);
        adjusted(removal, Adjustment::Removal(0.0), 10.0);
        assert_eq!(edges(removal), [Transition::Fall; 2]);
        assert_eq!(capture(removal), [("clk", 0.0), ("ff1/CK", 0.0)]);

        // The checks the flop had before its reset pin are as ever.
        check(path(&timing, "ff1/D", Analysis::Max), 10.0, 87.5, 77.5);
        check(path(&timing, "ff1/D", Analysis::Min), 10.0, 5.0, 5.0);
        check(path(&timing, "dout", Analysis::Max), 28.0, 95.0, 67.0);
        check(path(&timing, "dout", Analysis::Min), 21.0, -1.0, 22.0);
        Ok(())
    }

    #[test]
    fn a_data_edge_without_a_table_has_no_recovery_or_removal_check() -> R<()> {
        // rn arrives at 80 ps on either edge, and slowly on the falling one:
        // the falling edge would be the tighter one wherever it is checked.
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let flop = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c");
        let pin = reset_pin("recovery_rising", "removal_rising", "c");

        let library = library_with(CONSTRAINT_TEMPLATES, &with_reset(&flop, &pin, ""))?;
        let netlist = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(&netlist, &constraints)?;
        // The recovery check states its rise table alone and the removal
        // check its fall table alone, so the other edge of rn is not checked.
        let recovery = path(&timing, "ff1/RN", Analysis::Max);
        assert_eq!(edges(recovery).last(), Some(&Transition::Rise));
        check(recovery, 80.0, 88.0, 8.0);
        let removal = path(&timing, "ff1/RN", Analysis::Min);
        assert_eq!(edges(removal).last(), Some(&Transition::Fall));
        check(removal, 80.0, 10.0, 70.0);

        // A table for each edge checks each: the falling edge is recovered
        // with 9 + 0.2 * 50 + 0.05 * 20 ps and is the tighter one, and it is
        // removed with 4 + 0.1 * 50 + 0.05 * 20 ps, still the tighter one.
        let both = both_edges(&pin, "c");
        let library = library_with(CONSTRAINT_TEMPLATES, &with_reset(&flop, &both, ""))?;
        let netlist = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(&netlist, &constraints)?;
        let recovery = path(&timing, "ff1/RN", Analysis::Max);
        assert_eq!(edges(recovery), [Transition::Fall; 2]);
        check(recovery, 80.0, 80.0, 0.0);
        adjusted(recovery, Adjustment::Recovery(0.0), -20.0);
        let removal = path(&timing, "ff1/RN", Analysis::Min);
        assert_eq!(edges(removal), [Transition::Fall; 2]);
        check(removal, 80.0, 10.0, 70.0);

        // The table of an edge that is checked is still read along the axis
        // that holds its transition.
        let swapped = with_reset(
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "s"),
            &reset_pin("recovery_rising", "removal_rising", "s"),
            "",
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &swapped)?;
        let netlist = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(&netlist, &constraints)?;
        check(path(&timing, "ff1/RN", Analysis::Max), 80.0, 88.0, 8.0);
        check(path(&timing, "ff1/RN", Analysis::Min), 80.0, 10.0, 70.0);
        Ok(())
    }

    #[test]
    fn a_falling_edge_reset_is_timed_against_the_falling_clock_edge() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &reset_flipflop("falling", "c"))?;
        let netlist = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(
            &netlist,
            &with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 10.0),
        )?;

        // rn has an absolute arrival and no launch clock. Its recovery
        // check uses the falling edge of capture cycle one.
        let recovery = path(&timing, "ff1/RN", Analysis::Max);
        check(recovery, 80.0, 138.0, 58.0);
        near(recovery.capture, 150.0);
        adjusted(recovery, Adjustment::Recovery(0.0), -12.0);
        assert_eq!(capture(recovery), [("clk", 150.0), ("ff1/CK", 150.0)]);
        assert_eq!(
            recovery
                .capture_points
                .iter()
                .map(|point| point.transition)
                .collect::<Vec<_>>(),
            [Transition::Fall; 2]
        );

        // Removal uses the falling edge of capture cycle zero.
        let removal = path(&timing, "ff1/RN", Analysis::Min);
        check(removal, 80.0, 56.0, 24.0);
        near(removal.capture, 50.0);
        adjusted(removal, Adjustment::Removal(0.0), 6.0);
        assert_eq!(capture(removal), [("clk", 50.0), ("ff1/CK", 50.0)]);
        Ok(())
    }

    /// The timing group of an arc of `timing_type`, `clear` or `preset`, from
    /// `pin` to `Q` with the sense `sense`, or none stated when `None`, and
    /// the tables `tables` name: `cell_fall`, `fall_transition`, `cell_rise`
    /// or `rise_transition`. Its delay is `16 + 0.3 * s` ps and its output
    /// transition `10 + 0.2 * s` ps, for a transition `s` at `pin`.
    fn async_arc(pin: &str, timing_type: &str, sense: Option<&str>, tables: &[&str]) -> String {
        let table = |kind: &str, values: &str| {
            format!("        {kind} (t) {{ values ( \"{values}\" ); }}\n")
        };
        let groups: String = tables
            .iter()
            .map(|kind| match *kind {
                "cell_fall" | "cell_rise" => table(kind, "17.5, 31.0"),
                _ => table(kind, "11.0, 20.0"),
            })
            .collect();
        format!(
            "      timing () {{\n        related_pin : \"{pin}\"; timing_type : {timing_type};{}\n{groups}      }}\n",
            sense.map_or_else(String::new, |sense| format!(" timing_sense : {sense};"))
        )
    }

    /// `cells`, a flip-flop of `flipflop` with a reset pin, with `groups` as
    /// further timing groups of its output `Q`.
    fn on_q(cells: &str, groups: &str) -> String {
        cells.replacen(
            "    pin (Q) {\n      direction : output;\n",
            &format!("    pin (Q) {{\n      direction : output;\n{groups}"),
            1,
        )
    }

    /// The reset flip-flop with a `clear` arc from `RN` to `Q` of `sense`
    /// stating `tables`: as a library states one, its falling tables alone.
    fn clear_flop(sense: Option<&str>, tables: &[&str]) -> String {
        on_q(
            &reset_flipflop("rising", "c"),
            &async_arc("RN", "clear", sense, tables),
        )
    }

    /// The same flip-flop with a set pin `SN` in place of its reset pin, and
    /// a `preset` arc from `SN` to `Q`.
    fn preset_flop(sense: Option<&str>, tables: &[&str]) -> String {
        on_q(
            &reset_flipflop("rising", "c").replace("RN", "SN"),
            &async_arc("SN", "preset", sense, tables),
        )
    }

    const FALL_TABLES: [&str; 2] = ["cell_fall", "fall_transition"];
    const RISE_TABLES: [&str; 2] = ["cell_rise", "rise_transition"];

    /// A flip-flop `ff1` with the reset pin `rn` taking `din`, and a flip-flop
    /// `ff2` taking what `ff1` launches and driving `dout`, both clocked by
    /// the port.
    const TWO_RESET_FLOPS: &str = "module top (clk, rn, din, dout);\n  input clk, rn, din;\n  output dout;\n  wire q;\n  DFF ff1 (.CK(clk), .D(din), .RN(rn), .Q(q));\n  DFF ff2 (.CK(clk), .D(q), .Q(dout));\nendmodule\n";

    /// The same two flip-flops with the set pin `sn` on each.
    const TWO_SET_FLOPS: &str = "module top (clk, sn, din, dout);\n  input clk, sn, din;\n  output dout;\n  wire q;\n  DFF ff1 (.CK(clk), .D(din), .SN(sn), .Q(q));\n  DFF ff2 (.CK(clk), .D(q), .Q(dout));\nendmodule\n";

    /// The options that leave the `clear` and `preset` arcs out.
    fn arcs_off() -> AnalysisOptions {
        AnalysisOptions {
            clear_preset_arcs: false,
            ..AnalysisOptions::default()
        }
    }

    #[test]
    fn a_clear_arc_carries_the_falling_edge_of_the_reset_on_through_the_output() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &clear_flop(Some("positive_unate"), &FALL_TABLES),
        )?;
        let netlist = design(TWO_RESET_FLOPS, &library)?;

        // rn arrives at 80 ps on either edge, with a 10 ps transition rising
        // and a 50 ps one falling. Its falling edge begins the reset and
        // clears Q 16 + 0.3 * 50 = 31 ps later, with a 10 + 0.2 * 50 = 20 ps
        // transition: the latest arrival at ff2/D, where the transition is
        // the larger of the arc's and the 14 ps of the clock-to-output arc.
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff1/RN", Analysis::Min),
                ("ff1/RN", Analysis::Max),
                ("ff2/D", Analysis::Min),
                ("ff2/D", Analysis::Max)
            ]
        );
        let latest = path(&timing, "ff2/D", Analysis::Max);
        assert_eq!(
            (latest.startpoint.as_str(), latest.clock.as_str()),
            ("rn", "clk")
        );
        assert_eq!(pins(latest), ["rn", "ff1/RN", "ff1/Q", "ff2/D"]);
        assert_eq!(edges(latest), [Transition::Fall; 4]);
        assert_eq!(capture(latest), [("clk", 100.0), ("ff2/CK", 100.0)]);
        // The setup time of a falling data edge is 6 + 0.2 * 20 + 0.1 * 20.
        check(latest, 111.0, 88.0, -23.0);
        let (rn, q) = (&latest.points[1], &latest.points[2]);
        near(rn.arrival, 80.0);
        near(rn.slew, 50.0);
        near(q.delay, 31.0);
        near(q.slew, 20.0);
        near(latest.adjustments[0].signed(), -12.0);

        // The rising edge of rn ends the reset and launches nothing through
        // the arc: the latest rising arrival at ff2/D is the one ff1 launches
        // from din, and the earliest arrival is the falling one of that arc.
        let earliest = path(&timing, "ff2/D", Analysis::Min);
        assert_eq!(earliest.startpoint, "ff1");
        assert_eq!(pins(earliest), ["clk", "ff1/CK", "ff1/Q", "ff2/D"]);
        // The hold time of a falling data edge is 2 + 0.1 * 14 + 0.05 * 20.
        check(earliest, 21.0, 4.4, 16.6);

        // The checks of the reset pin are as without the arc.
        check(path(&timing, "ff1/RN", Analysis::Max), 80.0, 88.0, 8.0);
        check(path(&timing, "ff1/RN", Analysis::Min), 80.0, 10.0, 70.0);

        // With rn arriving at 0 ps and a 5 ps transition, the arc is the
        // earliest way to ff2/D as well: 16 + 0.3 * 5 = 17.5 ps, before the
        // 21 ps of the clock-to-output arc, with an 11 ps transition; the
        // hold time is 2 + 0.1 * 11 + 0.05 * 20.
        let timing = analyze(
            &netlist,
            &with_rn(sequential(ClockPropagation::Ideal), 0.0, 5.0, 5.0),
        )?;
        let earliest = path(&timing, "ff2/D", Analysis::Min);
        assert_eq!(earliest.startpoint, "rn");
        assert_eq!(pins(earliest), ["rn", "ff1/RN", "ff1/Q", "ff2/D"]);
        assert_eq!(edges(earliest), [Transition::Fall; 4]);
        check(earliest, 17.5, 4.1, 13.4);
        near(earliest.points[2].slew, 11.0);

        // The back-annotation states the arc's falling delay alone.
        let ff1 = &timing.annotations.cells[0];
        assert_eq!(ff1.instance, 0);
        let clear = ff1
            .arcs
            .iter()
            .find(|arc| (arc.from, arc.to) == (2, 3))
            .expect("the arc from RN to Q");
        assert_eq!(clear.rise, MinMax::default());
        assert_eq!((clear.fall.min, clear.fall.max), (Some(17.5), Some(17.5)));
        Ok(())
    }

    #[test]
    fn a_preset_arc_carries_the_rising_edge_of_the_set_alone() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &preset_flop(Some("positive_unate"), &RISE_TABLES),
        )?;
        let netlist = design(TWO_SET_FLOPS, &library)?;

        // sn arrives at 80 ps on either edge, with a 10 ps transition rising
        // and a 50 ps one falling. Its rising edge sets Q 16 + 0.3 * 10 =
        // 19 ps later: the latest arrival at ff2/D, with a 12 ps transition
        // under the 14 ps of the clock-to-output arc, against a setup time
        // of 8 + 0.25 * 14 + 0.1 * 20.
        let constraints = with_port(sequential(ClockPropagation::Ideal), "sn", 80.0, 10.0, 50.0);
        let timing = analyze(&netlist, &constraints)?;
        let latest = path(&timing, "ff2/D", Analysis::Max);
        assert_eq!(latest.startpoint, "sn");
        assert_eq!(pins(latest), ["sn", "ff1/SN", "ff1/Q", "ff2/D"]);
        assert_eq!(edges(latest), [Transition::Rise; 4]);
        check(latest, 99.0, 86.5, -12.5);
        near(latest.points[2].delay, 19.0);
        // The slew reported at Q is the worst of its arcs', the 14 ps of the
        // clock-to-output arc.
        near(latest.points[2].slew, 14.0);
        // Were the falling edge of sn to pass, the arc would give 80 + 16 +
        // 0.3 * 50 = 111 ps at ff2/D, the worse slack: it is the rising edge
        // alone that is reported.
        assert_eq!(
            path(&timing, "ff2/D", Analysis::Max)
                .points
                .last()
                .map(|p| p.transition),
            Some(Transition::Rise)
        );

        // The falling edge of sn reaches the pin for its removal check and
        // goes no further.
        let removal = path(&timing, "ff1/SN", Analysis::Min);
        assert_eq!(pins(removal), ["sn", "ff1/SN"]);
        assert_eq!(edges(removal), [Transition::Fall; 2]);
        check(removal, 80.0, 10.0, 70.0);

        // The back-annotation states the arc's rising delay alone.
        let preset = timing.annotations.cells[0]
            .arcs
            .iter()
            .find(|arc| (arc.from, arc.to) == (2, 3))
            .expect("the arc from SN to Q");
        assert_eq!(preset.fall, MinMax::default());
        assert_eq!((preset.rise.min, preset.rise.max), (Some(19.0), Some(19.0)));
        Ok(())
    }

    #[test]
    fn the_sense_of_a_clear_arc_says_which_edges_of_its_pin_launch_it() -> R<()> {
        // rn arrives at 80 ps, with a 10 ps transition rising and a 50 ps
        // one falling, so the arc delays the rising edge 19 ps and the
        // falling one 31 ps; and at 0 ps with 5 ps and 10 ps transitions,
        // when it delays them 17.5 ps and 19 ps, both before the 21 ps of
        // the clock-to-output arc.
        let late = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let early = with_rn(sequential(ClockPropagation::Ideal), 0.0, 5.0, 10.0);
        for (sense, tables, late_edge, latest, early_edge, earliest) in [
            // The falling edge alone: a library's clear arc.
            (
                Some("positive_unate"),
                &FALL_TABLES[..],
                Transition::Fall,
                111.0,
                Transition::Fall,
                19.0,
            ),
            // The rising edge alone.
            (
                Some("negative_unate"),
                &FALL_TABLES[..],
                Transition::Rise,
                99.0,
                Transition::Rise,
                17.5,
            ),
            // Both edges: the later of the two is the falling one, the
            // earlier the rising one.
            (
                None,
                &FALL_TABLES[..],
                Transition::Fall,
                111.0,
                Transition::Rise,
                17.5,
            ),
            (
                Some("non_unate"),
                &FALL_TABLES[..],
                Transition::Fall,
                111.0,
                Transition::Rise,
                17.5,
            ),
            // With rising tables stated too, the output still only falls.
            (
                Some("positive_unate"),
                &[
                    "cell_rise",
                    "cell_fall",
                    "rise_transition",
                    "fall_transition",
                ][..],
                Transition::Fall,
                111.0,
                Transition::Fall,
                19.0,
            ),
        ] {
            let library = library_with(CONSTRAINT_TEMPLATES, &clear_flop(sense, tables))?;
            let netlist = design(TWO_RESET_FLOPS, &library)?;
            let timing = analyze(&netlist, &late)?;
            let max = path(&timing, "ff2/D", Analysis::Max);
            assert_eq!(max.startpoint, "rn", "{sense:?}");
            assert_eq!(
                edges(max),
                [late_edge, late_edge, Transition::Fall, Transition::Fall]
            );
            near(max.arrival, latest);
            assert!(
                timing.paths.iter().all(|path| {
                    path.points
                        .iter()
                        .zip(path.points.iter().skip(1))
                        .all(|(a, b)| {
                            !(a.pin == "ff1/RN"
                                && b.pin == "ff1/Q"
                                && b.transition == Transition::Rise)
                        })
                }),
                "{sense:?}: a clear arc drives Q low alone"
            );
            let timing = analyze(&netlist, &early)?;
            let min = path(&timing, "ff2/D", Analysis::Min);
            assert_eq!(min.startpoint, "rn", "{sense:?}");
            assert_eq!(
                edges(min),
                [early_edge, early_edge, Transition::Fall, Transition::Fall]
            );
            near(min.arrival, earliest);
        }
        Ok(())
    }

    #[test]
    fn a_clear_or_preset_arc_without_the_table_of_the_edge_it_drives_is_refused() -> R<()> {
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        for (timing_type, pin, tables, missing) in [
            // A clear arc stating its rising tables alone, as one written
            // for a tool that reads the sense alone might: nothing drives Q
            // low with them.
            (
                "clear",
                "RN",
                &["cell_rise", "rise_transition"][..],
                "cell_fall",
            ),
            ("clear", "RN", &["cell_fall"][..], "fall_transition"),
            (
                "clear",
                "RN",
                &["cell_rise", "fall_transition"][..],
                "cell_fall",
            ),
            (
                "preset",
                "SN",
                &["cell_fall", "fall_transition"][..],
                "cell_rise",
            ),
            ("preset", "SN", &["cell_rise"][..], "rise_transition"),
            (
                "preset",
                "SN",
                &["cell_fall", "rise_transition"][..],
                "cell_rise",
            ),
        ] {
            let cells = on_q(
                &reset_flipflop("rising", "c").replace("RN", pin),
                &async_arc(pin, timing_type, Some("positive_unate"), tables),
            );
            let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
            let netlist = design(
                &TWO_RESET_FLOPS.replace("RN(rn)", &format!("{pin}(rn)")),
                &library,
            )?;
            let refused = analyze(&netlist, &constraints)
                .expect_err("a path needs the table of the edge the arc drives");
            assert_eq!(
                refused,
                StaError::MissingTable {
                    cell: "DFF".to_owned(),
                    pin: "ff1.Q".to_owned(),
                    related_pin: pin.to_owned(),
                    table: missing,
                },
                "{timing_type} {tables:?}"
            );
            assert_eq!(
                refused.to_string(),
                format!(
                    "the arc from \"{pin}\" to \"ff1.Q\" of cell \"DFF\" has no {missing} table"
                )
            );
            // Left out of the graph, the arc is never read: the design
            // analyzes, and no path goes through it.
            let timing = analyze_with_options(&netlist, &constraints, None, &arcs_off())?;
            let latest = path(&timing, "ff2/D", Analysis::Max);
            assert_eq!(latest.startpoint, "ff1", "{timing_type} {tables:?}");
            check(latest, 28.0, 86.5, 58.5);
        }
        Ok(())
    }

    #[test]
    fn a_reset_pin_fed_from_its_own_output_is_a_loop_unless_the_arcs_are_left_out() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &format!(
                "{}{}",
                clear_flop(Some("positive_unate"), &FALL_TABLES),
                inverter()
            ),
        )?;
        // The reset of ff1 is driven by an inverter on its own output, which
        // the clear arc joins back to the output: a loop of propagation edges.
        let netlist = design(
            "module top (clk, din);\n  input clk, din;\n  wire q, n;\n  DFF ff1 (.CK(clk), .D(din), .RN(n), .Q(q));\n  INV u1 (.A(q), .ZN(n));\nendmodule\n",
            &library,
        )?;
        let mut constraints = sequential(ClockPropagation::Ideal);
        constraints.outputs.clear();
        let refused = analyze(&netlist, &constraints)
            .expect_err("the clear arc closes a loop through the inverter");
        assert_eq!(
            refused,
            StaError::Graph(GraphError::Loop {
                cycle: ["ff1.RN", "ff1.Q", "u1.A", "u1.ZN"]
                    .map(String::from)
                    .to_vec(),
            })
        );
        assert_eq!(
            refused.to_string(),
            "loop in the timing graph -> ff1.RN -> ff1.Q -> u1.A -> u1.ZN -> ff1.RN"
        );

        // Without the arc the netlist is a register whose reset is driven
        // from its output through logic: the reset pin is reached from the
        // register, and timed for its recovery and removal checks alone.
        let timing = analyze_with_options(&netlist, &constraints, None, &arcs_off())?;
        assert_eq!(
            summary(&timing),
            [
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff1/RN", Analysis::Min),
                ("ff1/RN", Analysis::Max)
            ]
        );
        let recovery = path(&timing, "ff1/RN", Analysis::Max);
        assert_eq!(recovery.startpoint, "ff1");
        assert_eq!(
            pins(recovery),
            ["clk", "ff1/CK", "ff1/Q", "u1/A", "u1/ZN", "ff1/RN"]
        );
        assert_eq!(
            edges(recovery),
            [
                Transition::Rise,
                Transition::Rise,
                Transition::Fall,
                Transition::Fall,
                Transition::Rise,
                Transition::Rise
            ]
        );
        // Q falls at 15 + 0.3 * 20 = 21 ps and the inverter rises 20 + 0.4 *
        // 14 = 25.6 ps later; the recovery time is 9 + 0.2 * 12.8 + 0.05 * 20.
        check(recovery, 46.6, 100.0 - 12.56, 40.84);
        Ok(())
    }

    #[test]
    fn with_the_arcs_left_out_no_path_goes_through_them() -> R<()> {
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let with = library_with(
            CONSTRAINT_TEMPLATES,
            &clear_flop(Some("positive_unate"), &FALL_TABLES),
        )?;
        let without = library_with(CONSTRAINT_TEMPLATES, &reset_flipflop("rising", "c"))?;
        let (with, without) = (
            design(TWO_RESET_FLOPS, &with)?,
            design(TWO_RESET_FLOPS, &without)?,
        );

        // The analysis without the arcs is the analysis of the library that
        // states none, on every path, pin slack and slew.
        let off = analyze_with_options(&with, &constraints, None, &arcs_off())?;
        assert_eq!(off, analyze(&without, &constraints)?);
        assert_eq!(path(&off, "ff2/D", Analysis::Max).startpoint, "ff1");

        // With them, the reset path is the latest one at the second register.
        let on = analyze(&with, &constraints)?;
        assert_eq!(path(&on, "ff2/D", Analysis::Max).startpoint, "rn");
        near(on.worst_negative_slack(), -23.0);
        // The pin slacks: ff1/RN states the lesser of its checks and the
        // paths through it, and ff1/Q is on the reset path.
        let slack = |timing: &TimingResult, pin: &str, analysis| {
            timing
                .slacks
                .iter()
                .find(|s| s.pin == pin && s.analysis == analysis)
                .map(|s| s.slack)
        };
        assert_eq!(slack(&on, "ff1/Q", Analysis::Max), Some(-23.0));
        assert_eq!(slack(&on, "ff1/RN", Analysis::Max), Some(-23.0));
        assert_eq!(slack(&off, "ff1/Q", Analysis::Max), Some(58.5));
        assert_eq!(slack(&off, "ff1/RN", Analysis::Max), Some(8.0));
        Ok(())
    }

    #[test]
    fn the_exceptions_match_a_path_through_a_clear_arc_by_its_pins() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &clear_flop(Some("positive_unate"), &FALL_TABLES),
        )?;
        let netlist = design(TWO_RESET_FLOPS, &library)?;
        let mut constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);

        // A false path from the port, or through the reset pin, takes the
        // reset path away and leaves the register path behind it.
        for command in [
            "set_false_path -from [get_ports rn]",
            "set_false_path -through [get_pins ff1/RN]",
            "set_false_path -fall_to [get_pins ff2/D]",
        ] {
            exceptions(&mut constraints, &netlist, &library, command)?;
            let timing = analyze(&netlist, &constraints)?;
            assert!(timing.unmatched.is_empty(), "{command}");
            let latest = path(&timing, "ff2/D", Analysis::Max);
            assert_eq!(latest.startpoint, "ff1", "{command}");
            check(latest, 28.0, 86.5, 58.5);
        }
        // A multicycle path of two on the second register gives the reset
        // path a period more; a false path on the recovery check alone does
        // not touch it; a bound from the port replaces the capture edge.
        for (command, required, slack) in [
            (
                "set_multicycle_path 2 -setup -to [get_pins ff2/D]",
                188.0,
                77.0,
            ),
            ("set_false_path -to [get_pins ff1/RN]", 88.0, -23.0),
            (
                "set_max_delay 50 -from [get_ports rn] -to [get_pins ff2/D]",
                38.0,
                -73.0,
            ),
        ] {
            exceptions(&mut constraints, &netlist, &library, command)?;
            let timing = analyze(&netlist, &constraints)?;
            let latest = path(&timing, "ff2/D", Analysis::Max);
            assert_eq!(latest.startpoint, "rn", "{command}");
            check(latest, 111.0, required, slack);
        }
        Ok(())
    }

    #[test]
    fn a_recovery_or_removal_check_without_a_clock_is_refused() -> R<()> {
        for kind in ["recovery_rising", "removal_rising"] {
            let cells = format!(
                "  cell (DFF) {{\n    pin (CK) {{ direction : input; capacitance : 1.5; }}\n    pin (RN) {{\n      direction : input;\n      timing () {{ related_pin : \"CK\"; timing_type : {kind}; {} }}\n    }}\n  }}\n",
                constraint_table("c", "rise_constraint", 9.0, 0.2, 0.05)
            );
            let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
            let src =
                "module top (ck, rn);\n  input ck, rn;\n  DFF ff1 (.CK(ck), .RN(rn));\nendmodule\n";
            let netlist = design(src, &library)?;
            let refused = StaError::NoCaptureClock {
                pin: "ff1.RN".to_owned(),
                clock_pin: "ff1.CK".to_owned(),
            };
            // ck is an ordinary constrained input: its arrival reaches the
            // clock pin as data, which no check captures on.
            for inputs in [&["ck", "rn"][..], &["rn"][..], &["ck"][..]] {
                assert_eq!(
                    analyze(&netlist, &constrained(inputs, &[])),
                    Err(refused.clone()),
                    "{kind}, inputs {inputs:?}"
                );
            }
            assert_eq!(
                refused.to_string(),
                "no clock reaches \"ff1.CK\", the clock pin of the check at \"ff1.RN\""
            );
        }
        Ok(())
    }

    #[test]
    fn the_worst_of_setup_hold_recovery_and_removal_is_reported_per_analysis() -> R<()> {
        // D carries a recovery and a removal check beside its setup and hold
        // checks, with a table for each of its edges. With `base` of 30 ps
        // they are the tighter checks of D under either analysis; with 1 ps
        // the setup and the hold check are.
        let timed = |base: f64| -> R<TimingResult> {
            let (rise, fall) = ("rise_constraint", "fall_constraint");
            let (a, b) = (base, base - 5.0);
            let groups = format!(
                "      timing () {{\n        related_pin : \"CK\"; timing_type : recovery_rising;\n        {}\n        {}\n      }}\n      timing () {{\n        related_pin : \"CK\"; timing_type : removal_rising;\n        {}\n        {}\n      }}\n",
                constraint_table("c", fall, a, 0.2, 0.05),
                constraint_table("c", rise, a, 0.2, 0.05),
                constraint_table("c", rise, b, 0.1, 0.05),
                constraint_table("c", fall, b, 0.1, 0.05),
            );
            let cells = with_reset(
                &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
                "",
                &groups,
            );
            let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
            let netlist = design(ONE_FLOP, &library)?;
            Ok(analyze(&netlist, &sequential(ClockPropagation::Ideal))?)
        };

        let tight = timed(30.0)?;
        assert_eq!(
            summary(&tight),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max)
            ]
        );
        // The data is at 10 ps with a 10 ps transition, the clock at 0 ps
        // with 20 ps: 30 + 0.2 * 10 + 0.05 * 20 = 33 ps of recovery time
        // come off the edge a period later, and 30 - 5 + 0.1 * 10 + 1 = 27
        // ps of removal time add to the edge itself.
        let recovery = path(&tight, "ff1/D", Analysis::Max);
        check(recovery, 10.0, 67.0, 57.0);
        adjusted(recovery, Adjustment::Recovery(0.0), -33.0);
        let removal = path(&tight, "ff1/D", Analysis::Min);
        check(removal, 10.0, 27.0, -17.0);
        adjusted(removal, Adjustment::Removal(0.0), 27.0);

        let loose = timed(1.0)?;
        let setup = path(&loose, "ff1/D", Analysis::Max);
        check(setup, 10.0, 87.5, 77.5);
        adjusted(setup, Adjustment::Setup(0.0), -12.5);
        let hold = path(&loose, "ff1/D", Analysis::Min);
        check(hold, 10.0, 5.0, 5.0);
        adjusted(hold, Adjustment::Hold(0.0), 5.0);
        Ok(())
    }

    #[test]
    fn a_recovery_check_captures_the_earliest_clock_and_a_removal_check_the_latest() -> R<()> {
        let cells = format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")],
            ),
            reset_flipflop("rising", "c")
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(BUFFERED_RESET_FLOP, &library)?;
        let mut constraints = with_rn(sequential(ClockPropagation::Propagated), 40.0, 10.0, 10.0);
        constraints.wire_caps.insert("c1".to_owned(), 1.0);
        constraints
            .inputs
            .get_mut("clk")
            .expect("the source port of the clock")
            .reference = InputReference::Unclocked {
            min: 0.0,
            max: 20.0,
        };
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff1/RN", Analysis::Min),
                ("ff1/RN", Analysis::Max)
            ]
        );

        // The buffer delays the clock by 28 ps, to a 14 ps transition. The
        // reset ends at 40 ps, and is recovered against the earliest clock,
        // at 28 ps a period later.
        let recovery = path(&timing, "ff1/RN", Analysis::Max);
        check(recovery, 40.0, 116.3, 76.3);
        near(recovery.capture, 128.0);
        adjusted(recovery, Adjustment::Recovery(0.0), -11.7);
        assert_eq!(
            capture(recovery),
            [
                ("clk", 100.0),
                ("ckbuf/A", 100.0),
                ("ckbuf/ZN", 128.0),
                ("ff1/CK", 128.0)
            ]
        );

        // The reset begins at 40 ps too, and is removed against the latest
        // clock, at 48 ps: the check fails.
        let removal = path(&timing, "ff1/RN", Analysis::Min);
        check(removal, 40.0, 53.7, -13.7);
        adjusted(removal, Adjustment::Removal(0.0), 5.7);
        assert_eq!(
            capture(removal),
            [
                ("clk", 20.0),
                ("ckbuf/A", 20.0),
                ("ckbuf/ZN", 48.0),
                ("ff1/CK", 48.0)
            ]
        );

        check(path(&timing, "ff1/D", Analysis::Max), 10.0, 116.1, 106.1);
        check(path(&timing, "ff1/D", Analysis::Min), 10.0, 52.7, -42.7);
        check(path(&timing, "dout", Analysis::Max), 73.6, 95.0, 21.4);
        check(path(&timing, "dout", Analysis::Min), 47.2, -1.0, 48.2);

        for path in &timing.paths {
            let required = path.capture
                + path
                    .adjustments
                    .iter()
                    .map(|adjustment| adjustment.signed())
                    .sum::<f64>();
            near(path.required, required);
            near(path.slack, path.analysis.slack(path.arrival, path.required));
            if let Some(last) = path.capture_points.last() {
                near(last.arrival, path.capture);
            }
        }
        near(timing.worst_negative_slack(), -42.7);
        near(timing.total_negative_slack(), -56.4);
        Ok(())
    }

    #[test]
    fn constraints_naming_what_the_design_lacks_are_refused() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, y);\n  input a;\n  output y;\n  INV u1 (.A(a), .ZN(y));\nendmodule\n";
        let netlist = design(src, &library)?;
        let refused = |constraints: &TimingConstraints| {
            analyze(&netlist, constraints).expect_err("a constraint names nothing")
        };

        assert_eq!(
            refused(&constrained(&["nope"], &["y"])),
            StaError::UnknownInputPort {
                port: "nope".to_owned()
            }
        );
        assert_eq!(
            refused(&constrained(&["y"], &["y"])),
            StaError::UnknownInputPort {
                port: "y".to_owned()
            },
            "an output port does not launch paths"
        );
        assert_eq!(
            refused(&constrained(&["a"], &["nope"])),
            StaError::UnknownOutputPort {
                port: "nope".to_owned()
            }
        );
        assert_eq!(
            refused(&constrained(&["a"], &["a"])),
            StaError::UnknownOutputPort {
                port: "a".to_owned()
            },
            "an input port is not checked"
        );
        for (inputs, port) in [(&["a"][..], "a"), (&[][..], "y")] {
            let mut constraints = constrained(inputs, &["y"]);
            constraints.clocks.clear();
            let error = refused(&constraints);
            assert_eq!(
                error,
                StaError::UnknownClock {
                    port: port.to_owned(),
                    clock: "vclk".to_owned()
                }
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "the constraint of port {port:?} names clock \"vclk\", which is not defined"
                )
            );
        }
        let mut constraints = constrained(&["a"], &["y"]);
        constraints.wire_caps.insert("nope".to_owned(), 1.0);
        assert_eq!(
            refused(&constraints),
            StaError::UnknownNet {
                net: "nope".to_owned()
            }
        );
        Ok(())
    }

    #[test]
    fn nonfinite_clock_margins_and_latencies_are_refused_before_timing() -> R<()> {
        let cells = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "s");
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(ONE_FLOP, &library)?;
        let refused = |field: fn(&mut Clock) -> &mut f64, value, what: &str| {
            let mut constraints = sequential(ClockPropagation::Propagated);
            let clock = constraints.clocks.get_mut("clk").unwrap();
            *field(clock) = value;
            assert_eq!(
                analyze(&netlist, &constraints).unwrap_err(),
                StaError::NonFinite {
                    what: what.to_owned()
                },
            );
        };
        refused(
            |c| &mut c.uncertainty.setup,
            f64::NAN,
            "max uncertainty of clock \"clk\"",
        );
        refused(
            |c| &mut c.uncertainty.hold,
            f64::NEG_INFINITY,
            "min uncertainty of clock \"clk\"",
        );
        refused(
            |c| &mut c.latency.source.min.fall,
            f64::INFINITY,
            "min fall source latency of clock \"clk\"",
        );
        // Even an ideal-network constraint superseded by propagation is validated.
        refused(
            |c| &mut c.latency.network.max.rise,
            f64::NAN,
            "max rise network latency of clock \"clk\"",
        );
        refused(
            |c| &mut c.port_uncertainty.entry("clk".into()).or_default().setup,
            f64::INFINITY,
            "max uncertainty of port \"clk\" of clock \"clk\"",
        );
        refused(
            |c| &mut c.port_uncertainty.entry("clk".into()).or_default().hold,
            f64::NAN,
            "min uncertainty of port \"clk\" of clock \"clk\"",
        );
        Ok(())
    }

    #[test]
    fn default_clock_has_the_virtual_clock_waveform() {
        let clock = Clock::default();
        assert_eq!(clock.period, 100.0);
        assert_eq!(clock.waveform, [0.0, 50.0]);
        assert!(clock.sources.is_empty());
        assert_eq!(clock.propagation, ClockPropagation::Ideal);
    }

    #[test]
    fn a_clock_without_edges_and_a_number_that_is_not_finite_are_refused() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, y);\n  input a;\n  output y;\n  INV u1 (.A(a), .ZN(y));\nendmodule\n";
        let netlist = design(src, &library)?;
        let refused = |constraints: &TimingConstraints| {
            analyze(&netlist, constraints).expect_err("a constraint states no number")
        };

        let mut constraints = constrained(&["a"], &["y"]);
        vclk(&mut constraints).period = f64::NAN;
        let error = refused(&constraints);
        assert_eq!(
            error,
            StaError::NonFinite {
                what: "period of clock \"vclk\"".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "period of clock \"vclk\" is not a finite number"
        );

        let mut constraints = constrained(&["a"], &["y"]);
        vclk(&mut constraints).waveform[1] = f64::INFINITY;
        assert_eq!(
            refused(&constraints),
            StaError::NonFinite {
                what: "edge 1 of clock \"vclk\"".to_owned()
            }
        );

        let mut constraints = constrained(&["a"], &["y"]);
        vclk(&mut constraints).waveform.clear();
        let error = refused(&constraints);
        assert_eq!(
            error,
            StaError::NoEdges {
                clock: "vclk".to_owned()
            }
        );
        assert_eq!(error.to_string(), "clock \"vclk\" states no edges");

        let mut constraints = constrained(&["a"], &["y"]);
        constraints
            .inputs
            .get_mut("a")
            .expect("the input")
            .reference = InputReference::Unclocked {
            min: f64::NEG_INFINITY,
            max: 10.0,
        };
        assert_eq!(
            refused(&constraints),
            StaError::NonFinite {
                what: "arrival_min of input port \"a\"".to_owned()
            }
        );

        let mut constraints = constrained(&["a"], &["y"]);
        constraints
            .outputs
            .get_mut("y")
            .expect("the output")
            .pin_load = f64::NAN;
        assert_eq!(
            refused(&constraints),
            StaError::NonFinite {
                what: "pin_load of output port \"y\"".to_owned()
            }
        );
        Ok(())
    }

    #[test]
    fn only_constrained_ports_launch_and_end_paths() -> R<()> {
        let library = library(&inverter())?;
        let parallel = "module top (a, b, x, y);\n  input a, b;\n  output x, y;\n  INV u1 (.A(a), .ZN(x));\n  INV u2 (.A(b), .ZN(y));\nendmodule\n";
        let netlist = design(parallel, &library)?;
        let timing = analyze(&netlist, &constrained(&["a"], &["x", "y"]))?;
        assert_eq!(
            timing.paths.len(),
            2,
            "nothing launches at b, so y has no path"
        );
        assert!(timing.paths.iter().all(|path| path.endpoint == "x"));

        let chain = "module top (a, x, y);\n  input a;\n  output x, y;\n  INV u1 (.A(a), .ZN(x));\n  INV u2 (.A(x), .ZN(y));\nendmodule\n";
        let netlist = design(chain, &library)?;
        let mut constraints = constrained(&["a"], &["x", "y"]);
        constraints.outputs.get_mut("x").expect("the output").delays =
            vec![IoDelay::both("vclk".into(), 1.0, 90.0)];
        constraints.outputs.get_mut("y").expect("the output").delays =
            vec![IoDelay::both("vclk".into(), 1.0, 100.0)];
        let timing = analyze(&netlist, &constraints)?;

        let summary: Vec<(&str, Analysis)> = timing
            .paths
            .iter()
            .map(|path| (path.endpoint.as_str(), path.analysis))
            .collect();
        assert_eq!(
            summary,
            [
                ("x", Analysis::Min),
                ("x", Analysis::Max),
                ("y", Analysis::Min),
                ("y", Analysis::Max)
            ]
        );
        let path = |endpoint: &str, analysis: Analysis| {
            timing
                .paths
                .iter()
                .find(|path| path.endpoint == endpoint && path.analysis == analysis)
                .expect("the path")
        };
        check(path("x", Analysis::Min), 28.0, -1.0, 29.0);
        check(path("x", Analysis::Max), 34.0, 10.0, -24.0);
        check(path("y", Analysis::Min), 52.6, -1.0, 53.6);
        check(path("y", Analysis::Max), 52.8, 0.0, -52.8);
        near(timing.worst_negative_slack(), -52.8);
        near(timing.total_negative_slack(), -76.8);
        Ok(())
    }

    #[test]
    fn a_propagated_clock_delays_the_launch_and_the_capture_of_a_register() -> R<()> {
        let cells = format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")],
            ),
            flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(PIPELINE, &library)?;
        let mut constraints = sequential(ClockPropagation::Propagated);
        constraints.wire_caps.insert("c1".to_owned(), 1.0);
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff2/D", Analysis::Min),
                ("ff2/D", Analysis::Max)
            ]
        );

        // The buffer delays the clock by 20 + 0.4 * 20 = 28 ps, to a 14 ps
        // transition.
        let setup = path(&timing, "ff2/D", Analysis::Max);
        check(setup, 53.6, 115.4, 61.8);
        assert_eq!(
            (setup.startpoint.as_str(), setup.clock.as_str()),
            ("ff1", "clk")
        );
        near(setup.capture, 128.0);
        adjusted(setup, Adjustment::Setup(0.0), -12.6);
        assert_eq!(
            pins(setup),
            ["clk", "ckbuf/A", "ckbuf/ZN", "ff1/CK", "ff1/Q", "ff2/D"]
        );
        assert_eq!(
            capture(setup),
            [
                ("clk", 100.0),
                ("ckbuf/A", 100.0),
                ("ckbuf/ZN", 128.0),
                ("ff2/CK", 128.0)
            ]
        );
        near(setup.capture_points[2].delay, 28.0);

        // The earliest data is the falling edge, 28 + 15 + 0.3 * 14 = 47.2 ps.
        let hold = path(&timing, "ff2/D", Analysis::Min);
        check(hold, 47.2, 31.98, 15.22);
        near(hold.capture, 28.0);
        adjusted(hold, Adjustment::Hold(0.0), 3.98);
        assert_eq!(
            hold.points.last().map(|point| point.transition),
            Some(Transition::Fall)
        );

        check(path(&timing, "ff1/D", Analysis::Max), 10.0, 116.1, 106.1);
        // Data at 10 ps against a hold time: the rising edge fails by 22.7 ps.
        check(path(&timing, "ff1/D", Analysis::Min), 10.0, 32.7, -22.7);
        let to_output = path(&timing, "dout", Analysis::Max);
        check(to_output, 53.6, 95.0, 41.4);
        check(path(&timing, "dout", Analysis::Min), 47.2, -1.0, 48.2);
        assert_eq!(to_output.startpoint, "ff2");
        assert!(to_output.capture_points.is_empty());
        adjusted(to_output, Adjustment::OutputDelay(0.0), -5.0);
        assert_eq!(
            (
                to_output.capture,
                path(&timing, "dout", Analysis::Min).capture
            ),
            (100.0, 0.0)
        );

        for path in &timing.paths {
            let required = path.capture
                + path
                    .adjustments
                    .iter()
                    .map(|adjustment| adjustment.signed())
                    .sum::<f64>();
            near(path.required, required);
            near(path.slack, path.analysis.slack(path.arrival, path.required));
        }
        near(timing.worst_negative_slack(), -22.7);
        near(timing.total_negative_slack(), -22.7);
        Ok(())
    }

    #[test]
    fn a_setup_check_captures_the_earliest_clock_and_a_hold_check_the_latest() -> R<()> {
        let cells = format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")],
            ),
            flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(PIPELINE, &library)?;
        let mut constraints = sequential(ClockPropagation::Propagated);
        constraints.wire_caps.insert("c1".to_owned(), 1.0);
        constraints
            .inputs
            .get_mut("clk")
            .expect("the source port of the clock")
            .reference = InputReference::Unclocked {
            min: 0.0,
            max: 20.0,
        };
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff2/D", Analysis::Min),
                ("ff2/D", Analysis::Max)
            ]
        );

        // The latest data launches from the clock at 20 + 28 = 48 ps, and is
        // captured by the earliest clock, at 28 ps a period later.
        let setup = path(&timing, "ff2/D", Analysis::Max);
        check(setup, 73.6, 135.4, 61.8);
        assert_eq!(
            (setup.points[0].arrival, setup.points[3].arrival),
            (20.0, 48.0)
        );
        near(setup.capture, 128.0);
        // The 20 ps the clock's source port moves by between the two
        // analyses is paid on the launch and on the capture alike: it is
        // given back at the check between the two registers.
        assert_eq!(
            setup.adjustments,
            [
                Adjustment::SetupReconvergence(20.0),
                Adjustment::Setup(12.6)
            ]
        );
        assert_eq!(
            capture(setup),
            [
                ("clk", 100.0),
                ("ckbuf/A", 100.0),
                ("ckbuf/ZN", 128.0),
                ("ff2/CK", 128.0)
            ]
        );

        // The earliest data launches from the clock at 28 ps, and is captured
        // by the latest clock, at 48 ps: the hold check fails.
        let hold = path(&timing, "ff2/D", Analysis::Min);
        check(hold, 47.2, 31.98, 15.22);
        assert_eq!(
            (hold.points[0].arrival, hold.points[3].arrival),
            (0.0, 28.0)
        );
        near(hold.capture, 48.0);
        let term = |path: &Path, index: usize, kind: Adjustment, value: f64| {
            let adjustment = &path.adjustments[index];
            assert_eq!(
                std::mem::discriminant(adjustment),
                std::mem::discriminant(&kind)
            );
            near(adjustment.signed(), value);
        };
        assert_eq!(hold.adjustments.len(), 2);
        term(hold, 0, Adjustment::HoldReconvergence(0.0), -20.0);
        term(hold, 1, Adjustment::Hold(0.0), 3.98);
        assert_eq!(
            capture(hold),
            [
                ("clk", 20.0),
                ("ckbuf/A", 20.0),
                ("ckbuf/ZN", 48.0),
                ("ff2/CK", 48.0)
            ]
        );

        check(path(&timing, "ff1/D", Analysis::Max), 10.0, 116.1, 106.1);
        check(path(&timing, "ff1/D", Analysis::Min), 10.0, 52.7, -42.7);
        // An output port keeps the capture edge of its own analysis.
        let to_output = path(&timing, "dout", Analysis::Max);
        check(to_output, 73.6, 95.0, 21.4);
        // The input and the output path have a clock network on one side
        // alone, and the check is not given back without the option.
        assert_eq!(to_output.adjustments, [Adjustment::OutputDelay(5.0)]);
        check(path(&timing, "dout", Analysis::Min), 47.2, -1.0, 48.2);
        assert_eq!(
            (
                to_output.capture,
                path(&timing, "dout", Analysis::Min).capture
            ),
            (100.0, 0.0)
        );

        for path in &timing.paths {
            let required = path.capture
                + path
                    .adjustments
                    .iter()
                    .map(|adjustment| adjustment.signed())
                    .sum::<f64>();
            near(path.required, required);
            near(path.slack, path.analysis.slack(path.arrival, path.required));
            if let Some(last) = path.capture_points.last() {
                near(last.arrival, path.capture);
            }
        }
        // With the credit the hold check between the registers passes.
        near(timing.worst_negative_slack(), -42.7);
        near(timing.total_negative_slack(), -42.7);

        // Without the option nothing is given back: the check pays the
        // move of the clock's source twice over, as before.
        let uncredited = analyze_with_options(
            &netlist,
            &constraints,
            None,
            &AnalysisOptions {
                clock_reconvergence: false,
                ..AnalysisOptions::default()
            },
        )?;
        let setup = path(&uncredited, "ff2/D", Analysis::Max);
        check(setup, 73.6, 115.4, 41.8);
        adjusted(setup, Adjustment::Setup(0.0), -12.6);
        let hold = path(&uncredited, "ff2/D", Analysis::Min);
        check(hold, 47.2, 51.98, -4.78);
        adjusted(hold, Adjustment::Hold(0.0), 3.98);
        near(uncredited.worst_negative_slack(), -42.7);
        near(uncredited.total_negative_slack(), -47.48);
        Ok(())
    }

    #[test]
    fn a_clock_pin_can_launch_data_and_pass_on_a_timed_clock() -> R<()> {
        let cells = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c").replacen(
            "    pin (Q) {",
            r#"    pin (CKOUT) {
              direction : output;
              timing () {
                related_pin : "CK"; timing_sense : positive_unate;
                cell_rise (t) { values ("20, 20"); }
                cell_fall (t) { values ("20, 20"); }
                rise_transition (t) { values ("10, 10"); }
                fall_transition (t) { values ("10, 10"); }
              }
            }
            pin (Q) {"#,
            1,
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(
            "module top (clk, din, dout, clock_out);
                input clk, din;
                output dout, clock_out;
                DFF ff1 (.CK(clk), .D(din), .Q(dout), .CKOUT(clock_out));
            endmodule",
            &library,
        )?;
        let mut constraints = sequential(ClockPropagation::Propagated);
        let output = constraints.outputs.get_mut("dout").unwrap();
        let clock_out = output.clone();
        output.delays = vec![IoDelay::both("clk".into(), 1.0, 90.0)];
        constraints
            .outputs
            .insert("clock_out".to_owned(), clock_out);
        let timing = analyze(&netlist, &constraints)?;
        let clock_path = path(&timing, "clock_out", Analysis::Max);
        let data_path = path(&timing, "dout", Analysis::Max);
        assert!(clock_path.slack > data_path.slack);
        let slack = |pin| {
            timing
                .slacks
                .iter()
                .find(|slack| slack.pin == pin && slack.analysis == Analysis::Max)
                .unwrap()
                .slack
        };
        near(slack("clk"), clock_path.slack);
        near(slack("ff1/CK"), data_path.slack);
        near(slack("ff1/CKOUT"), clock_path.slack);
        Ok(())
    }

    #[test]
    fn an_ideal_clock_reaches_every_register_as_stated() -> R<()> {
        let cells = format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")],
            ),
            flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(
            "module top (input clk, input din, output dout, output c1);
                wire q;
                BUF ckbuf (.A(clk), .ZN(c1));
                DFF ff1 (.CK(c1), .D(din), .Q(q));
                DFF ff2 (.CK(c1), .D(q), .Q(dout));
            endmodule",
            &library,
        )?;
        let mut constraints = sequential(ClockPropagation::Ideal);
        constraints
            .outputs
            .insert("c1".to_owned(), constraints.outputs["dout"].clone());
        let wire = crate::spef::parse(
            r#"*SPEF "IEEE 1481-1999"
*DESIGN "top"
*DIVIDER /
*DELIMITER :
*BUS_DELIMITER [ ]
*T_UNIT 1 PS
*C_UNIT 1 FF
*R_UNIT 1 KOHM
*L_UNIT 1 HENRY
*D_NET clk 3
*CONN
*P clk I
*I ckbuf:A I
*CAP
1 ckbuf:A 3
*RES
1 clk ckbuf:A 1
*END
"#,
        )?;
        let timing = analyze_with_spef(&netlist, &constraints, &wire)?;

        // At the timed output the falling edge starts at 50 ps, spends
        // 5 ps on the wire (1 kohm into 3 + 2 fF), and 21 ps in the buffer.
        let output = path(&timing, "c1", Analysis::Max);
        check(output, 76.0, 95.0, 19.0);
        near(output.points[1].delay, 5.0);
        near(output.points.last().unwrap().slew, 14.0);
        check(path(&timing, "c1", Analysis::Min), 33.0, -1.0, 34.0);
        for analysis in ANALYSES {
            let source_slack = timing
                .slacks
                .iter()
                .find(|slack| slack.pin == "clk" && slack.analysis == analysis)
                .expect("the output is timed through the clock port");
            near(source_slack.slack, path(&timing, "c1", analysis).slack);
        }

        // Every pin of the clock network sees the edge at 0 ps, with the
        // 20 ps transition of the port.
        let setup = path(&timing, "ff2/D", Analysis::Max);
        let network: Vec<(&str, f64, f64, f64)> = setup.points[..4]
            .iter()
            .map(|point| (point.pin.as_str(), point.arrival, point.delay, point.slew))
            .collect();
        assert_eq!(
            network,
            [
                ("clk", 0.0, 0.0, 20.0),
                ("ckbuf/A", 0.0, 0.0, 20.0),
                ("ckbuf/ZN", 0.0, 0.0, 20.0),
                ("ff1/CK", 0.0, 0.0, 20.0)
            ]
        );
        // 20 + 0.4 * 20 = 28 ps after the edge, against 100 - (8 + 0.25 * 14
        // + 0.1 * 20).
        check(setup, 28.0, 86.5, 58.5);
        assert_eq!(
            capture(setup),
            [
                ("clk", 100.0),
                ("ckbuf/A", 100.0),
                ("ckbuf/ZN", 100.0),
                ("ff2/CK", 100.0)
            ]
        );
        let hold = path(&timing, "ff2/D", Analysis::Min);
        check(hold, 21.0, 4.4, 16.6);
        near(hold.capture, 0.0);
        adjusted(hold, Adjustment::Hold(0.0), 4.4);
        Ok(())
    }

    #[test]
    fn a_falling_edge_register_is_timed_against_the_falling_clock_edge() -> R<()> {
        let cells = flipflop("DFF", "falling_edge", "setup_falling", "hold_falling", "s");
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(ONE_FLOP, &library)?;
        let timing = analyze(&netlist, &sequential(ClockPropagation::Ideal))?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max)
            ]
        );

        // The falling edge at 50 ps launches the output: 50 + 20 + 0.4 * 20.
        let to_output = path(&timing, "dout", Analysis::Max);
        check(to_output, 78.0, 95.0, 17.0);
        assert_eq!(
            edges(to_output),
            [
                Transition::Fall,
                Transition::Fall,
                Transition::Rise,
                Transition::Rise
            ]
        );
        assert_eq!(to_output.points[0].arrival, 50.0);
        check(path(&timing, "dout", Analysis::Min), 71.0, -1.0, 72.0);

        // Data launched at zero must meet the falling edge at 50 ps. The
        // rising data edge needs 8 + 0.25 * 10 + 0.1 * 20 = 12.5 ps of setup.
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 10.0, 37.5, 27.5);
        assert_eq!(capture(setup), [("clk", 50.0), ("ff1/CK", 50.0)]);
        assert_eq!(setup.capture_points[1].transition, Transition::Fall);
        adjusted(setup, Adjustment::Setup(0.0), -12.5);
        // Data launched at 100 ps can first disturb the capture at 50 ps.
        let hold = path(&timing, "ff1/D", Analysis::Min);
        check(hold, 110.0, 55.0, 55.0);
        assert_eq!(capture(hold), [("clk", 50.0), ("ff1/CK", 50.0)]);
        adjusted(hold, Adjustment::Hold(0.0), 5.0);
        check_pin_slacks(&timing, hold, "din");
        check_pin_slacks(&timing, setup, "din");
        Ok(())
    }

    /// The latency qualifies the edge of the clock's source: a falling-edge
    /// register pays the falling latency, an ideal network latency at its
    /// clock pin, and a propagated clock times its network in its place.
    #[test]
    fn a_falling_edge_register_pays_the_falling_source_latency() -> R<()> {
        let cells = flipflop("DFF", "falling_edge", "setup_falling", "hold_falling", "s");
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(ONE_FLOP, &library)?;
        let latency = |propagation, latency: ClockLatency| {
            let mut constraints = sequential(propagation);
            constraints.clocks.get_mut("clk").unwrap().latency = latency;
            analyze(&netlist, &constraints)
        };
        let source = |rise, fall| Latency {
            min: RiseFall { rise, fall },
            max: RiseFall { rise, fall },
        };
        let both = Latency {
            min: RiseFall {
                rise: 2.0,
                fall: 2.0,
            },
            max: RiseFall {
                rise: 2.0,
                fall: 2.0,
            },
        };

        // 7 ps on the rising edge and 3 ps on the falling one: the register
        // triggers on the falling edge at 50 ps, which moves to 53 ps, and
        // the data launched there moves with it. The output delay counts
        // from the rising edge, which moves to 107 ps.
        let timing = latency(
            ClockPropagation::Ideal,
            ClockLatency {
                source: source(7.0, 3.0),
                network: Latency::default(),
            },
        )?;
        let to_output = path(&timing, "dout", Analysis::Max);
        check(to_output, 81.0, 107.0 - 5.0, 21.0);
        assert_eq!(to_output.points[0].arrival, 53.0);
        // The input delay counts from the rising edge too: din arrives at
        // 7 + 10 ps, and the capture at 53 ps needs 12.5 ps of setup.
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 17.0, 40.5, 23.5);
        assert_eq!(capture(setup), [("clk", 53.0), ("ff1/CK", 53.0)]);
        let hold = path(&timing, "ff1/D", Analysis::Min);
        check(hold, 117.0, 58.0, 59.0);

        // An ideal network latency is paid at the clock pin, and by the
        // input delay that counts from the clock.
        let timing = latency(
            ClockPropagation::Ideal,
            ClockLatency {
                source: Latency::default(),
                network: both,
            },
        )?;
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 12.0, 52.0 - 12.5, 27.5);
        assert_eq!(capture(setup), [("clk", 50.0), ("ff1/CK", 52.0)]);
        assert_eq!(setup.capture_points[1].delay, 2.0);
        // Under propagation the network is timed, and a register on the
        // clock port alone sees no latency: the network latency is dropped.
        let timing = latency(
            ClockPropagation::Propagated,
            ClockLatency {
                source: Latency::default(),
                network: both,
            },
        )?;
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 10.0, 37.5, 27.5);
        assert_eq!(capture(setup), [("clk", 50.0), ("ff1/CK", 50.0)]);
        // The source latency is kept under propagation.
        let timing = latency(
            ClockPropagation::Propagated,
            ClockLatency {
                source: source(7.0, 3.0),
                network: both,
            },
        )?;
        assert_eq!(
            capture(path(&timing, "ff1/D", Analysis::Max)),
            [("clk", 53.0), ("ff1/CK", 53.0)]
        );
        Ok(())
    }

    #[test]
    fn a_check_needs_its_tables_over_the_clock_and_data_transitions() -> R<()> {
        let timed = |cells: &str| -> R<Result<TimingResult, StaError>> {
            let library = library_with(CONSTRAINT_TEMPLATES, cells)?;
            let netlist = design(ONE_FLOP, &library)?;
            Ok(analyze(&netlist, &sequential(ClockPropagation::Ideal)))
        };

        // Over the data transition alone, the clock transition drops out.
        let timing = timed(&flipflop(
            "DFF",
            "rising_edge",
            "setup_rising",
            "hold_rising",
            "d",
        ))??;
        check(path(&timing, "ff1/D", Analysis::Max), 10.0, 89.5, 79.5);
        check(path(&timing, "ff1/D", Analysis::Min), 10.0, 4.0, 6.0);

        // A table over anything else is not read.
        let error = timed(&flipflop(
            "DFF",
            "rising_edge",
            "setup_rising",
            "hold_rising",
            "x",
        ))?
        .expect_err("a table over an input transition and a load");
        assert_eq!(
            error,
            StaError::ConstraintVariable {
                cell: "DFF".to_owned(),
                pin: "ff1.D".to_owned(),
                related_pin: "CK".to_owned(),
                table: "fall_constraint",
                axis: "variable_1",
                variable: Variable::InputNetTransition,
            }
        );
        assert_eq!(
            error.to_string(),
            "the fall_constraint table of the arc from \"CK\" to \"ff1.D\" of cell \"DFF\" is indexed by InputNetTransition along variable_1, not a pin transition"
        );

        // Both data edges of a check need their table.
        let cells: String = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
            .lines()
            .filter(|line| !line.trim_start().starts_with("fall_constraint (c)"))
            .collect::<Vec<_>>()
            .join("\n");
        let error = timed(&cells)?.expect_err("the falling data edge has no table");
        assert_eq!(
            error,
            StaError::MissingTable {
                cell: "DFF".to_owned(),
                pin: "ff1.D".to_owned(),
                related_pin: "CK".to_owned(),
                table: "fall_constraint",
            }
        );
        Ok(())
    }

    #[test]
    fn a_clock_source_needs_an_input_port_with_its_own_constraint() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
        )?;
        let netlist = design(ONE_FLOP, &library)?;
        let refused = |constraints: &TimingConstraints| {
            analyze(&netlist, constraints).expect_err("a clock source is not as needed")
        };
        let source = |port: &str| {
            let mut constraints = sequential(ClockPropagation::Propagated);
            constraints
                .clocks
                .get_mut("clk")
                .expect("the clock")
                .sources = vec![port.to_owned()];
            constraints
        };

        let error = refused(&source("nope"));
        assert_eq!(
            error,
            StaError::UnknownClockSource {
                clock: "clk".to_owned(),
                port: "nope".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "clock \"clk\" is defined on \"nope\", which is not an input port"
        );
        assert_eq!(
            refused(&source("dout")),
            StaError::UnknownClockSource {
                clock: "clk".to_owned(),
                port: "dout".to_owned()
            },
            "an output port does not launch a clock"
        );

        let mut constraints = source("clk");
        constraints.inputs.remove("clk");
        let error = refused(&constraints);
        assert_eq!(
            error,
            StaError::UnconstrainedClockSource {
                clock: "clk".to_owned(),
                port: "clk".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "clock \"clk\" is defined on \"clk\", which has no input constraint for its transition"
        );

        // Two clocks on one port are two modes of it, not an error.
        let mut constraints = source("clk");
        let other = constraints.clocks["clk"].clone();
        constraints.clocks.insert("other".to_owned(), other);
        analyze(&netlist, &constraints)?;
        Ok(())
    }

    #[test]
    fn a_register_no_clock_reaches_is_refused() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
        )?;
        let src =
            "module top (ck, d, q);\n  input ck, d;\n  output q;\n  DFF ff1 (.CK(ck), .D(d), .Q(q));\nendmodule\n";
        let netlist = design(src, &library)?;
        let refused = |inputs: &[&str], outputs: &[&str]| {
            analyze(&netlist, &constrained(inputs, outputs))
                .expect_err("a register no clock reaches is not timed")
        };

        // ck is an ordinary constrained input: its arrival reaches the clock
        // pin as data, which no check captures on.
        let error = refused(&["ck", "d"], &["q"]);
        assert_eq!(
            error,
            StaError::NoCaptureClock {
                pin: "ff1.D".to_owned(),
                clock_pin: "ff1.CK".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "no clock reaches \"ff1.CK\", the clock pin of the check at \"ff1.D\""
        );
        assert_eq!(
            refused(&["ck"], &["q"]),
            error,
            "nothing reaches the checked pin"
        );
        assert_eq!(
            refused(&["d"], &["q"]),
            error,
            "nothing reaches the clock pin"
        );
        Ok(())
    }

    #[test]
    fn a_clock_tree_that_reaches_no_register_is_refused() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
        )?;
        // The clock tree lacks the cell that would carry clk to ff1.
        let src = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  wire c1;\n  DFF ff1 (.CK(c1), .D(din), .Q(dout));\nendmodule\n";
        let netlist = design(src, &library)?;
        for propagation in [ClockPropagation::Ideal, ClockPropagation::Propagated] {
            assert_eq!(
                analyze(&netlist, &sequential(propagation))
                    .expect_err("a register no clock reaches is not timed"),
                StaError::NoCaptureClock {
                    pin: "ff1.D".to_owned(),
                    clock_pin: "ff1.CK".to_owned()
                }
            );
        }
        Ok(())
    }

    /// A NAND gate whose inputs arrive at different times, feeding a buffer:
    /// two paths reconverge at the output of the gate.
    const MERGE: &str = "module top (fast, late, out);\n  input fast, late;\n  output out;\n  wire n;\n  NAND2 u (.A(fast), .B(late), .ZN(n));\n  BUF b (.A(n), .ZN(out));\nendmodule\n";

    fn merge_library() -> R<Library> {
        let inputs = format!(
            "{}{}",
            input_pin("A", "capacitance : 2.0;"),
            input_pin("B", "capacitance : 2.0;")
        );
        library(&format!(
            "{}{}",
            cell(
                "NAND2",
                &inputs,
                &[("A", "negative_unate"), ("B", "negative_unate")]
            ),
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")]
            )
        ))
    }

    #[test]
    fn a_false_path_leaves_the_path_behind_the_worst_arrival() -> R<()> {
        let library = merge_library()?;
        let netlist = design(MERGE, &library)?;
        // late arrives between 0 and 40 ps: its path is the latest at the
        // output of the gate under max and the earliest under min, and hides
        // the path from fast behind it in both analyses.
        let mut constraints = constrained(&["fast", "late"], &["out"]);
        constraints
            .inputs
            .get_mut("late")
            .expect("the input")
            .reference = InputReference::clock("vclk", 0.0, 40.0);
        let hidden = analyze(&netlist, &constraints)?;
        // 40 + 24 + 24.8 under max; 0 + 18 + 18.6 under min.
        for (analysis, arrival, slack) in [(Analysis::Max, 88.8, 6.2), (Analysis::Min, 36.6, 37.6)]
        {
            let path = path(&hidden, "out", analysis);
            assert_eq!(path.startpoint, "late");
            check(path, arrival, path.required, slack);
        }

        for command in [
            "set_false_path -from [get_ports late]",
            "set_false_path -through [get_pins u/B]",
        ] {
            exceptions(&mut constraints, &netlist, &library, command)?;
            let timing = analyze(&netlist, &constraints)?;
            assert!(timing.unmatched.is_empty(), "{command}");
            // 10 + 24 + 24.8 through the gate and the buffer under max, and
            // 10 + 18 + 18.6 under min: the other input is reported instead.
            for (analysis, arrival, slack) in
                [(Analysis::Max, 58.8, 36.2), (Analysis::Min, 46.6, 47.6)]
            {
                let path = path(&timing, "out", analysis);
                assert_eq!(path.startpoint, "fast", "{command}, {analysis}");
                assert_eq!(pins(path), ["fast", "u/A", "u/ZN", "b/A", "b/ZN", "out"]);
                check(path, arrival, path.required, slack);
            }
        }
        Ok(())
    }

    #[test]
    fn through_stages_match_in_the_order_they_are_written() -> R<()> {
        let library = merge_library()?;
        let netlist = design(MERGE, &library)?;
        let mut constraints = constrained(&["fast", "late"], &["out"]);
        let plain = analyze(&netlist, &constraints)?;
        // Only the path from late passes u/B and then b/A.
        exceptions(
            &mut constraints,
            &netlist,
            &library,
            "set_false_path -through [get_pins u/B] -through [get_pins b/A]",
        )?;
        let in_order = analyze(&netlist, &constraints)?;
        let kept = path(&in_order, "out", Analysis::Max);
        assert_eq!(kept.startpoint, "fast");
        check(kept, 58.8, 95.0, 36.2);
        assert!(in_order.unmatched.is_empty());

        // The same two pins in the reverse order: no path passes b/A and
        // then u/B, so the exception matches nothing and is listed.
        exceptions(
            &mut constraints,
            &netlist,
            &library,
            "set_false_path -through [get_pins b/A] -through [get_pins u/B]",
        )?;
        let reversed = analyze(&netlist, &constraints)?;
        assert_eq!(reversed.paths, plain.paths);
        assert_eq!(
            reversed.unmatched,
            [UnmatchedException {
                index: 0,
                command: "set_false_path -through [get_pins b/A] -through [get_pins u/B]"
                    .to_owned()
            }]
        );
        Ok(())
    }

    /// The pipeline of an ideal clock under `commands`, read as SDC.
    fn pipelined(commands: &str) -> R<TimingResult> {
        let cells = format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")]
            ),
            flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(PIPELINE, &library)?;
        let mut constraints = sequential(ClockPropagation::Ideal);
        exceptions(
            &mut constraints,
            &netlist,
            &library,
            &format!("create_clock -name clk -period 100\n{commands}"),
        )?;
        Ok(analyze(&netlist, &constraints)?)
    }

    #[test]
    fn a_multicycle_path_moves_the_capture_edges_by_the_sdc_convention() -> R<()> {
        const PATH: &str = "-from [get_pins ff1/CK] -to [get_pins ff2/D]";
        // Without an exception: setup 28.0 against 86.5, hold 21.0 against 4.4.
        for (commands, setup, hold) in [
            // A setup multiplier of 2 captures one period later, and moves
            // the hold check one period after the launch edge with it.
            (format!("set_multicycle_path -setup 2 {PATH}"), 158.5, -83.4),
            (format!("set_multicycle_path 2 {PATH}"), 158.5, -83.4),
            (
                format!("set_multicycle_path -setup 2 -end {PATH}"),
                158.5,
                -83.4,
            ),
            (
                format!("set_multicycle_path -setup 2 -start {PATH}"),
                158.5,
                -83.4,
            ),
            // A hold multiplier of 1 keeps the hold check at the launch edge.
            (
                format!("set_multicycle_path -setup 2 {PATH}\nset_multicycle_path -hold 1 {PATH}"),
                158.5,
                16.6,
            ),
            // A hold multiplier alone moves the hold check two periods back
            // and leaves the setup check alone.
            (format!("set_multicycle_path -hold 2 {PATH}"), 58.5, 216.6),
            (format!("set_multicycle_path -hold 1 {PATH}"), 58.5, 116.6),
            (
                format!("set_multicycle_path -setup 3 {PATH}"),
                258.5,
                -183.4,
            ),
        ] {
            let timing = pipelined(&commands)?;
            assert!(timing.unmatched.is_empty(), "{commands}");
            let setup_path = path(&timing, "ff2/D", Analysis::Max);
            check(setup_path, 28.0, setup_path.required, setup);
            let hold_path = path(&timing, "ff2/D", Analysis::Min);
            check(hold_path, 21.0, hold_path.required, hold);
            // The ideal clock reaches every pin of the capture network at
            // the moved edge, and the launch network where it did.
            assert!(capture(hold_path)
                .iter()
                .all(|&(_, at)| at == hold_path.capture));
            assert!(capture(setup_path)
                .iter()
                .all(|&(_, at)| at == setup_path.capture));
            assert_eq!(setup_path.points[0].arrival, 0.0);
            // The other endpoints are not on the path.
            check(path(&timing, "dout", Analysis::Max), 28.0, 95.0, 67.0);
        }
        Ok(())
    }

    #[test]
    fn a_false_path_wins_and_the_more_specific_multicycle_path_applies() -> R<()> {
        const PATH: &str = "-from [get_pins ff1/CK] -to [get_pins ff2/D]";
        for (commands, setup) in [
            // A false path wins over a multicycle path of narrower selectors.
            (
                format!("set_multicycle_path -setup 3 {PATH}\nset_false_path -from [get_pins ff1/CK]"),
                f64::NAN,
            ),
            // -from outranks -to, whatever the order and the multipliers.
            (
                "set_multicycle_path -setup 3 -from [get_pins ff1/CK]\nset_multicycle_path -setup 2 -to [get_pins ff2/D]".to_owned(),
                258.5,
            ),
            (
                "set_multicycle_path -setup 2 -from [get_pins ff1/CK]\nset_multicycle_path -setup 3 -to [get_pins ff2/D]".to_owned(),
                158.5,
            ),
            // -from and -to outrank -from alone.
            (
                format!("set_multicycle_path -setup 2 -from [get_pins ff1/CK]\nset_multicycle_path -setup 3 {PATH}"),
                258.5,
            ),
            // A pin outranks a clock.
            (
                format!("set_multicycle_path -setup 2 {PATH}\nset_multicycle_path -setup 3 -from [get_clocks clk] -to [get_pins ff2/D]"),
                158.5,
            ),
            // -to outranks a -through stage.
            (
                "set_multicycle_path -setup 3 -through [get_pins ff1/Q]\nset_multicycle_path -setup 2 -to [get_pins ff2/D]".to_owned(),
                158.5,
            ),
            // The same objects: the later command takes its place.
            (
                "set_multicycle_path -setup 3 -to [get_pins ff2/D]\nset_multicycle_path -setup 2 -to [get_pins ff2/D]".to_owned(),
                158.5,
            ),
            (
                "set_multicycle_path -setup 2 -to [get_pins ff2/D]\nset_multicycle_path 3 -to [get_pins ff2/D]".to_owned(),
                158.5,
            ),
            // Different objects of one specificity apply side by side, and
            // the smaller multiplier is used.
            (
                "set_multicycle_path -setup 3 -through [get_pins ff1/Q]\nset_multicycle_path -setup 2 -through [get_pins ff2/D]".to_owned(),
                158.5,
            ),
        ] {
            let timing = pipelined(&commands)?;
            assert!(timing.unmatched.is_empty(), "{commands}");
            if setup.is_nan() {
                assert!(
                    timing.paths.iter().all(|path| path.endpoint != "ff2/D"),
                    "{commands}: the path is false in both analyses"
                );
            } else {
                let path = path(&timing, "ff2/D", Analysis::Max);
                check(path, 28.0, path.required, setup);
            }
        }
        // A false path for the setup check alone leaves the hold check.
        let timing = pipelined("set_false_path -setup -from [get_pins ff1/CK]")?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("ff1/D", Analysis::Min),
                ("ff1/D", Analysis::Max),
                ("ff2/D", Analysis::Min)
            ]
        );
        Ok(())
    }

    #[test]
    fn exceptions_name_start_and_end_by_pin_port_cell_and_clock() -> R<()> {
        // The path din -> ff1/D ends at the pin ff1/D, a pin of the cell ff1,
        // and starts at the port din.
        for command in [
            "set_false_path -from [get_ports din]",
            "set_false_path -from [get_nets din]",
            "set_false_path -to [get_pins ff1/D]",
            "set_false_path -to [get_cells ff1]",
            "set_false_path -through [get_pins ff1/D]",
        ] {
            let timing = pipelined(command)?;
            assert!(timing.unmatched.is_empty(), "{command}");
            assert!(
                timing.paths.iter().all(|path| path.endpoint != "ff1/D"),
                "{command}"
            );
            assert_eq!(summary(&timing).len(), 4, "{command}");
        }
        // Every path of the pipeline is launched by clk: the registers by
        // its rising edge at their clock pin, din by its rising edge.
        for command in [
            "set_false_path -from [get_clocks clk]",
            "set_false_path -rise_from [get_clocks clk]",
            "set_false_path -to [get_clocks clk]",
            "set_false_path -rise_to [get_clocks clk]",
        ] {
            let timing = pipelined(command)?;
            assert!(timing.unmatched.is_empty(), "{command}");
            assert!(timing.paths.is_empty(), "{command}");
        }
        // din arrives on both edges alike: without the rising one, the path
        // from the falling edge is timed alone, and the same for the check.
        for command in [
            "set_false_path -rise_from [get_ports din]",
            "set_false_path -rise_to [get_pins ff1/D]",
        ] {
            let timing = pipelined(command)?;
            for analysis in ANALYSES {
                let path = path(&timing, "ff1/D", analysis);
                assert_eq!(
                    path.points.last().map(|point| point.transition),
                    Some(Transition::Fall),
                    "{command}, {analysis}"
                );
            }
        }
        // The clock source port launches no data path, and a fall launch
        // launches nothing a rising-edge register times.
        for command in [
            "set_false_path -from [get_ports clk]",
            "set_false_path -fall_from [get_clocks clk]",
            "set_false_path -fall_to [get_clocks clk]",
        ] {
            let timing = pipelined(command)?;
            assert_eq!(timing.unmatched.len(), 1, "{command}");
            assert_eq!(summary(&timing).len(), 6, "{command}");
        }

        // The path ff1 -> ff2/D starts at the clock pin of ff1, by the rising
        // edge of the clock there: it is the rising edge of the clock, for a
        // rising-edge register, whatever the edge at Q.
        // For each exception: whether it leaves a setup path to ff2/D, the
        // data edge of the one it leaves, and whether it matches any path.
        for (command, kept, edge, matched) in [
            (
                "set_false_path -from [get_pins ff1/CK]",
                false,
                Transition::Rise,
                true,
            ),
            (
                "set_false_path -rise_from [get_pins ff1/CK]",
                false,
                Transition::Rise,
                true,
            ),
            (
                "set_false_path -fall_from [get_pins ff1/CK]",
                true,
                Transition::Rise,
                false,
            ),
            (
                "set_false_path -fall_to [get_pins ff2/D]",
                true,
                Transition::Rise,
                true,
            ),
            (
                "set_false_path -through [get_pins ff1/Q] -through [get_pins ff2/D]",
                false,
                Transition::Rise,
                true,
            ),
            // No path passes ff2/D and then ff1/Q.
            (
                "set_false_path -through [get_pins ff2/D] -through [get_pins ff1/Q]",
                true,
                Transition::Rise,
                false,
            ),
        ] {
            let timing = pipelined(command)?;
            let path = timing
                .paths
                .iter()
                .find(|path| path.endpoint == "ff2/D" && path.analysis == Analysis::Max);
            // ff2/D is reached from ff1 alone, so a false path of both data
            // edges leaves no setup path.
            assert_eq!(path.is_some(), kept, "{command}");
            if let Some(path) = path {
                assert_eq!(path.startpoint, "ff1", "{command}");
                assert_eq!(
                    path.points.last().map(|point| point.transition),
                    Some(edge),
                    "{command}"
                );
            }
            // An exception that matches no path is listed, not refused.
            assert_eq!(timing.unmatched.is_empty(), matched, "{command}");
        }
        // The rising edge alone leaves the falling one, with the other slack.
        let timing = pipelined("set_false_path -rise_to [get_pins ff2/D]")?;
        let kept = path(&timing, "ff2/D", Analysis::Max);
        assert_eq!(kept.startpoint, "ff1");
        assert_eq!(
            kept.points.last().map(|point| point.transition),
            Some(Transition::Fall)
        );
        assert!(timing.unmatched.is_empty());
        Ok(())
    }

    #[test]
    fn delay_bounds_use_the_tightest_of_equally_specific_selectors() -> R<()> {
        // The later command on ff1/Q replaces the earlier command. The
        // other selector at the same rank still competes with its replacement.
        let timing = pipelined(
            "set_max_delay 20 -through [get_pins ff1/Q]
             set_max_delay 40 -through [get_pins ff2/D]
             set_max_delay 60 -through [get_pins ff1/Q]
             set_min_delay 30 -through [get_pins ff2/D]
             set_min_delay 10 -through [get_pins ff1/Q]",
        )?;
        check(path(&timing, "ff2/D", Analysis::Max), 28.0, 26.5, -1.5);
        check(path(&timing, "ff2/D", Analysis::Min), 21.0, 34.4, -13.4);
        assert!(timing.unmatched.is_empty());
        Ok(())
    }

    #[test]
    fn delay_bounds_do_not_cut_paths_at_internal_pins() -> R<()> {
        let timing = pipelined(
            "set_max_delay 1 -from [get_pins ff1/Q]
             set_min_delay 2 -to [get_pins ckbuf/ZN]",
        )?;
        assert_eq!(timing.paths, pipelined("")?.paths);
        assert_eq!(timing.unmatched.len(), 2);
        assert_eq!(
            timing.unmatched[0].command,
            "set_max_delay -from [get_pins ff1/Q] 1"
        );
        assert_eq!(
            timing.unmatched[1].command,
            "set_min_delay -to [get_pins ckbuf/ZN] 2"
        );
        Ok(())
    }

    #[test]
    fn delay_bounds_measure_latency_from_the_active_edge() -> R<()> {
        let cells = flipflop("DFF", "falling_edge", "setup_falling", "hold_falling", "s");
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(ONE_FLOP, &library)?;
        let mut constraints = sequential(ClockPropagation::Ideal);
        exceptions(
            &mut constraints,
            &netlist,
            &library,
            "set_max_delay 35 -to [get_pins ff1/D]
             set_max_delay 40 -from [get_pins ff1/CK]
             set_min_delay 25 -from [get_pins ff1/CK]",
        )?;
        let timing = analyze(&netlist, &constraints)?;
        // Both clock edges are at 50 ps, with zero latency.
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 10.0, 35.0 - 12.5, 12.5);
        assert_eq!(setup.capture, 0.0);
        assert_eq!(capture(setup), [("clk", 35.0), ("ff1/CK", 35.0)]);
        assert_eq!(
            setup.adjustments,
            [Adjustment::MaxDelay(35.0), Adjustment::Setup(12.5)]
        );
        let min = path(&timing, "dout", Analysis::Min);
        check(min, 21.0, 25.0 - 1.0, -3.0);
        assert_eq!(min.points[0].arrival, 0.0);
        assert_eq!(
            min.adjustments,
            [Adjustment::MinDelay(25.0), Adjustment::OutputDelay(1.0)]
        );
        check_pin_slacks(&timing, min, "ff1/CK");
        let max = path(&timing, "dout", Analysis::Max);
        check(max, 28.0, 40.0 - 5.0, 7.0);
        check_pin_slacks(&timing, max, "ff1/CK");
        Ok(())
    }

    #[test]
    fn a_later_launch_edge_cannot_hide_a_longer_bounded_path() -> R<()> {
        let inputs = format!("{}{}", input_pin("A", ""), input_pin("B", ""));
        let cells = format!(
            "{}{}",
            flipflop("DFF", "falling_edge", "setup_falling", "hold_falling", "s"),
            cell(
                "OR",
                &inputs,
                &[("A", "positive_unate"), ("B", "positive_unate")]
            )
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(
            "module top(input clk, input din, output dout);
             wire q;
             DFF ff1 (.CK(clk), .D(din), .Q(q));
             OR u (.A(q), .B(din), .ZN(dout));
             endmodule",
            &library,
        )?;
        let mut constraints = sequential(ClockPropagation::Ideal);
        constraints.inputs.get_mut("din").unwrap().reference =
            InputReference::clock("clk", 10.0, 40.0);
        exceptions(
            &mut constraints,
            &netlist,
            &library,
            "set_max_delay 60 -to [get_ports dout]",
        )?;
        let timing = analyze(&netlist, &constraints)?;
        // The register arrives later in the cycle, but has less delay
        // measured from its own 50 ps launch edge than the input has.
        let bounded = path(&timing, "dout", Analysis::Max);
        assert_eq!(bounded.startpoint, "din");
        check(bounded, 40.0 + 24.0, 60.0 - 5.0, -9.0);
        Ok(())
    }

    #[test]
    fn exceptions_the_analysis_cannot_apply_are_refused() -> R<()> {
        let cells = format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")]
            ),
            flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &cells)?;
        let netlist = design(PIPELINE, &library)?;
        let clock = "create_clock -name clk -period 100\n";
        for (commands, command, what) in [
            (
                "set_max_delay 30 -rise -from [get_ports din]",
                "set_max_delay",
                "the -rise flag".to_owned(),
            ),
            (
                "set_min_delay 2 -fall -to [get_pins ff1/D]",
                "set_min_delay",
                "the -fall flag".to_owned(),
            ),
            (
                "set_false_path -rise -from [get_ports din]",
                "set_false_path",
                "the -rise flag".to_owned(),
            ),
            (
                "set_multicycle_path -fall 2 -to [get_pins ff1/D]",
                "set_multicycle_path",
                "the -fall flag".to_owned(),
            ),
            (
                "set_false_path -from [get_nets q]",
                "set_false_path",
                "-from naming net \"q\"".to_owned(),
            ),
            (
                "set_false_path -to [get_nets c1]",
                "set_false_path",
                "-to naming net \"c1\"".to_owned(),
            ),
            (
                "set_false_path -through [get_clocks clk]",
                "set_false_path",
                "-through naming a clock".to_owned(),
            ),
        ] {
            let mut constraints = sequential(ClockPropagation::Ideal);
            exceptions(
                &mut constraints,
                &netlist,
                &library,
                &format!("{clock}{commands}"),
            )?;
            let error = analyze(&netlist, &constraints).expect_err(commands);
            assert_eq!(
                error,
                StaError::UnsupportedException {
                    command,
                    what: what.clone()
                },
                "{commands}"
            );
            assert_eq!(
                error.to_string(),
                format!("the analysis cannot apply {what} of {command}")
            );
        }
        let mut constraints = sequential(ClockPropagation::Ideal);
        exceptions(
            &mut constraints,
            &netlist,
            &library,
            "set_max_delay 5 -to [get_pins ff1/D]",
        )?;
        let Exception::MaxDelay(bound) = &mut constraints.exceptions[0] else {
            unreachable!()
        };
        bound.value = f64::INFINITY;
        assert_eq!(
            analyze(&netlist, &constraints),
            Err(StaError::NonFinite {
                what: "set_max_delay".into()
            })
        );

        // Each -from and each -through stage is one bit of the state a
        // vertex keeps apart: 66 of them do not fit a 64-bit word.
        let mut commands = String::new();
        for _ in 0..33 {
            commands.push_str("set_false_path -from [get_ports din] -through [get_pins ff1/D]\n");
        }
        exceptions(&mut constraints, &netlist, &library, &commands)?;
        let error = analyze(&netlist, &constraints).expect_err("the budget");
        assert_eq!(error, StaError::ExceptionBudget { needed: 66 });
        assert_eq!(
            error.to_string(),
            "the timing exceptions need 66 bits of state along a path, and 64 are kept"
        );
        // Exactly 64 bits fit, with or without an exception that needs
        // none placed after them.
        let mut commands = String::from("set_false_path -from [get_ports din]");
        commands.push_str(&" -through [get_pins ff1/D]".repeat(63));
        commands.push_str("\nset_false_path -to [get_ports dout]\n");
        exceptions(&mut constraints, &netlist, &library, &commands)?;
        analyze(&netlist, &constraints)?;
        // 32 such exceptions do fit, and time as 32 false paths.
        let mut commands = String::new();
        for _ in 0..32 {
            commands.push_str("set_false_path -from [get_ports din] -through [get_pins ff1/D]\n");
        }
        exceptions(&mut constraints, &netlist, &library, &commands)?;
        let timing = analyze(&netlist, &constraints)?;
        assert!(timing.unmatched.is_empty());
        assert_eq!(summary(&timing).len(), 4);
        Ok(())
    }

    /// A buffer and a two-input gate, positive unate from either input, over
    /// the template `t` of every library.
    fn reconverging_cells() -> String {
        let two_inputs = format!(
            "{}{}",
            input_pin("A", "capacitance : 2.0;"),
            input_pin("B", "capacitance : 2.0;")
        );
        format!(
            "{}{}",
            cell(
                "BUF",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "positive_unate")]
            ),
            cell(
                "AND2",
                &two_inputs,
                &[("A", "positive_unate"), ("B", "positive_unate")]
            )
        )
    }

    /// A buffer whose arc carries the rising edge alone, so that a path
    /// through it keeps one arrival where a path through a `BUF` keeps two.
    fn rising_buffer() -> String {
        "  cell (RISE) {\n    pin (A) { direction : input; capacitance : 2.0; }\n    pin (ZN) {\n      direction : output;\n      timing () {\n        related_pin : \"A\"; timing_sense : positive_unate; timing_type : combinational_rise;\n        cell_rise (t) { values ( \"22.0, 40.0\" ); }\n        rise_transition (t) { values ( \"11.0, 20.0\" ); }\n      }\n    }\n  }\n".to_owned()
    }

    /// A netlist whose paths reconverge at every stage: the net `x_k` drives
    /// the buffers `ua_k` and `ub_k`, and the gate `g_k` joins them into
    /// `x_{k + 1}`. `x_1` is the input port `in` and `x_{N + 1}` the output
    /// port `out`, for a chain of `N` stages.
    fn reconverging(stages: usize) -> String {
        let mut nets = (2..=stages).map(|k| format!("x{k}")).collect::<Vec<_>>();
        for k in 1..=stages {
            nets.extend([format!("a{k}"), format!("b{k}")]);
        }
        let mut src = format!(
            "module top (in, out);\n  input in;\n  output out;\n  wire {};\n",
            nets.join(", ")
        );
        for k in 1..=stages {
            let input = if k == 1 {
                "in".to_owned()
            } else {
                format!("x{k}")
            };
            let output = if k == stages {
                "out".to_owned()
            } else {
                format!("x{}", k + 1)
            };
            src.push_str(&format!(
                "  BUF ua{k} (.A({input}), .ZN(a{k}));\n  BUF ub{k} (.A({input}), .ZN(b{k}));\n  AND2 g{k} (.A(a{k}), .B(b{k}), .ZN({output}));\n"
            ));
        }
        src.push_str("endmodule\n");
        src
    }

    /// The chain of `stages` stages against a false path through `ua_k/ZN`
    /// for every stage `k`. A path to `x_{k + 1}` has passed any subset of
    /// the buffers `ua_1` to `ua_k`, so `g_k/ZN` keeps the arrivals of `2^k`
    /// states of the exceptions apart under each analysis, on both edges.
    fn reconverging_chain<'a>(
        stages: usize,
        library: &'a Library,
    ) -> R<(Netlist<'a>, TimingConstraints)> {
        let netlist = design(&reconverging(stages), library)?;
        let mut commands = String::new();
        for k in 1..=stages {
            commands.push_str(&format!("set_false_path -through [get_pins ua{k}/ZN]\n"));
        }
        let mut constraints = constrained(&["in"], &["out"]);
        exceptions(&mut constraints, &netlist, library, &commands)?;
        Ok((netlist, constraints))
    }

    /// The options that let a vertex keep `limit` arrivals, and are
    /// otherwise the defaults.
    fn keeping(limit: usize) -> AnalysisOptions {
        AnalysisOptions {
            max_arrivals_per_vertex: limit,
            ..AnalysisOptions::default()
        }
    }

    #[test]
    fn a_vertex_keeps_at_most_the_arrivals_the_options_allow() -> R<()> {
        let library = library(&reconverging_cells())?;
        // g3/ZN, and out behind it, keep 2^3 states on both edges: 16
        // arrivals under each analysis. At the limit the chain is analyzed
        // as without one.
        let (netlist, constraints) = reconverging_chain(3, &library)?;
        let at_limit = analyze_with_options(&netlist, &constraints, None, &keeping(16))?;
        assert_eq!(
            at_limit,
            analyze_with_options(&netlist, &constraints, None, &keeping(usize::MAX))?
        );
        assert!(at_limit.unmatched.is_empty());
        assert_eq!(
            summary(&at_limit),
            [("out", Analysis::Min), ("out", Analysis::Max)]
        );
        // Every path through a ua_k is false: the path through ub_1, ub_2
        // and ub_3 is the one timed.
        for analysis in ANALYSES {
            assert_eq!(
                pins(path(&at_limit, "out", analysis)),
                [
                    "in", "ub1/A", "ub1/ZN", "g1/B", "g1/ZN", "ub2/A", "ub2/ZN", "g2/B", "g2/ZN",
                    "ub3/A", "ub3/ZN", "g3/B", "g3/ZN", "out"
                ],
                "{analysis}"
            );
        }
        // One arrival less allowed: the 16th arrival at g3/ZN is refused,
        // and the error names the vertex, the analysis, the count and the
        // limit.
        let error = analyze_with_options(&netlist, &constraints, None, &keeping(15))
            .expect_err("one arrival above the limit");
        assert_eq!(
            error,
            StaError::ArrivalBudget {
                pin: "g3/ZN".to_owned(),
                analysis: Analysis::Min,
                arrivals: 16,
                limit: 15
            }
        );
        assert_eq!(
            error.to_string(),
            "16 arrivals reach \"g3/ZN\" under min, and a vertex may keep at most 15"
        );
        Ok(())
    }

    #[test]
    fn one_arrival_more_than_the_limit_is_refused() -> R<()> {
        let library = library(&format!("{}{}", reconverging_cells(), rising_buffer()))?;
        // in drives the gate through u and through r, and a false path
        // passes through u/ZN: the paths through u keep a state of their own.
        let fork = |riser: &str| {
            format!(
                "module top (in, out);\n  input in;\n  output out;\n  wire n, p;\n  BUF u (.A(in), .ZN(n));\n  {riser} r (.A(in), .ZN(p));\n  AND2 g (.A(n), .B(p), .ZN(out));\nendmodule\n"
            )
        };
        let constrained_to = |src: &str| -> R<_> {
            let netlist = design(src, &library)?;
            let mut constraints = constrained(&["in"], &["out"]);
            exceptions(
                &mut constraints,
                &netlist,
                &library,
                "set_false_path -through [get_pins u/ZN]",
            )?;
            Ok::<_, Box<dyn std::error::Error>>((netlist, constraints))
        };
        // Through r a rising edge alone arrives: g/ZN keeps two arrivals of
        // the false path through u and one of the timed path through r.
        // Three is exactly the limit, and the fork is analyzed as without
        // one.
        let (netlist, constraints) = constrained_to(&fork("RISE"))?;
        let timing = analyze_with_options(&netlist, &constraints, None, &keeping(3))?;
        assert_eq!(
            timing,
            analyze_with_options(&netlist, &constraints, None, &keeping(usize::MAX))?
        );
        let timed = path(&timing, "out", Analysis::Max);
        assert_eq!(pins(timed), ["in", "r/A", "r/ZN", "g/B", "g/ZN", "out"]);
        assert_eq!(edges(timed), [Transition::Rise; 6]);
        // A buffer in place of r brings its falling edge too: one arrival
        // more than the limit, refused.
        let (netlist, constraints) = constrained_to(&fork("BUF"))?;
        let error = analyze_with_options(&netlist, &constraints, None, &keeping(3))
            .expect_err("one arrival more than the limit");
        assert_eq!(
            error,
            StaError::ArrivalBudget {
                pin: "g/ZN".to_owned(),
                analysis: Analysis::Min,
                arrivals: 4,
                limit: 3
            }
        );
        Ok(())
    }

    #[test]
    fn the_limit_counts_the_arrivals_a_path_starts_with() -> R<()> {
        let library = library(&reconverging_cells())?;
        let netlist = design(
            "module top (a, b);\n  input a;\n  output b;\n  BUF u1 (.A(a), .ZN(b));\nendmodule\n",
            &library,
        )?;
        let constraints = constrained(&["a"], &["b"]);
        // Both edges of the input port start a path, the rising one first:
        // a limit of none refuses the first arrival, a limit of one the
        // second.
        for (limit, arrivals) in [(0, 1), (1, 2)] {
            let error = analyze_with_options(&netlist, &constraints, None, &keeping(limit))
                .expect_err("a path starts whatever the limit is");
            assert_eq!(
                error,
                StaError::ArrivalBudget {
                    pin: "a".to_owned(),
                    analysis: Analysis::Min,
                    arrivals,
                    limit
                },
                "limit {limit}"
            );
        }
        // Every vertex of a buffer keeps both edges in one state: at two the
        // design is analyzed as without a limit.
        assert_eq!(
            analyze_with_options(&netlist, &constraints, None, &keeping(2))?,
            analyze_with_options(&netlist, &constraints, None, &keeping(usize::MAX))?
        );
        Ok(())
    }

    #[test]
    fn a_vertex_keeps_the_default_limit_of_arrivals_under_analyze() -> R<()> {
        let library = library(&reconverging_cells())?;
        const DEFAULT: usize = AnalysisOptions::DEFAULT_MAX_ARRIVALS_PER_VERTEX;
        assert_eq!(AnalysisOptions::default().max_arrivals_per_vertex, DEFAULT);
        // 2^12 states on both edges are the default: analyzed, as analyze
        // does without options.
        let (netlist, constraints) = reconverging_chain(12, &library)?;
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [("out", Analysis::Min), ("out", Analysis::Max)]
        );
        // One stage more doubles the states: refused, and the vertex named.
        let (netlist, constraints) = reconverging_chain(13, &library)?;
        let error = analyze(&netlist, &constraints).expect_err("twice the default limit");
        assert_eq!(
            error,
            StaError::ArrivalBudget {
                pin: "g13/ZN".to_owned(),
                analysis: Analysis::Min,
                arrivals: DEFAULT + 1,
                limit: DEFAULT
            }
        );
        assert_eq!(
            error.to_string(),
            "8193 arrivals reach \"g13/ZN\" under min, and a vertex may keep at most 8192"
        );
        Ok(())
    }
    /// A cell `name` with the input `A` of 2 fF, the output `ZN` and one arc
    /// from `A` to `ZN` of the sense `sense`, whose tables are each
    /// `a + b s + d c` ps over the template `x`: the buffer of the fixture
    /// library. A table given as `None` is left out.
    fn loaded_cell(
        name: &str,
        sense: &str,
        rise: Option<(f64, f64, f64)>,
        fall: Option<(f64, f64, f64)>,
        rise_transition: Option<(f64, f64, f64)>,
        fall_transition: Option<(f64, f64, f64)>,
    ) -> String {
        let table = |kind: &str, (a, b, d): (f64, f64, f64)| {
            let at = |s: f64, c: f64| a + b * s + d * c;
            format!(
                "        {kind} (x) {{ values ( \"{}, {}\", \"{}, {}\" ); }}\n",
                at(5.0, 1.0),
                at(5.0, 20.0),
                at(50.0, 1.0),
                at(50.0, 20.0)
            )
        };
        let mut tables = String::new();
        for (kind, coefficients) in [
            ("cell_rise", rise),
            ("cell_fall", fall),
            ("rise_transition", rise_transition),
            ("fall_transition", fall_transition),
        ] {
            if let Some(coefficients) = coefficients {
                tables.push_str(&table(kind, coefficients));
            }
        }
        format!(
            "  cell ({name}) {{\n    pin (A) {{ direction : input; capacitance : 2.0; }}\n    pin (ZN) {{\n      direction : output;\n      timing () {{\n        related_pin : \"A\";\n        timing_sense : {sense};\n{tables}      }}\n    }}\n  }}\n"
        )
    }

    /// The delay tables of the fixture buffer, `14 + 0.3 s + 0.6 c` ps, and
    /// its transition table, `10 + 0.2 s + 0.5 c` ps.
    const BUFFER_DELAY: (f64, f64, f64) = (14.0, 0.3, 0.6);
    const BUFFER_TRANSITION: (f64, f64, f64) = (10.0, 0.2, 0.5);

    /// A clock buffer and a flip-flop, `clk -> ckbuf -> c1 -> ff1`, with
    /// `c1` carrying 1 kΩ of wire and 1 fF of wire capacitance at each end:
    /// the net as the `*D_NET` block `clock_buffer_net` states it, with the
    /// 1.5 fF of the clock pin a load of 2.5 fF at the far end.
    const CLOCK_BUFFER: &str = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  wire c1;\n  BUF ckbuf (.A(clk), .ZN(c1));\n  DFF ff1 (.CK(c1), .D(din), .Q(dout));\nendmodule\n";

    /// The net `c1` of [`CLOCK_BUFFER`] as parsed SPEF.
    fn clock_buffer_net() -> R<crate::spef::Spef> {
        Ok(crate::spef::parse(
            r#"*SPEF "IEEE 1481-1999"
*DESIGN "top"
*DIVIDER /
*DELIMITER :
*BUS_DELIMITER [ ]
*T_UNIT 1 PS
*C_UNIT 1 FF
*R_UNIT 1 KOHM
*L_UNIT 1 HENRY
*D_NET c1 2
*CONN
*I ckbuf:ZN O
*I ff1:CK I
*CAP
1 ckbuf:ZN 1
2 ff1:CK 1
*RES
1 ckbuf:ZN ff1:CK 1
*END
"#,
        )?)
    }

    /// The library of [`CLOCK_BUFFER`]: the buffer with the tables given,
    /// a `None` one left out, and the flip-flop of the sequential tests.
    fn clock_buffer_library(
        rise: Option<(f64, f64, f64)>,
        transition: Option<(f64, f64, f64)>,
    ) -> R<Library> {
        library_with(
            CONSTRAINT_TEMPLATES,
            &format!(
                "{}{}",
                loaded_cell("BUF", "positive_unate", rise, rise, transition, transition),
                flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
            ),
        )
    }

    /// The delay the annotation states for the clock buffer's arc to a
    /// rising edge at `ZN` under `analysis`.
    fn buffer_annotation(timing: &TimingResult, netlist: &Netlist<'_>, analysis: Analysis) -> f64 {
        let index = netlist
            .instances
            .iter()
            .position(|instance| instance.name == "ckbuf")
            .unwrap();
        let cell = timing
            .annotations
            .cells
            .iter()
            .find(|cell| cell.instance == index)
            .expect("the buffer is annotated");
        let pin = |name: &str| {
            netlist.instances[index]
                .pins
                .iter()
                .position(|connected| connected.pin.name == name)
                .unwrap()
        };
        let arc = cell
            .arcs
            .iter()
            .find(|arc| arc.from == pin("A") && arc.to == pin("ZN"))
            .unwrap();
        match analysis {
            Analysis::Min => arc.rise.min,
            Analysis::Max => arc.rise.max,
        }
        .expect("a rising delay is stated")
    }

    #[test]
    fn an_ideal_clock_is_annotated_from_its_delay_table_alone_under_the_fitted_model() -> R<()> {
        // A buffer with delay tables and no transition table, which an ideal
        // clock may traverse: the clock reaches the register as stated, and
        // the annotation reads the delay table at the load a step source
        // sees, which needs no transition table. It is the load of the step
        // model, under every effective-capacitance model, the one whose wire
        // is timed by the ramp model included: its wire delays the clock pin
        // of the annotation behind the slew of the port, and the clock itself
        // ignores it.
        let library = clock_buffer_library(Some(BUFFER_DELAY), None)?;
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net()?;
        let constraints = sequential(ClockPropagation::Ideal);
        let mut stated = Vec::new();
        for wire_model in [
            WireModel::EffectiveCapacitance,
            WireModel::EffectiveCapacitanceRamp,
            WireModel::EffectiveCapacitanceRampWire,
        ] {
            let options = AnalysisOptions {
                wire_model,
                ..AnalysisOptions::default()
            };
            let timing = analyze_with_options(&netlist, &constraints, Some(&wire), &options)?;
            // The capture edge of the next period reaches every pin of the
            // clock network at 100 ps with the 20 ps transition of the port,
            // whatever the wire and the buffer.
            for (analysis, edge) in [(Analysis::Min, 0.0), (Analysis::Max, 100.0)] {
                let capture = capture(path(&timing, "ff1/D", analysis));
                assert_eq!(
                    capture,
                    [
                        ("clk", edge),
                        ("ckbuf/A", edge),
                        ("ckbuf/ZN", edge),
                        ("ff1/CK", edge)
                    ]
                );
                let slews: Vec<f64> = path(&timing, "ff1/D", analysis)
                    .capture_points
                    .iter()
                    .map(|point| point.slew)
                    .collect();
                assert_eq!(slews, [20.0; 4]);
            }
            // Against a setup time of 8 + 0.25 × 10 + 0.1 × 20 ps.
            check(path(&timing, "ff1/D", Analysis::Max), 10.0, 87.5, 77.5);
            let delay = buffer_annotation(&timing, &netlist, Analysis::Max);
            // 14 + 0.3 × 20 = 20 ps into no load, 22.1 ps into the 3.5 fF of
            // the net: the step sees less than the whole net behind 1 kΩ.
            assert!(delay > 20.0 && delay < 22.1, "{delay}");
            stated.push(delay);
        }
        for delay in &stated[1..] {
            near(*delay, stated[0]);
        }
        Ok(())
    }

    #[test]
    fn the_fitted_model_annotates_and_times_the_clock_buffer_behind_its_own_ramp() -> R<()> {
        // With its transition table the buffer's source is a ramp, and the
        // driver sees more of its net than a step does: the annotated delay
        // of the ideal clock is later than under the step model and still
        // before the whole net as a lump. With the clock propagated the
        // forward sweep times the arc at the same load, and the annotation
        // agrees with the reported delay.
        let library = clock_buffer_library(Some(BUFFER_DELAY), Some(BUFFER_TRANSITION))?;
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net()?;
        let options = |wire_model| AnalysisOptions {
            wire_model,
            ..AnalysisOptions::default()
        };
        let constraints = sequential(ClockPropagation::Ideal);
        let stepped = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitance),
        )?;
        let fitted = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitanceRamp),
        )?;
        let stepped = buffer_annotation(&stepped, &netlist, Analysis::Max);
        let fitted = buffer_annotation(&fitted, &netlist, Analysis::Max);
        assert!(fitted > stepped, "{fitted} against {stepped}");
        assert!(fitted < 22.1, "{fitted}");

        // Propagated: the buffer switches at the fitted delay with the slew
        // of its transition table at the fitted load, and the wire adds its
        // Elmore delay, 1 kΩ into the 2.5 fF at its end.
        let constraints = sequential(ClockPropagation::Propagated);
        let timing = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitanceRamp),
        )?;
        let setup = path(&timing, "ff1/D", Analysis::Max);
        assert_eq!(pins(setup), ["din", "ff1/D"]);
        let network = &setup.capture_points;
        assert_eq!(pins(setup)[0], "din");
        assert_eq!(network[3].pin, "ff1/CK");
        near(network[2].delay, fitted);
        near(network[3].delay, 2.5);
        near(network[3].arrival, 100.0 + fitted + 2.5);
        // The transition is read at a load of its own, which the far
        // capacitance stretches past the whole net: above the 15.75 ps the
        // 3.5 fF of the net give as a lump.
        assert!(network[2].slew > 15.75, "{}", network[2].slew);
        near(
            buffer_annotation(&timing, &netlist, Analysis::Max),
            network[2].delay,
        );
        Ok(())
    }

    #[test]
    fn the_fitted_rc_pipeline_drivers_match_the_ngspice_stimuli() -> R<()> {
        let library = Library::from_ast(&parse_library(include_str!(
            "../../fixtures/chronos_test_stdcells.lib"
        ))?)?;
        let netlist = design(
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.v"),
            &library,
        )?;
        let constraints = TimingConstraints::try_from(&sdc::parse(
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.sdc"),
            &netlist,
            &library,
        )?)?;
        let spef = crate::spef::parse(include_str!("../../fixtures/rc_pipeline/rc_pipeline.spef"))?;
        let options = AnalysisOptions {
            wire_model: WireModel::EffectiveCapacitanceRamp,
            slew_thresholds: library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        let graph = build(&netlist)?;
        let mut analyzer = Analyzer::new(&netlist, &graph, &constraints, Some(&spef), &options)?;
        let timing = analyzer.run(None)?;

        for (pin, to, _, _, delay_ff, slew_ff, stimulus) in rc_pipeline_drivers::FITTED {
            let input = timing
                .paths
                .iter()
                .flat_map(|path| [&path.points, &path.capture_points])
                .flat_map(|points| points.windows(2))
                .find(|pair| pair[1].pin == pin && pair[1].transition == to)
                .map(|pair| &pair[0])
                .expect("a timed driver edge");
            let edge = graph
                .edges
                .iter()
                .find(|edge| {
                    netlist.report_name(analyzer.terminal(edge.to.0)) == pin
                        && netlist.report_name(analyzer.terminal(edge.from.0)) == input.pin
                })
                .expect("the edge that drove this path point");
            let EdgeKind::Arc { arc, .. } = edge.kind else {
                panic!("expected a cell arc at {pin}")
            };
            let v = edge.to;
            let net = analyzer.driven[v.0].expect("a driven net");
            let pi = analyzer.pi[to.index()][net.0]
                .as_ref()
                .expect("an extracted pi");
            let fit = analyzer
                .fitted_driver(
                    pi,
                    analyzer.table(v, arc, to, false, input.slew)?,
                    Some(analyzer.table(v, arc, to, true, input.slew)?),
                    to,
                )
                .ok()
                .flatten()
                .ok_or("no fit for the extracted driver")?;
            for (what, solved, recorded) in [
                ("start (ps)", fit.source.start_ps, stimulus.start),
                ("duration (ps)", fit.source.ramp_ps, stimulus.ramp),
                ("resistance (kΩ)", fit.source.rd_kohm, stimulus.rd_kohm),
                ("delay load (fF)", fit.loads.delay_ff, delay_ff),
                ("transition load (fF)", fit.loads.slew_ff, slew_ff),
            ] {
                assert!(
                    (solved - recorded).abs() <= 0.00005,
                    "{pin} {to} {what}: {solved} vs {recorded}"
                );
            }
        }
        Ok(())
    }

    fn rc_pipeline_inputs(
        library: &Library,
    ) -> R<(Netlist<'_>, TimingConstraints, crate::spef::Spef)> {
        let netlist = design(
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.v"),
            library,
        )?;
        let constraints = TimingConstraints::try_from(&sdc::parse(
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.sdc"),
            &netlist,
            library,
        )?)?;
        let spef = crate::spef::parse(include_str!("../../fixtures/rc_pipeline/rc_pipeline.spef"))?;
        Ok((netlist, constraints, spef))
    }

    /// The analysis of `rc_pipeline` under `wire_model`, for a caller that
    /// reads the fit of a driver or the timing of a wire from the analyzer.
    fn with_rc_pipeline(
        wire_model: WireModel,
        with: impl FnOnce(&Analyzer<'_, '_>, &Netlist<'_>, &TimingGraph<'_>, &TimingResult) -> R<()>,
    ) -> R<()> {
        let library = Library::from_ast(&parse_library(include_str!(
            "../../fixtures/chronos_test_stdcells.lib"
        ))?)?;
        let (netlist, constraints, spef) = rc_pipeline_inputs(&library)?;
        let options = AnalysisOptions {
            wire_model,
            slew_thresholds: library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        let graph = build(&netlist)?;
        let mut analyzer = Analyzer::new(&netlist, &graph, &constraints, Some(&spef), &options)?;
        let timing = analyzer.run(None)?;
        with(&analyzer, &netlist, &graph, &timing)
    }

    /// A load of a wire, with the delay and the slew the analysis states
    /// there.
    type WiredLoad = (String, f64, Option<f64>);

    /// The fit of the driver `pin` for its `to` edge, at the input transition
    /// the analysis gave that edge; the delay and the slew the model states
    /// at the driver, the tables at the loads of the fit; and the wire from
    /// it to each load of its net as the analysis times that edge.
    fn fit_and_wires(
        analyzer: &Analyzer<'_, '_>,
        netlist: &Netlist<'_>,
        graph: &TimingGraph<'_>,
        pin: &str,
        to: Transition,
    ) -> R<(ceff::Fit, f64, f64, Vec<WiredLoad>)> {
        let vertex = |terminal: Terminal| -> R<VertexId> {
            Ok(VertexId(
                graph
                    .vertices
                    .iter()
                    .position(|vertex| vertex.terminal == terminal)
                    .ok_or("no such pin")?,
            ))
        };
        let v = VertexId(
            graph
                .vertices
                .iter()
                .position(|vertex| netlist.report_name(vertex.terminal) == pin)
                .ok_or("no such pin")?,
        );
        let e = *graph.vertices[v.0]
            .fanin
            .first()
            .ok_or("the driver has no arc")?;
        let edge = &graph.edges[e.0];
        let EdgeKind::Arc { arc, .. } = edge.kind else {
            return Err("not an arc".into());
        };
        // The input edge that gives `to`: the rising clock edge for a
        // clock-to-output arc, the unate input otherwise.
        let from = if clock_to_output(edge) {
            Transition::Rise
        } else {
            EDGES
                .into_iter()
                .find(|from| carries(edge, *from, to))
                .ok_or("no input edge gives this output edge")?
        };
        let analysis = Analysis::Max;
        let input = worst_arrival(
            analyzer.arrivals[analysis.index()][edge.from.0].on_edge(from),
            analysis,
        )
        .ok_or("no arrival at the input")?;
        let net = analyzer.driven[v.0].ok_or("the pin drives no net")?;
        let pi = analyzer.pi[to.index()][net.0]
            .as_ref()
            .ok_or("no pi for the net")?;
        let delay = analyzer.table(v, arc, to, false, input.slew)?;
        let transition = analyzer.table(v, arc, to, true, input.slew)?;
        let fit = analyzer
            .fitted_driver(pi, delay, Some(transition), to)
            .ok()
            .flatten()
            .ok_or("no fit for the extracted driver")?;
        let driver = (
            delay.at_load(fit.loads.delay_ff),
            transition.at_load(fit.loads.slew_ff),
        );
        let mut wires = Vec::new();
        for &load in &netlist.nets[net.0].loads {
            let lv = vertex(load)?;
            let wire = analyzer.wire_to[lv.0][to.index()].ok_or("no wire to the load")?;
            let (delay, slew) = analyzer.through(wire, driver.1, to);
            wires.push((netlist.report_name(load), delay, slew));
        }
        Ok((fit, driver.0, driver.1, wires))
    }

    #[test]
    fn the_wired_rc_pipeline_drivers_match_the_recorded_fits_and_wires() -> R<()> {
        with_rc_pipeline(
            WireModel::EffectiveCapacitanceRampWire,
            |analyzer, netlist, graph, _| {
                for (pin, to, _, slew, delay_ff, slew_ff, stimulus) in rc_pipeline_drivers::WIRED {
                    let (fit, _, driver_slew, _) =
                        fit_and_wires(analyzer, netlist, graph, pin, to)?;
                    for (what, solved, recorded) in [
                        ("start (ps)", fit.source.start_ps, stimulus.start),
                        ("duration (ps)", fit.source.ramp_ps, stimulus.ramp),
                        ("resistance (kΩ)", fit.source.rd_kohm, stimulus.rd_kohm),
                        ("delay load (fF)", fit.loads.delay_ff, delay_ff),
                        ("transition load (fF)", fit.loads.slew_ff, slew_ff),
                        ("slew (ps)", driver_slew, slew),
                    ] {
                        assert!(
                            (solved - recorded).abs() <= 0.00005,
                            "{pin} {to:?} {what}: {solved} vs {recorded}"
                        );
                    }
                }
                // The buffer's falling edge fits the source of its rising
                // one, its tables being the same, and times its wires alike.
                let (rise, rise_delay, rise_slew, rise_wires) =
                    fit_and_wires(analyzer, netlist, graph, "ckbuf/Z", Transition::Rise)?;
                let (fall, fall_delay, fall_slew, fall_wires) =
                    fit_and_wires(analyzer, netlist, graph, "ckbuf/Z", Transition::Fall)?;
                assert_eq!(
                    (fall, fall_delay, fall_slew, fall_wires),
                    (rise, rise_delay, rise_slew, rise_wires)
                );
                // Each wire is the response to the slew at its driver.
                for (pin, to) in [
                    ("ckbuf/Z", Transition::Rise),
                    ("ckbuf/Z", Transition::Fall),
                    ("ff1/Q", Transition::Rise),
                    ("ff1/Q", Transition::Fall),
                    ("u1/ZN", Transition::Rise),
                    ("u1/ZN", Transition::Fall),
                ] {
                    let (_, _, driver_slew, wires) =
                        fit_and_wires(analyzer, netlist, graph, pin, to)?;
                    for (load, delay, slew) in wires {
                        let (_, _, _, at_driver, recorded_delay, recorded_slew) =
                            *rc_pipeline_drivers::WIRED_WIRES
                                .iter()
                                .find(|&&(driver, edge, at, ..)| {
                                    driver == pin && edge == to && at == load
                                })
                                .ok_or_else(|| format!("no recorded wire to {load}"))?;
                        assert!(
                            (driver_slew - at_driver).abs() <= 0.00005,
                            "{pin} {to:?}: driver slew {driver_slew} vs {at_driver}"
                        );
                        assert!(
                            (delay - recorded_delay).abs() <= 0.00005,
                            "{pin} {to:?} to {load}: delay {delay} vs {recorded_delay}"
                        );
                        assert!(
                            (slew.unwrap() - recorded_slew).abs() <= 0.00005,
                            "{pin} {to:?} to {load}: slew {} vs {recorded_slew}",
                            slew.unwrap()
                        );
                    }
                }
                Ok(())
            },
        )
    }

    /// The net `c1` of [`CLOCK_BUFFER`] with a wire of no resistance, as
    /// parsed SPEF: the same 2 fF of wire capacitance, at the two ends.
    fn clock_buffer_net_without_resistance() -> R<crate::spef::Spef> {
        Ok(crate::spef::parse(
            r#"*SPEF "IEEE 1481-1999"
*DESIGN "top"
*DIVIDER /
*DELIMITER :
*BUS_DELIMITER [ ]
*T_UNIT 1 PS
*C_UNIT 1 FF
*R_UNIT 1 KOHM
*L_UNIT 1 HENRY
*D_NET c1 2
*CONN
*I ckbuf:ZN O
*I ff1:CK I
*CAP
1 ckbuf:ZN 1
2 ff1:CK 1
*RES
1 ckbuf:ZN ff1:CK 0
*END
"#,
        )?)
    }

    #[test]
    fn a_net_without_resistance_is_a_lump_under_the_fitted_model_with_ramp_wires() -> R<()> {
        // The pi of a net without resistance is its total at the root, so
        // the fit reads the tables there; the wire has no moments, so it
        // delays nothing and keeps the slew. The analysis is the lumped one,
        // exactly: the same paths and the same annotations.
        let library = clock_buffer_library(Some(BUFFER_DELAY), Some(BUFFER_TRANSITION))?;
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net_without_resistance()?;
        let constraints = sequential(ClockPropagation::Propagated);
        let mut lumped_constraints = constraints.clone();
        lumped_constraints.wire_caps.insert("c1".to_owned(), 2.0);
        let lumped = analyze(&netlist, &lumped_constraints)?;
        let options = AnalysisOptions {
            wire_model: WireModel::EffectiveCapacitanceRampWire,
            ..AnalysisOptions::default()
        };
        let wired = analyze_with_options(&netlist, &constraints, Some(&wire), &options)?;
        assert_eq!(wired.paths, lumped.paths);
        assert_eq!(wired.annotations.cells, lumped.annotations.cells);
        // The extracted wire is stated, and delays nothing on either edge.
        assert_eq!(wired.annotations.wires.len(), 1);
        for end in [
            wired.annotations.wires[0].rise,
            wired.annotations.wires[0].fall,
        ] {
            assert_eq!(
                end,
                MinMax {
                    min: Some(0.0),
                    max: Some(0.0)
                }
            );
        }
        assert!(lumped.annotations.wires.is_empty());
        // The buffer reads its tables at the whole 3.5 fF and the clock pin
        // receives its transition unchanged, with no delay.
        let network = &path(&wired, "ff1/D", Analysis::Max).capture_points;
        near(network[2].delay, 14.0 + 0.3 * 20.0 + 0.6 * 3.5);
        near(network[2].slew, 10.0 + 0.2 * 20.0 + 0.5 * 3.5);
        near(network[3].delay, 0.0);
        assert_eq!(network[3].slew, network[2].slew);
        Ok(())
    }

    /// Keep only the clock tree, with wire capacitances in SPEF record order.
    fn fractional_clock_caps(spef: &mut crate::spef::Spef, caps: [f64; 3]) {
        spef.nets.retain(|net| net.name == "ck");
        let clock = &mut spef.nets[0];
        assert_eq!(clock.capacitors.len(), caps.len());
        for (cap, value) in clock.capacitors.iter_mut().zip(caps) {
            cap.cap_ff = value;
        }
        clock.declared_cap_ff = clock.total_cap_ff();
    }

    #[test]
    fn fractional_caps_on_a_resistance_free_clock_match_the_lumped_analysis() -> R<()> {
        let library = Library::from_ast(&parse_library(include_str!(
            "../../fixtures/chronos_test_stdcells.lib"
        ))?)?;
        let (netlist, constraints, mut spef) = rc_pipeline_inputs(&library)?;
        fractional_clock_caps(&mut spef, [0.3, 1.1, 1.2]);
        for resistor in &mut spef.nets[0].resistors {
            resistor.ohms = 0.0;
        }
        let mut lumped_constraints = constraints.clone();
        lumped_constraints.wire_caps.insert("ck".to_owned(), 2.6);
        let lumped = analyze(&netlist, &lumped_constraints)?;
        // The pin caps must be added to the sum of the wire records. Adding
        // them to the nodes first rounds the total differently.
        for wire_model in [
            WireModel::EffectiveCapacitance,
            WireModel::EffectiveCapacitanceRamp,
            WireModel::EffectiveCapacitanceRampWire,
        ] {
            let options = AnalysisOptions {
                wire_model,
                slew_thresholds: library.slew_thresholds,
                ..AnalysisOptions::default()
            };
            let wired = analyze_with_options(&netlist, &constraints, Some(&spef), &options)?;
            assert_eq!(wired.paths, lumped.paths, "{wire_model:?}");
            assert_eq!(
                wired.annotations.cells, lumped.annotations.cells,
                "{wire_model:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn fractional_caps_on_a_clock_with_a_failed_fit_match_total_load_timing() -> R<()> {
        let mut library = Library::from_ast(&parse_library(include_str!(
            "../../fixtures/chronos_test_stdcells.lib"
        ))?)?;
        let buffer = library
            .cells
            .iter_mut()
            .find(|cell| cell.name == "BUF")
            .unwrap();
        let output = buffer.pins.iter_mut().find(|pin| pin.name == "Z").unwrap();
        let arc = &mut output.timing[0];
        for delay in [&mut arc.cell_rise, &mut arc.cell_fall] {
            let Some(Table::Two { table, .. }) = delay else {
                panic!("the fixture buffer has two-axis delay tables");
            };
            // Retain the load axis, with zero delay slope and no fit.
            *table = crate::nldm::Table2d::new(
                table.axis1().to_vec(),
                table.axis2().to_vec(),
                vec![16.1, 16.1, 29.6, 29.6],
            )?;
        }
        let (netlist, constraints, mut spef) = rc_pipeline_inputs(&library)?;
        fractional_clock_caps(&mut spef, [0.5, 1.1, 1.2]);
        let run = |wire_model| {
            analyze_with_options(
                &netlist,
                &constraints,
                Some(&spef),
                &AnalysisOptions {
                    wire_model,
                    slew_thresholds: library.slew_thresholds,
                    ..AnalysisOptions::default()
                },
            )
        };
        for (wire_model, lumped_driver) in [
            (WireModel::EffectiveCapacitance, WireModel::Elmore),
            (WireModel::EffectiveCapacitanceRamp, WireModel::Elmore),
            (
                WireModel::EffectiveCapacitanceRampWire,
                WireModel::TwoMomentRamp,
            ),
        ] {
            let wired = run(wire_model)?;
            let expected = run(lumped_driver)?;
            assert_eq!(wired.paths, expected.paths, "{wire_model:?}");
            assert_eq!(wired.annotations, expected.annotations, "{wire_model:?}");
        }
        Ok(())
    }

    #[test]
    fn a_transition_table_that_fits_no_ramp_drives_the_wire_with_the_slew_it_states() -> R<()> {
        // A transition table of 1 ps at every load: a step into the lumped
        // transition load takes longer than that between the thresholds, so
        // the fit gives a step and reads the tables at the loads of that
        // step. The driver is timed as under the fitted model without the
        // ramp wire, and the wire is driven by the 1 ps the table states
        // there, as a linear edge: it delays the edge by the two-moment
        // response to that edge and hands on a slower slew.
        let library = clock_buffer_library(Some(BUFFER_DELAY), Some((1.0, 0.0, 0.0)))?;
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net()?;
        let constraints = sequential(ClockPropagation::Propagated);
        let options = |wire_model| AnalysisOptions {
            wire_model,
            ..AnalysisOptions::default()
        };
        let elmore = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitanceRamp),
        )?;
        let wired = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitanceRampWire),
        )?;
        let driver =
            |timing: &TimingResult| path(timing, "ff1/D", Analysis::Max).capture_points[2].clone();
        let (stepped, ramped) = (driver(&elmore), driver(&wired));
        assert_eq!(stepped.slew, 1.0);
        near(ramped.delay, stepped.delay);
        near(ramped.slew, 1.0);
        let load =
            |timing: &TimingResult| path(timing, "ff1/D", Analysis::Max).capture_points[3].clone();
        near(load(&elmore).delay, 2.5);
        assert_eq!(load(&elmore).slew, 1.0);
        assert!(load(&wired).delay < 2.5, "{}", load(&wired).delay);
        assert!(load(&wired).slew > 1.0, "{}", load(&wired).slew);

        // The fit is a step, and the wire is the response of the tree to the
        // linear edge of the stated slew.
        let graph = build(&netlist)?;
        let mut analyzer = Analyzer::new(
            &netlist,
            &graph,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitanceRampWire),
        )?;
        analyzer.run(None)?;
        let (fit, _, driver_slew, wires) =
            fit_and_wires(&analyzer, &netlist, &graph, "ckbuf/ZN", Transition::Rise)?;
        assert_eq!(fit.source.ramp_ps, 0.0);
        near(driver_slew, 1.0);
        let (lower, upper) = analyzer.slews.levels(Transition::Rise);
        let delays =
            wire.nets[0].two_moment_delays_ps(|connection: &crate::spef::Connection| {
                if connection.node == "ff1:CK" {
                    1.5
                } else {
                    0.0
                }
            })?;
        let expected = delays["ff1:CK"]
            .ramp_response(analyzer.slews.ramp_ps(Transition::Rise, 1.0), lower, upper)
            .ok_or("a ramp")?;
        let (_, delay, slew) = &wires[0];
        near(*delay, expected.delay_ps);
        near(slew.unwrap(), expected.transition_ps);
        Ok(())
    }

    #[test]
    fn a_delay_table_without_a_load_axis_times_the_net_as_the_ramp_model_under_the_fitted_model_with_ramp_wires(
    ) -> R<()> {
        // The delay table gives no resistance to stand behind the source, so
        // the fitted solve fails and the net is timed at its total
        // capacitance: the tables at the total, and the wire behind the slew
        // they state there, as under the ramp model. The two analyses agree
        // exactly, paths and annotations.
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &format!(
                "{}{}",
                cell(
                    "BUF",
                    &input_pin("A", "capacitance : 2.0;"),
                    &[("A", "positive_unate")],
                ),
                flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
            ),
        )?;
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net()?;
        let constraints = sequential(ClockPropagation::Propagated);
        let options = |wire_model| AnalysisOptions {
            wire_model,
            ..AnalysisOptions::default()
        };
        let ramp = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::TwoMomentRamp),
        )?;
        let wired = analyze_with_options(
            &netlist,
            &constraints,
            Some(&wire),
            &options(WireModel::EffectiveCapacitanceRampWire),
        )?;
        assert_eq!(wired.paths, ramp.paths);
        assert_eq!(wired.annotations, ramp.annotations);
        // The buffer reads its delay at the 3.5 fF of the net, 20 + 0.4 ×
        // 20 = 28 ps, and hands on its 14 ps transition; the wire is the
        // response to that edge, shorter than the Elmore delay and slower.
        let network = &path(&wired, "ff1/D", Analysis::Max).capture_points;
        near(network[2].delay, 28.0);
        near(network[2].slew, 14.0);
        assert!(network[3].delay < 2.5, "{}", network[3].delay);
        assert!(network[3].slew > 14.0, "{}", network[3].slew);
        Ok(())
    }

    /// Runs `ngspice -b` on `deck` in a directory of its own, removed
    /// afterwards, and returns its output, failing the test with it when
    /// ngspice does not succeed.
    fn simulate(ngspice: &std::path::Path, deck: &str) -> R<String> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        let dir = std::env::temp_dir().join(format!(
            "chronos-sta-{}-{}",
            std::process::id(),
            nanos.as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        std::fs::write(dir.join("deck.cir"), deck)?;
        let output = std::process::Command::new(ngspice)
            .arg("-b")
            .arg("deck.cir")
            .current_dir(&dir)
            .output()?;
        let _ = std::fs::remove_dir_all(&dir);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "ngspice failed on {deck}:\n{text}");
        Ok(text)
    }

    /// A `.meas tran` result of an ngspice output, in ps.
    fn measurement(output: &str, name: &str) -> R<f64> {
        let line = output
            .lines()
            .find(|line| line.split_whitespace().next() == Some(name));
        let value = line
            .and_then(|line| line.split_whitespace().nth(2))
            .ok_or_else(|| format!("no measurement {name}:\n{output}"))?;
        Ok(value.parse::<f64>()? * 1e12)
    }

    /// A clock buffer driving three loads of no capacitance over `c1`, `l1`,
    /// `l3` and `l5`.
    const TRUNK: &str = "module top (clk);\n  input clk;\n  wire c1;\n  BUF ckbuf (.A(clk), .ZN(c1));\n  LOAD l1 (.I(c1));\n  LOAD l3 (.I(c1));\n  LOAD l5 (.I(c1));\nendmodule\n";

    /// The net `c1` of [`TRUNK`] as the trunk-dominated tree of the `spef`
    /// tests: from the buffer two 800 Ω sections with 5 fF at each node,
    /// then from the second a 100 Ω stub to 3 fF and a branch of two 200 Ω
    /// sections with 5 and 8 fF. `l1` sits at the first node of the trunk,
    /// `l3` at the end of the stub and `l5` at that of the branch.
    fn trunk_dominated_net() -> R<crate::spef::Spef> {
        Ok(crate::spef::parse(
            r#"*SPEF "IEEE 1481-1999"
*DESIGN "top"
*DIVIDER /
*DELIMITER :
*BUS_DELIMITER [ ]
*T_UNIT 1 PS
*C_UNIT 1 FF
*R_UNIT 1 KOHM
*L_UNIT 1 HENRY
*D_NET c1 26
*CONN
*I ckbuf:ZN O
*I l1:I I
*I l3:I I
*I l5:I I
*CAP
1 l1:I 5
2 n2 5
3 l3:I 3
4 n4 5
5 l5:I 8
*RES
1 ckbuf:ZN l1:I 0.8
2 l1:I n2 0.8
3 n2 l3:I 0.1
4 n2 n4 0.2
5 n4 l5:I 0.2
*END
"#,
        )?)
    }

    // The widest relative errors the test allows between the model and
    // ngspice-47 behind a fitted driver on the trunk-dominated tree: at the
    // root, where the pi model stands for the tree; at the end of the stub
    // and of the branch; and at `n1` on the trunk next to the driver, where
    // two moments describe the response badly whatever drives it. The
    // buffer of the fixture library fits a step there, since the step into
    // the far capacitance of the tree already takes longer than its
    // tabulated transition: its root jumps, and a linear edge of the stated
    // slew stands badly for it. A slower transition table fits a ramp.
    const TRUNK_STEP_BOUNDS: (f64, f64, f64, f64, f64, f64) = (0.04, 0.25, 0.34, 0.32, 0.34, 0.32);
    const TRUNK_RAMP_BOUNDS: (f64, f64, f64, f64, f64, f64) =
        (0.005, 0.01, 0.005, 0.21, 0.10, 0.20);

    #[test]
    fn ngspice_drives_a_trunk_dominated_tree_behind_the_fitted_driver() -> R<()> {
        // Reproduce with `cargo test -p chronos --lib ngspice_drives_a_trunk -- --nocapture`.
        let caller = std::env::current_dir()?;
        let Some((ngspice, _)) =
            std::env::var_os("PATH").and_then(|path| ngspice_on_path(&caller, &path))
        else {
            no_ngspice("the trunk-dominated tree was not simulated");
            return Ok(());
        };
        use std::fmt::Write as _;
        let load = format!(
            "  cell (LOAD) {{\n{}}}\n",
            input_pin("I", "capacitance : 0.0;")
        );
        let spef = trunk_dominated_net()?;
        let constraints = TimingConstraints {
            clocks: [(
                "clk".to_owned(),
                Clock {
                    period: 100.0,
                    waveform: vec![0.0, 50.0],
                    propagation: ClockPropagation::Propagated,
                    sources: vec!["clk".to_owned()],
                    ..Default::default()
                },
            )]
            .into(),
            inputs: [(
                "clk".to_owned(),
                InputConstraint {
                    transition_rise: 20.0,
                    transition_fall: 20.0,
                    driving_cell: Default::default(),
                    reference: InputReference::Unclocked { min: 0.0, max: 0.0 },
                },
            )]
            .into(),
            ..Default::default()
        };
        let options = AnalysisOptions {
            wire_model: WireModel::EffectiveCapacitanceRampWire,
            slew_thresholds: SlewThresholds {
                lower_rise: 20.0,
                upper_rise: 80.0,
                lower_fall: 20.0,
                upper_fall: 80.0,
                ..SlewThresholds::default()
            },
            ..AnalysisOptions::default()
        };
        // The deck: the fitted source behind its resistance at the root of
        // the tree, as the analysis assembles it.
        fn node(name: &str) -> &str {
            match name {
                "ckbuf:ZN" => "root",
                "l1:I" => "n1",
                "l3:I" => "n3",
                "l5:I" => "n5",
                other => other,
            }
        }
        let net = &spef.nets[0];
        let mut elements = String::new();
        let mut resistance = 0.0;
        for (index, resistor) in net.resistors.iter().enumerate() {
            writeln!(
                elements,
                "R{index} {} {} {}k",
                node(&resistor.from),
                node(&resistor.to),
                resistor.ohms / 1e3
            )?;
            resistance += resistor.ohms / 1e3;
        }
        let mut capacitance = 0.0;
        for (index, capacitor) in net.capacitors.iter().enumerate() {
            writeln!(
                elements,
                "C{index} {} 0 {}f",
                node(&capacitor.node),
                capacitor.cap_ff
            )?;
            capacitance += capacitor.cap_ff;
        }
        let elmore = net.elmore_delays_from_ps("ckbuf:ZN", &[])?;
        for (what, transition, bounds) in [
            (
                "the fixture buffer, a step source",
                BUFFER_TRANSITION,
                TRUNK_STEP_BOUNDS,
            ),
            (
                "a slower transition table, a ramp source",
                (20.0, 0.3, 0.8),
                TRUNK_RAMP_BOUNDS,
            ),
        ] {
            let library = library_with(
                CONSTRAINT_TEMPLATES,
                &format!(
                    "{}{load}",
                    loaded_cell(
                        "BUF",
                        "positive_unate",
                        Some(BUFFER_DELAY),
                        Some(BUFFER_DELAY),
                        Some(transition),
                        Some(transition)
                    )
                ),
            )?;
            let netlist = design(TRUNK, &library)?;
            let graph = build(&netlist)?;
            let mut analyzer =
                Analyzer::new(&netlist, &graph, &constraints, Some(&spef), &options)?;
            analyzer.run(None)?;
            let (fit, driver_delay, driver_slew, wires) =
                fit_and_wires(&analyzer, &netlist, &graph, "ckbuf/ZN", Transition::Rise)?;
            let (lower, upper) = analyzer.slews.levels(Transition::Rise);
            eprintln!(
                "\n{what}: transition table {transition:?}; source {:?}, loads {:?}; \
                 delay {driver_delay:.4} ps, slew {driver_slew:.4} ps",
                fit.source, fit.loads
            );
            // A ramp that starts before zero is shifted to start at zero:
            // the crossing at the root shifts with it, the delays after the
            // root and the transitions do not.
            let shift = -fit.source.start_ps.min(0.0);
            let start = fit.source.start_ps + shift;
            let end = start + fit.source.ramp_ps;
            let stop = end + 5.0 * (fit.source.rd_kohm + resistance) * capacitance;
            // The source from time zero on: a step of 1 as, or a ramp from
            // its start.
            let source = if fit.source.ramp_ps == 0.0 {
                format!("PWL(0 0 {start:.4}p 0 {:.6}p 1 {stop:.4}p 1)", start + 1e-6)
            } else {
                format!("PWL(0 0 {start:.4}p 0 {end:.4}p 1 {stop:.4}p 1)")
            };
            let mut deck = format!(
                "* the trunk-dominated tree behind {what}\n\
                 Vsrc src 0 {source}\n\
                 Rd src root {}k\n{elements}",
                (fit.source.rd_kohm * 1e4).round() / 1e4,
            );
            deck.push_str(".option reltol=1e-6 abstol=1e-20 vntol=1e-10 chgtol=1e-26\n");
            writeln!(deck, ".tran {:.6}p {stop:.4}p", stop / 20_000.0)?;
            writeln!(
                deck,
                ".meas tran t_root WHEN v(root) = 0.5 RISE=1\n\
                 .meas tran s_root TRIG v(root) VAL={lower} RISE=1 TARG v(root) VAL={upper} RISE=1"
            )?;
            for (load, _, _) in &wires {
                // The report writes a pin as `instance/pin` and the file as
                // `instance:pin`.
                let name = load.replace('/', ":");
                let n = node(&name);
                writeln!(
                    deck,
                    ".meas tran d_{n} TRIG v(root) VAL=0.5 RISE=1 TARG v({n}) VAL=0.5 RISE=1\n\
                     .meas tran s_{n} TRIG v({n}) VAL={lower} RISE=1 TARG v({n}) VAL={upper} RISE=1"
                )?;
            }
            deck.push_str(".end\n");
            eprint!("{deck}");
            let text = simulate(&ngspice, &deck)?;

            // The driver: the fitted source at the root of the real tree,
            // which the pi model stands for.
            let root_delay = measurement(&text, "t_root")? - shift;
            let root_slew = measurement(&text, "s_root")?;
            let delay_error = driver_delay / root_delay - 1.0;
            let slew_error = driver_slew / root_slew - 1.0;
            eprintln!(
                "at the root: delay {driver_delay:.4} against {root_delay:.4} ps ({:+.2} %); \
                 slew {driver_slew:.4} against {root_slew:.4} ps ({:+.2} %)",
                100.0 * delay_error,
                100.0 * slew_error
            );
            for (error, bound, kind) in [
                (delay_error, bounds.0, "the crossing"),
                (slew_error, bounds.1, "the transition"),
            ] {
                assert!(
                    error.abs() <= bound,
                    "{what}, at the root: {kind} error {error:+.4}"
                );
            }

            // The wire at each load, with the Elmore delay beside the model.
            for (load, delay, slew) in &wires {
                let name = load.replace('/', ":");
                let n = node(&name);
                let sim_delay = measurement(&text, &format!("d_{n}"))?;
                let sim_slew = measurement(&text, &format!("s_{n}"))?;
                let slew = slew.ok_or("a resistive load has a slew")?;
                let delay_error = delay / sim_delay - 1.0;
                let slew_error = slew / sim_slew - 1.0;
                eprintln!(
                    "{n}: delay {delay:.4} against {sim_delay:.4} ps ({:+.2} %), \
                     Elmore {:.4}; slew {slew:.4} against {sim_slew:.4} ps ({:+.2} %)",
                    100.0 * delay_error,
                    elmore[&name],
                    100.0 * slew_error
                );
                let (delay_bound, slew_bound) = if n == "n1" {
                    (bounds.4, bounds.5)
                } else {
                    (bounds.2, bounds.3)
                };
                assert!(
                    delay_error.abs() <= delay_bound,
                    "{what}, {n}: delay error {delay_error:+.4}"
                );
                assert!(
                    slew_error.abs() <= slew_bound,
                    "{what}, {n}: slew error {slew_error:+.4}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn the_fitted_driver_is_invariant_to_normalization_of_its_transition_table() -> R<()> {
        let wire = clock_buffer_net()?;
        let constraints = sequential(ClockPropagation::Propagated);
        let at_derate = |derate: f64| -> R<(f64, f64)> {
            let (a, b, c) = BUFFER_TRANSITION;
            let library = clock_buffer_library(
                Some(BUFFER_DELAY),
                Some((a / derate, b / derate, c / derate)),
            )?;
            let netlist = design(CLOCK_BUFFER, &library)?;
            let options = AnalysisOptions {
                wire_model: WireModel::EffectiveCapacitanceRamp,
                slew_thresholds: SlewThresholds {
                    derate,
                    ..library.slew_thresholds
                },
                ..AnalysisOptions::default()
            };
            let timing = analyze_with_options(&netlist, &constraints, Some(&wire), &options)?;
            let buffer = &path(&timing, "ff1/D", Analysis::Max).capture_points[2];
            Ok((buffer.delay, buffer.slew * derate))
        };
        let (delay, slew) = at_derate(1.0)?;
        assert!(delay > 20.0 && delay < 22.1, "{delay}");
        let normalized = at_derate(0.8)?;
        near(normalized.0, delay);
        near(normalized.1, slew);
        Ok(())
    }

    #[test]
    fn a_negative_fitted_transition_uses_total_load_for_both_clock_annotations() -> R<()> {
        // At the total (3.5 fF) the transition is 0.5 ps. The step's
        // effective slew load lies beyond 4 fF, where the table is negative.
        let mut library = clock_buffer_library(Some(BUFFER_DELAY), None)?;
        let transition = Table::One {
            variable_1: Variable::TotalOutputNetCapacitance,
            table: crate::nldm::Table1d::new(vec![1.0, 3.5], vec![3.0, 0.5])?,
        };
        let arc = &mut library.cells[0].pins[1].timing[0];
        arc.rise_transition = Some(transition.clone());
        arc.fall_transition = Some(transition);
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net()?;
        let options = AnalysisOptions {
            wire_model: WireModel::EffectiveCapacitanceRamp,
            ..AnalysisOptions::default()
        };
        for propagation in [ClockPropagation::Ideal, ClockPropagation::Propagated] {
            let constraints = sequential(propagation);
            let timing = analyze_with_options(&netlist, &constraints, Some(&wire), &options)?;
            near(buffer_annotation(&timing, &netlist, Analysis::Max), 22.1);
            if propagation == ClockPropagation::Propagated {
                let buffer = &path(&timing, "ff1/D", Analysis::Max).capture_points[2];
                near(buffer.delay, 22.1);
                near(buffer.slew, 0.5);
            }
        }
        Ok(())
    }

    #[test]
    fn the_loads_of_a_driver_give_the_timing_the_analysis_reports() -> R<()> {
        let library = Library::from_ast(&parse_library(include_str!(
            "../../fixtures/chronos_test_stdcells.lib"
        ))?)?;
        let (netlist, constraints, spef) = rc_pipeline_inputs(&library)?;
        for wire_model in WireModel::ALL {
            let options = AnalysisOptions {
                wire_model,
                slew_thresholds: library.slew_thresholds,
                ..AnalysisOptions::default()
            };
            let timing = analyze_with_options(&netlist, &constraints, Some(&spef), &options)?;
            let (mut arcs, mut effective) = (0, 0);
            for pair in timing.paths.iter().flat_map(|path| path.points.windows(2)) {
                let [from, to] = pair else { unreachable!() };
                let instance = |pin: &str| pin.split_once('/').map(|(name, _)| name.to_owned());
                if instance(&from.pin).is_none() || instance(&from.pin) != instance(&to.pin) {
                    continue;
                }
                let loads = driver_loads(
                    &netlist,
                    &constraints,
                    Some(&spef),
                    &options,
                    &from.pin,
                    &to.pin,
                    to.transition,
                    from.slew,
                )?;
                let [driver] = loads.as_slice() else {
                    panic!("{wire_model:?} {}: {loads:?}", to.pin)
                };
                assert_eq!(driver.delay, to.delay, "{wire_model:?} {}", to.pin);
                assert_eq!(driver.slew, to.slew, "{wire_model:?} {}", to.pin);
                assert_eq!(Some(driver.total_ff), to.cap, "{wire_model:?} {}", to.pin);
                arcs += 1;
                if let DriverLoad::Effective(load) = driver.load {
                    effective += 1;
                    near(driver.pi.unwrap().total_ff(), driver.total_ff);
                    assert!(load.delay_ff < driver.total_ff, "{}", to.pin);
                    assert!(load.slew_ff > driver.total_ff, "{}", to.pin);
                } else {
                    assert_eq!(driver.load, DriverLoad::Total, "{}", to.pin);
                }
            }
            assert!(arcs > 0);
            let solves = matches!(
                wire_model,
                WireModel::EffectiveCapacitance
                    | WireModel::EffectiveCapacitanceRamp
                    | WireModel::EffectiveCapacitanceRampWire
            );
            assert_eq!(effective > 0, solves, "{wire_model:?}");
        }
        Ok(())
    }

    #[test]
    fn the_loads_of_a_driver_state_why_its_net_is_read_at_its_total() -> R<()> {
        let falling = Table::One {
            variable_1: Variable::TotalOutputNetCapacitance,
            table: crate::nldm::Table1d::new(vec![1.0, 3.5], vec![3.0, 0.5])?,
        };
        let flat = Some((14.0, 0.3, 0.0));
        // The step model reads the transition table once it has its loads; the
        // fitted solve reads the negative value on its way to them.
        for (delay, transition, stepped, fitted) in [
            (
                flat,
                None,
                LoadFallback::Resistance,
                LoadFallback::Resistance,
            ),
            (
                Some(BUFFER_DELAY),
                Some(falling),
                LoadFallback::Transition,
                LoadFallback::Response,
            ),
        ] {
            let mut library = clock_buffer_library(delay, Some(BUFFER_TRANSITION))?;
            if let Some(table) = transition {
                library.cells[0].pins[1].timing[0].rise_transition = Some(table);
            }
            let netlist = design(CLOCK_BUFFER, &library)?;
            let wire = clock_buffer_net()?;
            let constraints = sequential(ClockPropagation::Propagated);
            for (wire_model, reason) in [
                (WireModel::EffectiveCapacitance, stepped),
                (WireModel::EffectiveCapacitanceRamp, fitted),
                (WireModel::EffectiveCapacitanceRampWire, fitted),
            ] {
                let options = AnalysisOptions {
                    wire_model,
                    ..AnalysisOptions::default()
                };
                let loads = |to: &str| {
                    driver_loads(
                        &netlist,
                        &constraints,
                        Some(&wire),
                        &options,
                        "ckbuf/A",
                        to,
                        Transition::Rise,
                        20.0,
                    )
                };
                let loaded = loads("ckbuf/ZN")?;
                assert_eq!(loaded.len(), 1);
                assert_eq!(loaded[0].load, DriverLoad::Fallback(reason));
                near(loaded[0].total_ff, 3.5);
                assert_eq!(loads("ff1/Q")?, [], "no such arc");
            }
        }
        Ok(())
    }

    #[test]
    fn a_delay_table_without_a_load_axis_times_the_net_at_its_total_under_the_fitted_model() -> R<()>
    {
        // The tables of the test cells run over the input transition alone,
        // so the delay table gives no resistance to stand behind the source:
        // the fitted solve fails with its typed error and the STA caller
        // times the net at its total capacitance, as under the Elmore model.
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &format!(
                "{}{}",
                cell(
                    "BUF",
                    &input_pin("A", "capacitance : 2.0;"),
                    &[("A", "positive_unate")],
                ),
                flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
            ),
        )?;
        let netlist = design(CLOCK_BUFFER, &library)?;
        let wire = clock_buffer_net()?;
        let constraints = sequential(ClockPropagation::Propagated);
        let elmore = analyze_with_spef(&netlist, &constraints, &wire)?;
        let options = AnalysisOptions {
            wire_model: WireModel::EffectiveCapacitanceRamp,
            ..AnalysisOptions::default()
        };
        let fitted = analyze_with_options(&netlist, &constraints, Some(&wire), &options)?;
        assert_eq!(fitted.paths, elmore.paths);
        assert_eq!(fitted.annotations, elmore.annotations);
        // The buffer reads its table at the 3.5 fF of the net, 20 + 0.4 ×
        // 20 = 28 ps, as a net without parasitics would have it, and the
        // clock reaches the register 2.5 ps later.
        let setup = path(&fitted, "ff1/D", Analysis::Max);
        let network = &setup.capture_points;
        assert_eq!(network[3].pin, "ff1/CK");
        near(network[2].delay, 28.0);
        near(network[3].delay, 2.5);
        near(network[3].arrival, 100.0 + 30.5);
        Ok(())
    }

    /// A latch `name` that opens on the `opens` edge of its enable `E` and
    /// closes on the other edge: its data-to-output arc is combinational and
    /// positive_unate, of 2 ps delay; its enable-to-output arc is on the
    /// opening edge, of 1 ps delay; both have a 1 ps transition; and its
    /// setup and hold checks at `D` against the closing edge are zero.
    fn latch(name: &str, opens: Transition) -> String {
        let enable = match opens {
            Transition::Rise => "E",
            Transition::Fall => "E'",
        };
        let (opening, closing) = match opens {
            Transition::Rise => ("rising", "falling"),
            Transition::Fall => ("falling", "rising"),
        };
        let check = |kind: &str| {
            format!(
                "      timing () {{\n        related_pin : \"E\"; timing_type : {kind}_{closing};\n        rise_constraint (c) {{ values ( \"0.0, 0.0\", \"0.0, 0.0\" ); }}\n        fall_constraint (c) {{ values ( \"0.0, 0.0\", \"0.0, 0.0\" ); }}\n      }}\n"
            )
        };
        let arc = |related: &str, tail: &str, delay: f64| {
            let table = |kind: &str, value: f64| {
                format!("{kind} (t) {{ values ( \"{value}, {value}\" ); }}")
            };
            format!(
                "      timing () {{\n        related_pin : \"{related}\"; {tail}\n        {}\n        {}\n        {}\n        {}\n      }}\n",
                table("cell_rise", delay),
                table("cell_fall", delay),
                table("rise_transition", 1.0),
                table("fall_transition", 1.0),
            )
        };
        format!(
            "  cell ({name}) {{\n    latch (IQ, IQN) {{ enable : \"{enable}\"; data_in : \"D\"; }}\n    pin (E) {{ direction : input; capacitance : 1.0; }}\n    pin (D) {{\n      direction : input; capacitance : 1.0;\n{}{}\n    }}\n    pin (Q) {{\n      direction : output;\n{}{}\n    }}\n  }}\n",
            check("setup"),
            check("hold"),
            arc("D", "timing_sense : positive_unate; timing_type : combinational;", 2.0),
            arc("E", &format!("timing_sense : non_unate; timing_type : {opening}_edge;"), 1.0),
        )
    }

    /// A buffer `name` of a constant `delay` ps and a 1 ps transition.
    fn buffer(name: &str, delay: f64) -> String {
        let table =
            |kind: &str, value: f64| format!("{kind} (t) {{ values ( \"{value}, {value}\" ); }}");
        format!(
            "  cell ({name}) {{\n    pin (A) {{ direction : input; capacitance : 1.0; }}\n    pin (Z) {{\n      direction : output;\n      timing () {{\n        related_pin : \"A\"; timing_sense : positive_unate;\n        {}\n        {}\n        {}\n        {}\n      }}\n    }}\n  }}\n",
            table("cell_rise", delay),
            table("cell_fall", delay),
            table("rise_transition", 1.0),
            table("fall_transition", 1.0),
        )
    }

    /// A cell `name` whose output `Z` follows either input, `A` or `B`, by
    /// an arc of the sense `sense`, a constant `delay` ps and a 1 ps
    /// transition. With `non_unate` arcs a clock that reaches both inputs
    /// reconverges at `Z`, the early arrival by the one input and the late
    /// one by the other.
    fn two_input(name: &str, sense: &str, delay: f64) -> String {
        let table =
            |kind: &str, value: f64| format!("{kind} (t) {{ values ( \"{value}, {value}\" ); }}");
        let arc = |related: &str| {
            format!(
                "      timing () {{\n        related_pin : \"{related}\"; timing_sense : {sense};\n        {}\n        {}\n        {}\n        {}\n      }}\n",
                table("cell_rise", delay),
                table("cell_fall", delay),
                table("rise_transition", 1.0),
                table("fall_transition", 1.0),
            )
        };
        format!(
            "  cell ({name}) {{\n    pin (A) {{ direction : input; capacitance : 1.0; }}\n    pin (B) {{ direction : input; capacitance : 1.0; }}\n    pin (Z) {{\n      direction : output;\n{}{}    }}\n  }}\n",
            arc("A"),
            arc("B")
        )
    }

    /// Two clocks of 100 ps, `p1` with the waveform `{0 40}` on `ck1` and
    /// `p2` with `{50 90}` on `ck2`, each launched with a 10 ps transition;
    /// `d` arrives `arrival` ps after the rising edge of `p1` with a 10 ps
    /// transition; `z` is checked against `p1` with no external delay and
    /// drives 3 fF.
    fn two_phase(arrival: f64) -> TimingConstraints {
        let clock = |waveform: &[f64], source: &str| Clock {
            period: 100.0,
            waveform: waveform.to_vec(),
            propagation: ClockPropagation::Ideal,
            sources: vec![source.to_owned()],
            transition: Latency {
                min: RiseFall {
                    rise: 10.0,
                    fall: 10.0,
                },
                max: RiseFall {
                    rise: 10.0,
                    fall: 10.0,
                },
            },
            ..Default::default()
        };
        let port = |reference: InputReference| InputConstraint {
            transition_rise: 10.0,
            transition_fall: 10.0,
            driving_cell: Default::default(),
            reference,
        };
        TimingConstraints {
            clocks: [
                ("p1".to_owned(), clock(&[0.0, 40.0], "ck1")),
                ("p2".to_owned(), clock(&[50.0, 90.0], "ck2")),
            ]
            .into(),
            inputs: [
                (
                    "ck1".to_owned(),
                    port(InputReference::Unclocked { min: 0.0, max: 0.0 }),
                ),
                (
                    "ck2".to_owned(),
                    port(InputReference::Unclocked { min: 0.0, max: 0.0 }),
                ),
                (
                    "d".to_owned(),
                    port(InputReference::clock("p1", arrival, arrival)),
                ),
            ]
            .into(),
            outputs: [("z".to_owned(), OutputConstraint::new("p1", 0.0, 0.0, 3.0))].into(),
            wire_caps: BTreeMap::new(),
            clock_groups: Vec::new(),
            interclock_uncertainty: Default::default(),
            exceptions: Vec::new(),
            derate: Default::default(),
            disabled: Vec::new(),
            case_values: Vec::new(),
            clock_gating: Default::default(),
            drive_limits: Default::default(),
            min_pulse_widths: Default::default(),
        }
    }

    /// The two-phase chain `d -> l1 (p1) -> g1 -> l2 (p2) -> g2 -> l3 (p1) -> z`,
    /// with the buffers `g1` and `g2` of the library.
    fn chain(g1: &str, g2: &str) -> String {
        format!(
            "module top (ck1, ck2, d, z);\n  input ck1, ck2, d;\n  output z;\n  wire q1, n1, q2, n2;\n  LATH l1 (.E(ck1), .D(d), .Q(q1));\n  {g1} g1 (.A(q1), .Z(n1));\n  LATH l2 (.E(ck2), .D(n1), .Q(q2));\n  {g2} g2 (.A(q2), .Z(n2));\n  LATH l3 (.E(ck1), .D(n2), .Q(z));\nendmodule\n"
        )
    }

    /// The two-phase loop `l1 (p1) -> g1 -> l2 (p2) -> g2 -> l1`, with `z`
    /// the output of `l1`.
    fn flip_flop_loop(g1: &str, g2: &str) -> String {
        format!(
            "module top (ck1, ck2, z);\n  input ck1, ck2;\n  output z;\n  wire n1, q2, n2;\n  LATH l1 (.E(ck1), .D(n2), .Q(z));\n  {g1} g1 (.A(z), .Z(n1));\n  LATH l2 (.E(ck2), .D(n1), .Q(q2));\n  {g2} g2 (.A(q2), .Z(n2));\nendmodule\n"
        )
    }

    /// The latches a path borrows from with the time and the limit it
    /// states for each.
    fn borrows(path: &Path) -> Vec<(&str, (f64, f64))> {
        path.borrows
            .iter()
            .map(|borrow| (borrow.pin.as_str(), (borrow.borrowed, borrow.limit)))
            .collect()
    }

    /// The arrival of the worst path through `pin` under `analysis`.
    fn pin_arrival(timing: &TimingResult, pin: &str, analysis: Analysis) -> f64 {
        timing
            .slacks
            .iter()
            .find(|slack| slack.pin == pin && slack.analysis == analysis)
            .unwrap_or_else(|| panic!("no {analysis:?} slack at {pin}"))
            .arrival
    }

    #[test]
    fn a_latch_borrows_while_open_and_launches_from_its_opening_edge_otherwise() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G60", 60.0) + &buffer("G20", 20.0)),
        )?;
        let netlist = design(&chain("G60", "G20"), &library)?;
        let timing = analyze(&netlist, &two_phase(0.0))?;

        // `d` arrives as `l1` opens and goes straight through; the gate
        // brings it to `l2` at 62 ps, 12 ps after `l2` opened at 50 ps, so
        // `l2` lends it those 12 ps of the 40 ps it is open: the check at
        // `l2/D` is against the closing edge at 90 ps.
        let at_l2 = path(&timing, "l2/D", Analysis::Max);
        check(at_l2, 62.0, 90.0, 28.0);
        assert_eq!(
            borrows(at_l2),
            [("l1/D", (0.0, 40.0)), ("l2/D", (12.0, 40.0))]
        );
        adjusted(at_l2, Adjustment::Setup(0.0), 0.0);
        assert_eq!(at_l2.startpoint, "d");
        // `l2` launches the data as it arrives, at 64 ps; `l3` is shut then
        // and opens next at 100 ps, so the data is captured by the closing
        // edge at 140 ps, not by the one at 40 ps the launch from `p1`
        // would have named.
        let at_l3 = path(&timing, "l3/D", Analysis::Max);
        check(at_l3, 84.0, 140.0, 56.0);
        assert_eq!(
            borrows(at_l3),
            [
                ("l1/D", (0.0, 40.0)),
                ("l2/D", (12.0, 40.0)),
                ("l3/D", (0.0, 40.0))
            ]
        );
        adjusted(at_l3, Adjustment::Setup(0.0), 0.0);
        let at_l1 = path(&timing, "l1/D", Analysis::Max);
        check(at_l1, 0.0, 40.0, 40.0);
        assert_eq!(borrows(at_l1), [("l1/D", (0.0, 40.0))]);
        // `l3` holds the data for its opening edge at 100 ps and launches
        // at 102 ps, a cycle later than the data left `d`: the path behind
        // the latch is reported on the cycle of its own capture, and the
        // output too.
        let to_z = path(&timing, "z", Analysis::Max);
        check(to_z, 2.0, 100.0, 98.0);
        assert_eq!(
            pins(to_z),
            [
                "d", "l1/D", "l1/Q", "g1/A", "g1/Z", "l2/D", "l2/Q", "g2/A", "g2/Z", "l3/D",
                "l3/Q", "z"
            ]
        );
        assert_eq!(
            borrows(to_z),
            [
                ("l1/D", (0.0, 40.0)),
                ("l2/D", (12.0, 40.0)),
                ("l3/D", (0.0, 40.0))
            ]
        );
        near(to_z.points[0].arrival, -100.0);
        near(to_z.points[5].arrival, -38.0);
        near(to_z.points[9].arrival, -16.0);
        near(to_z.points[10].arrival, 2.0);
        near(to_z.points[10].delay, 18.0);
        check_pin_slacks(&timing, to_z, "l3/Q");
        // The hold checks are against the closing edges, the data a period
        // on where the launch precedes the closing edge in the cycle.
        check(path(&timing, "l1/D", Analysis::Min), 100.0, 40.0, 60.0);
        check(path(&timing, "l2/D", Analysis::Min), 161.0, 90.0, 71.0);
        check(path(&timing, "l3/D", Analysis::Min), 71.0, 40.0, 31.0);
        check(path(&timing, "z", Analysis::Min), 1.0, 0.0, 1.0);
        assert!(timing
            .paths
            .iter()
            .all(|path| path.analysis == Analysis::Max || path.borrows.is_empty()));
        Ok(())
    }

    #[test]
    fn a_latch_lends_nothing_to_data_that_waits_for_its_opening_edge() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G20", 20.0)),
        )?;
        let netlist = design(&chain("G20", "G20"), &library)?;
        let timing = analyze(&netlist, &two_phase(0.0))?;

        let at_l2 = path(&timing, "l2/D", Analysis::Max);
        check(at_l2, 22.0, 90.0, 68.0);
        assert_eq!(
            borrows(at_l2),
            [("l1/D", (0.0, 40.0)), ("l2/D", (0.0, 40.0))]
        );
        let at_l3 = path(&timing, "l3/D", Analysis::Max);
        check(at_l3, 72.0, 140.0, 68.0);
        assert_eq!(
            borrows(at_l3),
            [
                ("l1/D", (0.0, 40.0)),
                ("l2/D", (0.0, 40.0)),
                ("l3/D", (0.0, 40.0))
            ]
        );
        assert_eq!(
            pins(at_l3),
            ["d", "l1/D", "l1/Q", "g1/A", "g1/Z", "l2/D", "l2/Q", "g2/A", "g2/Z", "l3/D"]
        );
        near(at_l3.points[6].arrival, 52.0);
        near(at_l3.points[6].delay, 30.0);
        let to_z = path(&timing, "z", Analysis::Max);
        check(to_z, 2.0, 100.0, 98.0);
        Ok(())
    }

    #[test]
    fn two_latches_in_turn_borrow_from_the_time_behind_them() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G60", 60.0) + &buffer("G45", 45.0)),
        )?;
        let netlist = design(&chain("G60", "G45"), &library)?;
        let timing = analyze(&netlist, &two_phase(0.0))?;

        // `l2` borrows 12 ps and launches at 64 ps; 45 ps later the data
        // reaches `l3` at 109 ps, 9 ps after `l3` opened at 100 ps, and `l3`
        // borrows those in turn: both fit within the 40 ps each is open.
        let at_l3 = path(&timing, "l3/D", Analysis::Max);
        check(at_l3, 109.0, 140.0, 31.0);
        assert_eq!(
            borrows(at_l3),
            [
                ("l1/D", (0.0, 40.0)),
                ("l2/D", (12.0, 40.0)),
                ("l3/D", (9.0, 40.0))
            ]
        );
        let to_z = path(&timing, "z", Analysis::Max);
        check(to_z, 11.0, 100.0, 89.0);
        assert_eq!(
            borrows(to_z),
            [
                ("l1/D", (0.0, 40.0)),
                ("l2/D", (12.0, 40.0)),
                ("l3/D", (9.0, 40.0))
            ]
        );
        Ok(())
    }

    #[test]
    fn data_that_reaches_a_latch_after_its_closing_edge_less_setup_fails_there() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G95", 95.0) + &buffer("G20", 20.0)),
        )?;
        let netlist = design(&chain("G95", "G20"), &library)?;
        let timing = analyze(&netlist, &two_phase(0.0))?;

        // The data reaches `l2/D` at 97 ps, after `l2` closed at 90 ps: it
        // needed 47 ps of the 40 ps the latch lends, and the setup check
        // fails by the 7 ps it came late.
        let at_l2 = path(&timing, "l2/D", Analysis::Max);
        check(at_l2, 97.0, 90.0, -7.0);
        assert_eq!(
            borrows(at_l2),
            [("l1/D", (0.0, 40.0)), ("l2/D", (47.0, 40.0))]
        );
        // `l2` holds the data for its next opening edge, at 150 ps, and the
        // path behind it counts from that edge.
        let at_l3 = path(&timing, "l3/D", Analysis::Max);
        check(at_l3, 72.0, 140.0, 68.0);
        assert_eq!(
            borrows(at_l3),
            [
                ("l1/D", (0.0, 40.0)),
                ("l2/D", (47.0, 40.0)),
                ("l3/D", (0.0, 40.0))
            ]
        );
        // The path is reported on the cycle of the launch from `l2`.
        near(at_l3.points[5].arrival, -3.0);
        near(at_l3.points[6].arrival, 52.0);
        let to_z = path(&timing, "z", Analysis::Max);
        check(to_z, 2.0, 100.0, 98.0);
        near(timing.worst_negative_slack(), -7.0);
        Ok(())
    }

    #[test]
    fn data_arriving_while_a_latch_is_shut_does_not_reach_its_output_before_the_opening_edge(
    ) -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G20", 20.0)),
        )?;
        let netlist = design(&chain("G20", "G20"), &library)?;
        let timing = analyze(&netlist, &two_phase(0.0))?;

        // The data is at `l2/D` at 22 ps, while `l2` is shut until 50 ps;
        // nothing appears at `l2/Q` before the launch from that edge.
        near(pin_arrival(&timing, "l2/D", Analysis::Max), 22.0);
        near(pin_arrival(&timing, "l2/Q", Analysis::Max), 52.0);
        near(pin_arrival(&timing, "l2/Q", Analysis::Min), 51.0);
        Ok(())
    }

    #[test]
    fn a_flip_flop_captured_by_a_clock_of_another_waveform_keeps_its_capture_edge() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(buffer("G60", 60.0)
                + &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")),
        )?;
        let src = "module top (ck1, ck2, d, z);\n  input ck1, ck2, d;\n  output z;\n  wire n1;\n  G60 g1 (.A(d), .Z(n1));\n  DFF ff (.CK(ck2), .D(n1), .Q(z));\nendmodule\n";
        let netlist = design(src, &library)?;
        let mut constraints = two_phase(0.0);
        constraints.outputs.clear();
        constraints
            .outputs
            .insert("z".to_owned(), OutputConstraint::new("p2", 0.0, 0.0, 3.0));
        let timing = analyze(&netlist, &constraints)?;

        // `ff` captures on the rising edge of `p2`, at 50 ps into the cycle
        // of the `p1` launch: the data arrives at 60 ps, 9.25 ps of setup
        // too late, and the next launch a period on clears the hold.
        let setup = path(&timing, "ff/D", Analysis::Max);
        check(setup, 60.0, 40.75, -19.25);
        assert_eq!(capture(setup), [("ck2", 50.0), ("ff/CK", 50.0)]);
        let hold = path(&timing, "ff/D", Analysis::Min);
        check(hold, 160.0, 53.6, 106.4);
        assert_eq!(capture(hold), [("ck2", 50.0), ("ff/CK", 50.0)]);
        // The output counts from the same edge: the next rising edge of
        // `p2` after the launch at 50 ps is a period on, and the latest
        // arrival is the launch from that edge, 20 + 0.4 × 10 ps after it.
        let to_z = path(&timing, "z", Analysis::Max);
        check(to_z, 74.0, 150.0, 76.0);
        assert_eq!(to_z.startpoint, "ff");
        check(path(&timing, "z", Analysis::Min), 68.0, 50.0, 18.0);
        Ok(())
    }

    #[test]
    fn a_loop_of_two_latches_is_timed_to_its_fixed_point() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G60", 60.0) + &buffer("G10", 10.0)),
        )?;
        let src = flip_flop_loop("G60", "G10");
        let netlist = design(&src, &library)?;
        // The loop through the two latches has a graph: only a loop through
        // delay arcs alone has none.
        let graph = build(&netlist)?;
        assert_eq!(graph.order.len(), graph.vertices.len());
        let mut constraints = two_phase(0.0);
        constraints.inputs.remove("d");
        let timing = analyze(&netlist, &constraints)?;

        // `l1` launches at 2 ps; `l2` borrows 12 ps and launches at 64 ps;
        // 10 ps later the data is back at `l1/D` at 74 ps, which `l1` holds
        // for its next opening edge: the loop launches each latch from its
        // own opening edge, and the next sweep changes nothing.
        // A reported path starts at the data pin of the latch that launched
        // it, so the loop is not walked round.
        let at_l2 = path(&timing, "l2/D", Analysis::Max);
        check(at_l2, 62.0, 90.0, 28.0);
        assert_eq!(
            borrows(at_l2),
            [("l1/D", (0.0, 40.0)), ("l2/D", (12.0, 40.0))]
        );
        assert_eq!(pins(at_l2), ["l1/D", "l1/Q", "g1/A", "g1/Z", "l2/D"]);
        assert_eq!(at_l2.startpoint, "l1/D");
        near(at_l2.points[0].arrival, -26.0);
        let at_l1 = path(&timing, "l1/D", Analysis::Max);
        check(at_l1, 74.0, 140.0, 66.0);
        assert_eq!(
            borrows(at_l1),
            [("l2/D", (12.0, 40.0)), ("l1/D", (0.0, 40.0))]
        );
        assert_eq!(pins(at_l1), ["l2/D", "l2/Q", "g2/A", "g2/Z", "l1/D"]);
        // `l2` borrowed, so its data pin is on the cycle of the launch from
        // it; `l1` did not, so its output is a period ahead of that cycle.
        near(at_l1.points[0].arrival, 62.0);
        near(at_l1.points[4].arrival, 74.0);
        let to_z = path(&timing, "z", Analysis::Max);
        check(to_z, 2.0, 100.0, 98.0);
        assert_eq!(borrows(to_z), [("l1/D", (0.0, 40.0))]);
        assert_eq!(pins(to_z), ["l1/D", "l1/Q", "z"]);
        near(to_z.points[0].arrival, -26.0);
        near(to_z.points[1].arrival, 2.0);
        check(path(&timing, "l1/D", Analysis::Min), 61.0, 40.0, 21.0);
        check(path(&timing, "l2/D", Analysis::Min), 161.0, 90.0, 71.0);
        check(path(&timing, "z", Analysis::Min), 1.0, 0.0, 1.0);
        Ok(())
    }

    /// Hold launches on the opening edge of the first latch. The setup
    /// path into the next latch carries borrowed data.
    #[test]
    fn a_latch_launches_a_credited_path_from_its_enable_and_a_latch_setup_gets_none() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G20", 20.0)),
        )?;
        let netlist = design(
            "module top (ck1, d, z);\n  input ck1, d;\n  output z;\n  wire q1, n1;\n \
             LATH l1 (.E(ck1), .D(d), .Q(q1));\n  G20 g1 (.A(q1), .Z(n1));\n \
             LATH l2 (.E(ck1), .D(n1), .Q(z));\nendmodule\n",
            &library,
        )?;
        // One propagated clock whose source latency is 8 ps early and 12 ps
        // late on either edge: 4 ps to give back where both sides pay it.
        let mut constraints = two_phase(0.0);
        let clock = Clock {
            period: 100.0,
            waveform: vec![0.0, 40.0],
            propagation: ClockPropagation::Propagated,
            sources: vec!["ck1".to_owned()],
            latency: ClockLatency {
                source: Latency {
                    min: RiseFall {
                        rise: 8.0,
                        fall: 8.0,
                    },
                    max: RiseFall {
                        rise: 12.0,
                        fall: 12.0,
                    },
                },
                network: Latency::default(),
            },
            ..Default::default()
        };
        constraints.clocks.clear();
        constraints.clocks.insert("p1".to_owned(), clock);
        constraints.inputs.remove("ck2");
        let timing = analyze(&netlist, &constraints)?;

        // The hold check at l2/D is launched by the opening edge of l1,
        // read early, and captured by the closing edge of l2, read late: the
        // difference at the port ck1 is given back.
        let hold = path(&timing, "l2/D", Analysis::Min);
        assert_eq!(hold.startpoint, "l1");
        assert_eq!(pins(hold)[..2], ["ck1", "l1/E"]);
        assert_eq!(
            hold.adjustments,
            [Adjustment::HoldReconvergence(4.0), Adjustment::Hold(0.0)]
        );
        near(hold.required, hold.capture - 4.0);
        // The setup check at l2/D goes through l1 while it is open and is
        // captured by the closing edge of l2: nothing is given back there.
        let setup = path(&timing, "l2/D", Analysis::Max);
        assert_eq!(
            setup.adjustments,
            [Adjustment::Setup(0.0)],
            "a setup check at a latch is given nothing back"
        );
        // The input path and the output path have a clock network on one
        // side alone.
        for (endpoint, analysis) in [
            ("l1/D", Analysis::Min),
            ("z", Analysis::Min),
            ("z", Analysis::Max),
        ] {
            let path = path(&timing, endpoint, analysis);
            assert_eq!(path.adjustments.len(), 1, "{endpoint} {analysis}");
        }

        // Without the option the hold check pays the difference.
        let uncredited = analyze_with_options(
            &netlist,
            &constraints,
            None,
            &AnalysisOptions {
                clock_reconvergence: false,
                ..AnalysisOptions::default()
            },
        )?;
        let hold = path(&uncredited, "l2/D", Analysis::Min);
        assert_eq!(hold.adjustments, [Adjustment::Hold(0.0)]);
        near(hold.required, hold.capture);
        Ok(())
    }

    /// The arrivals different registers launch are kept apart wherever the
    /// clock network pays an arrival apart early from late, which the
    /// constraints alone do not always say: a clock that reconverges through
    /// a `non_unate` cell does, the early arrival by the one input and the
    /// late one by the other, with a source latency the same early and
    /// late. The difference is given back at the last common pin like any
    /// other, here the 20 ps between the two routes to the output of the
    /// cell. So the worst path to `ff_c/D` is chosen once the credit is
    /// paid: the path from `ff_a` is the worse one before it under both
    /// analyses and the path from `ff_b`, which the clock reaches without
    /// crossing the cell and which is given nothing, the worse one after.
    /// Merged into one arrival, the path from `ff_a` would be the one
    /// credited and reported, 10 ps better than the worst; the analysis
    /// reads the swept clock network, sweeps again with the launches apart,
    /// and reports the path from `ff_b`. The path from `ff_a` to `ff_d`,
    /// which it has to itself, states the credit.
    #[test]
    fn a_reconverging_clock_keeps_launches_apart() -> R<()> {
        check_reconverging_clock("non_unate")?;
        check_reconverging_clock("positive_unate")
    }

    fn check_reconverging_clock(sense: &str) -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(two_input("MERGE", sense, 0.0)
                + &two_input("JOIN", "positive_unate", 5.0)
                + &buffer("G0", 0.0)
                + &buffer("G10", 10.0)
                + &buffer("G30", 30.0)
                + &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")),
        )?;
        let netlist = design(
            "module top (ck1, d, z);\n  input ck1, d;\n  output z;\n  wire m1, m2, cm, a, b, c, e, \
             qa, qb, n1, n2, dc;\n \
             G10 g1 (.A(ck1), .Z(m1));\n  G30 g2 (.A(ck1), .Z(m2));\n \
             MERGE mx (.A(m1), .B(m2), .Z(cm));\n \
             G0 ba (.A(cm), .Z(a));\n  G0 bb (.A(ck1), .Z(b));\n  G0 bc (.A(cm), .Z(c));\n \
             G0 be (.A(cm), .Z(e));\n \
             DFF ff_a (.CK(a), .D(d), .Q(qa));\n  DFF ff_b (.CK(b), .D(d), .Q(qb));\n \
             G10 u1 (.A(qb), .Z(n1));\n  G10 u2 (.A(n1), .Z(n2));\n \
             JOIN u (.A(qa), .B(n2), .Z(dc));\n \
             DFF ff_c (.CK(c), .D(dc), .Q(z));\n  DFF ff_d (.CK(e), .D(qa), .Q());\nendmodule\n",
            &library,
        )?;
        // One propagated clock whose source latency is the same early and
        // late: nothing in the constraints says its network pays an arrival
        // apart. It does at cm, 10 ps early by g1 and 30 ps late by g2.
        let mut constraints = two_phase(0.0);
        let clock = Clock {
            period: 100.0,
            waveform: vec![0.0, 40.0],
            propagation: ClockPropagation::Propagated,
            sources: vec!["ck1".to_owned()],
            ..Default::default()
        };
        constraints.clocks.clear();
        constraints.clocks.insert("p1".to_owned(), clock);
        constraints.inputs.remove("ck2");
        let options = AnalysisOptions::default();
        let timing = analyze_with_options(&netlist, &constraints, None, &options)?;
        // The path from ff_a to ff_d has the clock cross the cell on both
        // sides: the last common pin is its output, and the 20 ps between
        // the late and the early arrival there is given back.
        for (analysis, reconvergence, check) in [
            (
                Analysis::Max,
                Adjustment::SetupReconvergence(20.0),
                Adjustment::Setup(0.0),
            ),
            (
                Analysis::Min,
                Adjustment::HoldReconvergence(20.0),
                Adjustment::Hold(0.0),
            ),
        ] {
            let path = path(&timing, "ff_d/D", analysis);
            assert_eq!(path.startpoint, "ff_a");
            assert_eq!(path.adjustments.len(), 2, "{analysis}");
            assert_eq!(
                std::mem::discriminant(&path.adjustments[0]),
                std::mem::discriminant(&reconvergence),
                "{analysis}"
            );
            near(path.adjustments[0].signed(), reconvergence.signed());
            assert_eq!(
                std::mem::discriminant(&path.adjustments[1]),
                std::mem::discriminant(&check),
                "{analysis}"
            );
        }
        // The path from ff_a to ff_c is the worse one before the credit and
        // the path from ff_b the worse one after: it is the one reported,
        // with no credit, 10 ps better than the worse one before it.
        let uncredited = analyze_with_options(
            &netlist,
            &constraints,
            None,
            &AnalysisOptions {
                clock_reconvergence: false,
                ..AnalysisOptions::default()
            },
        )?;
        for analysis in [Analysis::Max, Analysis::Min] {
            let before = path(&uncredited, "ff_c/D", analysis);
            assert_eq!(before.startpoint, "ff_a", "{analysis} without the credit");
            let after = path(&timing, "ff_c/D", analysis);
            assert_eq!(after.startpoint, "ff_b", "{analysis} with the credit");
            assert_eq!(
                after.adjustments.len(),
                1,
                "{analysis}: ff_b is given nothing back"
            );
            near(after.slack, before.slack + 10.0);
            let pin = timing
                .slacks
                .iter()
                .find(|slack| slack.pin == "ff_c/D" && slack.analysis == analysis)
                .unwrap_or_else(|| panic!("no pin slack at ff_c/D under {analysis}"));
            near(pin.slack, after.slack);
        }
        Ok(())
    }

    #[test]
    fn a_loop_of_latches_whose_borrows_do_not_settle_is_a_named_error() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G55", 55.0)),
        )?;
        let netlist = design(&flip_flop_loop("G55", "G55"), &library)?;
        let mut constraints = two_phase(0.0);
        constraints.inputs.remove("d");
        // Each turn of the loop takes 55 ps where each latch lends 40: the
        // borrow of one latch moves the other's launch past its closing
        // edge, which moves the first one's back, and no sweep repeats the
        // one before.
        let pins = match analyze_with_options(
            &netlist,
            &constraints,
            None,
            &AnalysisOptions {
                max_latch_passes: 8,
                ..AnalysisOptions::default()
            },
        ) {
            Err(StaError::UnsettledLatchLoop {
                analysis,
                limit,
                pins,
            }) => {
                assert_eq!(analysis, Analysis::Max);
                assert_eq!(limit, 8);
                pins
            }
            other => panic!(
                "an unsettled loop, not {:?}",
                other.map(|timing| timing.paths.len())
            ),
        };
        for output in ["l1/Q", "l2/Q"] {
            assert!(pins.contains(&output.to_owned()), "{pins:?} names {output}");
        }
        // A loop through delay arcs alone is still refused by the graph.
        let combinational = library_with(
            CONSTRAINT_TEMPLATES,
            &(cell(
                "INV",
                &input_pin("A", "capacitance : 2.0;"),
                &[("A", "negative_unate")],
            )),
        )?;
        let netlist = design(
            "module top (b);\n  output b;\n  INV u1 (.A(n), .ZN(b));\n  INV u2 (.A(b), .ZN(n));\nendmodule\n",
            &combinational,
        )?;
        assert!(matches!(
            analyze(&netlist, &constrained(&[], &["b"])),
            Err(StaError::Graph(GraphError::Loop { .. }))
        ));
        Ok(())
    }

    /// The constraints of the tests of clocks of two periods: a clock of
    /// `period` and `waveform` for each `(name, period, waveform, source)`,
    /// on the port `source` or virtual where that is `None`. Every clock
    /// states a 20 ps transition, as does the port of each; `din` arrives 10 ps after the rising
    /// edge of the clock `input` with a 10 ps transition; `dout`, where
    /// `output` names a clock, is checked against it with 1 ps and 5 ps of
    /// external delay and drives 3 fF.
    fn clocks(
        specs: &[(&str, f64, &[f64], Option<&str>)],
        input: &str,
        output: Option<&str>,
    ) -> TimingConstraints {
        let port = |reference: InputReference| InputConstraint {
            transition_rise: 20.0,
            transition_fall: 20.0,
            driving_cell: Default::default(),
            reference,
        };
        let both_edges = RiseFall {
            rise: 20.0,
            fall: 20.0,
        };
        TimingConstraints {
            clocks: specs
                .iter()
                .map(|&(name, period, waveform, source)| {
                    (
                        name.to_owned(),
                        Clock {
                            period,
                            waveform: waveform.to_vec(),
                            propagation: ClockPropagation::Ideal,
                            sources: source.into_iter().map(str::to_owned).collect(),
                            transition: Latency {
                                min: both_edges,
                                max: both_edges,
                            },
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            inputs: specs
                .iter()
                .filter_map(|&(_, _, _, source)| {
                    source.map(|source| {
                        (
                            source.to_owned(),
                            port(InputReference::Unclocked { min: 0.0, max: 0.0 }),
                        )
                    })
                })
                .chain([(
                    "din".to_owned(),
                    InputConstraint {
                        transition_rise: 10.0,
                        transition_fall: 10.0,
                        driving_cell: Default::default(),
                        ..port(InputReference::clock(input, 10.0, 10.0))
                    },
                )])
                .collect(),
            outputs: output
                .map(|clock| {
                    [(
                        "dout".to_owned(),
                        OutputConstraint::new(clock, 1.0, 5.0, 3.0),
                    )]
                    .into()
                })
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    /// `din` into `f1` on `fast`; `f1` into `s1` on `slow`; `s1` into `f2`
    /// on `fast` and into `m1` on `mid`, which drives `dout`: the ratios
    /// 1:2, 2:1 and 2:3, an input delay from a virtual clock and an output
    /// delay against one.
    const THREE_PERIODS: &str = "module top (fast, slow, mid, din, dout);\n  input fast, slow, mid, din;\n  output dout;\n  wire q1, q2, q3;\n  DFF f1 (.CK(fast), .D(din), .Q(q1));\n  DFF s1 (.CK(slow), .D(q1), .Q(q2));\n  DFF f2 (.CK(fast), .D(q2), .Q(q3));\n  DFF m1 (.CK(mid), .D(q2), .Q(dout));\nendmodule\n";

    /// `fast` is 50 ps of `{0 25}`, `slow` 100 ps of `{20 70}` and `mid`
    /// 150 ps of `{50 125}`; `vin` and `vout` are virtual clocks of 70 ps.
    /// `din` counts from `vin` and `dout` is checked against `vout`.
    fn three_periods() -> TimingConstraints {
        clocks(
            &[
                ("fast", 50.0, &[0.0, 25.0], Some("fast")),
                ("slow", 100.0, &[20.0, 70.0], Some("slow")),
                ("mid", 150.0, &[50.0, 125.0], Some("mid")),
                ("vin", 70.0, &[0.0, 35.0], None),
                ("vout", 70.0, &[0.0, 35.0], None),
            ],
            "vin",
            Some("vout"),
        )
    }

    fn rising() -> String {
        flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c")
    }

    #[test]
    fn checks_between_clocks_of_two_periods_pair_the_closest_edges() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let timing = analyze(&design(THREE_PERIODS, &library)?, &three_periods())?;
        assert_eq!(
            summary(&timing),
            [
                ("dout", Analysis::Min),
                ("dout", Analysis::Max),
                ("f1/D", Analysis::Min),
                ("f1/D", Analysis::Max),
                ("f2/D", Analysis::Min),
                ("f2/D", Analysis::Max),
                ("m1/D", Analysis::Min),
                ("m1/D", Analysis::Max),
                ("s1/D", Analysis::Min),
                ("s1/D", Analysis::Max),
            ]
        );
        // A clock-to-Q delay of 28 ps to a rising and 21 ps to a falling
        // output, with a 14 ps transition, makes the setup time 13.5 ps and
        // the hold time 5.4 ps for a rising and 4.4 ps for a falling data
        // edge; `din`, at 10 ps with a 10 ps transition, needs 12.5 ps of
        // setup and 5.0 ps of hold.
        //
        // `vin` (70 ps) into `fast` `{0 25}`, over 350 ps: of the launch
        // edges at 0, 70, 140, 210 and 280, the one at 140 is the closest to
        // the capture edge after it, at 150, 10 ps; the capture edge at 0 is
        // on a launch edge, which is the hold pair.
        check(path(&timing, "f1/D", Analysis::Max), 150.0, 137.5, -12.5);
        check(path(&timing, "f1/D", Analysis::Min), 10.0, 5.0, 5.0);

        // 1:2, `fast` into `slow`, over 100 ps: the launch at 0 is 20 ps
        // before the capture at 20, closer than the launch at 50 is to the
        // capture at 120. The hold pair is the launch at 50 against the
        // capture at 20, and the launch network is reported on that cycle.
        let setup = path(&timing, "s1/D", Analysis::Max);
        check(setup, 28.0, 6.5, -21.5);
        assert_eq!(capture(setup), [("slow", 20.0), ("s1/CK", 20.0)]);
        let hold = path(&timing, "s1/D", Analysis::Min);
        check(hold, 71.0, 24.4, 46.6);
        assert_eq!(pins(hold), ["fast", "f1/CK", "f1/Q", "s1/D"]);
        assert_eq!(hold.points[0].arrival, 50.0);
        assert_eq!(capture(hold), [("slow", 20.0), ("s1/CK", 20.0)]);

        // 2:1, `slow` into `fast`: the launch at 20 is 30 ps before the
        // capture at 50; the hold pair is the launch at 20 against the
        // capture at 0.
        let setup = path(&timing, "f2/D", Analysis::Max);
        check(setup, 48.0, 36.5, -11.5);
        assert_eq!(capture(setup), [("fast", 50.0), ("f2/CK", 50.0)]);
        let hold = path(&timing, "f2/D", Analysis::Min);
        check(hold, 41.0, 4.4, 36.6);
        assert_eq!(capture(hold), [("fast", 0.0), ("f2/CK", 0.0)]);

        // 2:3, `slow` into `mid` `{50 125}`, over 300 ps: the launch at 20
        // is 30 ps before the capture at 50. For hold the launch at 220 is
        // 20 ps after the capture at 200: the launch network and the data
        // are reported two periods of `slow` on, the capture network one
        // period of `mid` on. The falling edge of `s1/Q` is the earlier one.
        let setup = path(&timing, "m1/D", Analysis::Max);
        check(setup, 48.0, 36.5, -11.5);
        assert_eq!(capture(setup), [("mid", 50.0), ("m1/CK", 50.0)]);
        let hold = path(&timing, "m1/D", Analysis::Min);
        check(hold, 241.0, 204.4, 36.6);
        assert_eq!(pins(hold), ["slow", "s1/CK", "s1/Q", "m1/D"]);
        assert_eq!(
            (
                hold.points[0].arrival,
                hold.points[1].arrival,
                hold.points[2].arrival
            ),
            (220.0, 220.0, 241.0)
        );
        assert_eq!(capture(hold), [("mid", 200.0), ("m1/CK", 200.0)]);

        // `mid` into the virtual `vout` (70 ps), over 1050 ps: the launch at
        // 200 is 10 ps before the capture at 210, closer than the launch at
        // 1250 is to the capture at 1260. The capture edge at 350 is on a
        // launch edge, the hold pair; the early output delay comes off it.
        check(path(&timing, "dout", Analysis::Max), 228.0, 205.0, -23.0);
        check(path(&timing, "dout", Analysis::Min), 371.0, 349.0, 22.0);
        check_pin_slacks(&timing, path(&timing, "f1/D", Analysis::Max), "din");
        check_pin_slacks(&timing, path(&timing, "s1/D", Analysis::Max), "f1/CK");
        check_pin_slacks(&timing, path(&timing, "m1/D", Analysis::Min), "s1/CK");
        check_pin_slacks(&timing, path(&timing, "dout", Analysis::Min), "m1/CK");
        Ok(())
    }

    #[test]
    fn data_launched_by_clocks_of_one_phase_and_two_periods_stays_apart() -> R<()> {
        // `fast` (50 ps) and `slow` (100 ps) share the waveform `{0 50}`, so
        // their launch edges have the same phase. The register `f` on `fast`
        // and the register `m` on `slow` take `din`; `m` goes through a
        // buffer, so its arrival at `s/D` is the later one of the two, and
        // `j` joins both for `s` on `slow`. The buffer takes 25.6 ps from
        // `m`, and `j` takes 25.6 ps from `f` and 25.12 ps from the buffer.
        let join = cell(
            "JOIN",
            &format!(
                "{}{}",
                input_pin("A", "capacitance : 2.0;"),
                input_pin("B", "capacitance : 2.0;")
            ),
            &[("A", "positive_unate"), ("B", "positive_unate")],
        );
        let buffer = cell(
            "BUF",
            &input_pin("A", "capacitance : 2.0;"),
            &[("A", "positive_unate")],
        );
        let library = library_with(CONSTRAINT_TEMPLATES, &(rising() + &join + &buffer))?;
        let netlist = design(
            "module top (fast, slow, din);\n  input fast, slow, din;\n  wire q1, q2, q3, n, b;\n  DFF f (.CK(fast), .D(din), .Q(q1));\n  DFF m (.CK(slow), .D(din), .Q(q2));\n  BUF ub (.A(q2), .ZN(b));\n  JOIN j (.A(q1), .B(b), .ZN(n));\n  DFF s (.CK(slow), .D(n), .Q(q3));\nendmodule\n",
            &library,
        )?;
        let constraints = clocks(
            &[
                ("fast", 50.0, &[0.0, 50.0], Some("fast")),
                ("slow", 100.0, &[0.0, 50.0], Some("slow")),
            ],
            "fast",
            None,
        );
        let timing = analyze(&netlist, &constraints)?;
        // The path from `f` is launched at 0 or at 50; the capture edge of
        // `slow` at 100 is 50 ps after the launch at 50, the closest pair,
        // where the path from `m` has a whole period. So the path from `f`
        // is reported on the launch at 50, and it is the worst of the two
        // under either analysis: 86.8 − 103.6 under `Max`, where the path
        // from `m` has 8.08 to spare, and 35.944 under `Min`. Had the two
        // merged into one arrival, the one state would have given the later
        // arrival the cycle of one launch and reported another slack.
        let setup = path(&timing, "s/D", Analysis::Max);
        assert_eq!(setup.startpoint, "f");
        assert_eq!(setup.points[0].arrival, 50.0);
        check(setup, 103.6, 86.8, -16.8);
        let hold = path(&timing, "s/D", Analysis::Min);
        assert_eq!(hold.startpoint, "f");
        check(hold, 40.2, 4.256, 35.944);
        check_pin_slacks(&timing, setup, "f/CK");
        Ok(())
    }

    #[test]
    fn falling_edges_and_waveforms_away_from_zero_pair_over_the_common_period() -> R<()> {
        // `din` into `rl` and `fl` on `fast` `{0 25}`: `rl` launches on the
        // rising edge at 0 and 50, `fl` on the falling one at 25 and 75. `rl`
        // drives `fc`, which captures on the falling edge of `slow` `{20 70}`,
        // at 70; `fl` drives `rc`, which captures on its rising edge, at 20,
        // and `fc2`, on its falling edge.
        let falling = flipflop("DFFF", "falling_edge", "setup_falling", "hold_falling", "c");
        let library = library_with(CONSTRAINT_TEMPLATES, &(rising() + &falling))?;
        let netlist = design(
            "module top (fast, slow, din);\n  input fast, slow, din;\n  wire q1, q2, q3, q4, q5;\n  DFF rl (.CK(fast), .D(din), .Q(q1));\n  DFFF fl (.CK(fast), .D(din), .Q(q2));\n  DFFF fc (.CK(slow), .D(q1), .Q(q3));\n  DFF rc (.CK(slow), .D(q2), .Q(q4));\n  DFFF fc2 (.CK(slow), .D(q2), .Q(q5));\nendmodule\n",
            &library,
        )?;
        let constraints = clocks(
            &[
                ("fast", 50.0, &[0.0, 25.0], Some("fast")),
                ("slow", 100.0, &[20.0, 70.0], Some("slow")),
            ],
            "fast",
            None,
        );
        let timing = analyze(&netlist, &constraints)?;
        assert_eq!(
            summary(&timing),
            [
                ("fc/D", Analysis::Min),
                ("fc/D", Analysis::Max),
                ("fc2/D", Analysis::Min),
                ("fc2/D", Analysis::Max),
                ("fl/D", Analysis::Min),
                ("fl/D", Analysis::Max),
                ("rc/D", Analysis::Min),
                ("rc/D", Analysis::Max),
                ("rl/D", Analysis::Min),
                ("rl/D", Analysis::Max),
            ]
        );
        // Rising into falling: the launch at 50 is 20 ps before the capture
        // at 70, closer than the launch at 100 is to the capture at 170; for
        // hold the launch at 100 is 30 ps after the capture at 70.
        let setup = path(&timing, "fc/D", Analysis::Max);
        check(setup, 78.0, 56.5, -21.5);
        assert_eq!(capture(setup), [("slow", 70.0), ("fc/CK", 70.0)]);
        assert_eq!(setup.capture_points[1].transition, Transition::Fall);
        let hold = path(&timing, "fc/D", Analysis::Min);
        check(hold, 121.0, 74.4, 46.6);
        assert_eq!(hold.points[1].arrival, 100.0);
        // Falling into falling: the launch at 25 is 45 ps before the capture
        // at 70, closer than the launch at 75 is to the capture at 170.
        check(path(&timing, "fc2/D", Analysis::Max), 53.0, 56.5, 3.5);
        check(path(&timing, "fc2/D", Analysis::Min), 96.0, 74.4, 21.6);
        // Falling into rising: the launch at 75 is 45 ps before the capture
        // at 120; for hold the launch at 25 is 5 ps after the capture at 20.
        let setup = path(&timing, "rc/D", Analysis::Max);
        check(setup, 103.0, 106.5, 3.5);
        assert_eq!(capture(setup), [("slow", 120.0), ("rc/CK", 120.0)]);
        check(path(&timing, "rc/D", Analysis::Min), 46.0, 24.4, 21.6);
        // `din` counts from the rising edge of `fast`: into `rl` as into any
        // rising register, and into `fl` against its falling edge at 25,
        // which the launch at 50 first disturbs.
        check(path(&timing, "rl/D", Analysis::Max), 10.0, 37.5, 27.5);
        check(path(&timing, "rl/D", Analysis::Min), 10.0, 5.0, 5.0);
        check(path(&timing, "fl/D", Analysis::Max), 10.0, 12.5, 2.5);
        check(path(&timing, "fl/D", Analysis::Min), 60.0, 30.0, 30.0);
        Ok(())
    }

    #[test]
    fn recovery_and_removal_follow_setup_and_hold_between_two_periods() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &reset_flipflop("rising", "c"))?;
        let netlist = design(
            "module top (fast, slow, din);\n  input fast, slow, din;\n  wire q1, q2;\n  DFF f1 (.CK(fast), .D(din), .Q(q1));\n  DFF s1 (.CK(slow), .D(din), .RN(q1), .Q(q2));\nendmodule\n",
            &library,
        )?;
        let constraints = clocks(
            &[
                ("fast", 50.0, &[0.0, 25.0], Some("fast")),
                ("slow", 100.0, &[20.0, 70.0], Some("slow")),
            ],
            "fast",
            None,
        );
        let timing = analyze(&netlist, &constraints)?;
        // The reset of `s1` is launched at 0 and 50 and recovered on the
        // edge at 20: the rising edge of `q1` needs 9 + 0.2 * 14 + 0.05 * 20
        // = 12.8 ps of recovery, and its falling edge, at 71 on the launch
        // at 50, 4 + 0.1 * 14 + 0.05 * 20 = 6.4 ps of removal before the
        // edge at 20.
        let recovery = path(&timing, "s1/RN", Analysis::Max);
        check(recovery, 28.0, 7.2, -20.8);
        assert_eq!(capture(recovery), [("slow", 20.0), ("s1/CK", 20.0)]);
        let removal = path(&timing, "s1/RN", Analysis::Min);
        check(removal, 71.0, 26.4, 44.6);
        check_pin_slacks(&timing, removal, "f1/CK");
        Ok(())
    }

    /// The two registers `f` on `fast` and `s` on `slow`, `f` into `s`.
    const TWO_REGISTERS: &str = "module top (fast, slow, din, dout);\n  input fast, slow, din;\n  output dout;\n  wire q;\n  DFF f (.CK(fast), .D(din), .Q(q));\n  DFF s (.CK(slow), .D(q), .Q(dout));\nendmodule\n";

    #[test]
    fn long_periods_keep_a_capture_shortly_after_the_launch() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let netlist = design(TWO_REGISTERS, &library)?;
        let slack = |launch: f64, capture: f64, analysis: Analysis| -> R<f64> {
            let constraints = clocks(
                &[
                    ("fast", launch, &[0.0, launch / 2.0], Some("fast")),
                    ("slow", capture, &[1.0, capture / 2.0], Some("slow")),
                ],
                "fast",
                None,
            );
            let timing = analyze(&netlist, &constraints)?;
            Ok(path(&timing, "s/D", analysis).slack)
        };
        // 1000 cycles of the first are 999 of the second, and the launch at 0
        // is captured at 1 ps: the setup slack is that of one long period.
        let (launch, capture) = (1_998_000.0, 2_000_000.0);
        near(
            slack(launch, capture, Analysis::Max)?,
            slack(launch, launch, Analysis::Max)?,
        );
        // One picosecond more on each and they no longer repeat in time.
        assert!(matches!(
            slack(1_998_001.0, 2_000_001.0, Analysis::Max),
            Err(error) if error.to_string().contains("common period")
        ));
        Ok(())
    }

    #[test]
    fn a_waveform_too_far_from_zero_to_resolve_its_edges_is_refused() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let netlist = design(TWO_REGISTERS, &library)?;
        let far = 1e17;
        let constraints = clocks(
            &[
                ("fast", 100.0, &[0.0, 50.0], Some("fast")),
                ("slow", 100.0, &[far, far + 48.0], Some("slow")),
            ],
            "fast",
            None,
        );
        assert!(matches!(
            analyze(&netlist, &constraints),
            Err(StaError::UnresolvedEdges { pin, capture, .. })
                if pin == "s/D" && capture == "slow"
        ));
        Ok(())
    }

    #[test]
    fn a_multiplier_of_zero_built_by_hand_is_refused() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let netlist = design(TWO_REGISTERS, &library)?;
        for checks in [Checks::Setup, Checks::Hold, Checks::Both] {
            let mut constraints = clocks(
                &[
                    ("fast", 100.0, &[0.0, 50.0], Some("fast")),
                    ("slow", 100.0, &[0.0, 50.0], Some("slow")),
                ],
                "fast",
                None,
            );
            constraints
                .exceptions
                .push(Exception::MulticyclePath(MulticyclePath {
                    path: crate::sdc::Path {
                        from: None,
                        through: Vec::new(),
                        to: None,
                    },
                    checks,
                    edge: None,
                    reference: None,
                    multiplier: 0,
                }));
            assert_eq!(
                analyze(&netlist, &constraints),
                Err(StaError::UnsupportedException {
                    command: "set_multicycle_path",
                    what: "a multiplier of 0".to_owned(),
                })
            );
        }
        Ok(())
    }

    #[test]
    fn an_unclocked_input_borrows_the_same_at_a_latch_and_through_it() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(latch("LATH", Transition::Rise) + &buffer("G20", 20.0)),
        )?;
        let netlist = design(&chain("G20", "G20"), &library)?;
        let mut constraints = two_phase(0.0);
        let input = constraints.inputs.get_mut("d").expect("the input d");
        input.reference = InputReference::Unclocked {
            min: 110.0,
            max: 110.0,
        };
        let timing = analyze(&netlist, &constraints)?;

        // `l1` closes at 140 ps in the cycle that captures an unclocked path.
        let at_l1 = path(&timing, "l1/D", Analysis::Max);
        assert_eq!(borrows(at_l1), [("l1/D", (10.0, 40.0))]);
        let at_l2 = path(&timing, "l2/D", Analysis::Max);
        assert_eq!(borrows(at_l2)[0], ("l1/D", (10.0, 40.0)));
        Ok(())
    }

    #[test]
    fn clocks_with_no_common_period_within_the_limit_are_refused() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let netlist = design(
            "module top (fast, slow, din, dout);\n  input fast, slow, din;\n  output dout;\n  wire q;\n  DFF f (.CK(fast), .D(din), .Q(q));\n  DFF s (.CK(slow), .D(q), .Q(dout));\nendmodule\n",
            &library,
        )?;
        let two = |launch: f64, capture: f64| {
            clocks(
                &[
                    ("fast", launch, &[0.0, launch / 2.0], Some("fast")),
                    ("slow", capture, &[0.0, capture / 2.0], Some("slow")),
                ],
                "fast",
                None,
            )
        };
        let pi = std::f64::consts::PI;
        for (launch, capture) in [
            // Not commensurate, and commensurate only beyond the limit.
            (10.0, 10.0 * pi),
            (10.0, 30.0001),
            (1.0, 1001.0),
            (1001.0, 1.0),
        ] {
            assert_eq!(
                analyze(&netlist, &two(launch, capture)),
                Err(StaError::NoCommonPeriod {
                    pin: "s/D".to_owned(),
                    launch_period: launch,
                    capture: "slow".to_owned(),
                    capture_period: capture,
                    limit: MAX_COMMON_CYCLES,
                }),
                "{launch} into {capture}"
            );
        }
        // An output against a virtual clock with no common period is refused
        // the same way, naming the port.
        let mut output = two(10.0, 10.0);
        output.clocks.insert(
            "vout".to_owned(),
            Clock {
                period: 10.0 * pi,
                ..Clock::default()
            },
        );
        output.outputs.insert(
            "dout".to_owned(),
            OutputConstraint::new("vout", 1.0, 5.0, 3.0),
        );
        assert_eq!(
            analyze(&netlist, &output),
            Err(StaError::NoCommonPeriod {
                pin: "dout".to_owned(),
                launch_period: 10.0,
                capture: "vout".to_owned(),
                capture_period: 10.0 * pi,
                limit: MAX_COMMON_CYCLES,
            })
        );
        // At the limit itself the clocks are timed: 1 ps into 1000 ps has a
        // common period of 1000 cycles of the first, and the launch at 999
        // is captured by the edge at 1000, 1 ps later; the launch at 0 is on
        // the capture edge at 0.
        let timing = analyze(&netlist, &two(1.0, 1000.0))?;
        check(path(&timing, "s/D", Analysis::Max), 1027.0, 986.5, -40.5);
        check(path(&timing, "s/D", Analysis::Min), 21.0, 4.4, 16.6);
        Ok(())
    }

    #[test]
    fn a_clock_whose_period_is_not_positive_is_refused() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let netlist = design(THREE_PERIODS, &library)?;
        for period in [0.0, -5.0] {
            let mut constraints = three_periods();
            constraints.clocks.get_mut("slow").unwrap().period = period;
            assert_eq!(
                analyze(&netlist, &constraints),
                Err(StaError::NonPositivePeriod {
                    clock: "slow".to_owned()
                })
            );
        }
        Ok(())
    }

    #[test]
    fn a_latch_between_clocks_of_two_periods_is_refused() -> R<()> {
        // `f` on `p1` drives the data pin of `l1`, enabled by `p2`.
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &(rising() + &latch("LATH", Transition::Rise)),
        )?;
        let netlist = design(
            "module top (ck1, ck2, din, z);\n  input ck1, ck2, din;\n  output z;\n  wire q;\n  DFF f (.CK(ck1), .D(din), .Q(q));\n  LATH l1 (.E(ck2), .D(q), .Q(z));\nendmodule\n",
            &library,
        )?;
        let constrained = |enable: f64| {
            clocks(
                &[
                    ("p1", 100.0, &[0.0, 40.0], Some("ck1")),
                    ("p2", enable, &[0.0, 20.0], Some("ck2")),
                ],
                "p1",
                None,
            )
        };
        assert_eq!(
            analyze(&netlist, &constrained(50.0)),
            Err(StaError::LatchClockPeriod {
                pin: "l1/D".to_owned(),
                launch_period: 100.0,
                enable: "p2".to_owned(),
                enable_period: 50.0,
            })
        );
        // Of one period, the latch is timed.
        let timing = analyze(&netlist, &constrained(100.0))?;
        assert_eq!(
            summary(&timing),
            [
                ("f/D", Analysis::Min),
                ("f/D", Analysis::Max),
                ("l1/D", Analysis::Min),
                ("l1/D", Analysis::Max)
            ]
        );
        Ok(())
    }

    #[test]
    fn a_multicycle_path_between_two_periods_counts_the_cycles_of_the_clock_its_flags_name() -> R<()>
    {
        const PATH: &str = "-from [get_pins f1/CK] -to [get_pins s1/D]";
        let library = library_with(CONSTRAINT_TEMPLATES, &rising())?;
        let netlist = design(
            "module top (fast, slow, din);\n  input fast, slow, din;\n  wire q;\n  DFF f1 (.CK(fast), .D(din), .Q(q));\n  DFF s1 (.CK(slow), .D(q), .Q(r));\nendmodule\n",
            &library,
        )?;
        let constraints = clocks(
            &[
                ("fast", 50.0, &[0.0, 25.0], Some("fast")),
                ("slow", 100.0, &[20.0, 70.0], Some("slow")),
            ],
            "fast",
            None,
        );
        // The path is launched at 0 and captured at 20, and held by the
        // launch at 50 against the capture at 20. A setup multiplier of 2
        // moves both capture edges on by a cycle of the capture clock, 100 ps,
        // under `-end` and under a command naming neither flag, and by a
        // cycle of the launch clock, 50 ps, under `-start`. A hold multiplier
        // of 1 moves the hold capture edge back by a cycle of the launch
        // clock where neither flag is stated and under `-start`, and by a
        // cycle of the capture clock under `-end`: as OpenSTA 3.1.0 does.
        for (commands, setup_capture, hold_capture) in [
            (format!("set_multicycle_path -setup 2 {PATH}"), 120.0, 120.0),
            (format!("set_multicycle_path -setup 2 -end {PATH}"), 120.0, 120.0),
            (format!("set_multicycle_path 2 {PATH}"), 120.0, 120.0),
            (format!("set_multicycle_path -setup 2 -start {PATH}"), 70.0, 70.0),
            (format!("set_multicycle_path 2 -start {PATH}"), 70.0, 70.0),
            (format!("set_multicycle_path -hold 1 {PATH}"), 20.0, -30.0),
            (format!("set_multicycle_path -hold 1 -start {PATH}"), 20.0, -30.0),
            (format!("set_multicycle_path -hold 1 -end {PATH}"), 20.0, -80.0),
            (
                format!("set_multicycle_path -setup 2 {PATH}\nset_multicycle_path -hold 1 {PATH}"),
                120.0,
                70.0,
            ),
            (
                format!("set_multicycle_path -setup 2 -start {PATH}\nset_multicycle_path -hold 1 -end {PATH}"),
                70.0,
                -30.0,
            ),
        ] {
            let mut constrained = constraints.clone();
            exceptions(&mut constrained, &netlist, &library, &commands)?;
            let timing = analyze(&netlist, &constrained)?;
            assert!(timing.unmatched.is_empty(), "{commands}");
            // The setup time of the path is 13.5 ps and its hold time 4.4 ps.
            let setup = path(&timing, "s1/D", Analysis::Max);
            assert_eq!(setup.capture, setup_capture, "{commands}");
            check(setup, 28.0, setup_capture - 13.5, setup_capture - 41.5);
            let hold = path(&timing, "s1/D", Analysis::Min);
            assert_eq!(hold.capture, hold_capture, "{commands}");
            check(hold, 71.0, hold_capture + 4.4, 66.6 - hold_capture);
            // The launch edges stay where they were, and the capture network
            // is reported at the moved edge.
            assert_eq!((setup.points[1].arrival, hold.points[1].arrival), (0.0, 50.0), "{commands}");
            assert_eq!(capture(setup), [("slow", setup_capture), ("s1/CK", setup_capture)]);
            assert_eq!(capture(hold), [("slow", hold_capture), ("s1/CK", hold_capture)]);
            // The other endpoint is not on the path.
            check(path(&timing, "f1/D", Analysis::Max), 10.0, 37.5, 27.5);
        }
        Ok(())
    }

    /// The kinds of check and the slacks stated at `endpoint` under
    /// `analysis` by the corner `corner`.
    fn kinds(
        timing: &MultiCornerResult,
        corner: usize,
        endpoint: &str,
        analysis: Analysis,
    ) -> Vec<(CheckKind, f64)> {
        timing.corners[corner]
            .checks
            .iter()
            .filter(|check| check.endpoint == endpoint && check.analysis == analysis)
            .map(|check| (check.check, check.slack))
            .collect()
    }

    #[test]
    fn corners_need_at_least_one_name_and_one_name_each() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
        )?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let constraints = sequential(ClockPropagation::Ideal);

        let error = analyze_corners(module, &constraints, &[]).unwrap_err();
        assert_eq!(error, CornerError::NoCorners);
        assert_eq!(error.to_string(), "no corner to analyze");

        let error = analyze_corners(
            module,
            &constraints,
            &[
                Corner::new("typical", &library),
                Corner::new("slow", &library),
                Corner::new("typical", &library),
            ],
        )
        .unwrap_err();
        assert_eq!(
            error,
            CornerError::DuplicateCorner {
                name: "typical".to_owned()
            }
        );
        assert_eq!(error.to_string(), "two corners are named \"typical\"");
        Ok(())
    }

    #[test]
    fn a_corner_whose_cell_lacks_an_arc_is_named_with_the_cell() -> R<()> {
        let flop = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c");
        let typical = library_with(CONSTRAINT_TEMPLATES, &flop)?;
        // The other library's flop states no hold check: the group at the
        // hold check's place is one the graph does not read.
        let other = library_with(
            CONSTRAINT_TEMPLATES,
            &flop.replace("hold_rising", "minimum_period"),
        )?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let constraints = sequential(ClockPropagation::Ideal);

        let error = analyze_corners(
            module,
            &constraints,
            &[
                Corner::new("typical", &typical),
                Corner::new("slow", &other),
            ],
        )
        .unwrap_err();
        assert_eq!(
            error,
            CornerError::Topology {
                corner: "slow".to_owned(),
                error: TopologyError::MissingArc {
                    cell: "DFF".to_owned(),
                    pin: "D".to_owned(),
                    arc: 1,
                },
            }
        );
        let text = error.to_string();
        assert!(
            text.contains("corner \"slow\"") && text.contains("cell \"DFF\""),
            "{text}"
        );

        // The other way round, the corner states an arc the first lacks.
        let error = analyze_corners(
            module,
            &constraints,
            &[
                Corner::new("slow", &other),
                Corner::new("typical", &typical),
            ],
        )
        .unwrap_err();
        assert_eq!(
            error,
            CornerError::Topology {
                corner: "typical".to_owned(),
                error: TopologyError::ExtraArc {
                    cell: "DFF".to_owned(),
                    pin: "D".to_owned(),
                    arc: 1,
                },
            }
        );
        Ok(())
    }

    #[test]
    fn a_linked_netlist_is_bound_to_each_corner_and_names_an_incompatible_cell() -> R<()> {
        let flop = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c");
        let typical = library_with(CONSTRAINT_TEMPLATES, &flop)?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let constraints = sequential(ClockPropagation::Ideal);
        let netlist = link(module, &typical)?;
        let corners = [Corner::new("typical", &typical)];
        assert_eq!(
            analyze_linked_corners(&netlist, &constraints, &corners)?,
            analyze_corners(module, &constraints, &corners)?
        );

        // D as an output is reported at the cell, not as a net's two drivers.
        let other = library_with(
            CONSTRAINT_TEMPLATES,
            &flop.replace(
                "pin (D) {\n      direction : input;",
                "pin (D) {\n      direction : output;",
            ),
        )?;
        let corners = [
            Corner::new("typical", &typical),
            Corner::new("slow", &other),
        ];
        let expected = CornerError::Topology {
            corner: "slow".to_owned(),
            error: TopologyError::Pins {
                cell: "DFF".to_owned(),
                pin: "D".to_owned(),
            },
        };
        for error in [
            analyze_corners(module, &constraints, &corners),
            analyze_linked_corners(&netlist, &constraints, &corners),
        ] {
            assert_eq!(error.unwrap_err(), expected);
        }
        Ok(())
    }

    #[test]
    fn an_option_that_changes_no_arc_may_differ_between_corners() -> R<()> {
        let typical = library_with(
            CONSTRAINT_TEMPLATES,
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
        )?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let constraints = sequential(ClockPropagation::Ideal);
        let mut slow = Corner::new("slow", &typical);
        slow.options.clear_preset_arcs = false;
        let timing = analyze_corners(
            module,
            &constraints,
            &[Corner::new("typical", &typical), slow],
        )?;
        assert_eq!(timing.corners[0].result, timing.corners[1].result);
        Ok(())
    }

    #[test]
    fn a_new_corner_takes_the_slew_thresholds_of_its_library() -> R<()> {
        let mut library = library(&inverter())?;
        library.slew_thresholds.lower_rise = 20.0;
        assert_eq!(
            Corner::new("typical", &library).options.slew_thresholds,
            library.slew_thresholds
        );
        Ok(())
    }

    #[test]
    fn a_corner_whose_library_does_not_link_is_named() -> R<()> {
        let typical = library_with(
            CONSTRAINT_TEMPLATES,
            &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
        )?;
        let other = library(&inverter())?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let error = analyze_corners(
            module,
            &sequential(ClockPropagation::Ideal),
            &[
                Corner::new("typical", &typical),
                Corner::new("slow", &other),
            ],
        )
        .unwrap_err();
        assert!(matches!(
            error,
            CornerError::Link { corner, error }
                if corner == "slow" && matches!(*error, LinkError::UnknownCell { .. })
        ));
        Ok(())
    }

    #[test]
    fn the_corners_may_differ_in_tables_alone_and_the_view_ties_by_name() -> R<()> {
        let flop = flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c");
        let typical = library_with(CONSTRAINT_TEMPLATES, &flop)?;
        // The same arcs with other tables and another capacitance on D.
        let other = library_with(
            CONSTRAINT_TEMPLATES,
            &flop
                .replace("capacitance : 2.0;", "capacitance : 3.0;")
                .replace("22.0, 40.0", "27.5, 50.0"),
        )?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let constraints = sequential(ClockPropagation::Ideal);
        let view = |corners: &[Corner<'_>]| {
            analyze_corners(module, &constraints, corners).map(|timing| timing.merged)
        };

        // Two corners of the same cells give exact ties: the name that
        // comes first wins, whatever order the corners are given in.
        let (first, second) = (
            Corner::new("zeta", &typical),
            Corner::new("alpha", &typical),
        );
        let tied = view(&[first.clone(), second.clone()])?;
        assert_eq!(tied, view(&[second, first])?);
        assert!(tied.rows.iter().all(|row| row.corner == "alpha"));
        let alone = view(&[Corner::new("zeta", &typical)])?;
        let rows = |view: &MergedView| {
            view.rows
                .iter()
                .map(|row| (row.endpoint.clone(), row.check, row.analysis, row.slack))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(&tied), rows(&alone));

        // The rows are sorted by endpoint, then by check, then by analysis.
        let timing = analyze_corners(
            module,
            &constraints,
            &[
                Corner::new("typical", &typical),
                Corner::new("other", &other),
            ],
        )?;
        let order: Vec<(&str, CheckKind, Analysis)> = timing
            .merged
            .rows
            .iter()
            .map(|row| (row.endpoint.as_str(), row.check, row.analysis))
            .collect();
        assert_eq!(
            order,
            [
                ("dout", CheckKind::Output, Analysis::Min),
                ("dout", CheckKind::Output, Analysis::Max),
                ("ff1/D", CheckKind::Setup, Analysis::Max),
                ("ff1/D", CheckKind::Hold, Analysis::Min),
            ]
        );
        // Each corner's analysis is the one of a standalone run.
        for (corner, library) in [(&timing.corners[0], &typical), (&timing.corners[1], &other)] {
            let netlist = design(ONE_FLOP, library)?;
            assert_eq!(corner.result, analyze(&netlist, &constraints)?);
        }
        Ok(())
    }

    #[test]
    fn a_check_one_corner_does_not_time_is_stated_from_the_others() -> R<()> {
        let typical = library_with(CONSTRAINT_TEMPLATES, &reset_flipflop("rising", "c"))?;
        // The other library's reset pin states its checks with no table, so
        // no data edge of the reset is checked.
        let no_tables = "    pin (RN) {\n      direction : input; capacitance : 2.0;\n      timing () {\n        related_pin : \"CK\"; timing_type : recovery_rising;\n      }\n      timing () {\n        related_pin : \"CK\"; timing_type : removal_rising;\n      }\n    }\n";
        let other = library_with(
            CONSTRAINT_TEMPLATES,
            &with_reset(
                &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
                no_tables,
                "",
            ),
        )?;
        let module = &parse(ONE_RESET_FLOP)?.modules[0];
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let timing = analyze_corners(
            module,
            &constraints,
            &[
                Corner::new("typical", &typical),
                Corner::new("slow", &other),
            ],
        )?;

        assert_eq!(
            kinds(&timing, 0, "ff1/RN", Analysis::Max),
            [(CheckKind::Recovery, 8.0)]
        );
        assert!(kinds(&timing, 1, "ff1/RN", Analysis::Max).is_empty());
        let rows: Vec<(&str, CheckKind, Analysis, &str)> = timing
            .merged
            .rows
            .iter()
            .filter(|row| row.endpoint == "ff1/RN")
            .map(|row| {
                (
                    row.endpoint.as_str(),
                    row.check,
                    row.analysis,
                    row.corner.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("ff1/RN", CheckKind::Recovery, Analysis::Max, "typical"),
                ("ff1/RN", CheckKind::Removal, Analysis::Min, "typical"),
            ]
        );
        // The corner that checks nothing at the reset pin has no path there.
        assert!(summary(&timing.corners[1].result)
            .iter()
            .all(|(endpoint, _)| *endpoint != "ff1/RN"));
        Ok(())
    }

    #[test]
    fn two_kinds_of_check_at_one_endpoint_under_one_analysis_are_kept_apart() -> R<()> {
        // The data pin has a recovery check against the clock beside its
        // setup check.
        let cells = |recovery: f64| {
            let groups = format!(
            "      timing () {{\n        related_pin : \"CK\"; timing_type : recovery_rising;\n        {}\n      }}\n",
            constraint_table("c", "rise_constraint", recovery, 0.2, 0.05)
        );
            with_reset(
                &flipflop("DFF", "rising_edge", "setup_rising", "hold_rising", "c"),
                "",
                &groups,
            )
        };
        let typical = library_with(CONSTRAINT_TEMPLATES, &cells(9.0))?;
        // The other library recovers sooner and sets up no sooner.
        let other = library_with(CONSTRAINT_TEMPLATES, &cells(7.0))?;
        let module = &parse(ONE_FLOP)?.modules[0];
        let constraints = sequential(ClockPropagation::Ideal);

        let netlist = design(ONE_FLOP, &typical)?;
        let standalone = analyze(&netlist, &constraints)?;
        // One late path to ff1/D: the setup check, the tighter of the two.
        check(path(&standalone, "ff1/D", Analysis::Max), 10.0, 87.5, 77.5);

        let timing = analyze_corners(
            module,
            &constraints,
            &[
                Corner::new("typical", &typical),
                Corner::new("other", &other),
            ],
        )?;
        assert_eq!(timing.corners[0].result, standalone);
        // Both kinds are stated under `Max`, each with its own slack.
        assert_eq!(
            kinds(&timing, 0, "ff1/D", Analysis::Max),
            [(CheckKind::Setup, 77.5), (CheckKind::Recovery, 78.0)]
        );
        let rows: Vec<(CheckKind, Analysis, f64, &str)> = timing
            .merged
            .rows
            .iter()
            .filter(|row| row.endpoint == "ff1/D" && row.analysis == Analysis::Max)
            .map(|row| (row.check, row.analysis, row.slack, row.corner.as_str()))
            .collect();
        // The setup check ties and goes to the name that comes first; the
        // recovery check is the typical corner's alone.
        assert_eq!(
            kinds(&timing, 1, "ff1/D", Analysis::Max),
            [(CheckKind::Setup, 77.5), (CheckKind::Recovery, 80.0)]
        );
        assert_eq!(
            rows,
            [
                (CheckKind::Setup, Analysis::Max, 77.5, "other"),
                (CheckKind::Recovery, Analysis::Max, 78.0, "typical"),
            ]
        );
        Ok(())
    }

    #[test]
    fn the_corners_must_agree_on_the_clear_and_preset_arcs() -> R<()> {
        let library = library_with(
            CONSTRAINT_TEMPLATES,
            &clear_flop(Some("positive_unate"), &FALL_TABLES),
        )?;
        let module = &parse(TWO_RESET_FLOPS)?.modules[0];
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 20.0, 10.0, 10.0);

        let mut slow = Corner::new("slow", &library);
        slow.options = arcs_off();
        let error = analyze_corners(
            module,
            &constraints,
            &[Corner::new("typical", &library), slow],
        )
        .unwrap_err();
        assert_eq!(
            error,
            CornerError::GraphOptions {
                corner: "slow".to_owned()
            }
        );

        // Agreeing to leave the arcs out, each corner times the design as
        // its standalone analysis does.
        let timing = analyze_corners(
            module,
            &constraints,
            &[
                Corner {
                    options: arcs_off(),
                    ..Corner::new("typical", &library)
                },
                Corner {
                    options: arcs_off(),
                    ..Corner::new("slow", &library)
                },
            ],
        )?;
        let netlist = design(TWO_RESET_FLOPS, &library)?;
        let alone = analyze_with_options(&netlist, &constraints, None, &arcs_off())?;
        assert_eq!(timing.corners[0].result, alone);
        assert_eq!(timing.corners[1].result, alone);
        Ok(())
    }
}
