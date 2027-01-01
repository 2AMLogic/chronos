//! SDC (Synopsys Design Constraints) front end: a reader for the timing
//! constraints of a block, and the typed model it builds.
//!
//! [`parse`] reads the text of an SDC file — a subset of the published
//! command set, written in the Tcl language — against the linked netlist it
//! constrains and the library that sets its units. The commands are:
//!
//! * `create_clock -name <name> -period <value> [-waveform {<rise> <fall>}] [-add]`,
//!   on ports or on no port for a virtual clock, and `set_propagated_clock`.
//!   A later clock of the same name redefines the earlier one where it is,
//!   keeping what other commands stated on it. Without `-add`, the ports of a
//!   clock leave every other clock. When a clock loses its last port, the
//!   reader removes its I/O delays, gating margins and pulse widths and drops
//!   it from clock groups and exception selectors. An exception is removed
//!   if any selector becomes empty.
//!   With `-add`, which needs `-name`, the clocks of one port coexist.
//! * `create_generated_clock -source <port or pin>` with a waveform selected
//!   by `-divide_by`, `-multiply_by` or `-edges`, optional `-combinational`
//!   and optional `-name`, `-master_clock` and `-add`, on one port or pin
//!   (see [Generated clocks](#generated-clocks)). The same rules of `-add`
//!   apply as for `create_clock`, and `-add` needs `-name` and `-master_clock`;
//! * `set_clock_latency`, with `-min` or `-max`, `-rise` or `-fall`,
//!   and optionally `-source` with `-early` or `-late`, and
//!   `set_clock_uncertainty`, with `-setup` or `-hold`: each takes one
//!   number and the clocks, or the ports the clocks are defined on, it
//!   applies to;
//! * `set_clock_uncertainty`, with `-from` and `-to`, which name a launch and
//!   a capture clock in place of the query, by name or with
//!   `[get_clocks ...]`;
//! * `set_clock_groups`, with `-asynchronous`, `-physically_exclusive` or
//!   `-logically_exclusive`, an optional `-name` and one or more `-group`;
//! * `set_min_pulse_width [-high | -low] value [objects]`: the least width of
//!   the clock pulses, in the Liberty time unit, not negative. The objects
//!   are leaf pins (`[get_pins ...]`), leaf instances (`[get_cells ...]`) or
//!   clocks (`[get_clocks ...]`, `[all_clocks]`), and without them it applies
//!   to the design. Without a flag it sets both levels; giving a flag twice,
//!   or both, is an error. See [the
//!   checks](crate::sta#minimum-pulse-width-and-minimum-period);
//! * `set_clock_transition`, with `-min`, `-max`, `-rise` and `-fall`, on
//!   clocks: the transition of an ideal clock at the pins it reaches, zero
//!   unless stated. `set_input_transition` on the source port of an ideal
//!   clock does not state it;
//! * `set_input_delay` and `set_output_delay`, with `-clock`, `-clock_fall`,
//!   `-rise`, `-fall`, `-min`, `-max` and `-add_delay` (see [I/O delays](#io-delays));
//! * `set_input_transition`, with `-min`, `-max`, `-rise` and `-fall`;
//! * `set_driving_cell`, with `-lib_cell`, `-pin`, `-from_pin`,
//!   `-input_transition_rise`, `-input_transition_fall`, `-rise`, `-fall`,
//!   `-min` and `-max`, on input ports, as
//!   [below](#driving-cells);
//! * `set_max_transition`, `set_max_capacitance` and `set_max_fanout` with
//!   a nonnegative value and a port query or `[current_design]`. Fanout on
//!   a port requires an input. Clock-scoped and edge-specific limits are
//!   unsupported. Electrical limits affect guidance only.
//! * `set_load`, with `-pin_load` or `-wire_load`; with neither, the load is
//!   that of the wire;
//! * `set_false_path`, `set_multicycle_path`, `set_max_delay` and
//!   `set_min_delay`, the timing exceptions, which name the paths they apply
//!   to with `-from`, `-through` and `-to`;
//! * `set_timing_derate`, with `-early` or `-late`, with `-clock` or
//!   `-data`, with `-cell_delay`, `-net_delay` or `-cell_check`, one number
//!   (the factor) and an optional `[get_cells ...]`, `[get_lib_cells ...]`
//!   or `[get_nets ...]` object list;
//! * `set_disable_timing`, which leaves timing out of the analysis, as
//!   described below.
//!
//! Each command takes the objects it applies to from a query in brackets:
//! `[get_ports ...]`, `[get_nets ...]`, `[get_clocks ...]`, `[all_inputs]`,
//! `[all_outputs]` or `[all_clocks]`; a path of an exception is named by
//! `[get_cells ...]` and `[get_pins ...]` as well. `[all_clocks]` names
//! every clock defined so far, in the order of their definition, and takes
//! no argument. Comments, words in braces or quotes, `;` and a
//! backslash at the end of a line follow the rules of Tcl. The rest of the
//! language — variables, nested commands, patterns, expressions — is outside
//! this reader: where a file would need it, the file is an error, never a
//! guess.
//!
//! The result is a [`Constraints`]: every time in picoseconds and every
//! capacitance in femtofarads, each number scaled once with the units of the
//! library. A delay keeps its sign and its clock, the early and the late
//! bound of a constraint are set apart, and a bound that no command has set
//! is not the same as one set to zero. The exceptions are kept in the order
//! of their commands, each with the paths it names and its qualifiers; which
//! of them applies where they overlap is left to [`chronos::sta`](crate::sta).
//! The analysis resolves false paths, explicit delay bounds and multicycle
//! paths in that order for each check. The same
//! constraints can be built in Rust without a file, through the methods the
//! reader uses.
//!
//! # I/O delays
//!
//! `-clock` takes a name or a query for one clock. The default reference
//! is its rising edge. `-clock_fall` selects its falling edge. The command
//! applies to both data transitions and analyses unless `-rise`, `-fall`,
//! `-min` or `-max` narrow them.
//!
//! A command retains the unselected values of its own reference clock edge
//! and removes other references on the same port in the same direction.
//! With `-add_delay`, all references survive. Repeated additive values for
//! the same clock edge, data transition and analysis keep the smaller
//! minimum or larger maximum. A missing value on a reference contributes
//! no input arrival or output requirement for that transition and analysis.
//!
//! # Generated clocks
//!
//! `create_generated_clock` derives a clock from a master clock, as a clock
//! divider does. The master is the clock that reaches `-source` through nets
//! and combinational arcs; `-master_clock` chooses one where several do.
//! Case analysis can block the master's insertion delay path. The generated
//! clock still takes its period and waveform from that master.
//! No master, several without `-master_clock`, and generated clocks that are
//! each other's master are errors of the conversion to
//! [`chronos::sta`](crate::sta), which finds the master in the netlist.
//! Other commands name a generated clock with `[get_clocks ...]`; its port
//! does not stand for it as a port of `create_clock` does.
//!
//! `-combinational` restricts the insertion path from `-source` to the target
//! to combinational logic. It excludes register clock-to-output arcs from
//! the latency. With no waveform selection it implies `-divide_by 1`.
//! An explicit `-divide_by` must be one. For this implicit or explicit
//! division by one, each generated edge follows the corresponding master
//! edge, or the opposite edge with `-invert`. With `-multiply_by` either
//! master edge can contribute. With `-edges` the specified edges apply.
//!
//! Without `-add`, a later clock replaces every earlier clock on the shared
//! port or pin. A clock that loses its last target is removed.
//!
//! The waveform follows OpenSTA 3.1.0. With a master rising at `r`, falling
//! at `f`, of period `T`:
//!
//! * `-divide_by N`, `N` a power of two above one: rise `r`, fall
//!   `r + N T / 2`, period `N T`;
//! * `-divide_by N`, any other `N`: rise `N r`, fall `N f`, period `N T`;
//! * `-multiply_by N`: rise `r / N`, fall `f / N`, period `T / N`;
//! * With `-multiply_by`, `-duty_cycle` takes a finite percentage from 0
//!   to 100 inclusive. A positive percentage sets the fall to the generated
//!   rise plus that fraction of the generated period. Zero keeps the
//!   ordinary multiplied waveform.
//! * `-invert` on a divided or multiplied clock takes the resulting edges
//!   `{a b}` of period `P` to `{b a+P}` if `a < P`, or `{b-P a}` otherwise.
//! * `-edges {i j k}` requires three strictly increasing positive integer
//!   indices into the repeating master waveform `r, f, r+T, f+T, ...`,
//!   numbered from 1. They select rise, fall and next rise. With this form,
//!   `-edge_shift {s1 s2 s3}` adds a finite signed time in the Liberty time
//!   unit to each selected edge. The period is the shifted next rise minus
//!   the shifted first rise. Conversion requires finite edges and a finite
//!   positive period. The reader rejects `-invert` with `-edges`.
//!
//! The generated clock starts at its port or pin, where incoming waveforms
//! and data paths stop. An input delay relative to another clock can still
//! launch data at a generated clock's input port. Where the master is
//! propagated, the source latency of the generated clock is the master's
//! source latency plus the delay of the path through the named `-source`
//! terminal to the generated clock's port or pin, taken early and late for
//! each edge. When the target is itself the `-source`, the analysis
//! considers paths from every source of the master to that target.
//! With `-edges`, that path starts at the selected master
//! transition even when both master transitions reach the target.
//! Both ideal and propagated generated clocks pay the latency. As in
//! OpenSTA 3.1.0, an ideal master gives none, not even its own source
//! latency. `set_clock_latency -source` on the generated clock replaces it.
//! The default transition of an ideal generated clock is zero, which
//! `set_clock_transition` overrides; a propagated one takes the transition at
//! its pin. A `set_false_path` of both checks that names only `-through` pins
//! also cuts the insertion delay paths through them, from the `-source`
//! terminal on.
//!
//! `set_clock_latency` sets network latency by default and source latency
//! with `-source`. The operating condition (`-min` or `-max`) and source
//! arrival (`-early` or `-late`) are independent qualifiers. A source
//! arrival qualifier requires `-source`. See the
//! [Vivado Tcl Command Reference (UG835), `set_clock_latency`](https://docs.amd.com/r/2023.2-English/ug835-vivado-tcl-commands/set_clock_latency).
//!
//! Chronos times early arrivals under the minimum condition and late
//! arrivals under the maximum condition. Either qualifier alone selects
//! its corresponding sweep, as do the pairs `-min -early` and `-max -late`.
//! The reader reports `-min -late` and `-max -early` as unsupported.
//! Omitting both qualifiers sets both sweeps. `-rise` and `-fall` select
//! clock source edges and default to both. A later command replaces what
//! an earlier one set on the analyses and the
//! edges it names and leaves the rest. The objects are clocks, or the ports
//! the clocks are defined on, in which case the command applies to those
//! clocks; a port no clock is defined on is an error. An uncertainty
//! without `-setup` or `-hold` is both: `max` is the setup uncertainty,
//! which the setup and recovery checks pay, and `min` the hold uncertainty,
//! which the hold and removal checks pay. On a port, the uncertainty is
//! paid by checks whose capture clock reaches them from that port. The
//! port overrides each margin it states, including an explicit zero. An
//! omitted margin comes from the clock regardless of command order.
//! Other source ports and I/O delays keep their own applicable margins.
//! The uncertainty between two clocks, written with `-from` and `-to`, is
//! kept apart from the clock's own ([`Constraints::interclock_uncertainty`]):
//! the margin it states replaces the capture clock's, and that of its source
//! port, for checks of data the `-from` clock launches. Each names one clock
//! or several. `-rise_from` and `-fall_from` take the place of `-from` to
//! state a margin for one edge of the launch waveform, and `-rise_to` and
//! `-fall_to` that of `-to` for one edge of the capture waveform; `-from`
//! and `-to` cover both edges. A command takes one launch and one capture
//! selector, and one margin is kept for each pair of edges and each check
//! ([`EdgeUncertainty`]): a later command replaces only those it covers.
//!
//! `set_clock_groups` states clocks that have no timing relation
//! ([`ClockGroups`]). The three relations time alike. A command needs exactly
//! one of them; a clock in two of its groups is an error, and one with the
//! `-name` of an earlier command takes its place. `-allow_paths` is not read.
//!
//! `set_timing_derate` states an on-chip variation margin as factors the
//! analysis scales the delays by ([`TimingDerate`]). The factor is
//! dimensionless, so the units of the library do not scale it, and it has
//! to be finite and positive. Exactly one of `-early` and `-late` names the
//! analysis the factor is for, as OpenSTA 3.1.0 requires: a command with
//! neither or both is an error. `-clock` selects the delays of the clock
//! network and `-data` those of the data paths, a register's clock-to-output
//! arc included; `-cell_delay` selects the delay arcs of the cells and
//! `-net_delay` the wires of the nets with extracted parasitics. A pair
//! neither of which a command states selects both of its members, and a
//! later command replaces what an earlier one set on the analyses, the paths
//! and the kinds of delay it names, leaving the rest: distinct settings
//! coexist, and what no command names stays at 1.0.
//!
//! `-cell_check` scales the values of the library checks. It is stated only by
//! name: a command without it leaves the checks alone. A check belongs to the
//! data paths, so `-clock` with `-cell_check` and no delay, which would set
//! nothing, is an error.
//!
//! `[get_lib_cells chronos_test_stdcells/BUF]` selects every instance of
//! `BUF` from that library. Each name in the query must exactly match a
//! `library/cell` in the linked library. Both library cells and instances
//! (`get_cells`) accept `-cell_delay` (the default) and `-cell_check`.
//! Nets (`get_nets`) accept `-net_delay` (the default).
//!
//! For each analysis, path and kind, the instance factor takes precedence
//! over the library-cell factor, followed by the design-wide factor. A net
//! factor overrides the design-wide wire factor. At the same scope the last
//! setting for that factor wins. OpenSTA 3.1.0 gives this precedence in both
//! command orders. An incompatible kind, an unsupported query, a second
//! object list or an unresolved name is an error at the offending argument.
//! See [timing derates](crate::sta#timing-derates) for the scaled quantities.
//!
//! # Driving cells
//!
//! `set_driving_cell` states that a Liberty cell outside the block drives
//! an input port ([`DrivingCell`]): `-lib_cell` names the cell and `-pin`
//! its output pin, which the one output pin of the cell replaces where the
//! command names none; `-from_pin` names the input pin whose arc to the
//! output drives the port, and where it names none the first input pin of
//! the cell, in the order the library states its pins, that has a delay arc
//! to the output pin; `-input_transition_rise` and `-input_transition_fall`
//! state the transition at that input pin, zero where neither is stated.
//! `-rise` and `-fall` choose the edge of the port and `-min` and `-max`
//! the analysis, each flag at most once and `-rise -fall` or `-min -max`
//! being both, as for `set_input_transition`. A command sets the driving
//! cell of each edge and analysis it names ([`DrivingCells`]) and a later
//! one replaces what an earlier one set there, leaving the rest. Where an
//! edge has a driving cell under an analysis it takes the place of
//! `set_input_transition` there, whatever the order of the commands; the
//! analysis reads its tables, as the
//! [module documentation of `chronos::sta`](crate::sta#driving-cells) says.
//! The command applies to input ports: a query for anything else, an output
//! port among them, is an error naming the object. The cell, its pins and
//! the arc have to be in the library the netlist was linked against, which
//! no instance has to name; `-library`, `-multiply_by`, `-dont_scale` and
//! `-no_design_rule` are not read: each is an error at the flag.
//!
//! `set_disable_timing` takes one query, and its forms select:
//!
//! * `[get_cells u1]`: every delay arc of the instance, the clock-to-output,
//!   `clear` and `preset` arcs included. Its setup, hold, recovery and
//!   removal checks stay.
//! * `-from A -to Z [get_cells u1]`: the delay arcs and the checks of `u1`
//!   from its cell's pin `A` to its pin `Z`, in that direction only; a check
//!   leads from its clock pin, so `-from CK -to D` removes the setup and hold
//!   checks of a flip-flop. `-from` and `-to` come together.
//! * `[get_pins u1/A]`: what leaves the pin, which is the delay arcs it is
//!   the related pin of, the net edges it drives and the checks timed against
//!   it. So an input pin of a gate loses the paths through it from that
//!   input, and an output pin the paths it drives. A checked data pin, which
//!   nothing leaves, keeps its check.
//! * `[get_ports p]`: what leaves the port, so an input port launches no
//!   path, and a clock port no clock. An output port drives nothing in the
//!   module, so naming it changes nothing.
//!
//! On unannotated wires the pin and port forms match OpenSTA 3.1.0 for slews
//! too. A disabled cell arc takes no part in slew calculation. A load of a
//! disabled output pin still receives the driver's slew through its wire
//! model, unless that dependency would close a loop. A load of a disabled
//! input port receives no transition. A check whose clock
//! is cut off by any of these is not made. A query may name several objects.
//! The arcs still load their nets. Library cells and library pins cannot be
//! named.
//!
//! `set_case_analysis 0|1` fixes each pin or port that its query names to a
//! logic value. A later command for the same object replaces the value; no
//! command is an error for contradicting another or the logic. The values,
//! with the constants of the netlist, propagate forward over the nets and
//! through the `function` of each output pin, as
//! [`build_with_case`](crate::graph::build_with_case) states. A value on a pin
//! holds there against the one the logic gives it, which the analysis lists
//! ([`TimingResult::case_conflicts`](crate::sta::TimingResult::case_conflicts)),
//! as OpenSTA 3.1.0 warns of it. What follows is what OpenSTA 3.1.0 does:
//!
//! * A pin or port with a value neither launches nor receives a transition,
//!   and a clock that reaches a clock pin no more makes no check there.
//! * On an instance with such a pin, an arc keeps the sense its output's
//!   `function` still has, and is gone where the output no longer depends on
//!   its related pin or the arc has the opposite sense. An arc or check whose
//!   `when` condition is false is gone, and one without a condition beside one
//!   whose condition is true.
//! * Clear and preset values prune only what leaves their own pins: a
//!   flip-flop held in reset still launches from its clock.
//! * Delay calculation still merges the output transition of every arc between
//!   two pins without a value, the arcs no path crosses included.
//!
//! Known differences from OpenSTA 3.1.0: behind a latch whose enable is held
//! open, OpenSTA gives the latch output no transition time and the next cell
//! no delay, where the analysis here times both from the library; a clock pin
//! tied to a constant in the netlist itself is reported as having no capture
//! clock; and a `three_state` output is given no value. `rise` and `fall`
//! values are not read.
//!
//! Nothing here panics on input. What cannot be read is an [`SdcError`] with
//! the span of the token at fault.

