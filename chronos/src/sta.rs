//! Static timing analysis of a netlist: what [`analyze`] computes from a
//! linked [`Netlist`], the [`TimingGraph`] that [`build`](crate::graph::build)
//! made of it, and a [`TimingConstraints`], what [`analyze_with_spef`]
//! computes when it is also given the extracted parasitics of a [`Spef`], and
//! what [`analyze_with_options`] computes under any [`WireModel`] and the
//! thresholds of any library.
//!
//! # The model
//!
//! A net bit is one lumped capacitance: the capacitance of the pins that load
//! it, the wire capacitance stated for it, and the pin load of an output port
//! it reaches. Its fanout is its number of load terminals, an output port
//! included. Without parasitics a net delays nothing: the edge from the driver
//! of a net bit to one of its loads passes the arrival and the slew on
//! unchanged.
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
//! * The load on the driver of an annotated net bit is the sum of its `*CAP`
//!   records, the capacitance of the pins that load it and the pin load of
//!   an output port it reaches. A delay arc reads its tables at that load,
//!   as it does at a lumped one: the resistance of the wire hides none of it
//!   from the driver.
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
//! index between the bus delimiters. The linked netlist is one flat module,
//! so the hierarchy divider separates nothing in it: it is a character of
//! the name like any other, and `blk/u1:A` is the pin `A` of the instance
//! the netlist spells `\blk/u1`.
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
//! The delay of an edge is whatever the library and the wire model state,
//! and the two-moment delay is the time between the 50 % crossings of a step
//! response. A library whose delay thresholds are not 50 % is analyzed as if
//! they were.
//!
//! Timing starts at an input port with an [`InputConstraint`], and at each
//! source port of a clock, where every edge of the clock's waveform arrives
//! with the transition the port's constraint states. A delay arc reads its
//! delay and its output transition from its tables, at the transition on its
//! related pin and the capacitance of the net that the pin it sits on drives.
//! Which input edges give which output edge follows the arc's `timing_sense`;
//! an arc that states none is read as `non_unate`. The clock-to-output arc of
//! a register, `rising_edge` or `falling_edge`, is a delay arc of the same
//! kind that the rising, or the falling, edge at the clock pin alone launches.
//!
//! Under each analysis, [`Analysis::Min`] or [`Analysis::Max`], and for each
//! edge, a vertex keeps two things of its own:
//!
//! * the earliest or the latest arrival at it, with the edge it came along;
//! * the smallest or the largest transition among the edges that reach it.
//!
//! The transition is chosen independently of the arrival: an arc downstream
//! reads the transition at its related pin, whichever edge gave the arrival
//! there. Candidates that bring the same arrival are told apart by the order
//! they are visited in: the fan-in edges of a vertex by index, and each arc
//! from a falling and then from a rising input edge. The last of them is
//! kept, so a path is traced the same way every time.
//!
//! An endpoint is an output port with an [`OutputConstraint`], or a pin with
//! a timing check: setup, hold, recovery or removal. Its capture time is the
//! arrival of the clock edge it is captured on: at an output port, time zero
//! of its clock under `Min` and one period under `Max`; at a checked pin, the
//! arrival of the clock at the related clock pin under the other analysis,
//! one period later under `Max`, so that a setup or a recovery check
//! captures the earliest clock and a hold or a removal check the latest one.
//! The [`Adjustment`]s turn the capture time into the required time: the
//! external delay, a setup time and a recovery time come off it, a hold time
//! and a removal time add to it. A setup check and a recovery check are timed
//! under `Max`, a hold check and a removal check under `Min`. The clock edge
//! a check captures on is the one its `timing_type` names: the rising edge
//! at the related pin for a `*_rising` type, the falling one for a
//! `*_falling` type.
//!
//! `rise_constraint` and `fall_constraint` are read at the transition of the
//! clock edge and that of the data edge, and of the data edges the one with
//! the least slack is reported. A setup or hold check needs a table for each
//! data edge. A recovery or removal check constrains one edge of its pin,
//! the one that ends or begins the reset, and a cell states its table alone:
//! a data edge without a table has no check, and that is not an error.
//!
//! A clock is ideal or propagated. An ideal one reaches every pin its network
//! leads to as stated: each edge at the time of its waveform, with the
//! transition of the source port. A propagated one travels through its
//! network, which delays its edges and degrades their transitions.
//!
//! The slack of a path is its arrival less its required time under `Min` and
//! the reverse under `Max`, so that a negative slack fails under both. A path
//! a register launches lists the pins of its clock network first, from the
//! clock's source port, and starts at the register; a check lists the pins of
//! its capture clock network beside it, a period later under `Max`.
//!
//! The result also holds what a back-annotation states ([`Annotations`]):
//! the delay of every cell arc and wire and the value of every check that an
//! arrival reaches, under both analyses. [`sdf::write`](crate::sdf::write)
//! writes them as an SDF file.
//!
//! A check whose clock pin no clock reaches is not analyzed, whether or not
//! data reaches the checked pin: it is a [`StaError::NoCaptureClock`].
//!
//! Nothing here panics on input. What cannot be analyzed is a [`StaError`].

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::graph::{build, EdgeId, EdgeKind, TimingCheck, TimingGraph, VertexId};
use crate::liberty::{
    Direction, Pin, SlewThresholds, Table, TimingArc, TimingSense, TimingType, Variable,
};
use crate::netlist::{NetId, Netlist, Terminal};
use crate::spef::{combine_slews_ps, Spef};

mod from_sdc;
mod parasitics;
mod slew;
pub use from_sdc::SdcConversionError;
pub use parasitics::{AnnotationError, WireModel};
use slew::SlewScale;

/// Analyzes the timing of the netlist that `graph` was built from, under
/// `constraints`.
///
/// The result holds the worst path to every endpoint that timing reaches,
/// under both analyses, and the [`Annotations`] a back-annotation states.
///
/// # Errors
///
/// Returns a [`StaError::NegativeCapacitance`] if a wire or a load terminal
/// contributes a negative capacitance to its net.
///
/// Returns a [`StaError::ForeignGraph`] when a vertex, an edge or an order
/// entry of `graph` does not fit `netlist` or the graph; a
/// [`StaError::NoCaptureClock`] when the clock pin of a check is reached by
/// no clock; a
/// [`StaError::NoEdges`] or a [`StaError::NonFinite`] when a constraint states
/// no usable number; a [`StaError::UnknownInputPort`], a
/// [`StaError::UnknownOutputPort`], a [`StaError::UnknownNet`] or a
/// [`StaError::UnknownClock`] when a constraint names what the design does not
/// have; a [`StaError::UnknownClockSource`], a
/// [`StaError::UnconstrainedClockSource`] or a [`StaError::SharedClockSource`]
/// when the source port of a clock is not an input port with a constraint of
/// its own; and a [`StaError::MissingTable`] or a
/// [`StaError::ConstraintVariable`] when a path or a check needs a table an
/// arc does not state, or one indexed by what the analysis cannot supply.
///
/// # Examples
///
/// ```
/// use chronos::graph::build;
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::sta::{
///     analyze, Analysis, Adjustment, Clock, ClockPropagation, InputConstraint,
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
/// let graph = build(&netlist)?;
///
/// let constraints = TimingConstraints {
///     clocks: [(
///         "vclk".to_owned(),
///         Clock {
///             period: 100.0,
///             waveform: vec![0.0, 50.0],
///             propagation: ClockPropagation::Ideal,
///             sources: Vec::new(),
///         },
///     )].into(),
///     inputs: [(
///         "a".to_owned(),
///         InputConstraint {
///             arrival_min: 10.0,
///             arrival_max: 10.0,
///             transition_rise: 10.0,
///             transition_fall: 10.0,
///         },
///     )].into(),
///     outputs: [(
///         "b".to_owned(),
///         OutputConstraint {
///             clock: "vclk".to_owned(),
///             delay_min: 1.0,
///             delay_max: 5.0,
///             pin_load: 3.0,
///         },
///     )].into(),
///     wire_caps: Default::default(),
/// };
/// let timing = analyze(&netlist, &graph, &constraints)?;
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
pub fn analyze<'a, 'lib>(
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &TimingConstraints,
) -> Result<TimingResult, StaError> {
    analyze_with_options(
        netlist,
        graph,
        constraints,
        None,
        &AnalysisOptions::default(),
    )
}

/// Analyzes the timing of the netlist that `graph` was built from, under
/// `constraints`, with the wires that `spef` holds extracted parasitics for.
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
/// use chronos::graph::build;
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::spef;
/// use chronos::sta::{analyze, analyze_with_spef, InputConstraint, TimingConstraints};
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
/// let graph = build(&netlist)?;
/// # let constraints = TimingConstraints {
/// #     clocks: [(
/// #         "vclk".to_owned(),
/// #         Clock {
/// #             period: 100.0,
/// #             waveform: vec![0.0, 50.0],
/// #             propagation: ClockPropagation::Ideal,
/// #             sources: Vec::new(),
/// #         },
/// #     )].into(),
/// #     inputs: [(
/// #         "a".to_owned(),
/// #         InputConstraint {
/// #             arrival_min: 10.0,
/// #             arrival_max: 10.0,
/// #             transition_rise: 10.0,
/// #             transition_fall: 10.0,
/// #         },
/// #     )].into(),
/// #     outputs: [(
/// #         "b".to_owned(),
/// #         OutputConstraint {
/// #             clock: "vclk".to_owned(),
/// #             delay_min: 1.0,
/// #             delay_max: 5.0,
/// #             pin_load: 3.0,
/// #         },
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
/// let wired = analyze_with_spef(&netlist, &graph, &constraints, &parasitics)?;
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
/// let lumped = analyze(&netlist, &graph, &constraints)?;
/// assert!((max.arrival - lumped.paths[1].arrival - 20.0).abs() < 1e-9);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze_with_spef<'a, 'lib>(
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &TimingConstraints,
    spef: &Spef,
) -> Result<TimingResult, StaError> {
    analyze_with_options(
        netlist,
        graph,
        constraints,
        Some(spef),
        &AnalysisOptions::default(),
    )
}

/// What an analysis takes beyond its constraints: how the wire of a net bit
/// with extracted parasitics acts on an edge, and between which thresholds
/// the library measures a transition.
///
/// [`AnalysisOptions::default`] times a wire by its Elmore delay and takes
/// the thresholds of a library that states none, which is what [`analyze`]
/// and [`analyze_with_spef`] analyze with. A library that states other
/// thresholds matters under [`WireModel::TwoMoment`] alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnalysisOptions {
    /// How the wire of an annotated net bit delays an edge and changes its
    /// slew.
    pub wire_model: WireModel,
    /// The thresholds between which the library measures a transition, and
    /// its slew derate:
    /// [`Library::slew_thresholds`](crate::liberty::Library::slew_thresholds)
    /// of the library the netlist was linked against.
    pub slew_thresholds: SlewThresholds,
}

impl Default for AnalysisOptions {
    /// The Elmore wire model and the thresholds of a library that states
    /// none: 10 and 90 %, and no derate.
    fn default() -> Self {
        Self {
            wire_model: WireModel::Elmore,
            slew_thresholds: SlewThresholds::default(),
        }
    }
}

/// Analyzes the timing of the netlist that `graph` was built from, under
/// `constraints`, with the wires that `spef` holds extracted parasitics for,
/// after `options`.
///
/// This is [`analyze_with_spef`] with the [`WireModel`] and the
/// [`SlewThresholds`] of `options`, or [`analyze`] when `spef` is `None`.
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
/// use chronos::graph::build;
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::spef;
/// use chronos::sta::{
///     analyze_with_options, AnalysisOptions, Clock, ClockPropagation, InputConstraint,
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
/// let graph = build(&netlist)?;
/// # let constraints = TimingConstraints {
/// #     clocks: [(
/// #         "vclk".to_owned(),
/// #         Clock {
/// #             period: 100.0,
/// #             waveform: vec![0.0, 50.0],
/// #             propagation: ClockPropagation::Ideal,
/// #             sources: Vec::new(),
/// #         },
/// #     )].into(),
/// #     inputs: [(
/// #         "a".to_owned(),
/// #         InputConstraint {
/// #             arrival_min: 10.0,
/// #             arrival_max: 10.0,
/// #             transition_rise: 10.0,
/// #             transition_fall: 10.0,
/// #         },
/// #     )].into(),
/// #     outputs: [(
/// #         "b".to_owned(),
/// #         OutputConstraint {
/// #             clock: "vclk".to_owned(),
/// #             delay_min: 1.0,
/// #             delay_max: 5.0,
/// #             pin_load: 3.0,
/// #         },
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
/// };
/// let wired = analyze_with_options(&netlist, &graph, &constraints, Some(&parasitics), &options)?;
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
/// let default = analyze_with_options(&netlist, &graph, &constraints, Some(&parasitics), &AnalysisOptions::default())?;
/// let receiver = &default.paths[1].points[3];
/// assert!((receiver.delay - 20.0).abs() < 1e-9);
/// assert_eq!(receiver.slew, 12.0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze_with_options<'a, 'lib>(
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &TimingConstraints,
    spef: Option<&Spef>,
    options: &AnalysisOptions,
) -> Result<TimingResult, StaError> {
    Analyzer::new(netlist, graph, constraints, spef, options)?.run()
}

/// The timing constraints of a design. Construct them directly or use
/// `TimingConstraints::try_from(&parsed)` with [parsed SDC](crate::sdc::Constraints).
/// Times are in picoseconds, capacitances in femtofarads, and port and net
/// names use their Verilog spelling.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimingConstraints {
    /// The clocks, by name.
    pub clocks: BTreeMap<String, Clock>,
    /// The input ports timing starts at, by port name.
    pub inputs: BTreeMap<String, InputConstraint>,
    /// The output ports that are checked, by port name.
    pub outputs: BTreeMap<String, OutputConstraint>,
    /// The wire capacitance of a net in fF, by net name.
    pub wire_caps: BTreeMap<String, f64>,
}

/// A clock of the design.
#[derive(Debug, Clone, PartialEq)]
pub struct Clock {
    /// The period in ps.
    pub period: f64,
    /// The edge times of the first period in ps: a rising edge followed by a
    /// falling edge for a clock with a 50 % duty cycle. A cycle counts from
    /// the rising edge, wherever the waveform puts it: the falling edge comes
    /// `waveform[1] - waveform[0]` after it, and the capture time of an
    /// output port counts from time zero of the clock.
    pub waveform: Vec<f64>,
    /// How the clock reaches the clock pins its network leads to.
    pub propagation: ClockPropagation,
    /// The input ports the clock is defined on, by name; empty for a virtual
    /// clock.
    pub sources: Vec<String>,
}

impl Clock {
    /// The time in ps of the first edge of `edge` in a cycle, counted from
    /// the rising edge: `None` where the waveform states no falling edge.
    fn edge(&self, edge: Transition) -> Option<f64> {
        match edge {
            Transition::Rise => self.waveform.first().map(|_| 0.0),
            Transition::Fall => self.waveform.get(1).map(|fall| fall - self.waveform[0]),
        }
    }
}

/// How a clock reaches the clock pins its network leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockPropagation {
    /// An ideal clock: every pin of its network sees each edge at the time of
    /// the waveform, with the transition of the source port.
    Ideal,
    /// A propagated clock: its edges travel through the network, which delays
    /// them and degrades their transitions.
    Propagated,
}

/// What constrains an input port: when its signal arrives and how fast it
/// switches.
///
/// The transitions are measured between the thresholds of the library the
/// netlist was linked against, as the transitions of its cells are: a
/// constraint has no thresholds of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputConstraint {
    /// The earliest arrival of either edge in ps: the `-min` input delay. At
    /// the source port of a clock, the time every edge of the clock is
    /// delayed by under `Min`.
    pub arrival_min: f64,
    /// The latest arrival of either edge in ps: the `-max` input delay. At
    /// the source port of a clock, the time every edge of the clock is
    /// delayed by under `Max`.
    pub arrival_max: f64,
    /// The transition of the rising edge in ps.
    pub transition_rise: f64,
    /// The transition of the falling edge in ps.
    pub transition_fall: f64,
}

impl InputConstraint {
    /// The arrival under `analysis`.
    fn arrival(self, analysis: Analysis) -> f64 {
        match analysis {
            Analysis::Min => self.arrival_min,
            Analysis::Max => self.arrival_max,
        }
    }
}

/// What constrains an output port: the clock and the external delay it is
/// checked against, and the load it drives.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputConstraint {
    /// The name of the clock the external delay counts from.
    pub clock: String,
    /// The earliest time in ps the logic outside the block needs the signal:
    /// the `-min` output delay.
    pub delay_min: f64,
    /// The latest time in ps that logic needs it: the `-max` output delay.
    pub delay_max: f64,
    /// The capacitance in fF of the pin the port drives.
    pub pin_load: f64,
}

/// The result of [`analyze`].
#[derive(Debug, Clone, PartialEq)]
pub struct TimingResult {
    /// The worst path to each endpoint that timing reaches, under each
    /// analysis: by endpoint name, the earliest paths before the latest ones.
    /// An endpoint is an output port with an [`OutputConstraint`] or a pin
    /// with a timing check. Empty when nothing reaches one.
    pub paths: Vec<Path>,
    /// The delay of every arc and wire and the value of every check that an
    /// arrival reaches, under both analyses: what a back-annotation states.
    pub annotations: Annotations,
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
/// analysis, under `Max` at those of the `Max` analysis.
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
/// * **An arc that no arrival reaches** has no transition to read its tables
///   at. It is left out, and so is an instance left with neither an arc nor
///   a check. Where only one output edge of an arc is reached, the other is
///   left empty under that analysis: `None` here, an empty triple `()` in
///   the file, which annotates nothing. No value is invented for either.
/// * **An ideal clock network** is stated with the table delays of its cells
///   and the wire delays of its nets, although the analysis lets the clock
///   through them unchanged. Each pin of such a network keeps the transition
///   of the clock's source port, so the tables are read at that transition.
///   An arc of the network without a delay table is left empty, since the
///   analysis never reads it.
///
/// # Wires
///
/// A net bit with extracted parasitics states the delay from its driver to
/// each of its loads after the [`WireModel`] of the analysis, the Elmore
/// delay or the two-moment 50 % delay, the same under both analyses, whether
/// the net carries data or an ideal clock. A net bit without parasitics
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
/// Nothing here is read from a file. [`Annotations`] follows the netlist and
/// the graph it was computed from: it names instances and pins by their
/// indices in the netlist.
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
    /// The clock pin of the check, likewise.
    pub related: usize,
    /// Which check it is: [`TimingType::SetupRising`], [`TimingType::SetupFalling`],
    /// [`TimingType::HoldRising`], [`TimingType::HoldFalling`],
    /// [`TimingType::RecoveryRising`], [`TimingType::RecoveryFalling`],
    /// [`TimingType::RemovalRising`] or [`TimingType::RemovalFalling`].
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
    /// The Elmore delay in ps, the same under both analyses.
    pub delay: f64,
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
    /// Where the path starts: an input port, or the instance that launches it
    /// through a clock-to-output arc.
    pub startpoint: String,
    /// The output port, or `instance/pin`, the path ends at.
    pub endpoint: String,
    /// The name of the clock the endpoint is captured by: the clock of the
    /// output constraint, or the clock whose network reaches the capture pin.
    pub clock: String,
    /// The arrival time at the endpoint in ps.
    pub arrival: f64,
    /// The required time at the endpoint in ps.
    pub required: f64,
    /// The slack in ps; negative when the check fails.
    pub slack: f64,
    /// The capture time in ps: the arrival of the clock edge the endpoint is
    /// captured on, before the adjustments. The required time is the capture
    /// time and the adjustments together.
    pub capture: f64,
    /// What turns the capture time into the required time.
    pub adjustments: Vec<Adjustment>,
    /// The pins from the startpoint to the endpoint. A register launch puts
    /// the pins of its clock network first, from the clock's source port.
    pub points: Vec<PathPoint>,
    /// The pins of the capture clock network, from the clock's source port to
    /// the capture pin, each at the time of the capture edge. Empty at an
    /// output port.
    pub capture_points: Vec<PathPoint>,
}