mod lexer;
mod model;
mod reader;

use std::fmt;

use crate::liberty::Library;
use crate::netlist::Netlist;

pub use crate::graph::DisabledTiming;
pub use crate::liberty::{Pos, Span};
pub(crate) use model::driving_arc;
pub use model::{
    ActiveLevel, Bound, Checks, Clock, ClockGating, ClockGatingScope, ClockGatingSettings,
    ClockGroups, ClockLatency, ClockRatio, Constraints, Delay, DelayDerate, DelayOptions,
    DriveLimits, DrivingCell, DrivingCells, Edge, EdgeUncertainty, Exception, FalsePath,
    GeneratedClock, IoDelay, Latency, Limit, LoadKind, Loads, LocalDerate, MinMax, MinPulseWidths,
    MulticyclePath, ObjectDerate, Path, PathDelayBound, PathDerate, PathObjects, PortConstraints,
    PulseScope, PulseWidths, Reference, RiseFall, Selector, TimingDerate,
};

/// Parses an SDC file into the constraints it puts on `netlist`, with the
/// units of `library`.
///
/// # Errors
///
/// Returns an [`SdcError`] carrying the span of the token at fault when the
/// text is not in the subset read here: a word or a query that never ends,
/// something of Tcl the reader does not evaluate, a command or a flag outside
/// the subset, an argument missing or out of place, a number that is not a
/// finite decimal, a name that matches no port, net bit, clock, cell or pin,
/// a clock without a positive period, `-add` without what it needs,
/// `-combinational` with `-divide_by` other than one, a waveform
/// that is not a pair, an exception that names no path or whose multiplier is not a
/// positive integer, a derate without exactly one of `-early` and `-late`,
/// with an object list or a selector it cannot take, or whose factor is not a
/// positive number, a port without the direction its constraint needs, a
/// port that is not the source of a clock where `set_clock_latency` or
/// `set_clock_uncertainty` needs one, a clock in two groups of one `set_clock_groups`, a
/// `set_driving_cell` that names no `-lib_cell`, a cell, a pin or an arc the
/// library does not have, `-pin` for a cell with other than one output pin,
/// or a `set_driving_cell` on an output port or an internal pin.
/// The input is never panicked on.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse, NetId, Terminal};
/// use chronos::sdc::{parse as parse_sdc, Edge, Exception, Loads, PathObjects};
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ns"; capacitive_load_unit (1, pf); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 0.002; }
///       pin (ZN) { direction : output; }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
/// let sdc_src = "
///   create_clock -name clk -period 10 [get_ports a]
///   set_propagated_clock [get_clocks clk]
///   set_input_delay 0.05 [get_ports a]
///   set_input_transition -max 0.02 [get_ports a]
///   set_output_delay -min 0.03 -clock clk [get_ports b]
///   set_load 0.001 [get_nets n]
///   set_load -pin_load 0.004 [get_ports b]
///   set_max_delay -rise -from [get_pins u1/ZN] 0.02
/// ";
/// let sdc = parse_sdc(sdc_src, &netlist, &library)?;
///
/// let clk = sdc.clock("clk").expect("the clock");
/// // Written in nanoseconds and picofarads, kept in picoseconds and femtofarads.
/// assert_eq!((clk.period, clk.waveform), (10000.0, [0.0, 5000.0]));
/// assert_eq!((clk.sources.as_slice(), clk.propagated), ([NetId(0)].as_slice(), true));
///
/// let a = sdc.port(NetId(0)).expect("a is a port");
/// // 0.05 ns is 50 ps.
/// assert_eq!((a.input_delay[0].values.rise.min, &a.input_delay[0].clock), (Some(50.0), &None));
/// // The late bound alone is set; the early one stays unset.
/// assert_eq!((a.input_transition.rise.max, a.input_transition.rise.min), (Some(20.0), None));
///
/// let b = sdc.port(NetId(1)).expect("b is a port");
/// let output = &b.output_delay[0];
/// assert_eq!((output.values.rise.min, output.clock.as_deref()), (Some(30.0), Some("clk")));
/// assert_eq!(output.values.rise.max, None);
///
/// assert_eq!(sdc.loads(NetId(2)), Some(Loads { wire: Some(1.0), pin: None }));
///
/// // The exception keeps its bound, its qualifier and the path it names.
/// let [Exception::MaxDelay(bound)] = sdc.exceptions.as_slice() else {
///     panic!("one set_max_delay")
/// };
/// assert_eq!(bound.value, 20.0);
/// assert_eq!(bound.edge, Some(Edge::Rise));
/// assert_eq!(
///     bound.path.from.as_ref().map(|from| from.objects.clone()),
///     Some(PathObjects::Pins(vec![Terminal::Pin { instance: 0, pin: 1 }]))
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn parse<'n>(
    src: &str,
    netlist: &'n Netlist<'_>,
    library: &Library,
) -> Result<Constraints<'n>, SdcError> {
    lexer::with_logical_lines(src, |src| {
        let mut constraints = Constraints::new(netlist);
        reader::Reader::new(src, library.units, netlist)?.read(&mut constraints)?;
        Ok(constraints)
    })
}