/// A term between the capture time and the required time of a [`Path`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Adjustment {
    /// The external delay of an output port in ps, which comes off the
    /// capture time.
    OutputDelay(f64),
    /// The setup time of a check in ps, which comes off the capture time.
    Setup(f64),
    /// The hold time of a check in ps, which adds to the capture time.
    Hold(f64),
    /// The recovery time of a check in ps, which comes off the capture time.
    Recovery(f64),
    /// The removal time of a check in ps, which adds to the capture time.
    Removal(f64),
}

impl Adjustment {
    /// The term in ps as it enters the required time.
    pub fn signed(self) -> f64 {
        match self {
            Self::OutputDelay(delay) | Self::Setup(delay) | Self::Recovery(delay) => -delay,
            Self::Hold(delay) | Self::Removal(delay) => delay,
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
    /// startpoint, and at a pin that receives a net bit without parasitics.
    pub delay: f64,
    /// The slew at the pin in ps.
    pub slew: f64,
    /// The capacitance in fF of the net the pin drives, if it drives one.
    pub cap: Option<f64>,
    /// The number of load terminals of the net the pin drives, if it drives
    /// one.
    pub fanout: Option<u32>,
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
}

impl fmt::Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rise => "rise",
            Self::Fall => "fall",
        })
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
    /// A vertex, an edge or an order entry of the timing graph does not fit
    /// the netlist or the graph itself.
    ForeignGraph,
    /// A pin carries a check whose clock pin no clock reaches, so the check
    /// has no edge to capture on.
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
    /// A number of the constraints is NaN or infinite.
    NonFinite {
        /// What the number is, for example `period of clock "vclk"`.
        what: String,
    },
    /// A wire or load terminal contributes a negative capacitance to its net.
    NegativeCapacitance {
        /// The wire or pin load and its location.
        what: String,
        /// The offending capacitance in fF.
        value: f64,
    },
    /// An input constraint names a port that is not an input port of the
    /// module.
    UnknownInputPort {
        /// The name of the port.
        port: String,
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
    /// An output constraint names a clock that is not defined.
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
    /// Two clocks are defined on one port.
    SharedClockSource {
        /// The name of the clock defined second.
        clock: String,
        /// The name of the clock defined first.
        other: String,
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
    /// The slew thresholds of the [`AnalysisOptions`] are not, for either
    /// edge, two distinct percentages strictly between 0 and 100, or their
    /// derate is not a positive number.
    SlewThresholds {
        /// What is wrong, for example `slew_derate_from_library of the
        /// analysis options is 0`.
        what: String,
    },
}

impl fmt::Display for StaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignGraph => f.write_str("the timing graph does not describe the netlist"),
            Self::NoCaptureClock { pin, clock_pin } => write!(
                f,
                "no clock reaches {clock_pin:?}, the clock pin of the check at {pin:?}"
            ),
            Self::NoEdges { clock } => write!(f, "clock {clock:?} states no edges"),
            Self::NonFinite { what } => write!(f, "{what} is not a finite number"),
            Self::NegativeCapacitance { what, value } => write!(f, "{what} is negative ({value} fF)"),
            Self::UnknownInputPort { port } => {
                write!(f, "no input port {port:?} for an input constraint")
            }
            Self::UnknownOutputPort { port } => {
                write!(f, "no output port {port:?} for an output constraint")
            }
            Self::UnknownNet { net } => {
                write!(f, "no net {net:?} for a wire capacitance")
            }
            Self::UnknownClock { port, clock } => write!(
                f,
                "the constraint of output port {port:?} names clock {clock:?}, which is not defined"
            ),
            Self::UnknownClockSource { clock, port } => write!(
                f,
                "clock {clock:?} is defined on {port:?}, which is not an input port"
            ),
            Self::UnconstrainedClockSource { clock, port } => write!(
                f,
                "clock {clock:?} is defined on {port:?}, which has no input constraint for its transition"
            ),
            Self::SharedClockSource { clock, other, port } => write!(
                f,
                "clock {clock:?} is defined on {port:?}, like clock {other:?}"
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
            Self::SlewThresholds { what } => write!(
                f,
                "{what}: the thresholds of a transition must differ and lie strictly between \
                 0 and 100 %, and the derate must be a positive number"
            ),
        }
    }
}

impl std::error::Error for StaError {}

impl From<AnnotationError> for StaError {
    fn from(error: AnnotationError) -> Self {
        Self::Annotation(error)
    }
}

/// The arrival and the slew at one vertex for one edge.
#[derive(Debug, Clone, Copy)]
struct Arrival {
    /// The arrival time in ps.
    time: f64,
    /// The worst slew over the edges that reach the vertex, whichever of them
    /// gave the arrival.
    slew: f64,
    /// How the arrival reached the vertex; `None` where timing starts.
    via: Option<Via>,
    /// The clock the arrival is an edge of, as an index into
    /// [`Analyzer::launches`], while it travels the clock network; `None`
    /// for data.
    launched: Option<usize>,
}

/// How an arrival reached a vertex.
#[derive(Debug, Clone, Copy)]
struct Via {
    /// The edge of the graph the arrival came along.
    edge: EdgeId,
    /// The edge at the vertex the edge starts from.
    from: Transition,
    /// The delay the edge added: zero for a net bit without parasitics.
    delay: f64,
}

/// A clock leaving one of its source ports.
#[derive(Debug, Clone, Copy)]
struct Launch<'a> {
    /// The name of the clock.
    name: &'a str,
    /// The clock.
    clock: &'a Clock,
    /// The time of each edge at the port under each analysis, `[edge][analysis]`;
    /// `None` where the clock states no such edge.
    time: [[Option<f64>; 2]; 2],
}

/// What a vertex launches: the arrival by edge and analysis, the slew by edge.
#[derive(Debug, Clone, Copy)]
struct Start {
    time: [[Option<f64>; 2]; 2],
    slew: [f64; 2],
    /// The clock a source port launches, or `None` for an input port.
    launch: Option<usize>,
}

/// An endpoint: an output port that is checked, or a pin with checks.
struct Endpoint<'a> {
    /// The port, or `instance/pin`.
    pin: String,
    vertex: VertexId,
    kind: End<'a>,
}

enum End<'a> {
    /// An output port, and the time of the clock edge it is captured on
    /// under `Min`, and one period after it under `Max`.
    Output {
        constraint: &'a OutputConstraint,
        capture: [f64; 2],
    },
    /// A pin with timing checks.
    Checks,
}

/// A traced path before it is reported: its pins, its capture time and what
/// turns that into the required time.
struct Traced {
    /// The pins from the start to the endpoint.
    data: Vec<(VertexId, Transition, Arrival)>,
    /// The pins of the capture clock network, to the capture pin.
    capture: Vec<(VertexId, Transition, Arrival)>,
    /// What is added to the clock arrivals along the capture network to put
    /// them at the capture edge.
    shift: f64,
    /// The time of the capture edge at the endpoint.
    capture_time: f64,
    adjustments: Vec<Adjustment>,
    /// The name of the capture clock.
    clock: String,
}

struct Analyzer<'a, 'lib> {
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &'a TimingConstraints,
    /// The clock each source port launches.
    launches: Vec<Launch<'a>>,
    /// The net bit each vertex drives, if it is the driver of one.
    driven: Vec<Option<NetId>>,
    /// The lumped capacitance in fF of each net bit.
    caps: Vec<f64>,
    /// The load terminals of each net bit.
    fanout: Vec<u32>,
    /// For each analysis, the arrival at every vertex on each edge.
    arrivals: Vec<Vec<[Option<Arrival>; 2]>>,
    /// The extracted parasitics, if the analysis was given any.
    spef: Option<&'a Spef>,
    /// How the wire of an annotated net bit acts on an edge.
    wire_model: WireModel,
    /// The wire along each edge of the graph that is an annotated net bit:
    /// its delay, and the 10–90 % transition of its step response where the
    /// wire model states one; `None` along a delay arc and a net bit without
    /// parasitics. Empty without parasitics.
    wires: Vec<Option<parasitics::Wire>>,
    /// Puts the slew of each edge on the 10–90 % thresholds and back.
    slews: SlewScale,
}

impl<'a, 'lib> Analyzer<'a, 'lib> {
    fn new(
        netlist: &'a Netlist<'lib>,
        graph: &'a TimingGraph<'lib>,
        constraints: &'a TimingConstraints,
        spef: Option<&'a Spef>,
        options: &AnalysisOptions,
    ) -> Result<Self, StaError> {
        Ok(Self {
            netlist,
            graph,
            constraints,
            launches: Vec::new(),
            driven: Vec::new(),
            caps: Vec::new(),
            fanout: Vec::new(),
            arrivals: Vec::new(),
            spef,
            wire_model: options.wire_model,
            wires: Vec::new(),
            slews: SlewScale::new(&options.slew_thresholds)?,
        })
    }

    fn run(mut self) -> Result<TimingResult, StaError> {
        self.check_graph()?;
        self.check_numbers()?;
        let starts = self.starts()?;
        let endpoints = self.endpoints()?;
        let mut wire = self.wire()?;
        self.find_driven();
        if let Some(spef) = self.spef {
            let annotation = parasitics::annotate(
                self.netlist,
                self.graph,
                spef,
                |net| self.constraints.wire_caps.contains_key(net),
                |load| self.terminal_cap(load),
                self.wire_model,
            )?;
            for (net, cap) in annotation.caps {
                wire[net.0] = cap;
            }
            self.wires = annotation.wires;
        }
        self.find_loads(&wire)?;
        let sweeps = ANALYSES.map(|analysis| self.sweep(analysis, &starts));
        self.arrivals = sweeps.into_iter().collect::<Result<Vec<_>, StaError>>()?;
        let mut paths = Vec::new();
        for endpoint in &endpoints {
            for analysis in ANALYSES {
                if let Some(path) = self.path(endpoint, analysis)? {
                    paths.push(path);
                }
            }
        }
        let annotations = self.annotations()?;
        Ok(TimingResult { paths, annotations })
    }

    /// What a back-annotation of the delays and the checks states, once the
    /// arrivals of both analyses are known: [`Annotations`].
    fn annotations(&self) -> Result<Annotations, StaError> {
        let instances = self.netlist.instances.len();
        // The arcs from one pin to another of each instance, and the edges
        // of the graph that carry them, in the order the cell first states
        // each pair of pins.
        let mut arcs: Vec<Vec<ArcDelays>> = vec![Vec::new(); instances];
        let mut edges_of: Vec<Vec<Vec<EdgeId>>> = vec![Vec::new(); instances];
        for (e, edge) in self.graph.edges.iter().enumerate() {
            let EdgeKind::Arc { .. } = &edge.kind else {
                continue;
            };
            let (instance, from, to) = match (self.terminal(edge.from.0), self.terminal(edge.to.0))
            {
                (Terminal::Pin { pin: from, .. }, Terminal::Pin { instance, pin: to }) => {
                    (instance, from, to)
                }
                // A delay arc joins two pins of one instance.
                _ => continue,
            };
            let at = arcs[instance]
                .iter()
                .position(|arc| arc.from == from && arc.to == to)
                .unwrap_or_else(|| {
                    arcs[instance].push(ArcDelays {
                        from,
                        to,
                        rise: MinMax::default(),
                        fall: MinMax::default(),
                    });
                    edges_of[instance].push(Vec::new());
                    arcs[instance].len() - 1
                });
            edges_of[instance][at].push(EdgeId(e));
        }
        for (instance, pairs) in arcs.iter_mut().enumerate() {
            for (pair, edges) in pairs.iter_mut().zip(&edges_of[instance]) {
                pair.rise = self.arc_delays(edges, Transition::Rise)?;
                pair.fall = self.arc_delays(edges, Transition::Fall)?;
            }
        }
        // An arc that no arrival reaches on either output edge is left out.
        let stated = |arc: &ArcDelays| arc.rise.is_stated() || arc.fall.is_stated();
        let mut cells: Vec<CellAnnotations> = arcs
            .into_iter()
            .enumerate()
            .map(|(instance, arcs)| CellAnnotations {
                instance,
                arcs: arcs.into_iter().filter(stated).collect(),
                checks: Vec::new(),
            })
            .collect();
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
        let wires = self
            .graph
            .edges
            .iter()
            .zip(&self.wires)
            .filter_map(|(edge, wire)| {
                let delay = wire.as_ref()?.delay_ps;
                let EdgeKind::Net(net) = edge.kind else {
                    return None;
                };
                Some(WireDelay {
                    net,
                    driver: self.terminal(edge.from.0),
                    load: self.terminal(edge.to.0),
                    delay,
                })
            })
            .collect();
        Ok(Annotations { cells, wires })
    }