/// What went wrong while reading an SDC file or building constraints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdcErrorKind {
    /// Something other than `expected` was found.
    Unexpected {
        /// What was needed at that point.
        expected: String,
        /// What was found instead, as written.
        found: String,
    },
    /// A quoted word, a braced word or a bracketed query was never closed.
    Unterminated {
        /// Which one: a quoted word, a braced word or a bracketed query.
        what: &'static str,
    },
    /// A construct of the Tcl language that the reader does not evaluate.
    Unsupported {
        /// The construct.
        what: &'static str,
    },
    /// A command outside the supported subset.
    UnknownCommand {
        /// The command, as written.
        command: String,
    },
    /// A flag the command does not have.
    UnknownFlag {
        /// The command.
        command: String,
        /// The flag, as written.
        flag: String,
    },
    /// The same flag twice in one command.
    DuplicateFlag {
        /// The command.
        command: String,
        /// The flag, as written.
        flag: String,
    },
    /// A number was needed, and the text is not a finite decimal.
    NotANumber {
        /// The text, as written.
        text: String,
    },
    /// A name that matches no port of the netlist.
    UnknownPort {
        /// The name, as written.
        name: String,
    },
    /// A name that matches no net bit of the netlist.
    UnknownNet {
        /// The name, as written.
        name: String,
    },
    /// A name that matches no clock defined so far.
    UnknownClock {
        /// The name, as written.
        name: String,
    },
    /// A name that matches no instance of the netlist.
    UnknownCell {
        /// The name, as written.
        name: String,
    },
    /// A name that matches no connection of an instance of the netlist.
    UnknownPin {
        /// The name, as written.
        name: String,
    },
    /// An instance/pin name that matches multiple connected pins.
    AmbiguousPin {
        /// The name, as written.
        name: String,
    },
    /// A `-lib_cell` or `get_lib_cells` name that matches no cell of the linked library.
    UnknownLibCell {
        /// The name, as written.
        name: String,
    },
    /// A `-pin` or `-from_pin` that matches no pin of the cell it names.
    UnknownLibPin {
        /// The cell, as written.
        cell: String,
        /// The pin, as written.
        pin: String,
    },
    /// A `set_driving_cell` that names no `-pin`, on a cell that has other
    /// than one output pin.
    DrivingPinNeeded {
        /// The cell, as written.
        cell: String,
    },
    /// A `set_driving_cell` whose cell has no delay arc from its input pin to
    /// its output pin; from any input pin where `-from_pin` named none.
    NoDrivingArc {
        /// The cell, as written.
        cell: Box<str>,
        /// The output pin, as written or as the cell's one output pin.
        pin: Box<str>,
        /// The input pin `-from_pin` named, if it named one.
        from_pin: Option<Box<str>>,
    },
    /// A timing exception has no start, through or end selector.
    MissingPathSelector,
    /// A `set_disable_timing` whose two pins the cell joins by no delay arc
    /// and no timing check in that direction.
    NoTimingArc {
        /// The name of the instance.
        instance: String,
        /// The pin `-from` names.
        from: String,
        /// The pin `-to` names.
        to: String,
    },
    /// A `set_units` unit that is not the unit of the library.
    UnitMismatch {
        /// The flag: `-time` or `-capacitance`.
        flag: String,
        /// The unit, as written.
        unit: String,
    },
    /// A list of queries that mixes clocks with other objects, or a
    /// [`PathObjects::Any`] that holds another.
    MixedList,
    /// A net bit that is not a port, where a port is needed.
    NotAPort {
        /// The net bit.
        name: String,
    },
    /// A port without the direction that an input constraint needs.
    NotAnInput {
        /// The port.
        port: String,
    },
    /// A port without the direction that an output constraint needs.
    NotAnOutput {
        /// The port.
        port: String,
    },
    /// A port that is not the source of a clock, where a command needs one.
    NotAClockSource {
        /// The port.
        port: String,
    },
    /// `set_clock_groups` names a clock in two of its groups.
    ClockInTwoGroups {
        /// The name of the clock.
        name: String,
    },
    /// A form of `set_timing_derate` the reader does not take: an object list
    /// or a selector that does not fit it.
    UnsupportedDerate {
        /// The command, as written.
        command: String,
        /// What it states that is not read, such as `a list of ports` or
        /// `-net_delay on cells`.
        what: &'static str,
    },
    /// A derate factor that is not finite or not positive.
    InvalidDerate {
        /// The factor, as written.
        text: String,
    },
    /// A period that is not finite or not positive.
    InvalidPeriod {
        /// The period, as written.
        text: String,
    },
    /// A waveform that is not a pair of finite edge times.
    InvalidWaveform {
        /// The waveform, as written.
        text: String,
    },
    /// A factor of `-divide_by` or `-multiply_by` that is not a positive
    /// integer.
    InvalidFactor {
        /// The factor, as written.
        text: String,
    },
    /// A `set_min_pulse_width` value that is negative or not finite.
    InvalidPulseWidth {
        /// The value, as written.
        text: String,
    },
    /// A path multiplier that is not a positive integer.
    InvalidMultiplier {
        /// The multiplier, as written.
        text: String,
    },
}