    /// The terminal of the vertex `v`.
    fn terminal(&self, v: usize) -> Terminal {
        self.graph.vertices[v].terminal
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
                let EdgeKind::Arc { sense, arc } = &self.graph.edges[e.0].kind else {
                    continue;
                };
                for from in EDGES {
                    if !propagates(*sense, arc.timing_type, from, to) {
                        continue;
                    }
                    let Some(candidate) = self.carried(e, from, to, analysis)? else {
                        continue;
                    };
                    if kept.is_none_or(|(_, time)| !analysis.is_worse(time, candidate.1)) {
                        kept = Some(candidate);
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

    /// What the delay arc `e` gives its output edge `to` from its input edge
    /// `from` under `analysis`: the delay its table states, and the arrival
    /// that gives the pin. `None` when no arrival reaches the input edge, or
    /// when an ideal clock reaches the pin through an arc without a table.
    fn carried(
        &self,
        e: EdgeId,
        from: Transition,
        to: Transition,
        analysis: Analysis,
    ) -> Result<Option<(f64, f64)>, StaError> {
        let edge = &self.graph.edges[e.0];
        let EdgeKind::Arc { arc, .. } = &edge.kind else {
            return Ok(None);
        };
        let Some(source) = self.arrivals[analysis.index()][edge.from.0][from.index()] else {
            return Ok(None);
        };
        let ideal = self.ideal(&source, arc, to, analysis);
        let table = match self.table(edge.to, arc, to, false) {
            Ok(table) => Some(table),
            Err(error) => {
                // An ideal clock reaches the pin without the table, so the
                // analysis never read it and there is no delay to state.
                if ideal.is_some() {
                    None
                } else {
                    return Err(error);
                }
            }
        };
        let Some(table) = table else {
            return Ok(None);
        };
        let delay = eval(table, source.slew, self.load(edge.to));
        let time = ideal.map_or(source.time + delay, |(time, _)| time);
        Ok(Some((delay, time)))
    }

    /// The value of `check` on `v` for the data edge `edge` under each
    /// analysis: its table at the transition of the data edge under that
    /// analysis and at the transition of the clock edge under the other. A
    /// recovery or removal check states nothing for a data edge whose table
    /// the arc does not.
    fn check_values(
        &self,
        v: VertexId,
        check: &TimingCheck<'lib>,
        edge: Transition,
    ) -> Result<MinMax, StaError> {
        let clock_edge = clock_edge_of(check.timing_type);
        let mut values = MinMax::default();
        for analysis in ANALYSES {
            let (Some(data), Some(clock)) = (
                self.arrivals[analysis.index()][v.0][edge.index()],
                self.arrivals[analysis.opposite().index()][check.related.0][clock_edge.index()],
            ) else {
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

    /// Checks that every vertex, edge and order entry the walk follows lies
    /// inside the graph, and that every vertex is a terminal of the netlist.
    /// Each analysis of a graph that passes these checks rebuilds the entire
    /// graph for comparison, since valid indices alone cannot detect stale
    /// connectivity.
    fn check_graph(&self) -> Result<(), StaError> {
        let vertices = self.graph.vertices.len();
        let edges = self.graph.edges.len();
        let fits = self.graph.order.iter().all(|&v| v.0 < vertices)
            && self
                .graph
                .vertices
                .iter()
                .all(|vertex| vertex.fanin.iter().all(|&e| e.0 < edges))
            && self
                .graph
                .edges
                .iter()
                .all(|edge| edge.from.0 < vertices && edge.to.0 < vertices)
            && self
                .graph
                .vertices
                .iter()
                .all(|vertex| self.resolves(vertex.terminal));
        let fits = fits && build(self.netlist).is_ok_and(|rebuilt| rebuilt == *self.graph);
        if fits {
            Ok(())
        } else {
            Err(StaError::ForeignGraph)
        }
    }

    /// Whether `terminal` is a port bit or a pin connection of the netlist.
    fn resolves(&self, terminal: Terminal) -> bool {
        match terminal {
            Terminal::Port(net) => self
                .netlist
                .nets
                .get(net.0)
                .is_some_and(|bit| bit.port.is_some()),
            Terminal::Pin { instance, pin } => self
                .netlist
                .instances
                .get(instance)
                .is_some_and(|cell| cell.pins.get(pin).is_some()),
        }
    }

    /// Checks that every clock has an edge and that every number of the
    /// constraints is finite.
    fn check_numbers(&self) -> Result<(), StaError> {
        for (name, clock) in &self.constraints.clocks {
            finite(clock.period, &format!("period of clock {name:?}"))?;
            if clock.waveform.is_empty() {
                return Err(StaError::NoEdges {
                    clock: name.clone(),
                });
            }
            for (index, edge) in clock.waveform.iter().enumerate() {
                finite(*edge, &format!("edge {index} of clock {name:?}"))?;
            }
        }
        for (name, input) in &self.constraints.inputs {
            let what = |field: &str| format!("{field} of input port {name:?}");
            finite(input.arrival_min, &what("arrival_min"))?;
            finite(input.arrival_max, &what("arrival_max"))?;
            finite(input.transition_rise, &what("transition_rise"))?;
            finite(input.transition_fall, &what("transition_fall"))?;
        }
        for (name, output) in &self.constraints.outputs {
            let what = |field: &str| format!("{field} of output port {name:?}");
            finite(output.delay_min, &what("delay_min"))?;
            finite(output.delay_max, &what("delay_max"))?;
            finite(output.pin_load, &what("pin_load"))?;
        }
        for (name, cap) in &self.constraints.wire_caps {
            finite(*cap, &format!("wire capacitance of net {name:?}"))?;
        }
        Ok(())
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
    fn starts(&mut self) -> Result<Vec<Option<Start>>, StaError> {
        let constraints = self.constraints;
        let mut starts = vec![None; self.graph.vertices.len()];
        let mut sources = BTreeMap::new();
        for (name, clock) in &constraints.clocks {
            for port in &clock.sources {
                let Some((vertex, _)) = self
                    .port(port)
                    .filter(|(_, direction)| *direction != Direction::Output)
                else {
                    return Err(StaError::UnknownClockSource {
                        clock: name.clone(),
                        port: port.clone(),
                    });
                };
                let input = constraints.inputs.get(port).copied().ok_or_else(|| {
                    StaError::UnconstrainedClockSource {
                        clock: name.clone(),
                        port: port.clone(),
                    }
                })?;
                if let Some(other) = sources.insert(vertex, name.as_str()) {
                    return Err(StaError::SharedClockSource {
                        clock: name.clone(),
                        other: other.to_owned(),
                        port: port.clone(),
                    });
                }
                let time = EDGES_BY_INDEX.map(|edge| {
                    ANALYSES
                        .map(|analysis| clock.edge(edge).map(|time| time + input.arrival(analysis)))
                });
                starts[vertex.0] = Some(Start {
                    time,
                    slew: [input.transition_rise, input.transition_fall],
                    launch: Some(self.launches.len()),
                });
                self.launches.push(Launch { name, clock, time });
            }
        }
        for (name, input) in &constraints.inputs {
            let Some((vertex, _)) = self
                .port(name)
                .filter(|(_, direction)| *direction != Direction::Output)
            else {
                return Err(StaError::UnknownInputPort { port: name.clone() });
            };
            // A clock's source port launches the edges of the clock, at the
            // transition of its constraint.
            if starts[vertex.0].is_some() {
                continue;
            }
            starts[vertex.0] = Some(Start {
                time: [[Some(input.arrival_min), Some(input.arrival_max)]; 2],
                slew: [input.transition_rise, input.transition_fall],
                launch: None,
            });
        }
        Ok(starts)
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
            let clock = self
                .constraints
                .clocks
                .get(&constraint.clock)
                .ok_or_else(|| StaError::UnknownClock {
                    port: name.clone(),
                    clock: constraint.clock.clone(),
                })?;
            endpoints.insert(
                name.clone(),
                Endpoint {
                    pin: name.clone(),
                    vertex,
                    kind: End::Output {
                        constraint,
                        capture: [0.0, clock.period],
                    },
                },
            );
        }
        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            if !vertex.checks.is_empty() {
                let pin = pin_name(self.netlist, vertex.terminal);
                endpoints.insert(
                    pin.clone(),
                    Endpoint {
                        pin,
                        vertex: VertexId(v),
                        kind: End::Checks,
                    },
                );
            }
        }
        Ok(endpoints.into_values().collect())
    }

    /// The wire capacitance of each net bit.
    fn wire(&self) -> Result<Vec<f64>, StaError> {
        let mut wire = vec![0.0; self.netlist.nets.len()];
        for (name, cap) in &self.constraints.wire_caps {
            let net = self
                .netlist
                .nets
                .iter()
                .position(|bit| bit.name == name.as_str())
                .ok_or_else(|| StaError::UnknownNet { net: name.clone() })?;
            wire[net] = *cap;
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
    fn find_loads(&mut self, wire: &[f64]) -> Result<(), StaError> {
        let netlist = self.netlist;
        for (bit, wire) in netlist.nets.iter().zip(wire) {
            if *wire < 0.0 {
                return Err(StaError::NegativeCapacitance {
                    what: format!("wire capacitance of net {:?}", bit.name),
                    value: *wire,
                });
            }
            let mut cap = *wire;
            let mut fanout = 0;
            let mut seen = HashSet::new();
            for &load in &bit.loads {
                if bit.loads.len() > 1 && !seen.insert(load) {
                    continue;
                }
                fanout += 1;
                let pin_load = self.terminal_cap(load);
                if pin_load < 0.0 {
                    return Err(StaError::NegativeCapacitance {
                        what: format!("pin load at {:?}", pin_name(netlist, load)),
                        value: pin_load,
                    });
                }
                cap += pin_load;
            }
            self.caps.push(cap);
            self.fanout.push(fanout);
        }
        Ok(())
    }

    /// The capacitance in fF a load terminal charges its net bit with: that
    /// of an input pin, or the pin load of a constrained output port.
    fn terminal_cap(&self, load: Terminal) -> f64 {
        match load {
            Terminal::Pin { instance, pin } => {
                pin_cap(self.netlist.instances[instance].pins[pin].pin)
            }
            Terminal::Port(net) => self
                .constraints
                .outputs
                .get(&self.netlist.nets[net.0].name)
                .map_or(0.0, |output| output.pin_load),
        }
    }

    /// The wire along the net edge `e` for the arrival `source` at its
    /// driver, on the edge `to`: the delay it adds in ps and, under the
    /// two-moment model, the slew it leaves at the load. `None` where the
    /// wire does nothing: along a net bit without parasitics, and inside the
    /// network of an ideal clock, whose edges reach every pin as the waveform
    /// states them.
    ///
    /// The slew at the load puts the slew at the driver on the 10–90 %
    /// thresholds, combines it there with the step response of the wire, and
    /// puts the result back on the thresholds of the library.
    fn wire_crossing(
        &self,
        e: EdgeId,
        source: &Arrival,
        to: Transition,
    ) -> Option<(f64, Option<f64>)> {
        let ideal = source
            .launched
            .and_then(|index| self.launches.get(index))
            .is_some_and(|launch| launch.clock.propagation == ClockPropagation::Ideal);
        if ideal {
            return None;
        }
        let wire = self.wires.get(e.0).copied().flatten()?;
        let slew = wire.step_slew_ps.map(|step| {
            let driver = self.slews.on_10_90(to, source.slew);
            self.slews.on_library(to, combine_slews_ps(driver, step))
        });
        Some((wire.delay_ps, slew))
    }

    /// The capacitance in fF of the net bit `v` drives, if it drives one.
    fn load(&self, v: VertexId) -> f64 {
        self.driven[v.0].map_or(0.0, |net| self.caps[net.0])
    }

    /// Propagates the arrivals of one analysis along the order of the graph.
    fn sweep(
        &self,
        analysis: Analysis,
        starts: &[Option<Start>],
    ) -> Result<Vec<[Option<Arrival>; 2]>, StaError> {
        let mut arrivals: Vec<[Option<Arrival>; 2]> = self
            .graph
            .vertices
            .iter()
            .zip(starts)
            .map(|(_, start)| {
                start.map_or([None, None], |start| {
                    // Indexed by `Transition::index`, not in visiting order.
                    EDGES_BY_INDEX.map(|edge| {
                        start.time[edge.index()][analysis.index()].map(|time| Arrival {
                            time,
                            slew: start.slew[edge.index()],
                            via: None,
                            launched: start.launch,
                        })
                    })
                })
            })
            .collect();
        for &v in &self.graph.order {
            let load = self.load(v);
            for &e in &self.graph.vertices[v.0].fanin {
                let edge = &self.graph.edges[e.0];
                let upstream = arrivals[edge.from.0];
                let on = |at: Transition| upstream[at.index()];
                for to in EDGES {
                    for from in EDGES {
                        let carried = match &edge.kind {
                            // A wire delays an edge, and under the two-moment
                            // model slows it down.
                            EdgeKind::Net(_) if from == to => {
                                on(to).map(|source| match self.wire_crossing(e, &source, to) {
                                    Some((delay, Some(slew))) => {
                                        (source, slew, source.time + delay, delay)
                                    }
                                    Some((delay, None)) => {
                                        (source, source.slew, source.time + delay, delay)
                                    }
                                    None => (source, source.slew, source.time, 0.0),
                                })
                            }
                            EdgeKind::Arc { sense, arc }
                                if propagates(*sense, arc.timing_type, from, to) =>
                            {
                                match on(from) {
                                    Some(source) => {
                                        if let Some((time, slew)) =
                                            self.ideal(&source, arc, to, analysis)
                                        {
                                            Some((source, slew, time, 0.0))
                                        } else {
                                            let delay = eval(
                                                self.table(v, arc, to, false)?,
                                                source.slew,
                                                load,
                                            );
                                            let slew = eval(
                                                self.table(v, arc, to, true)?,
                                                source.slew,
                                                load,
                                            );
                                            Some((source, slew, source.time + delay, delay))
                                        }
                                    }
                                    None => None,
                                }
                            }
                            _ => None,
                        };
                        let Some((source, slew, time, delay)) = carried else {
                            continue;
                        };
                        // A clock-to-output arc is where the clock stops and data begins.
                        let launched = match &edge.kind {
                            EdgeKind::Arc { arc, .. } if clock_to_output(arc) => None,
                            _ => source.launched,
                        };
                        offer(
                            &mut arrivals[v.0][to.index()],
                            analysis,
                            time,
                            slew,
                            Via {
                                edge: e,
                                from,
                                delay,
                            },
                            launched,
                        );
                    }
                }
            }
        }
        Ok(arrivals)
    }

    /// Under an ideal clock, the time and the slew its edge takes along `arc`
    /// to the edge `to`: those it has at the source port. `None` for a
    /// propagated clock, and for a clock-to-output arc, which leaves the
    /// clock network.
    fn ideal(
        &self,
        source: &Arrival,
        arc: &TimingArc,
        to: Transition,
        analysis: Analysis,
    ) -> Option<(f64, f64)> {
        let launch = self.launches.get(source.launched?)?;
        if launch.clock.propagation != ClockPropagation::Ideal || clock_to_output(arc) {
            return None;
        }
        Some((launch.time[to.index()][analysis.index()]?, source.slew))
    }

    /// The delay table, or with `transition` the transition table, of `arc`
    /// for its `to` edge. The arc ends at `v`.
    fn table(
        &self,
        v: VertexId,
        arc: &'lib TimingArc,
        to: Transition,
        transition: bool,
    ) -> Result<&'lib Table, StaError> {
        let (table, name) = match (to, transition) {
            (Transition::Rise, false) => (&arc.cell_rise, "cell_rise"),
            (Transition::Fall, false) => (&arc.cell_fall, "cell_fall"),
            (Transition::Rise, true) => (&arc.rise_transition, "rise_transition"),
            (Transition::Fall, true) => (&arc.fall_transition, "fall_transition"),
        };
        table
            .as_ref()
            .ok_or_else(|| self.missing_table(v, arc, name))
    }

    /// The constraint of the check `check` on `v` for the data edge `edge`:
    /// its table at the transition `clock` of the clock edge and the
    /// transition `data` of the data edge, each along the axis that holds it.
    /// A recovery or removal check has none for a data edge whose table the
    /// arc does not state.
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
            if is_recovery_or_removal(check.timing_type) {
                return Ok(None);
            }
            return Err(self.missing_table(v, arc, name));
        };
        let along = |variable: Variable, axis: &'static str| match variable {
            Variable::RelatedPinTransition => Ok(clock),
            Variable::ConstrainedPinTransition => Ok(data),
            variable => {
                let (cell, pin, related_pin) = self.site(v, arc);
                Err(StaError::ConstraintVariable {
                    cell,
                    pin,
                    related_pin,
                    table: name,
                    axis,
                    variable,
                })
            }
        };
        let x = along(table.variable_1(), "variable_1")?;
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
    /// reaches it.
    fn path(&self, endpoint: &Endpoint<'_>, analysis: Analysis) -> Result<Option<Path>, StaError> {
        match endpoint.kind {
            End::Output {
                constraint,
                capture,
            } => Ok(self.output_path(endpoint, constraint, capture, analysis)),
            End::Checks => self.check_path(endpoint, analysis),
        }
    }

    /// The path to an output port: the latest or the earliest of its
    /// arrivals, against the capture edge less the external delay.
    fn output_path(
        &self,
        endpoint: &Endpoint<'_>,
        constraint: &OutputConstraint,
        capture: [f64; 2],
        analysis: Analysis,
    ) -> Option<Path> {
        let arrivals = &self.arrivals[analysis.index()];
        let mut worst: Option<(Transition, Arrival)> = None;
        for edge in EDGES {
            if let Some(arrival) = arrivals[endpoint.vertex.0][edge.index()] {
                if worst.is_none_or(|(_, kept)| !analysis.is_worse(kept.time, arrival.time)) {
                    worst = Some((edge, arrival));
                }
            }
        }
        let (edge, arrival) = worst?;
        let output_delay = match analysis {
            Analysis::Min => constraint.delay_min,
            Analysis::Max => constraint.delay_max,
        };
        self.assemble(
            endpoint,
            analysis,
            Traced {
                data: self.trace(analysis, endpoint.vertex, edge, arrival)?,
                capture: Vec::new(),
                shift: 0.0,
                capture_time: capture[analysis.index()],
                adjustments: vec![Adjustment::OutputDelay(output_delay)],
                clock: constraint.clock.clone(),
            },
        )
    }

    /// The path to a pin with checks: among its data edges and the checks
    /// the analysis times, the one with the least slack, against the arrival
    /// of the capture clock edge under the other analysis. A data edge that a
    /// recovery or removal check has no table for is not checked by it.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::NoCaptureClock`] when the clock pin of a check
    /// the analysis times is reached by no clock, whether or not anything
    /// reaches the checked pin.
    fn check_path(
        &self,
        endpoint: &Endpoint<'_>,
        analysis: Analysis,
    ) -> Result<Option<Path>, StaError> {
        let arrivals = &self.arrivals[analysis.index()];
        let capture = &self.arrivals[analysis.opposite().index()];
        let vertex = &self.graph.vertices[endpoint.vertex.0];
        // The capture of each check is found before the data is looked at,
        // since the checked pin may be reached by nothing.
        let mut captures = Vec::new();
        for check in &vertex.checks {
            if !timed_under(check.timing_type, analysis) {
                continue;
            }
            let clock_edge = clock_edge_of(check.timing_type);
            // Only a clock that reaches the related pin captures.
            let clock = capture[check.related.0][clock_edge.index()]
                .ok_or_else(|| self.no_capture_clock(endpoint.vertex, check))?;
            let launch = clock
                .launched
                .and_then(|index| self.launches.get(index))
                .ok_or_else(|| self.no_capture_clock(endpoint.vertex, check))?;
            captures.push((check, clock_edge, clock, launch));
        }
        let mut worst: Option<Path> = None;
        for edge in EDGES {
            let Some(data) = arrivals[endpoint.vertex.0][edge.index()] else {
                continue;
            };
            for &(check, clock_edge, clock, launch) in &captures {
                let Some(value) =
                    self.constraint(endpoint.vertex, check, edge, clock.slew, data.slew)?
                else {
                    continue;
                };
                let (adjustment, shift) =
                    capture_rule(check.timing_type, value, launch.clock.period);
                let (Some(data_points), Some(capture_points)) = (
                    self.trace(analysis, endpoint.vertex, edge, data),
                    self.trace(analysis.opposite(), check.related, clock_edge, clock),
                ) else {
                    continue;
                };
                let Some(path) = self.assemble(
                    endpoint,
                    analysis,
                    Traced {
                        data: data_points,
                        capture: capture_points,
                        shift,
                        capture_time: clock.time + shift,
                        adjustments: vec![adjustment],
                        clock: launch.name.to_owned(),
                    },
                ) else {
                    continue;
                };
                // The last of equal slacks is kept, so a rising edge wins
                // over a falling one.
                if worst.as_ref().is_none_or(|kept| kept.slack >= path.slack) {
                    worst = Some(path);
                }
            }
        }
        Ok(worst)
    }

    /// The pins from where the arrival at `v` on `edge` starts down to `v`,
    /// in the order a signal travels them.
    fn trace(
        &self,
        analysis: Analysis,
        v: VertexId,
        edge: Transition,
        arrival: Arrival,
    ) -> Option<Vec<(VertexId, Transition, Arrival)>> {
        let arrivals = &self.arrivals[analysis.index()];
        let mut points = Vec::new();
        let mut at = (v, edge, arrival);
        loop {
            points.push(at);
            let Some(via) = at.2.via else {
                break;
            };
            let from = self.graph.edges[via.edge.0].from;
            at = (from, via.from, arrivals[from.0][via.from.index()]?);
        }
        points.reverse();
        Some(points)
    }

    /// Where a path starts: the instance that launches it through a
    /// clock-to-output arc, the last one along it, or else its first pin.
    fn startpoint(&self, data: &[(VertexId, Transition, Arrival)]) -> String {
        let launch = data.iter().rev().find_map(|&(_, _, arrival)| {
            let edge = &self.graph.edges[arrival.via?.edge.0];
            let EdgeKind::Arc { arc, .. } = &edge.kind else {
                return None;
            };
            if !clock_to_output(arc) {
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
                pin_name(self.netlist, self.graph.vertices[v.0].terminal)
            })
        })
    }

    /// The reported path to `endpoint` under `analysis` that `traced` describes.
    fn assemble(
        &self,
        endpoint: &Endpoint<'_>,
        analysis: Analysis,
        traced: Traced,
    ) -> Option<Path> {
        let arrival = traced.data.last()?.2.time;
        let required = traced.capture_time
            + traced
                .adjustments
                .iter()
                .map(|adjustment| adjustment.signed())
                .sum::<f64>();
        Some(Path {
            analysis,
            startpoint: self.startpoint(&traced.data),
            endpoint: endpoint.pin.clone(),
            clock: traced.clock,
            arrival,
            required,
            slack: analysis.slack(arrival, required),
            capture: traced.capture_time,
            adjustments: traced.adjustments,
            points: traced.data.iter().map(|&at| self.point(at, 0.0)).collect(),
            capture_points: traced
                .capture
                .iter()
                .map(|&at| self.point(at, traced.shift))
                .collect(),
        })
    }

    /// The point of a path at `v`, which it reaches with `edge` by `arrival`,
    /// reported `shift` ps later.
    fn point(&self, (v, edge, arrival): (VertexId, Transition, Arrival), shift: f64) -> PathPoint {
        let net = self.driven[v.0];
        PathPoint {
            pin: pin_name(self.netlist, self.graph.vertices[v.0].terminal),
            transition: edge,
            arrival: arrival.time + shift,
            delay: arrival.via.map_or(0.0, |via| via.delay),
            slew: arrival.slew,
            cap: net.map(|net| self.caps[net.0]),
            fanout: net.map(|net| self.fanout[net.0]),
        }
    }
}

/// How a timing report names a terminal: the port, or `instance/pin`. A
/// diagnostic writes [`Netlist::name`], with a dot.
fn pin_name(netlist: &Netlist<'_>, terminal: Terminal) -> String {
    match terminal {
        Terminal::Port(net) => netlist.nets[net.0].name.clone(),
        Terminal::Pin { instance, pin } => {
            let instance = &netlist.instances[instance];
            format!("{}/{}", instance.name, instance.pins[pin].pin.name)
        }
    }
}

/// Merges a candidate into the arrival of one edge: it replaces the kept
/// arrival unless that is strictly worse, and the kept slew unless that is
/// worse.
fn offer(
    slot: &mut Option<Arrival>,
    analysis: Analysis,
    time: f64,
    slew: f64,
    via: Via,
    launched: Option<usize>,
) {
    match slot {
        None => {
            *slot = Some(Arrival {
                time,
                slew,
                via: Some(via),
                launched,
            })
        }
        Some(kept) => {
            if !analysis.is_worse(kept.time, time) {
                kept.time = time;
                kept.via = Some(via);
                kept.launched = launched;
            }
            kept.slew = analysis.worst(kept.slew, slew);
        }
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
    let launched = match timing_type {
        Some(TimingType::CombinationalRise) => to == Transition::Rise,
        Some(TimingType::CombinationalFall) => to == Transition::Fall,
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

/// Whether `arc` is the clock-to-output arc of a register.
fn clock_to_output(arc: &TimingArc) -> bool {
    matches!(
        arc.timing_type,
        Some(TimingType::RisingEdge | TimingType::FallingEdge)
    )
}

/// Whether a check of this type is timed under `analysis`: a setup or a
/// recovery check under `Max`, a hold or a removal check under `Min`.
fn timed_under(timing_type: TimingType, analysis: Analysis) -> bool {
    matches!(
        (timing_type, analysis),
        (
            TimingType::SetupRising
                | TimingType::SetupFalling
                | TimingType::RecoveryRising
                | TimingType::RecoveryFalling,
            Analysis::Max
        ) | (
            TimingType::HoldRising
                | TimingType::HoldFalling
                | TimingType::RemovalRising
                | TimingType::RemovalFalling,
            Analysis::Min
        )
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
fn clock_edge_of(timing_type: TimingType) -> Transition {
    match timing_type {
        TimingType::SetupFalling
        | TimingType::HoldFalling
        | TimingType::RecoveryFalling
        | TimingType::RemovalFalling => Transition::Fall,
        _ => Transition::Rise,
    }
}

/// What a check of one of the eight timed types makes of its constraint
/// `value` ps: the adjustment it puts on the capture time, and how far the
/// capture clock is moved to the edge it captures on. A check timed under
/// `Max` captures one period after the launch edge, one timed under `Min` on
/// the launch edge itself.
fn capture_rule(timing_type: TimingType, value: f64, period: f64) -> (Adjustment, f64) {
    match timing_type {
        TimingType::SetupRising | TimingType::SetupFalling => (Adjustment::Setup(value), period),
        TimingType::RecoveryRising | TimingType::RecoveryFalling => {
            (Adjustment::Recovery(value), period)
        }
        TimingType::HoldRising | TimingType::HoldFalling => (Adjustment::Hold(value), 0.0),
        _ => (Adjustment::Removal(value), 0.0),
    }
}

/// The constraint table a check reads for the data edge `edge`.
fn constraint_name(edge: Transition) -> &'static str {
    match edge {
        Transition::Rise => "rise_constraint",
        Transition::Fall => "fall_constraint",
    }
}

/// Evaluates a delay or transition table of an arc at an input transition of
/// `slew` ps and a load of `load` fF, each along the axis that holds it.
fn eval(table: &Table, slew: f64, load: f64) -> f64 {
    if table.variable_1() == Variable::InputNetTransition {
        table.eval(slew, load)
    } else {
        table.eval(load, slew)
    }
}

/// The capacitance in fF an input pin loads its net with: `capacitance`, or
/// the larger of `rise_capacitance` and `fall_capacitance` when the library
/// states only those.
fn pin_cap(pin: &Pin) -> f64 {
    pin.capacitance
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
mod tests {
    use super::*;
    use crate::graph::build;
    use crate::liberty::{parse as parse_library, Library};
    use crate::netlist::{link, parse};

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
            arrival_min: 10.0,
            arrival_max: 10.0,
            transition_rise: 10.0,
            transition_fall: 10.0,
        };
        let output = OutputConstraint {
            clock: "vclk".to_owned(),
            delay_min: 1.0,
            delay_max: 5.0,
            pin_load: 3.0,
        };
        TimingConstraints {
            clocks: [(
                "vclk".to_owned(),
                Clock {
                    period: 100.0,
                    waveform: vec![0.0, 50.0],
                    propagation: ClockPropagation::Ideal,
                    sources: Vec::new(),
                },
            )]
            .into(),
            inputs: inputs
                .iter()
                .map(|&name| (name.to_owned(), input))
                .collect(),
            outputs: outputs
                .iter()
                .map(|&name| (name.to_owned(), output.clone()))
                .collect(),
            wire_caps: BTreeMap::new(),
        }
    }

    /// The linked netlist and the graph of the one module of `src`.
    fn design<'a>(src: &str, library: &'a Library) -> R<(Netlist<'a>, TimingGraph<'a>)> {
        let netlist = link(&parse(src)?.modules[0], library)?;
        let graph = build(&netlist)?;
        Ok((netlist, graph))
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
        mut constraints: TimingConstraints,
        arrival: f64,
        rise: f64,
        fall: f64,
    ) -> TimingConstraints {
        constraints.inputs.insert(
            "rn".to_owned(),
            InputConstraint {
                arrival_min: arrival,
                arrival_max: arrival,
                transition_rise: rise,
                transition_fall: fall,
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
            arrival_min: arrival,
            arrival_max: arrival,
            transition_rise: 20.0,
            transition_fall: 20.0,
        };
        TimingConstraints {
            clocks: [(
                "clk".to_owned(),
                Clock {
                    period: 100.0,
                    waveform: vec![0.0, 50.0],
                    propagation,
                    sources: vec!["clk".to_owned()],
                },
            )]
            .into(),
            inputs: [
                ("clk".to_owned(), edge(0.0)),
                (
                    "din".to_owned(),
                    InputConstraint {
                        transition_rise: 10.0,
                        transition_fall: 10.0,
                        ..edge(10.0)
                    },
                ),
            ]
            .into(),
            outputs: [(
                "dout".to_owned(),
                OutputConstraint {
                    clock: "clk".to_owned(),
                    delay_min: 1.0,
                    delay_max: 5.0,
                    pin_load: 3.0,
                },
            )]
            .into(),
            wire_caps: BTreeMap::new(),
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
        let (netlist, graph) = design(src, &library)?;
        let timing = analyze(&netlist, &graph, &constrained(&["a"], &["b"]))?;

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
    fn a_wire_capacitance_adds_to_the_pin_capacitances() -> R<()> {
        let library = library(&inverter())?;
        let src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
        let (netlist, graph) = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        constraints.wire_caps.insert("n".to_owned(), 4.0);
        let timing = analyze(&netlist, &graph, &constraints)?;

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
        let (netlist, graph) = design(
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
                analyze(&netlist, &graph, &constraints),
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
            ("rise_capacitance : -1; fall_capacitance : 3;", 3.0),
        ] {
            let library = library(&cell(
                "INV",
                &input_pin("A", attributes),
                &[("A", "negative_unate")],
            ))?;
            let (netlist, graph) = design(
                "module top(input a, output b); INV u1(.A(a), .ZN(b)); endmodule",
                &library,
            )?;
            let result = analyze(&netlist, &graph, &constraints);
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
        let (netlist, graph) = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        let mut port = constraints.outputs["b"].clone();
        port.pin_load = 7.0;
        constraints.outputs.insert("a".to_owned(), port);
        let timing = analyze(&netlist, &graph, &constraints)?;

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
        let graph = build(&netlist)?;
        let timing = analyze(&netlist, &graph, &constrained(&["a"], &["a", "b"]))?;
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

        let (netlist, graph) = design(
            "module top (s, z);\n  input s;\n  output z;\n  TWO u (.A(s), .B(s), .ZN(z));\nendmodule\n",
            &library,
        )?;
        let timing = analyze(&netlist, &graph, &constrained(&["s"], &["z"]))?;
        assert_eq!(timing.paths.len(), 2);
        for path in &timing.paths {
            assert_eq!(
                pins(path),
                ["s", "u/B", "u/ZN", "z"],
                "the later of two equal arcs"
            );
        }

        let (netlist, graph) = design(
            "module top (s, z);\n  input s;\n  output z;\n  SEL u (.S(s), .ZN(z));\nendmodule\n",
            &library,
        )?;
        let timing = analyze(&netlist, &graph, &constrained(&["s"], &["z"]))?;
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
        let (netlist, graph) = design(src, &library)?;
        let timing = analyze(&netlist, &graph, &constrained(&["a"], &["b"]))?;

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
        let (netlist, graph) = design(src, &library)?;
        let timing = analyze(&netlist, &graph, &constrained(&["a"], &["b"]))?;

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
        let (netlist, graph) = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        let input = constraints.inputs.get_mut("a").expect("input a");
        input.transition_rise = 5.0;
        input.transition_fall = 50.0;
        let timing = analyze(&netlist, &graph, &constraints)?;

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
    fn the_required_time_counts_from_time_zero_of_the_clock() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let (netlist, graph) = design(src, &library)?;
        let mut constraints = constrained(&["a"], &["b"]);
        vclk(&mut constraints).waveform = vec![10.0, 60.0];
        let timing = analyze(&netlist, &graph, &constraints)?;

        let [min, max] = timing.paths.as_slice() else {
            panic!("the earliest and the latest path")
        };
        near(min.required, -1.0);
        near(max.required, 95.0);
        Ok(())
    }

    #[test]
    fn a_graph_with_stale_connectivity_is_refused() -> R<()> {
        let library = library(&inverter())?;
        let head = "module top (a, x, b);\n  input a;\n  input x;\n  output b;\n";
        let built = format!("{head}  INV u1 (.A(a), .ZN(b));\nendmodule\n");
        let rewired = format!("{head}  INV u1 (.A(x), .ZN(b));\nendmodule\n");
        let (_, graph) = design(&built, &library)?;
        let (netlist, _) = design(&rewired, &library)?;

        assert_eq!(
            analyze(&netlist, &graph, &constrained(&["a"], &["b"])).unwrap_err(),
            StaError::ForeignGraph
        );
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
        let (netlist, graph) = design(src, &library)?;
        let timing = analyze(&netlist, &graph, &constrained(&["a"], &["b"]))?;

        let [min, max] = timing.paths.as_slice() else {
            panic!("the earliest and the latest path")
        };
        // 10 + 0.5 * 10 + 3.0 = 18 ps of delay at a 10 ps transition and a 3 fF load.
        near(max.arrival, 28.0);
        near(max.points[2].slew, 13.5);
        near(min.arrival, 28.0);
        assert_eq!(
            (min.points[0].cap, min.points[0].fanout),
            (Some(3.0), Some(1)),
            "the larger of the rise and the fall capacitance"
        );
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
        let (netlist, graph) = design(src, &library)?;
        let error = analyze(&netlist, &graph, &constrained(&["a"], &["b"]))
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
        let (netlist, graph) = design(ONE_RESET_FLOP, &library)?;
        let constraints = with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 50.0);
        let timing = analyze(&netlist, &graph, &constraints)?;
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
        let (netlist, graph) = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(&netlist, &graph, &constraints)?;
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
        let (netlist, graph) = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(&netlist, &graph, &constraints)?;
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
        let (netlist, graph) = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(&netlist, &graph, &constraints)?;
        check(path(&timing, "ff1/RN", Analysis::Max), 80.0, 88.0, 8.0);
        check(path(&timing, "ff1/RN", Analysis::Min), 80.0, 10.0, 70.0);
        Ok(())
    }

    #[test]
    fn a_falling_edge_reset_is_timed_against_the_falling_clock_edge() -> R<()> {
        let library = library_with(CONSTRAINT_TEMPLATES, &reset_flipflop("falling", "c"))?;
        let (netlist, graph) = design(ONE_RESET_FLOP, &library)?;
        let timing = analyze(
            &netlist,
            &graph,
            &with_rn(sequential(ClockPropagation::Ideal), 80.0, 10.0, 10.0),
        )?;

        // Captured by the falling edge at 50 ps, a period later for recovery.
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

        // Captured by the falling edge at 50 ps, the launch edge itself, for
        // removal.
        let removal = path(&timing, "ff1/RN", Analysis::Min);
        check(removal, 80.0, 56.0, 24.0);
        near(removal.capture, 50.0);
        adjusted(removal, Adjustment::Removal(0.0), 6.0);
        assert_eq!(capture(removal), [("clk", 50.0), ("ff1/CK", 50.0)]);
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
            let (netlist, graph) = design(src, &library)?;
            let refused = StaError::NoCaptureClock {
                pin: "ff1.RN".to_owned(),
                clock_pin: "ff1.CK".to_owned(),
            };
            // ck is an ordinary constrained input: its arrival reaches the
            // clock pin as data, which no check captures on.
            for inputs in [&["ck", "rn"][..], &["rn"][..], &["ck"][..]] {
                assert_eq!(
                    analyze(&netlist, &graph, &constrained(inputs, &[])),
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
            let (netlist, graph) = design(ONE_FLOP, &library)?;
            Ok(analyze(
                &netlist,
                &graph,
                &sequential(ClockPropagation::Ideal),
            )?)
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
        let (netlist, graph) = design(BUFFERED_RESET_FLOP, &library)?;
        let mut constraints = with_rn(sequential(ClockPropagation::Propagated), 40.0, 10.0, 10.0);
        constraints.wire_caps.insert("c1".to_owned(), 1.0);
        constraints
            .inputs
            .get_mut("clk")
            .expect("the source port of the clock")
            .arrival_max = 20.0;
        let timing = analyze(&netlist, &graph, &constraints)?;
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
    fn a_graph_that_does_not_describe_the_netlist_is_refused() -> R<()> {
        let library = library(&inverter())?;
        let one =
            "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
        let two = "module top (a, c);\n  input a;\n  output c;\n  wire b;\n  INV u1 (.A(a), .ZN(b));\n  INV u2 (.A(b), .ZN(c));\nendmodule\n";
        let (netlist, graph) = design(one, &library)?;
        let (_, other) = design(two, &library)?;
        let constraints = constrained(&["a"], &["b"]);

        assert_eq!(
            analyze(&netlist, &other, &constraints).unwrap_err(),
            StaError::ForeignGraph
        );
        let broken = TimingGraph {
            order: vec![VertexId(usize::MAX)],
            ..graph.clone()
        };
        assert_eq!(
            analyze(&netlist, &broken, &constraints).unwrap_err(),
            StaError::ForeignGraph
        );
        assert_eq!(
            StaError::ForeignGraph.to_string(),
            "the timing graph does not describe the netlist"
        );
        assert!(analyze(&netlist, &graph, &constraints).is_ok());
        Ok(())
    }

    #[test]
    fn constraints_naming_what_the_design_lacks_are_refused() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, y);\n  input a;\n  output y;\n  INV u1 (.A(a), .ZN(y));\nendmodule\n";
        let (netlist, graph) = design(src, &library)?;
        let refused = |constraints: &TimingConstraints| {
            analyze(&netlist, &graph, constraints).expect_err("a constraint names nothing")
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
        let mut constraints = constrained(&["a"], &["y"]);
        constraints.clocks.clear();
        let error = refused(&constraints);
        assert_eq!(
            error,
            StaError::UnknownClock {
                port: "y".to_owned(),
                clock: "vclk".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "the constraint of output port \"y\" names clock \"vclk\", which is not defined"
        );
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
    fn a_clock_without_edges_and_a_number_that_is_not_finite_are_refused() -> R<()> {
        let library = library(&inverter())?;
        let src =
            "module top (a, y);\n  input a;\n  output y;\n  INV u1 (.A(a), .ZN(y));\nendmodule\n";
        let (netlist, graph) = design(src, &library)?;
        let refused = |constraints: &TimingConstraints| {
            analyze(&netlist, &graph, constraints).expect_err("a constraint states no number")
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
            .arrival_min = f64::NEG_INFINITY;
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
        let (netlist, graph) = design(parallel, &library)?;
        let timing = analyze(&netlist, &graph, &constrained(&["a"], &["x", "y"]))?;
        assert_eq!(
            timing.paths.len(),
            2,
            "nothing launches at b, so y has no path"
        );
        assert!(timing.paths.iter().all(|path| path.endpoint == "x"));

        let chain = "module top (a, x, y);\n  input a;\n  output x, y;\n  INV u1 (.A(a), .ZN(x));\n  INV u2 (.A(x), .ZN(y));\nendmodule\n";
        let (netlist, graph) = design(chain, &library)?;
        let mut constraints = constrained(&["a"], &["x", "y"]);
        constraints
            .outputs
            .get_mut("x")
            .expect("the output")
            .delay_max = 90.0;
        constraints
            .outputs
            .get_mut("y")
            .expect("the output")
            .delay_max = 100.0;
        let timing = analyze(&netlist, &graph, &constraints)?;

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
        let (netlist, graph) = design(PIPELINE, &library)?;
        let mut constraints = sequential(ClockPropagation::Propagated);
        constraints.wire_caps.insert("c1".to_owned(), 1.0);
        let timing = analyze(&netlist, &graph, &constraints)?;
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
        let (netlist, graph) = design(PIPELINE, &library)?;
        let mut constraints = sequential(ClockPropagation::Propagated);
        constraints.wire_caps.insert("c1".to_owned(), 1.0);
        constraints
            .inputs
            .get_mut("clk")
            .expect("the source port of the clock")
            .arrival_max = 20.0;
        let timing = analyze(&netlist, &graph, &constraints)?;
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
        check(setup, 73.6, 115.4, 41.8);
        assert_eq!(
            (setup.points[0].arrival, setup.points[3].arrival),
            (20.0, 48.0)
        );
        near(setup.capture, 128.0);
        adjusted(setup, Adjustment::Setup(0.0), -12.6);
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
        check(hold, 47.2, 51.98, -4.78);
        assert_eq!(
            (hold.points[0].arrival, hold.points[3].arrival),
            (0.0, 28.0)
        );
        near(hold.capture, 48.0);
        adjusted(hold, Adjustment::Hold(0.0), 3.98);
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
        near(timing.worst_negative_slack(), -42.7);
        near(timing.total_negative_slack(), -47.48);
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
        let (netlist, graph) = design(PIPELINE, &library)?;
        let timing = analyze(&netlist, &graph, &sequential(ClockPropagation::Ideal))?;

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
        let (netlist, graph) = design(ONE_FLOP, &library)?;
        let timing = analyze(&netlist, &graph, &sequential(ClockPropagation::Ideal))?;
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

        // Captured by the falling edge a period later. The rising data edge
        // needs 8 + 0.25 * 10 + 0.1 * 20 = 12.5 ps of setup time, more than
        // the falling one.
        let setup = path(&timing, "ff1/D", Analysis::Max);
        check(setup, 10.0, 137.5, 127.5);
        assert_eq!(capture(setup), [("clk", 150.0), ("ff1/CK", 150.0)]);
        assert_eq!(setup.capture_points[1].transition, Transition::Fall);
        adjusted(setup, Adjustment::Setup(0.0), -12.5);
        // Data at 10 ps is long gone when the edge falls at 50 ps: the check
        // fails by 45 ps, the worse of the two data edges.
        let hold = path(&timing, "ff1/D", Analysis::Min);
        check(hold, 10.0, 55.0, -45.0);
        assert_eq!(capture(hold), [("clk", 50.0), ("ff1/CK", 50.0)]);
        adjusted(hold, Adjustment::Hold(0.0), 5.0);
        Ok(())
    }

    #[test]
    fn a_check_needs_its_tables_over_the_clock_and_data_transitions() -> R<()> {
        let timed = |cells: &str| -> R<Result<TimingResult, StaError>> {
            let library = library_with(CONSTRAINT_TEMPLATES, cells)?;
            let (netlist, graph) = design(ONE_FLOP, &library)?;
            Ok(analyze(
                &netlist,
                &graph,
                &sequential(ClockPropagation::Ideal),
            ))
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
        let (netlist, graph) = design(ONE_FLOP, &library)?;
        let refused = |constraints: &TimingConstraints| {
            analyze(&netlist, &graph, constraints).expect_err("a clock source is not as needed")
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

        let mut constraints = source("clk");
        let other = constraints.clocks["clk"].clone();
        constraints.clocks.insert("other".to_owned(), other);
        let error = refused(&constraints);
        assert_eq!(
            error,
            StaError::SharedClockSource {
                clock: "other".to_owned(),
                other: "clk".to_owned(),
                port: "clk".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "clock \"other\" is defined on \"clk\", like clock \"clk\""
        );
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
        let (netlist, graph) = design(src, &library)?;
        let refused = |inputs: &[&str], outputs: &[&str]| {
            analyze(&netlist, &graph, &constrained(inputs, outputs))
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
        let (netlist, graph) = design(src, &library)?;
        for propagation in [ClockPropagation::Ideal, ClockPropagation::Propagated] {
            assert_eq!(
                analyze(&netlist, &graph, &sequential(propagation))
                    .expect_err("a register no clock reaches is not timed"),
                StaError::NoCaptureClock {
                    pin: "ff1.D".to_owned(),
                    clock_pin: "ff1.CK".to_owned()
                }
            );
        }
        Ok(())
    }
}