/// Why an SDC file could not be read, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdcError {
    /// What went wrong.
    pub kind: SdcErrorKind,
    /// The token at fault, or the point where the input ended.
    pub span: Span,
}

impl SdcError {
    /// An error of `kind` covering `span`.
    pub(crate) fn new(span: Span, kind: SdcErrorKind) -> Self {
        SdcError { kind, span }
    }
}

impl fmt::Display for SdcError {
    /// `line:column: message`, in the manner of a compiler diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.span.start, self.kind)
    }
}

impl std::error::Error for SdcError {}

impl std::error::Error for SdcErrorKind {}

impl fmt::Display for SdcErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unexpected { expected, found } => {
                write!(f, "expected {expected}, found {found}")
            }
            Self::Unterminated { what } => write!(f, "unterminated {what}"),
            Self::Unsupported { what } => write!(
                f,
                "{what} is not supported; write a name that needs it in braces, as in {{d[2]}}"
            ),
            Self::UnknownCommand { command } => write!(f, "unknown command {command:?}"),
            Self::UnknownFlag { command, flag } => write!(f, "unknown flag {flag} of {command:?}"),
            Self::DuplicateFlag { command, flag } => {
                write!(f, "flag {flag} of {command:?} is given twice")
            }
            Self::NotANumber { text } => write!(f, "{text:?} is not a finite number"),
            Self::UnknownPort { name } => write!(f, "no port {name:?} in the netlist"),
            Self::UnknownNet { name } => write!(f, "no net {name:?} in the netlist"),
            Self::UnknownClock { name } => write!(f, "no clock {name:?}"),
            Self::UnknownCell { name } => write!(f, "no cell {name:?} in the netlist"),
            Self::UnknownPin { name } => write!(f, "no pin {name:?} in the netlist"),
            Self::AmbiguousPin { name } => {
                write!(f, "pin name {name:?} matches multiple connections")
            }
            Self::UnknownLibCell { name } => write!(f, "no liberty cell {name:?} in the library"),
            Self::UnknownLibPin { cell, pin } => {
                write!(f, "liberty cell {cell:?} has no pin {pin:?}")
            }
            Self::DrivingPinNeeded { cell } => write!(
                f,
                "liberty cell {cell:?} has other than one output pin, so needs -pin"
            ),
            Self::NoDrivingArc {
                cell,
                pin,
                from_pin,
            } => match from_pin {
                Some(from_pin) => write!(
                    f,
                    "liberty cell {cell:?} has no timing arc from {from_pin:?} to {pin:?}"
                ),
                None => write!(f, "liberty cell {cell:?} has no timing arc to pin {pin:?}"),
            },
            Self::NoTimingArc { instance, from, to } => write!(
                f,
                "cell {instance:?} has no timing arc from pin {from:?} to pin {to:?}"
            ),
            Self::MissingPathSelector => write!(f, "a timing exception needs a path selector"),
            Self::UnitMismatch { flag, unit } => write!(
                f,
                "set_units {flag} {unit:?} is not the unit of the liberty library"
            ),
            Self::MixedList => {
                f.write_str("a list cannot mix clocks with other objects, or hold another list")
            }
            Self::NotAPort { name } => write!(f, "{name:?} is not a port"),
            Self::NotAnInput { port } => write!(f, "port {port:?} is not an input"),
            Self::NotAnOutput { port } => write!(f, "port {port:?} is not an output"),
            Self::NotAClockSource { port } => {
                write!(f, "port {port:?} is not the source of a clock")
            }
            Self::ClockInTwoGroups { name } => {
                write!(f, "clock {name:?} is in two groups of one command")
            }
            Self::UnsupportedDerate { command, what } => {
                write!(f, "{command} with {what} is not supported")
            }
            Self::InvalidDerate { text } => {
                write!(f, "a derate factor is finite and positive, not {text}")
            }
            Self::InvalidPeriod { text } => {
                write!(f, "a clock period is finite and positive, not {text}")
            }
            Self::InvalidWaveform { text } => {
                write!(f, "a waveform is a pair of finite edge times, not {text:?}")
            }
            Self::InvalidFactor { text } => {
                write!(f, "a clock ratio is a positive integer, not {text:?}")
            }
            Self::InvalidPulseWidth { text } => {
                write!(f, "a pulse width is finite and not negative, not {text}")
            }
            Self::InvalidMultiplier { text } => {
                write!(f, "a path multiplier is a positive integer, not {text:?}")
            }
        }
    }
}
