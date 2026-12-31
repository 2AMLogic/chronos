//! A black-box timing model of a block: one Liberty cell that stands for a
//! linked netlist, characterized by timing the netlist with [`sta`].
//!
//! [`extract`] takes the gate-level Verilog of a block linked against its
//! leaf library, the constraints of its SDC file and, if it has one, its
//! extracted parasitics, and gives a [`MacroModel`]: two Liberty views, one
//! per analysis, and a [`ModelSummary`] of the timing checks the model hides.
//! A parent timed against a view sees the block as a cell: its boundary
//! ports, their capacitances, and NLDM tables for what crosses the boundary.
//!
//! # What the model states
//!
//! * **Ports.** Every port of the block, with its direction. The
//!   `capacitance` of an input port is the load its net bit puts on its
//!   driver: the capacitance of the pins it reaches, its wire capacitance
//!   from the SDC file or, where a SPEF file annotates the net bit, the
//!   extracted capacitance, coupling capacitors counted in full.
//! * **Combinational arcs.** For every input `A` and output `O` that a
//!   combinational path joins, a `timing()` group on `O` with `related_pin A`
//!   states `cell_rise`, `cell_fall`, `rise_transition` and `fall_transition`
//!   over the input slew and the load at `O`. Its `timing_sense` is the
//!   polarity of the paths from `A` to `O`: `positive_unate` where a rising
//!   edge at `A` gives a rising edge at `O`, `negative_unate` where it gives a
//!   falling one, and `non_unate` where the paths disagree.
//! * **Clock-to-output arcs.** In a block with registers, every output a
//!   register drives has a `timing()` group with the clock port as its
//!   `related_pin` and `timing_type : rising_edge`, or `falling_edge` where an
//!   inversion in the clock network makes the registers trigger on the falling
//!   edge at the port. Its delay is measured from that edge at the port.
//! * **Input constraints.** Each setup or hold check reached from an input
//!   through a combinational path contributes to a `setup_*` or `hold_*`
//!   group against the clock port, over the data slew at the input and the
//!   clock slew at the port. The group keeps the tightest constraint over
//!   those checks and carries the latency of the internal clock network: a
//!   setup value is the register's setup time plus the data path to its pin,
//!   less the earliest clock latency to that pin, and can be negative. The
//!   parent check gives the same slack as the tightest flat check reached
//!   from that input.
//! * **Reset ports.** The reset pin of a register, with a recovery or a
//!   removal check or a `clear` or `preset` arc, puts its timing on each
//!   input that drives it through combinational logic. A `recovery_*` and
//!   a `removal_*` group against the clock port state, for each edge of the
//!   input, the tightest late and the tightest early check that edge
//!   reaches: the recovery or removal time of the pin, and the setup or
//!   hold of the data pins the reset reaches through the arc, which the
//!   edge asserting the reset launches. The two groups carry the internal
//!   clock latency as the input constraints do. Those data checks are
//!   stated in the two groups and not in groups of their own because the
//!   reset asserts on one edge alone: the other edge has no check to state,
//!   and a setup or hold group is read through both edges of its pin. A
//!   group states the table of an edge alone where that edge alone is
//!   checked, as a library states a reset pin. Where the reset reaches an
//!   output port through the arc and no combinational path joins the two,
//!   the view states a `clear` or `preset` arc from the input to that
//!   output, with the one edge the arc drives, over the input slew and the
//!   load at the output; where a combinational path joins them, the
//!   combinational arc carries the worst arrival of either edge. The parent
//!   check gives the same slack as the tightest flat check reached from that
//!   input.
//! * **Thresholds.** The view states the delay thresholds, the slew
//!   thresholds and `slew_derate_from_library` of the leaf library, in its
//!   own units of picoseconds and femtofarads.
//!
//! Nothing else crosses: no power, no function.
//!
//! # Boundary conditions
//!
//! Every table entry is one analysis of the block with its inputs driven at
//! the axes of the entry. The analysis keeps arrival times from the source
//! being characterized separate from competing paths. All paths still
//! contribute to the same slew extrema as in flat STA.
//! Each sample starts at the block ports, with zero external input delay
//! and zero clock latency from SDC, and with no driving cell: a
//! `set_driving_cell` of the block's constraints drives no port of a sample,
//! whose tables are indexed by the slew at the port, so the swept slew is the
//! one at the port, neither altered by the cell nor combined with it.
//! Propagated delays inside the block contribute to the sequential tables.
//! Hidden checks use the original timing constraints, driving cells
//! included.
//!
//! Liberty delay tables carry nominal increments. A parent applies its
//! design-wide timing derate once to each macro arc. For a combinational
//! block this reproduces flat timing when all increments collapsed into
//! that arc use the same factor. With extracted wires, cell and net factors
//! must therefore agree for each path type and analysis. A sequential
//! block's tables also fold in clock latency and check values. Flat timing
//! for those blocks requires unit factors in extraction and in the parent.
//!
//! * **Combinational arcs** are indexed by the slew at `A` and the load at
//!   `O`. At a sample every data input of the block has the slew of the row,
//!   on both edges, and the output `O` loads the capacitance of the column;
//!   every other output holds its *reference load*, the pin load of its SDC
//!   constraint or the one [`MacroRequest::reference_loads_ff`] states. The
//!   entry states the block as it is at the reference loads of the other
//!   outputs: where an output also feeds internal logic, as `tap` does in
//!   `rc_pipeline`, its load moves what it feeds, and an arc or a check that
//!   depends on it is exact at the reference load alone. Such a check is in
//!   the summary, which is taken at the reference loads.
//! * **Clock-to-output arcs** are indexed by the slew at the clock port and
//!   the load at the output, the other outputs at their reference loads.
//! * **Input constraints** are indexed by the data slew at the input and the
//!   clock slew at the port; each axis is swept independently of the other.
//!   The recovery and removal groups of a reset port are too.
//! * **Clear and preset arcs** from a reset port are indexed by the slew at
//!   the port and the load at the output, the other outputs at their
//!   reference loads.
//! * **Timing** is the analysis of [`sta`](crate::sta) under
//!   [`WireModel::Elmore`](crate::sta::WireModel::Elmore), the default: a
//!   wire delays an edge by its Elmore delay and leaves its slew unchanged.
//!
//! # The exact domain
//!
//! Within those conditions a parent timed against the views reproduces the
//! flat timing of the block exactly, to the precision of the arithmetic,
//! provided every data input of an instance has the same slew, on both
//! edges, and that slew is a point of the slew axis, and every output is
//! loaded at a point of the load axis. The engine evaluates an arc at the
//! worst slew at its input pin, and that slew at an internal pin depends on
//! the slews of every input that reaches the pin, so a Liberty arc, indexed
//! by the slew of its own related pin alone, reproduces the block only where
//! those slews agree. The clock port is apart: its slew may differ from the
//! data slews where no output edge depends on both, as in `reg_to_reg` and
//! `async_reset`; where a reset reaches an output, the transition of the
//! edge it drives depends on the clock slew as well, and the clock and the
//! reset have to agree for the model to be exact. Elsewhere the model
//! interpolates: the tests of `chronos-harness`
//! (`chronos-harness/tests/macro_model.rs`) measure the error of an
//! off-grid slew and load and of unequal slews on the fixtures
//! `comb_mux_adder`, `reg_to_reg`, `rc_pipeline` and `async_reset`, and of
//! unequal clock and reset slews on designs whose reset reaches an output,
//! and bound them there.
//!
//! # Views
//!
//! A table has one value per point and an analysis has two, so the model
//! states two libraries: [`MacroView::library_name`] ends in `_min` or `_max`.
//! The early analysis of a parent, hold, reads the `_min` view and the late
//! analysis, setup, the `_max` view. [`sta`](crate::sta) links a netlist
//! against one library, so time a parent twice: once against the `_min` view,
//! keeping its `Min` paths, and once against the `_max` view, keeping its
//! `Max` paths. A tool that keeps an early and a late library for one run,
//! as OpenSTA does with `set_min_library`, takes the two views as those. A
//! view applied to the other analysis is not the block.
//!
//! # What is refused
//!
//! A construct the model cannot state is a [`ModelError`], never a table
//! with a value left out:
//!
//! * a timing exception (`set_false_path`, `set_multicycle_path`,
//!   `set_max_delay`, `set_min_delay`), clock groups or an uncertainty between
//!   two clocks in the constraints;
//! * a derate on an instance, library cell or net, or a design-wide derate
//!   that cannot be applied to a macro arc as a single factor ([`ModelError::TimingDerate`]);
//! * no clock, or more than one; a generated clock is outside the SDC reader,
//!   which refuses the file;
//! * a latch;
//! * a timing group the model cannot state: one the analysis does not read,
//!   a three-state arc, a non-sequential setup or hold check,
//!   a minimum-period, clock-tree or no-change group; a `clear`
//!   or `preset` arc, or a recovery or removal check, on a cell without an
//!   `ff` group; or one of `combinational_rise` or `combinational_fall`
//!   type, likewise. A clock-to-output path must also produce both output
//!   edges;
//! * a reset pin that no input port drives through combinational logic: one
//!   a register drives, or one reached through the clear or preset arc of
//!   another register;
//! * a recovery or removal check made against the other edge of the clock
//!   than the registers capture on;
//! * registers that capture, or launch, on different edges of the port, or a
//!   clock network whose arcs are not unate;
//! * an input whose paths to a register pin arrive with both polarities: the
//!   constraint of each of its edges would need a path the analysis does
//!   not keep apart, whether the pin is a data pin or a reset pin;
//! * a clock that reaches an output port through combinational logic;
//! * an `inout` port, and an input or output port the SDC file does not
//!   constrain.
//!
//! # Examples
//!
//! ```
//! use chronos::liberty::{parse as parse_library, DelayThresholds, Library, Table, TimingSense};
//! use chronos::netlist::{link, parse};
//! use chronos::sta::{
//!     Analysis, Clock, ClockPropagation, InputConstraint, InputReference, OutputConstraint,
//!     TimingConstraints,
//! };
//! use chronos::timing_model::{extract, MacroAxes, MacroRequest};
//!
//! let library_src = r#"
//!   library (demo) {
//!     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
//!     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
//!     input_threshold_pct_rise : 40.0;
//!     lu_table_template (t) {
//!       variable_1 : input_net_transition;
//!       variable_2 : total_output_net_capacitance;
//!       index_1 ( "5.0, 50.0" );
//!       index_2 ( "1.0, 20.0" );
//!     }
//!     cell (INV) {
//!       pin (A) { direction : input; capacitance : 2.0; }
//!       pin (ZN) {
//!         direction : output;
//!         timing () {
//!           related_pin : "A"; timing_sense : negative_unate;
//!           cell_rise (t) { values ( "22.8, 38.0", "40.8, 56.0" ); }
//!           cell_fall (t) { values ( "17.1, 28.5", "30.6, 42.0" ); }
//!           rise_transition (t) { values ( "11.5, 21.0", "20.5, 30.0" ); }
//!           fall_transition (t) { values ( "11.5, 21.0", "20.5, 30.0" ); }
//!         }
//!       }
//!     }
//!   }
//! "#;
//! let library = Library::from_ast(&parse_library(library_src)?)?;
//! // Two inverters in series, from a to y.
//! let netlist_src = "module top (a, y);\n  input a;\n  output y;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(y));\nendmodule\n";
//! let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
//! let constraints = TimingConstraints {
//!     clocks: [(
//!         "vclk".to_owned(),
//!         Clock { period: 100.0, waveform: vec![0.0, 50.0], propagation: ClockPropagation::Ideal, sources: Vec::new(), ..Default::default() },
//!     )].into(),
//!     inputs: [(
//!         "a".to_owned(),
//!         InputConstraint {
//!             transition_rise: 20.0, transition_fall: 20.0,
//!             driving_cell: Default::default(),
//!             reference: InputReference::clock("vclk", 10.0, 10.0),
//!         },
//!     )].into(),
//!     outputs: [(
//!         "y".to_owned(),
//!         OutputConstraint::new("vclk", 1.0, 5.0, 3.0),
//!     )].into(),
//!     wire_caps: Default::default(),
//!     clock_groups: Vec::new(),
//!     interclock_uncertainty: Default::default(),
//!     exceptions: Vec::new(),
//!     derate: Default::default(),
//!     disabled: Vec::new(),
//!     case_values: Vec::new(),
//!     clock_gating: Default::default(),
//!     drive_limits: Default::default(),
//! };
//! let model = extract(&MacroRequest {
//!     netlist: &netlist,
//!     library: &library,
//!     constraints: &constraints,
//!     spef: None,
//!     axes: MacroAxes { slews_ps: vec![10.0, 20.0], loads_ff: vec![2.0, 8.0] },
//!     reference_loads_ff: Default::default(),
//! })?;
//!
//! // Two views, each a library the parent links against.
//! assert_eq!(model.views.len(), 2);
//! let (early, late) = (&model.views[0], &model.views[1]);
//! assert_eq!((early.analysis, late.analysis), (Analysis::Min, Analysis::Max));
//! assert_eq!(early.file_name(), "top_min.lib");
//! assert!(late.liberty.starts_with("/* top:"));
//! let cell = late.library.cell("top").expect("the block");
//! assert_eq!(cell.pins.iter().map(|pin| pin.name.as_str()).collect::<Vec<_>>(), ["a", "y"]);
//! // The input loads its driver with u1/A: 2 fF.
//! assert_eq!(cell.pin("a").unwrap().capacitance, Some(2.0));
//! let arc = &cell.pin("y").unwrap().timing[0];
//! assert_eq!((arc.related_pin.as_deref(), arc.timing_sense), (Some("a"), Some(TimingSense::PositiveUnate)));
//! // Two inversions: a rising edge at a gives a rising edge at y. The tables
//! // are 20 + 0.4 s + 0.8 c to rise and 15 + 0.3 s + 0.6 c to fall, behind a
//! // transition of 10 + 0.2 s + 0.5 c. At 20 ps in and 2 fF out the first
//! // inverter falls in 22.2 ps and switches in 15 ps, and the second rises in
//! // 27.6 ps behind that: 49.8 ps.
//! let Table::Two { table, .. } = arc.cell_rise.as_ref().unwrap() else { panic!("two axes") };
//! assert!((table.eval(20.0, 2.0) - 49.8).abs() < 1e-9);
//! assert!((table.eval(10.0, 8.0) - 50.8).abs() < 1e-9);
//! // The leaf's delay threshold travels with the model.
//! assert_eq!(late.library.delay_thresholds, DelayThresholds { input_rise: 40.0, ..DelayThresholds::default() });
//! // Nothing is hidden in a block without registers, and the summary says so.
//! assert!(model.summary.hidden_checks.is_empty());
//! assert!(model.summary.to_json().contains("\"hidden_checks\": []"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Nothing here panics on input. What cannot be modeled is a [`ModelError`].

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use crate::graph::{build as build_graph, EdgeKind, GraphError, TimingGraph, VertexId};
use crate::liberty::{self, Direction, Library, Table, TimingArc, TimingSense, TimingType};
use crate::netlist::{NetId, Netlist, Terminal};
use crate::spef::Spef;
use crate::sta::{
    self, clock_edge_of, timed_under, Analysis, AnalysisOptions, Analyzer, ClockPropagation,
    DataSource, EdgeArrival, StaError, TimingConstraints, TimingResult, Transition,
};

/// The axes of the tables of a model: the input slews and the output loads
/// they are sampled at, in ps and in fF.
///
/// Each axis needs at least two strictly increasing finite points; the slews
/// are positive and the loads not negative. The slew axis indexes the input
/// slew of every combinational arc, the clock slew of every clock-to-output
/// arc, and both axes of every input constraint; the load axis indexes the
/// load at the output of every delay arc.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroAxes {
    /// The input slews in ps.
    pub slews_ps: Vec<f64>,
    /// The loads in fF, as the pin load at an output port.
    pub loads_ff: Vec<f64>,
}

/// What [`extract`] models: a block, its constraints, its parasitics and the
/// axes of its tables.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroRequest<'a, 'lib> {
    /// The block, linked against `library`.
    pub netlist: &'a Netlist<'lib>,
    /// The leaf library the block was linked against, whose thresholds the
    /// views state.
    pub library: &'lib Library,
    /// The constraints of the block's SDC file, as
    /// `TimingConstraints::try_from` makes them. They constrain every input
    /// and output port, state no timing exception, and define one clock: a
    /// virtual clock for a block without registers, a clock on one input
    /// port for a block with them. Their input transitions, input delays and
    /// output delays are those of the summary, and the pin load of each
    /// output is its reference load unless `reference_loads_ff` states it.
    pub constraints: &'a TimingConstraints,
    /// The extracted parasitics of the block, if it has any.
    pub spef: Option<&'a Spef>,
    /// The axes of the tables.
    pub axes: MacroAxes,
    /// The reference load in fF of an output port, by name: the load it holds
    /// while another output is swept, and the load of the summary. An output
    /// left out holds the pin load of its constraint.
    pub reference_loads_ff: BTreeMap<String, f64>,
}

/// The model of a block: its two views and the summary of the checks they
/// hide.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroModel {
    /// The name of the block: its module, and the name of its cell.
    pub cell: String,
    /// The views, the `Min` view first and the `Max` view second.
    pub views: [MacroView; 2],
    /// The timing checks hidden inside the model, at the reference loads.
    pub summary: ModelSummary,
}

impl MacroModel {
    /// The view of `analysis`.
    pub fn view(&self, analysis: Analysis) -> &MacroView {
        self.views
            .iter()
            .find(|view| view.analysis == analysis)
            .expect("a model states one view per analysis")
    }
}

/// One analysis of a model as a Liberty library.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroView {
    /// The analysis the tables state.
    pub analysis: Analysis,
    /// The name of the library: the cell and `_min` or `_max`.
    pub library_name: String,
    /// The Liberty text of the view, which states the library of
    /// `library_name` and nothing else.
    pub liberty: String,
    /// The same view, read back with [`liberty::parse`] and
    /// [`Library::from_ast`].
    pub library: Library,
}

impl MacroView {
    /// `<library_name>.lib`: the name the view is written under.
    pub fn file_name(&self) -> String {
        format!("{}.lib", self.library_name)
    }
}

/// The checks hidden inside a model: those at the pins of its registers, at
/// the reference loads, under the constraints the request states.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSummary {
    /// The name of the block.
    pub cell: String,
    /// The one clock of the block.
    pub clock: SummaryClock,
    /// The axes of the tables.
    pub axes: MacroAxes,
    /// The names of the two libraries, the `Min` view first.
    pub libraries: [String; 2],
    /// The input ports of the block, in port order.
    pub inputs: Vec<InputModel>,
    /// The output ports of the block, in port order.
    pub outputs: Vec<OutputModel>,
    /// The worst setup and hold path to every register data pin a path
    /// reaches, by endpoint and analysis.
    pub hidden_checks: Vec<HiddenCheck>,
}

impl ModelSummary {
    /// The least slack of the hidden checks in ps, or zero when none fails.
    pub fn worst_negative_slack_ps(&self) -> f64 {
        self.hidden_checks
            .iter()
            .map(|check| check.slack_ps)
            .filter(|&slack| slack < 0.0)
            .fold(0.0, f64::min)
    }

    /// The hidden checks that fail, in the order of
    /// [`Self::hidden_checks`].
    pub fn violations(&self) -> impl Iterator<Item = &HiddenCheck> {
        self.hidden_checks.iter().filter(|check| check.violated)
    }

    /// The summary as JSON text: an object with one key per field of this
    /// structure, an edge as `rise` or `fall`, an analysis as `min` or
    /// `max`, and every number as the shortest decimal that reads back as
    /// the same value. The same summary always gives the same text.
    pub fn to_json(&self) -> String {
        let edge = |edge: Transition| Json::from(edge_name(edge));
        let mut json = Json::object();
        json.set("cell", Json::from(self.cell.clone()));
        json.set(
            "clock",
            Json::object()
                .with("name", Json::from(self.clock.name.clone()))
                .with("period_ps", Json::from(self.clock.period_ps))
                .with("sources", Json::strings(self.clock.sources.iter()))
                .with("propagated", Json::from(self.clock.propagated))
                .with(
                    "capture_edge",
                    self.clock.capture_edge.map_or(Json::Null, edge),
                )
                .with(
                    "launch_edge",
                    self.clock.launch_edge.map_or(Json::Null, edge),
                ),
        );
        json.set(
            "axes",
            Json::object()
                .with("slews_ps", Json::numbers(&self.axes.slews_ps))
                .with("loads_ff", Json::numbers(&self.axes.loads_ff)),
        );
        json.set(
            "views",
            Json::array(
                [Analysis::Min, Analysis::Max]
                    .into_iter()
                    .zip(&self.libraries)
                    .map(|(analysis, library)| {
                        Json::object()
                            .with("analysis", Json::from(analysis.to_string()))
                            .with("library", Json::from(library.clone()))
                    }),
            ),
        );
        json.set(
            "inputs",
            Json::array(self.inputs.iter().map(|input| {
                Json::object()
                    .with("pin", Json::from(input.name.clone()))
                    .with("capacitance_ff", Json::from(input.capacitance_ff))
                    .with("clock", Json::from(input.clock))
                    .with(
                        "checks",
                        Json::strings(input.checks.iter().map(|check| timing_name(*check))),
                    )
                    .with(
                        "combinational_outputs",
                        Json::strings(input.combinational_outputs.iter()),
                    )
            })),
        );
        json.set(
            "outputs",
            Json::array(self.outputs.iter().map(|output| {
                Json::object()
                    .with("pin", Json::from(output.name.clone()))
                    .with("reference_load_ff", Json::from(output.reference_load_ff))
                    .with("launched_by", output.launched_by.map_or(Json::Null, edge))
                    .with(
                        "combinational_inputs",
                        Json::strings(output.combinational_inputs.iter()),
                    )
            })),
        );
        json.set(
            "hidden_checks",
            Json::array(self.hidden_checks.iter().map(|check| {
                Json::object()
                    .with("endpoint", Json::from(check.endpoint.clone()))
                    .with("check", Json::from(timing_name(check.check)))
                    .with("analysis", Json::from(check.analysis.to_string()))
                    .with("startpoint", Json::from(check.startpoint.clone()))
                    .with("data_edge", edge(check.data_edge))
                    .with("capture_edge", edge(check.capture_edge))
                    .with("capture_pin", Json::from(check.capture_pin.clone()))
                    .with("arrival_ps", Json::from(check.arrival_ps))
                    .with("required_ps", Json::from(check.required_ps))
                    .with("slack_ps", Json::from(check.slack_ps))
                    .with("violated", Json::from(check.violated))
            })),
        );
        json.set("wire_model", Json::from("Elmore"));
        json.set(
            "worst_negative_slack_ps",
            Json::from(self.worst_negative_slack_ps()),
        );
        json.set(
            "violations",
            Json::array(self.violations().map(|check| {
                Json::object()
                    .with("endpoint", Json::from(check.endpoint.clone()))
                    .with("check", Json::from(timing_name(check.check)))
                    .with("analysis", Json::from(check.analysis.to_string()))
                    .with("slack_ps", Json::from(check.slack_ps))
            })),
        );
        let mut text = String::new();
        json.write(&mut text);
        text
    }
}

/// The clock of a block as its summary states it.
#[derive(Debug, Clone, PartialEq)]
pub struct SummaryClock {
    /// The name of the clock.
    pub name: String,
    /// The period in ps.
    pub period_ps: f64,
    /// The input ports the clock is defined on; empty for a virtual clock.
    pub sources: Vec<String>,
    /// Whether the clock propagates through the network of the block.
    pub propagated: bool,
    /// The edge of the port its registers capture on, when it has registers.
    pub capture_edge: Option<Transition>,
    /// The edge of the port its registers launch on, when it has registers.
    pub launch_edge: Option<Transition>,
}

/// An input port of the block.
#[derive(Debug, Clone, PartialEq)]
pub struct InputModel {
    /// The port.
    pub name: String,
    /// The `capacitance` of the pin in fF.
    pub capacitance_ff: f64,
    /// Whether the pin is the clock of the cell.
    pub clock: bool,
    /// The input constraints on the pin, as `TimingType`s: setup before
    /// hold, then recovery before removal.
    pub checks: Vec<TimingType>,
    /// The outputs an arc from this input reaches, in port order: a
    /// combinational arc, or the `clear` or `preset` arc of a reset.
    pub combinational_outputs: Vec<String>,
}

/// An output port of the block.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputModel {
    /// The port.
    pub name: String,
    /// The load in fF the output holds while another output is swept.
    pub reference_load_ff: f64,
    /// The edge of the clock port that launches the output, when a register
    /// drives it.
    pub launched_by: Option<Transition>,
    /// The inputs an arc to this output comes from, in port order: a
    /// combinational arc, or the `clear` or `preset` arc of a reset.
    pub combinational_inputs: Vec<String>,
}

/// One hidden timing check: the worst path of one analysis to a register's
/// data or reset pin, where the model has no pin.
#[derive(Debug, Clone, PartialEq)]
pub struct HiddenCheck {
    /// The checked pin, as `instance/pin`.
    pub endpoint: String,
    /// The check: `SetupRising`, `SetupFalling`, `HoldRising`,
    /// `HoldFalling`, `RecoveryRising`, `RecoveryFalling`, `RemovalRising`
    /// or `RemovalFalling`.
    pub check: TimingType,
    /// The analysis the check is timed under.
    pub analysis: Analysis,
    /// Where the path starts: the input port, or the register that launches
    /// it.
    pub startpoint: String,
    /// The edge of the data at the checked pin.
    pub data_edge: Transition,
    /// The edge of the clock at the capture pin.
    pub capture_edge: Transition,
    /// The capture pin, as `instance/pin`.
    pub capture_pin: String,
    /// The arrival time at the pin in ps.
    pub arrival_ps: f64,
    /// The required time in ps.
    pub required_ps: f64,
    /// The slack in ps; negative when the check fails.
    pub slack_ps: f64,
    /// Whether the check fails.
    pub violated: bool,
}

/// Why a block has no model.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelError {
    /// An axis of the tables has fewer than two points, a point that is not
    /// a finite number, two points that do not increase, a slew that is not
    /// positive or a load that is negative.
    Axes {
        /// What is wrong, as `slews_ps: point 2 is not greater than the
        /// point before it`.
        what: String,
    },
    /// A reference load names a port that is not an output port of the
    /// block, or is negative or not finite.
    ReferenceLoad {
        /// The port.
        port: String,
        /// What is wrong with its load, as `is not an output port` or
        /// `is -1 fF`.
        what: String,
    },
    /// The constraints state a timing exception, a relation between clocks,
    /// or disable timing.
    TimingException {
        /// The command that stated it: `set_false_path`,
        /// `set_multicycle_path`, `set_max_delay`, `set_min_delay`,
        /// `set_clock_groups`, `set_clock_uncertainty -from/-to` or
        /// `set_disable_timing`.
        command: &'static str,
    },
    /// An object-specific derate, non-unit derates on a sequential block,
    /// or distinct cell and net factors on a block with extracted wires.
    TimingDerate,
    /// The block has no clock, or more than one.
    Clocks {
        /// The clocks the constraints define.
        found: Vec<String>,
    },
    /// A block with registers whose clock is defined on no input port, or on
    /// more than one.
    ClockSource {
        /// The clock.
        clock: String,
        /// The ports it is defined on.
        sources: Vec<String>,
    },
    /// An `inout` port.
    InoutPort {
        /// The port.
        port: String,
    },
    /// An input port without an input constraint.
    UnconstrainedInput {
        /// The port.
        port: String,
    },
    /// An output port without an output constraint.
    UnconstrainedOutput {
        /// The port.
        port: String,
    },
    /// An instance of a cell with a `latch` group.
    Latch {
        /// The instance.
        instance: String,
        /// The cell.
        cell: String,
    },
    /// A timing group of an instantiated cell that the model does not read:
    /// one the analysis does not time, or the clear or preset arc or the
    /// recovery or removal check of a cell without an `ff` group.
    UnhandledArc {
        /// The pin the group sits on, as `instance/pin`.
        pin: String,
        /// Its `timing_type`, if any.
        timing_type: Option<TimingType>,
    },
    /// A reset pin that no input port drives through combinational logic.
    ResetSource {
        /// The pin, as `instance/pin`.
        pin: String,
    },
    /// A recovery or removal check made against the other edge of the clock
    /// than the registers capture on.
    ResetCheckEdge {
        /// The pin, as `instance/pin`.
        pin: String,
        /// The check.
        timing_type: TimingType,
    },
    /// An instance of a cell with an `ff` group whose clock pin no delay arc
    /// or check of the cell names.
    NoClockPin {
        /// The instance.
        instance: String,
        /// The cell.
        cell: String,
    },
    /// The registers of the block do not all capture, or all launch, on the
    /// same edge of the clock port.
    MixedClockEdges {
        /// The clock.
        clock: String,
    },
    /// The clock reaches a register's clock pin through an arc that is not
    /// unate.
    NonUnateClockPath {
        /// The clock pin, as `instance/pin`.
        pin: String,
    },
    /// The paths from an input to a register's data or reset pin arrive with
    /// both polarities.
    AmbiguousPolarity {
        /// The input port.
        input: String,
        /// The data pin, as `instance/pin`.
        pin: String,
    },
    /// The clock port reaches an output port through combinational logic.
    ClockPathToOutput {
        /// The output port.
        output: String,
    },
    /// A path being characterized has no arrival on a required edge.
    MissingArrival {
        /// The endpoint and the source of the sample.
        path: String,
        /// The analysis in which the arrival is missing.
        analysis: Analysis,
        /// The edge of the endpoint that has no arrival.
        edge: Transition,
    },
    /// The block has no timing graph.
    Graph(GraphError),
    /// The block cannot be analyzed.
    Analysis(StaError),
    /// A view, read back, is not the library it was written as.
    RoundTrip(liberty::LibertyError),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Axes { what } => write!(f, "{what}"),
            Self::ReferenceLoad { port, what } => {
                write!(f, "the reference load of output port {port:?} {what}")
            }
            Self::TimingException { command } => {
                write!(f, "the constraints state a timing exception, {command}")
            }
            Self::TimingDerate => f.write_str(
                "macro models require design-wide timing derates. Non-unit factors require a combinational block with a common cell and net factor wherever the block has extracted wires",
            ),
            Self::Clocks { found } => write!(
                f,
                "the block needs one clock and its constraints define {}: {}",
                found.len(),
                found.join(", ")
            ),
            Self::ClockSource { clock, sources } => write!(
                f,
                "clock {clock:?} of a block with registers is defined on {} port(s): {}",
                sources.len(),
                sources.join(", ")
            ),
            Self::InoutPort { port } => write!(f, "inout port {port:?}"),
            Self::UnconstrainedInput { port } => {
                write!(f, "no input constraint on input port {port:?}")
            }
            Self::UnconstrainedOutput { port } => {
                write!(f, "no output constraint on output port {port:?}")
            }
            Self::Latch { instance, cell } => {
                write!(f, "instance {instance:?} of cell {cell:?} is a latch")
            }
            Self::UnhandledArc {
                pin,
                timing_type,
            } => match timing_type {
                Some(timing_type) => write!(f, "a {timing_type:?} arc on pin {pin:?}"),
                None => write!(f, "an arc on pin {pin:?} that states no timing type"),
            },
            Self::ResetSource { pin } => write!(
                f,
                "reset pin {pin:?} is driven by no input port through combinational logic"
            ),
            Self::ResetCheckEdge { pin, timing_type } => write!(
                f,
                "the {timing_type:?} check on pin {pin:?} is against the other edge of the clock \
                 than its registers capture on"
            ),
            Self::NoClockPin { instance, cell } => write!(
                f,
                "instance {instance:?} of cell {cell:?} has an ff group and no clock pin"
            ),
            Self::MixedClockEdges { clock } => write!(
                f,
                "the registers of the block do not all capture and launch on one edge of clock {clock:?}"
            ),
            Self::NonUnateClockPath { pin } => {
                write!(f, "the clock reaches {pin:?} through an arc that is not unate")
            }
            Self::AmbiguousPolarity { input, pin } => write!(
                f,
                "the paths from input {input:?} to {pin:?} arrive with both polarities"
            ),
            Self::ClockPathToOutput { output } => write!(
                f,
                "the clock reaches output port {output:?} through combinational logic"
            ),
            Self::MissingArrival { path, analysis, edge } => {
                write!(f, "no arrival at {path} on the {edge} edge under {analysis}")
            }
            Self::Graph(error) => error.fmt(f),
            Self::Analysis(error) => error.fmt(f),
            Self::RoundTrip(error) => write!(f, "a view does not read back: {error}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// Models the block of `request`: its two Liberty views and the summary of
/// the checks they hide.
///
/// # Errors
///
/// Returns a [`ModelError`] for a construct the model cannot state, as the
/// [module documentation](self) lists, and for a block
/// [`sta::analyze_with_options`] cannot time.
pub fn extract(request: &MacroRequest<'_, '_>) -> Result<MacroModel, ModelError> {
    let grid = Grid::new(&request.axes)?;
    let block = Block::new(request)?;
    let reference = block.reference_constraints(request);
    let reference_timing = block.run(&reference)?;
    let hidden = block.hidden_checks(&reference_timing)?;
    let tables = block.characterize(&grid, &reference)?;
    let cell = block.netlist.module.clone();
    let views = [Analysis::Min, Analysis::Max].map(|analysis| -> Result<MacroView, ModelError> {
        let liberty = block.liberty(analysis, &tables, &reference_timing, &grid);
        let library = Library::from_ast(
            &liberty::parse(&liberty).map_err(|error| ModelError::RoundTrip(error.into()))?,
        )
        .map_err(ModelError::RoundTrip)?;
        let library_name = format!("{cell}_{analysis}");
        Ok(MacroView {
            analysis,
            library_name,
            liberty,
            library,
        })
    });
    let [min, max] = views;
    let views = [min?, max?];
    let summary = block.summary(&reference_timing, hidden, &views, &grid);
    Ok(MacroModel {
        cell,
        views,
        summary,
    })
}

/// The validated axes of the tables.
struct Grid {
    slews: Vec<f64>,
    loads: Vec<f64>,
}

impl Grid {
    fn new(axes: &MacroAxes) -> Result<Self, ModelError> {
        fn check(axis: &[f64], name: &str, positive: bool) -> Result<(), ModelError> {
            if axis.len() < 2 {
                return Err(ModelError::Axes {
                    what: format!(
                        "{name}: {} point(s), and at least two are needed",
                        axis.len()
                    ),
                });
            }
            for (index, &point) in axis.iter().enumerate() {
                let what = if !point.is_finite() {
                    Some("is not a finite number")
                } else if positive && point <= 0.0 {
                    Some("is not positive")
                } else if !positive && point < 0.0 {
                    Some("is negative")
                } else if index > 0 && point <= axis[index - 1] {
                    Some("is not greater than the point before it")
                } else {
                    None
                };
                if let Some(what) = what {
                    return Err(ModelError::Axes {
                        what: format!("{name}: point {index} {what}"),
                    });
                }
            }
            Ok(())
        }
        check(&axes.slews_ps, "slews_ps", true)?;
        check(&axes.loads_ff, "loads_ff", false)?;
        Ok(Self {
            slews: axes.slews_ps.clone(),
            loads: axes.loads_ff.clone(),
        })
    }
}

/// A boundary port of the block.
struct Port {
    name: String,
    net: NetId,
    vertex: VertexId,
}

/// A register of the block: an instance of a cell with an `ff` group.
struct Register {
    clock_pin: VertexId,
    /// The pins with a check other than the clock pin: the data pins, and
    /// a reset pin with a recovery or removal check.
    data_pins: Vec<VertexId>,
}

/// A reset pin of a register: one with a recovery or removal check, or the
/// related pin of a `clear` or `preset` arc.
struct ResetPin {
    /// The pin.
    pin: VertexId,
    /// The clear and preset arcs from the pin, as indices into
    /// [`Block::reset_arcs`].
    arcs: Vec<usize>,
}

/// A `clear` or `preset` arc of a register, as the path from its reset pin
/// that it launches.
struct ResetArc {
    /// The reset pin the arc starts from.
    pin: VertexId,
    /// The edge the arc drives at its output: the falling one for `clear`,
    /// the rising one for `preset`.
    driven: Transition,
    /// The edges at the reset pin that launch it, by the arc's sense.
    launch: Vec<Transition>,
    /// The polarity of the combinational paths from the pin the arc sits on
    /// to every vertex, as [`Block::parity`] states it.
    beyond: Vec<u8>,
}

/// The block as the model reads it: what crosses its boundary, and what is
/// behind it.
struct Block<'a, 'lib> {
    netlist: &'a Netlist<'lib>,
    library: &'lib Library,
    spef: Option<&'a Spef>,
    graph: TimingGraph<'lib>,
    clock: &'a sta::Clock,
    clock_name: &'a str,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    /// The input the clock is defined on, as an index into `inputs`.
    clock_input: Option<usize>,
    registers: Vec<Register>,
    /// The reset pins of the registers, in vertex order.
    resets: Vec<ResetPin>,
    /// The clear and preset arcs of the registers, in edge order.
    reset_arcs: Vec<ResetArc>,
    /// The edge of the clock port its registers capture on.
    capture: Transition,
    /// The edge of the clock port its registers launch on.
    launch: Transition,
    /// For each input, the polarity of the paths from it to each vertex: 1
    /// where a rising edge at the input gives a rising edge at the vertex, 2
    /// where it gives a falling one, 3 where it gives either, and 0 where no
    /// combinational path leads.
    parity: Vec<Vec<u8>>,
    /// For each input, the reset pins its combinational paths reach: an
    /// index into `resets` with the polarity of the paths, as `parity`
    /// states it.
    drives: Vec<Vec<(usize, u8)>>,
    /// The load in fF of each output while another is swept.
    reference_loads: BTreeMap<String, f64>,
}

impl<'a, 'lib> Block<'a, 'lib> {
    /// Reads the block of `request`: its ports, its registers, the polarity
    /// of its paths and its clock edges, and refuses what the model cannot
    /// state.
    fn new(request: &MacroRequest<'a, 'lib>) -> Result<Self, ModelError> {
        let netlist = request.netlist;
        let constraints = request.constraints;
        let graph = build_graph(netlist).map_err(ModelError::Graph)?;
        let (mut inputs, mut outputs) = (Vec::new(), Vec::new());
        for (net, bit) in netlist.nets.iter().enumerate() {
            let Some(direction) = bit.port else { continue };
            let vertex = graph
                .vertices
                .iter()
                .position(|vertex| vertex.terminal == Terminal::Port(NetId(net)));
            let Some(vertex) = vertex.map(VertexId) else {
                continue;
            };
            let port = Port {
                name: bit.name.clone(),
                net: NetId(net),
                vertex,
            };
            match direction {
                Direction::Input => inputs.push(port),
                Direction::Output => outputs.push(port),
                Direction::Inout | Direction::Internal => {
                    return Err(ModelError::InoutPort {
                        port: bit.name.clone(),
                    })
                }
            }
        }

        if let Some(exception) = constraints.exceptions.first() {
            return Err(ModelError::TimingException {
                command: exception_command(exception),
            });
        }
        if !constraints.clock_groups.is_empty() {
            return Err(ModelError::TimingException {
                command: "set_clock_groups",
            });
        }
        if !constraints.interclock_uncertainty.is_empty() {
            return Err(ModelError::TimingException {
                command: "set_clock_uncertainty -from/-to",
            });
        }
        if !constraints.disabled.is_empty() {
            return Err(ModelError::TimingException {
                command: "set_disable_timing",
            });
        }
        if !constraints.case_values.is_empty() {
            return Err(ModelError::TimingException {
                command: "set_case_analysis",
            });
        }
        let mut clocks = constraints.clocks.iter();
        let Some((clock_name, clock)) = clocks.next() else {
            return Err(ModelError::Clocks { found: Vec::new() });
        };
        if clocks.next().is_some() {
            return Err(ModelError::Clocks {
                found: constraints.clocks.keys().cloned().collect(),
            });
        }
        for input in &inputs {
            if !constraints.inputs.contains_key(&input.name) {
                return Err(ModelError::UnconstrainedInput {
                    port: input.name.clone(),
                });
            }
        }
        for output in &outputs {
            if !constraints.outputs.contains_key(&output.name) {
                return Err(ModelError::UnconstrainedOutput {
                    port: output.name.clone(),
                });
            }
        }
        let mut reference_loads = BTreeMap::new();
        for output in &outputs {
            let load = constraints.outputs[&output.name].pin_load;
            reference_loads.insert(output.name.clone(), load);
        }
        for (port, load) in &request.reference_loads_ff {
            let what = if !outputs.iter().any(|output| &output.name == port) {
                "is not an output port".to_owned()
            } else if !load.is_finite() || *load < 0.0 {
                format!("is {load} fF")
            } else {
                reference_loads.insert(port.clone(), *load);
                continue;
            };
            return Err(ModelError::ReferenceLoad {
                port: port.clone(),
                what,
            });
        }

        let mut registers = Vec::new();
        for (instance, cell) in netlist.instances.iter().enumerate() {
            let (instance_name, cell_name) = (cell.name.as_str(), cell.cell.name.as_str());
            if !cell.cell.latches.is_empty() {
                return Err(ModelError::Latch {
                    instance: instance_name.to_owned(),
                    cell: cell_name.to_owned(),
                });
            }
            for pin in &cell.cell.pins {
                for arc in &pin.timing {
                    if let Some(timing_type) = unsupported(arc.timing_type, cell.cell.ff.is_some())
                    {
                        return Err(ModelError::UnhandledArc {
                            pin: format!("{instance_name}/{}", pin.name),
                            timing_type: Some(timing_type),
                        });
                    }
                }
            }
            if cell.cell.ff.is_none() {
                continue;
            }
            let of_instance = |v: usize| matches!(graph.vertices[v].terminal, Terminal::Pin { instance: i, .. } if i == instance);
            let Some(clock_pin) =
                (0..graph.vertices.len()).find(|&v| of_instance(v) && graph.vertices[v].clock)
            else {
                return Err(ModelError::NoClockPin {
                    instance: instance_name.to_owned(),
                    cell: cell_name.to_owned(),
                });
            };
            let data_pins = (0..graph.vertices.len())
                .filter(|&v| {
                    of_instance(v)
                        && !graph.vertices[v].clock
                        && !graph.vertices[v].checks.is_empty()
                })
                .map(VertexId)
                .collect();
            registers.push(Register {
                clock_pin: VertexId(clock_pin),
                data_pins,
            });
        }

        let clock_input = clock
            .sources
            .first()
            .and_then(|source| inputs.iter().position(|input| &input.name == source));
        let derate = &constraints.derate;
        let has_wires = request.spef.is_some_and(|spef| !spef.nets.is_empty());
        let split_factors = [derate.early, derate.late]
            .iter()
            .any(|paths| paths.clock.cell != paths.clock.net || paths.data.cell != paths.data.net);
        // A block's model cannot keep a factor stated on one of its objects.
        let local =
            !derate.instances.is_empty() || !derate.lib_cells.is_empty() || !derate.nets.is_empty();
        if local
            || (!registers.is_empty() && *derate != Default::default())
            || (has_wires && split_factors)
        {
            return Err(ModelError::TimingDerate);
        }
        let mut block = Self {
            netlist,
            library: request.library,
            spef: request.spef,
            graph,
            clock,
            clock_name,
            inputs,
            outputs,
            clock_input,
            registers,
            resets: Vec::new(),
            reset_arcs: Vec::new(),
            capture: Transition::Rise,
            launch: Transition::Rise,
            parity: Vec::new(),
            drives: Vec::new(),
            reference_loads,
        };
        if !block.registers.is_empty() {
            if clock.sources.len() != 1 || block.clock_input.is_none() {
                return Err(ModelError::ClockSource {
                    clock: clock_name.to_owned(),
                    sources: clock.sources.clone(),
                });
            }
            block.edges()?;
        }
        block.reset_arcs = block.find_reset_arcs();
        block.resets = block.find_reset_pins();
        block.parity = (0..block.inputs.len())
            .map(|i| block.parities_from(block.inputs[i].vertex))
            .collect();
        block.drives = (0..block.inputs.len()).map(|i| block.drives(i)).collect();
        block.check_resets()?;
        Ok(block)
    }

    /// The clear and preset arcs of the registers, in edge order, each with
    /// the edges of its reset pin that launch it and the polarity of the
    /// combinational paths from its output.
    fn find_reset_arcs(&self) -> Vec<ResetArc> {
        self.graph
            .edges
            .iter()
            .filter_map(|edge| {
                let EdgeKind::Arc { sense, arc } = &edge.kind else {
                    return None;
                };
                // A clear arc drives its output low and a preset arc high,
                // whichever tables it states, as the analysis reads them.
                let driven = match arc.timing_type {
                    Some(TimingType::Clear) => Transition::Fall,
                    Some(TimingType::Preset) => Transition::Rise,
                    _ => return None,
                };
                let launched_by = other(driven);
                let launch = match sense {
                    Some(TimingSense::PositiveUnate) => vec![driven],
                    Some(TimingSense::NegativeUnate) => vec![launched_by],
                    Some(TimingSense::NonUnate) | None => vec![launched_by, driven],
                };
                Some(ResetArc {
                    pin: edge.from,
                    driven,
                    launch,
                    beyond: self.parities_from(edge.to),
                })
            })
            .collect()
    }

    /// The reset pins of the registers, in vertex order: the pins with a
    /// recovery or removal check and the related pins of the clear and
    /// preset arcs.
    fn find_reset_pins(&self) -> Vec<ResetPin> {
        let mut pins: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, arc) in self.reset_arcs.iter().enumerate() {
            pins.entry(arc.pin.0).or_default().push(index);
        }
        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            if vertex
                .checks
                .iter()
                .any(|check| is_reset_check(check.timing_type))
            {
                pins.entry(v).or_default();
            }
        }
        pins.into_iter()
            .map(|(pin, arcs)| ResetPin {
                pin: VertexId(pin),
                arcs,
            })
            .collect()
    }

    /// The polarity of the combinational paths from `start` to every
    /// vertex.
    fn parities_from(&self, start: VertexId) -> Vec<u8> {
        let flip = |parity: u8| match parity {
            1 => 2,
            2 => 1,
            both => both,
        };
        let mut parity = vec![0; self.graph.vertices.len()];
        let mut queue = VecDeque::new();
        parity[start.0] = 1;
        queue.push_back(start);
        while let Some(v) = queue.pop_front() {
            for &e in &self.graph.vertices[v.0].fanout {
                let edge = &self.graph.edges[e.0];
                let mut next = parity[v.0];
                if let EdgeKind::Arc { sense, arc } = &edge.kind {
                    // The data a register launches starts at its clock pin:
                    // a clock-to-output arc is no path from an input, and a
                    // clear or preset arc is no combinational path: it is
                    // read apart, from the reset pin that launches it.
                    if is_clock_to_output(arc.timing_type) || is_clear_or_preset(arc.timing_type) {
                        continue;
                    }
                    next = match sense {
                        Some(TimingSense::PositiveUnate) => next,
                        Some(TimingSense::NegativeUnate) => flip(next),
                        Some(TimingSense::NonUnate) | None => 3,
                    };
                }
                if parity[edge.to.0] | next != parity[edge.to.0] {
                    parity[edge.to.0] |= next;
                    queue.push_back(edge.to);
                }
            }
        }
        parity
    }

    /// The reset pins the combinational paths from `input` reach, each with
    /// the polarity of those paths.
    fn drives(&self, input: usize) -> Vec<(usize, u8)> {
        self.resets
            .iter()
            .enumerate()
            .map(|(index, reset)| (index, self.parity[input][reset.pin.0]))
            .filter(|&(_, mask)| mask != 0)
            .collect()
    }

    /// Refuses a reset pin no input port drives through combinational logic,
    /// and a reset pin an input reaches with both polarities.
    fn check_resets(&self) -> Result<(), ModelError> {
        for (index, reset) in self.resets.iter().enumerate() {
            if !self
                .drives
                .iter()
                .any(|driven| driven.iter().any(|&(at, _)| at == index))
            {
                return Err(ModelError::ResetSource {
                    pin: self.pin_name(reset.pin),
                });
            }
        }
        for (input, driven) in self.drives.iter().enumerate() {
            if let Some(pin) = driven
                .iter()
                .find(|&&(_, mask)| mask == 3)
                .map(|&(index, _)| self.resets[index].pin)
            {
                return Err(ModelError::AmbiguousPolarity {
                    input: self.inputs[input].name.clone(),
                    pin: self.pin_name(pin),
                });
            }
        }
        Ok(())
    }

    /// Finds the edges of the clock port its registers capture and launch
    /// on, and refuses a clock network that is not unate, registers that
    /// disagree, and a reset pin checked against the other edge of the clock
    /// than its register captures on.
    fn edges(&mut self) -> Result<(), ModelError> {
        let parity =
            self.parities_from(self.inputs[self.clock_input.expect("checked by new")].vertex);
        let mut edges = None;
        for register in &self.registers {
            let pin = register.clock_pin;
            let mask = parity[pin.0];
            if mask != 1 && mask != 2 {
                return Err(ModelError::NonUnateClockPath {
                    pin: self.pin_name(pin),
                });
            }
            let inverted = mask == 2;
            // The edge the register captures on is that of its data pins'
            // checks, the setup and hold checks before the recovery and
            // removal ones; a register without a check captures on its launch
            // edge.
            let first_checks = || {
                register
                    .data_pins
                    .iter()
                    .filter_map(|&pin| self.graph.vertices[pin.0].checks.first())
            };
            let data_checks = || first_checks().filter(|check| is_data_check(check.timing_type));
            let data = data_checks().next().is_some().then(|| {
                edge_of(
                    data_checks().any(|check| clock_edge_of(check.timing_type) == Transition::Fall),
                )
            });
            let reset = first_checks().find(|check| is_reset_check(check.timing_type));
            if let (Some(data), Some(reset)) = (data, reset) {
                if clock_edge_of(reset.timing_type) != data {
                    let pin = register
                        .data_pins
                        .iter()
                        .copied()
                        .find(|&pin| self.graph.vertices[pin.0].checks.first() == Some(reset))
                        .unwrap_or(pin);
                    return Err(ModelError::ResetCheckEdge {
                        pin: self.pin_name(pin),
                        timing_type: reset.timing_type,
                    });
                }
            }
            let captures_falling = data
                .or_else(|| reset.map(|check| clock_edge_of(check.timing_type)))
                .is_some_and(|edge| edge == Transition::Fall);
            let here = (edge_of(inverted), edge_of(captures_falling != inverted));
            if edges.is_some_and(|found| found != here) {
                return Err(ModelError::MixedClockEdges {
                    clock: self.clock_name.to_owned(),
                });
            }
            edges = Some(here);
        }
        if let Some((launch, capture)) = edges {
            (self.launch, self.capture) = (launch, capture);
        }
        Ok(())
    }

    /// The constraints of the reference analysis: those of the request, with
    /// every output at its reference load.
    fn reference_constraints(&self, request: &MacroRequest<'_, '_>) -> TimingConstraints {
        let mut constraints = request.constraints.clone();
        for output in &self.outputs {
            constraints
                .outputs
                .get_mut(&output.name)
                .expect("checked by new")
                .pin_load = self.reference_loads[&output.name];
        }
        constraints
    }

    /// Times the block under its reference constraints, for its hidden
    /// checks and the loads of its summary, on the graph of the block.
    fn run(&self, constraints: &TimingConstraints) -> Result<TimingResult, ModelError> {
        let options = AnalysisOptions {
            slew_thresholds: self.library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        sta::analyze_with_graph(self.netlist, &self.graph, constraints, self.spef, &options)
            .map_err(ModelError::Analysis)
    }

    fn pin_name(&self, v: VertexId) -> String {
        self.netlist.report_name(self.graph.vertices[v.0].terminal)
    }

    /// The reference load of `output`, or the load of the output `swept` at
    /// `load` and of every other output.
    fn loads<'s>(&'s self, swept: Option<(&'s str, f64)>) -> impl Fn(&str) -> f64 + 's {
        move |output| match swept {
            Some((name, load)) if name == output => load,
            _ => self.reference_loads[output],
        }
    }

    /// The constraints of one characterization: the block under the
    /// reference constraints, every input driving `data_slew` on both edges,
    /// or `clock_slew` at the clock port. All inputs start at zero and
    /// every output is loaded as `loads` states. A `set_driving_cell` of the
    /// reference constraints drives none of its ports here: the tables of
    /// the model are indexed by the slew at the port, so the swept slew is
    /// the one at the port, neither altered by the cell nor combined with it.
    /// The reference analysis, which finds the checks the model hides, keeps
    /// the driving cells.
    fn characterization(
        &self,
        reference: &TimingConstraints,
        data_slew: f64,
        clock_slew: f64,
        loads: impl Fn(&str) -> f64,
    ) -> TimingConstraints {
        let mut constraints = reference.clone();
        // The parent applies its design-wide factor to the whole macro arc.
        constraints.derate = Default::default();
        // Measure from the block port. The parent supplies the ideal network
        // estimate, while a propagated clock still times the internal tree.
        // An ideal clock states its own transition: it is the one the
        // parent will drive the block with, the clock slew of the sample.
        let edges = crate::sdc::RiseFall {
            rise: clock_slew,
            fall: clock_slew,
        };
        for clock in constraints.clocks.values_mut() {
            clock.latency = Default::default();
            clock.transition = sta::Latency {
                min: edges,
                max: edges,
            };
        }
        for (ai, input) in self.inputs.iter().enumerate() {
            let slew = if Some(ai) == self.clock_input {
                clock_slew
            } else {
                data_slew
            };
            let constraint = constraints
                .inputs
                .get_mut(&input.name)
                .expect("checked by new");
            constraint.reference = sta::InputReference::Unclocked { min: 0.0, max: 0.0 };
            (constraint.transition_rise, constraint.transition_fall) = (slew, slew);
            constraint.driving_cell = Default::default();
        }
        for output in &self.outputs {
            constraints
                .outputs
                .get_mut(&output.name)
                .expect("checked by new")
                .pin_load = loads(&output.name);
        }
        constraints
    }

    fn sample<'s>(
        &'s self,
        constraints: &'s TimingConstraints,
        source: DataSource,
    ) -> Result<Analyzer<'s, 'lib>, ModelError> {
        let options = AnalysisOptions {
            slew_thresholds: self.library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        Analyzer::sample(
            self.netlist,
            &self.graph,
            constraints,
            self.spef,
            &options,
            source,
        )
        .map_err(ModelError::Analysis)
    }

    /// The hidden checks of the reference analysis: the worst path of each
    /// analysis to every register data and reset pin a path reaches. A clock
    /// that reaches an output port is refused.
    fn hidden_checks(&self, timing: &TimingResult) -> Result<Vec<HiddenCheck>, ModelError> {
        let mut hidden = Vec::new();
        let clock_port = self.clock_input.map(|i| self.inputs[i].name.as_str());
        for path in &timing.paths {
            let Some((_, check)) = self.register_pin(&path.endpoint, path.analysis) else {
                if clock_port == Some(path.startpoint.as_str()) {
                    return Err(ModelError::ClockPathToOutput {
                        output: path.endpoint.clone(),
                    });
                }
                continue;
            };
            let (Some(data), Some(capture)) = (path.points.last(), path.capture_points.last())
            else {
                continue;
            };
            hidden.push(HiddenCheck {
                endpoint: path.endpoint.clone(),
                check,
                analysis: path.analysis,
                startpoint: path.startpoint.clone(),
                data_edge: data.transition,
                capture_edge: capture.transition,
                capture_pin: capture.pin.clone(),
                arrival_ps: path.arrival,
                required_ps: path.required,
                slack_ps: path.slack,
                violated: path.slack < 0.0,
            });
        }
        Ok(hidden)
    }

    /// The register pin a report names, with the first check on the pin
    /// that is timed under `analysis`: `None` for any other pin, and for a
    /// pin none of whose checks `analysis` times.
    fn register_pin(&self, endpoint: &str, analysis: Analysis) -> Option<(VertexId, TimingType)> {
        self.registers
            .iter()
            .flat_map(|register| register.data_pins.iter().copied())
            .find(|&pin| self.pin_name(pin) == endpoint)
            .and_then(|pin| {
                let checks = &self.graph.vertices[pin.0].checks;
                let timing_type =
                    hidden_check_type(checks.iter().map(|check| check.timing_type), analysis)?;
                Some((pin, timing_type))
            })
    }

    /// Samples every table: the combinational arcs, the clock-to-output arcs
    /// and the input constraints, under both analyses.
    fn characterize(
        &self,
        grid: &Grid,
        reference: &TimingConstraints,
    ) -> Result<Tables, ModelError> {
        let mut tables = Tables::new(grid);
        let data_inputs: Vec<usize> = (0..self.inputs.len())
            .filter(|&i| Some(i) != self.clock_input)
            .collect();
        // Delay arcs: sweep each output at every load and slew, sampling
        // arrivals from each data input and from the registers.
        let launch_time = self.launch_time();
        for output in &self.outputs {
            for (li, &load) in grid.loads.iter().enumerate() {
                for (si, &slew) in grid.slews.iter().enumerate() {
                    let constraints = self.characterization(
                        reference,
                        slew,
                        slew,
                        self.loads(Some((output.name.as_str(), load))),
                    );
                    for &ai in &data_inputs {
                        let mask = self.parity[ai][output.vertex.0];
                        // A clear or preset arc from the input is stated alone
                        // where no combinational path joins the two: the
                        // tables of a combinational arc already carry the
                        // worst arrival of either edge.
                        let through = self.through_resets(ai, output.vertex);
                        if mask == 0 && through.is_empty() {
                            continue;
                        }
                        let input = &self.inputs[ai];
                        let timing = self.sample(&constraints, DataSource::Input(input.vertex))?;
                        for analysis in [Analysis::Min, Analysis::Max] {
                            if mask != 0 {
                                let arrived = |edge| {
                                    Self::arrived(
                                        timing.sampled_arrival(output.vertex, analysis, edge),
                                        analysis,
                                        edge,
                                        || format!("{} from {}", output.name, input.name),
                                    )
                                };
                                let rise = arrived(Transition::Rise)?;
                                let fall = arrived(Transition::Fall)?;
                                tables
                                    .comb_arc(analysis, &input.name, &output.name, mask)
                                    .set((si, li), [rise.time, fall.time, rise.slew, fall.slew]);
                            }
                            for (edge, launched) in &through {
                                let arrival = Self::arrived(
                                    timing.sampled_arrival(output.vertex, analysis, *edge),
                                    analysis,
                                    *edge,
                                    || {
                                        format!(
                                            "{} from {} through a reset",
                                            output.name, input.name
                                        )
                                    },
                                )?;
                                tables
                                    .reset_arc(
                                        analysis,
                                        &input.name,
                                        &output.name,
                                        *edge,
                                        sense(launched, *edge),
                                    )
                                    .set((si, li), [arrival.time, arrival.slew]);
                            }
                        }
                    }
                    if self.clock_input.is_none() {
                        continue;
                    }
                    let timing = self.sample(&constraints, DataSource::Registers)?;
                    for analysis in [Analysis::Min, Analysis::Max] {
                        let rise =
                            timing.sampled_arrival(output.vertex, analysis, Transition::Rise);
                        let fall =
                            timing.sampled_arrival(output.vertex, analysis, Transition::Fall);
                        // Reachability is a property of the graph and the
                        // clock waveform, independent of the load and slew.
                        if rise.is_none() && fall.is_none() {
                            continue;
                        }
                        let what = || format!("{} from the clock", output.name);
                        let rise = Self::arrived(rise, analysis, Transition::Rise, what)?;
                        let fall = Self::arrived(fall, analysis, Transition::Fall, what)?;
                        tables.clock_arc(analysis, &output.name).set(
                            (si, li),
                            [
                                rise.time - launch_time,
                                fall.time - launch_time,
                                rise.slew,
                                fall.slew,
                            ],
                        );
                    }
                }
            }
        }

        // Input constraints: the data input at its slew, the clock at its
        // own, swept independently.
        for &ai in &data_inputs {
            let input = &self.inputs[ai];
            let reachable: Vec<_> = self
                .registers
                .iter()
                .flat_map(|register| register.data_pins.iter().copied())
                .filter(|pin| self.parity[ai][pin.0] != 0)
                .collect();
            if reachable.is_empty() && self.drives[ai].is_empty() {
                continue;
            }
            if let Some(&pin) = reachable.iter().find(|pin| self.parity[ai][pin.0] == 3) {
                return Err(ModelError::AmbiguousPolarity {
                    input: input.name.clone(),
                    pin: self.pin_name(pin),
                });
            }
            for (si, &data_slew) in grid.slews.iter().enumerate() {
                for (ci, &clock_slew) in grid.slews.iter().enumerate() {
                    let constraints =
                        self.characterization(reference, data_slew, clock_slew, self.loads(None));
                    let timing = self.sample(&constraints, DataSource::Input(input.vertex))?;
                    // Rows are clock slew, columns data slew.
                    let at = (ci, si);
                    for &pin in &reachable {
                        let inverted = self.parity[ai][pin.0] == 2;
                        for check in &self.graph.vertices[pin.0].checks {
                            let Some(family) = Family::of(check.timing_type) else {
                                continue;
                            };
                            let analysis = family.analysis();
                            for input_edge in EDGES {
                                let pin_edge = if inverted {
                                    other(input_edge)
                                } else {
                                    input_edge
                                };
                                // A recovery or removal check constrains the
                                // edge of the reset pin that ends or begins
                                // the reset alone: its other edge states no
                                // table and has no check.
                                if family.is_reset()
                                    && constraint_table(check.arc, pin_edge).is_none()
                                {
                                    continue;
                                }
                                let arrival = Self::arrived(
                                    timing.sampled_arrival(pin, analysis, pin_edge),
                                    analysis,
                                    pin_edge,
                                    || format!("{} from {}", self.pin_name(pin), input.name),
                                )?;
                                let candidate = timing
                                    .sampled_constraint(pin, check, analysis, pin_edge, arrival)
                                    .map_err(ModelError::Analysis)?;
                                tables.tighten(&input.name, family, input_edge, at, candidate);
                            }
                        }
                    }
                    // The data pins the reset reaches through a clear or
                    // preset arc: checked for the edge of the input that
                    // asserts the reset alone, and stated as recovery and
                    // removal, as the module documentation says.
                    for &(index, mask) in &self.drives[ai] {
                        for &arc in &self.resets[index].arcs {
                            let arc = &self.reset_arcs[arc];
                            let launched: Vec<Transition> = arc
                                .launch
                                .iter()
                                .map(|&edge| if mask == 2 { other(edge) } else { edge })
                                .collect();
                            for register in &self.registers {
                                for &pin in &register.data_pins {
                                    for pin_edge in carried(arc.beyond[pin.0], arc.driven) {
                                        for check in &self.graph.vertices[pin.0].checks {
                                            if !is_data_check(check.timing_type) {
                                                continue;
                                            }
                                            let family = Family::of(check.timing_type)
                                                .expect("a data check has its family");
                                            let analysis = family.analysis();
                                            let arrival = Self::arrived(
                                                timing.sampled_arrival(pin, analysis, pin_edge),
                                                analysis,
                                                pin_edge,
                                                || {
                                                    format!(
                                                        "{} from {} through a reset",
                                                        self.pin_name(pin),
                                                        input.name
                                                    )
                                                },
                                            )?;
                                            let candidate = timing
                                                .sampled_constraint(
                                                    pin, check, analysis, pin_edge, arrival,
                                                )
                                                .map_err(ModelError::Analysis)?;
                                            for &input_edge in &launched {
                                                tables.tighten(
                                                    &input.name,
                                                    family.through_reset(),
                                                    input_edge,
                                                    at,
                                                    candidate,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(tables)
    }

    /// The edges of the input `ai` that reach `v` through the clear and
    /// preset arcs of the reset pins it drives: each edge at `v` with the
    /// edges of the input that launch it, the rising edge first.
    fn through_resets(&self, ai: usize, v: VertexId) -> Vec<(Transition, [bool; 2])> {
        let mut through: [Option<[bool; 2]>; 2] = [None, None];
        for &(index, mask) in &self.drives[ai] {
            for &arc in &self.resets[index].arcs {
                let arc = &self.reset_arcs[arc];
                for edge in carried(arc.beyond[v.0], arc.driven) {
                    let launched = through[edge_index(edge)].get_or_insert([false; 2]);
                    for &edge in &arc.launch {
                        launched[edge_index(if mask == 2 { other(edge) } else { edge })] = true;
                    }
                }
            }
        }
        EDGES
            .into_iter()
            .enumerate()
            .filter_map(|(index, edge)| through[index].map(|launched| (edge, launched)))
            .collect()
    }

    /// The time of the launch edge of the clock in its first cycle.
    fn launch_time(&self) -> f64 {
        match self.launch {
            Transition::Rise => 0.0,
            Transition::Fall => self.clock.waveform[1] - self.clock.waveform[0],
        }
    }

    /// Requires an arrival on a sampled path whose edge should be reachable.
    fn arrived(
        arrival: Option<EdgeArrival>,
        analysis: Analysis,
        edge: Transition,
        path: impl FnOnce() -> String,
    ) -> Result<EdgeArrival, ModelError> {
        arrival.ok_or_else(|| ModelError::MissingArrival {
            path: path(),
            analysis,
            edge,
        })
    }

    /// The Liberty text of the view of `analysis`, from the sampled `tables`
    /// and the loads of the reference analysis `timing`.
    fn liberty(
        &self,
        analysis: Analysis,
        tables: &Tables,
        timing: &TimingResult,
        grid: &Grid,
    ) -> String {
        let cell = &self.netlist.module;
        let delays = tables.of(analysis);
        let clock_pin = self
            .clock_input
            .map_or(String::new(), |i| self.inputs[i].name.clone());
        let mut out = String::new();
        out.push_str(&format!(
            "/* {cell}: black-box NLDM timing model of a block, {analysis} analysis, extracted \
             by chronos. Every data input drives one slew per row; an output holds its \
             reference load while another is swept. */\n"
        ));
        out.push_str(&format!("library (\"{cell}_{analysis}\") {{\n"));
        out.push_str(
            "  delay_model : \"table_lookup\";\n  time_unit : \"1ps\";\n  \
             capacitive_load_unit (1, ff);\n  voltage_unit : \"1V\";\n  \
             current_unit : \"1mA\";\n  pulling_resistance_unit (1, kohm);\n  \
             leakage_power_unit : \"1nW\";\n",
        );
        let d = self.library.delay_thresholds;
        let s = self.library.slew_thresholds;
        for (attribute, value) in [
            ("input_threshold_pct_rise", d.input_rise),
            ("input_threshold_pct_fall", d.input_fall),
            ("output_threshold_pct_rise", d.output_rise),
            ("output_threshold_pct_fall", d.output_fall),
            ("slew_lower_threshold_pct_rise", s.lower_rise),
            ("slew_upper_threshold_pct_rise", s.upper_rise),
            ("slew_lower_threshold_pct_fall", s.lower_fall),
            ("slew_upper_threshold_pct_fall", s.upper_fall),
            ("slew_derate_from_library", s.derate),
        ] {
            out.push_str(&format!("  {attribute} : {};\n", number(value)));
        }
        out.push_str(
            "  lu_table_template (delay) {\n    variable_1 : input_net_transition;\n    \
             variable_2 : total_output_net_capacitance;\n",
        );
        out.push_str(&format!("    index_1 (\"{}\");\n", axis(&grid.slews)));
        out.push_str(&format!("    index_2 (\"{}\");\n  }}\n", axis(&grid.loads)));
        out.push_str(
            "  lu_table_template (constraint) {\n    variable_1 : related_pin_transition;\n    \
             variable_2 : constrained_pin_transition;\n",
        );
        out.push_str(&format!("    index_1 (\"{}\");\n", axis(&grid.slews)));
        out.push_str(&format!("    index_2 (\"{}\");\n  }}\n", axis(&grid.slews)));
        out.push_str(&format!("  cell ({cell}) {{\n"));

        // The flip-flop group names the clock and one constrained data
        // input: what a reader needs to know the cell is sequential. A data
        // input with a setup or hold table is preferred to a reset port.
        let constrained = self
            .inputs
            .iter()
            .find(|input| {
                tables
                    .constraints
                    .get(&input.name)
                    .is_some_and(Constraints::has_data_tables)
            })
            .or_else(|| {
                self.inputs
                    .iter()
                    .find(|input| tables.constraints.contains_key(&input.name))
            });
        if let (Some(data), false) = (constrained, self.registers.is_empty()) {
            out.push_str(&format!(
                "    ff (IQ, IQN) {{\n      clocked_on : \"{clock_pin}\";\n      \
                 next_state : \"{}\";\n    }}\n",
                data.name
            ));
        }
        for input in &self.inputs {
            out.push_str(&format!(
                "    pin ({}) {{\n      direction : input;\n      capacitance : {};\n",
                input.name,
                number(timing.loads[input.net.0].cap_ff)
            ));
            if input.name == clock_pin && !self.registers.is_empty() {
                out.push_str("      clock : true;\n");
            }
            if let Some(constraint) = tables.constraints.get(&input.name) {
                for family in [
                    Family::Setup,
                    Family::Hold,
                    Family::Recovery,
                    Family::Removal,
                ] {
                    let entries = constraint.of(family);
                    if entries.iter().all(Option::is_none) {
                        continue;
                    }
                    out.push_str(&format!(
                        "      timing () {{\n        related_pin : \"{clock_pin}\";\n        \
                         timing_type : \"{}\";\n",
                        timing_name(family.timing_type(self.capture))
                    ));
                    for (name, table) in [
                        ("rise_constraint", &entries[0]),
                        ("fall_constraint", &entries[1]),
                    ] {
                        if let Some(table) = table {
                            out.push_str(&format!(
                                "        {name} (constraint) {{\n          values ({});\n        }}\n",
                                table.rows()
                            ));
                        }
                    }
                    out.push_str("      }\n");
                }
            }
            out.push_str("    }\n");
        }
        for output in &self.outputs {
            out.push_str(&format!(
                "    pin ({}) {{\n      direction : output;\n",
                output.name
            ));
            // The combinational groups in port order, then the clock, then
            // the clear and preset groups in port order.
            let mut groups: Vec<(String, Vec<(&str, &Sampled)>)> = self
                .inputs
                .iter()
                .filter_map(|input| {
                    let arc = delays
                        .comb
                        .get(&(input.name.clone(), output.name.clone()))?;
                    Some((
                        format!(
                            "        related_pin : \"{}\";\n        timing_sense : \"{}\";\n        \
                             timing_type : \"combinational\";\n",
                            input.name,
                            sense_name(arc.sense)
                        ),
                        four(&arc.delay),
                    ))
                })
                .collect();
            if let Some(arc) = delays.clock.get(&output.name) {
                groups.push((
                    format!(
                        "        related_pin : \"{clock_pin}\";\n        timing_sense : \
                         \"non_unate\";\n        timing_type : \"{}\";\n",
                        timing_name(launch_type(self.launch))
                    ),
                    four(arc),
                ));
            }
            for input in &self.inputs {
                for (timing_type, edge, names) in [
                    (
                        TimingType::Clear,
                        Transition::Fall,
                        ["cell_fall", "fall_transition"],
                    ),
                    (
                        TimingType::Preset,
                        Transition::Rise,
                        ["cell_rise", "rise_transition"],
                    ),
                ] {
                    let Some(arc) =
                        delays
                            .reset
                            .get(&(input.name.clone(), output.name.clone(), edge))
                    else {
                        continue;
                    };
                    groups.push((
                        format!(
                            "        related_pin : \"{}\";\n        timing_sense : \"{}\";\n        \
                             timing_type : \"{}\";\n",
                            input.name,
                            sense_name(arc.sense),
                            timing_name(timing_type)
                        ),
                        vec![(names[0], &arc.delay), (names[1], &arc.transition)],
                    ));
                }
            }
            for (header, tables) in &groups {
                out.push_str(&format!("      timing () {{\n{header}"));
                for (name, table) in tables {
                    out.push_str(&format!(
                        "        {name} (delay) {{\n          values ({});\n        }}\n",
                        table.rows()
                    ));
                }
                out.push_str("      }\n");
            }
            out.push_str("    }\n");
        }
        out.push_str("  }\n}\n");
        out
    }

    /// The summary of the model.
    fn summary(
        &self,
        timing: &TimingResult,
        hidden: Vec<HiddenCheck>,
        views: &[MacroView; 2],
        grid: &Grid,
    ) -> ModelSummary {
        // What the late view states of a pin, which is what both views state
        // of the structure of the cell.
        let late = views[1].library.cell(&self.netlist.module);
        let pin_of = |name: &str| late.and_then(|cell| cell.pin(name));
        let is_clock = |name: &str| {
            !self.registers.is_empty()
                && Some(name) == self.clock_input.map(|i| self.inputs[i].name.as_str())
        };
        let checks = |name: &str| -> Vec<TimingType> {
            pin_of(name)
                .into_iter()
                .flat_map(|pin| pin.timing.iter().filter_map(|arc| arc.timing_type))
                .filter(|timing_type| Family::of(*timing_type).is_some())
                .collect()
        };
        let clock_arc = |name: &str| {
            pin_of(name).is_some_and(|pin| {
                pin.timing
                    .iter()
                    .any(|arc| is_clock_to_output(arc.timing_type))
            })
        };
        // Whether the late view states an arc from the input `input` to the
        // output `output` that no register launches: a combinational arc, or
        // a clear or preset arc.
        let arc_from = |input: &str, output: &str| {
            pin_of(output).is_some_and(|pin| {
                pin.timing.iter().any(|arc| {
                    arc.related_pin.as_deref() == Some(input)
                        && !is_clock_to_output(arc.timing_type)
                })
            })
        };
        let from_input = |ai: usize, output: &Port| {
            self.parity[ai][output.vertex.0] != 0 || arc_from(&self.inputs[ai].name, &output.name)
        };
        ModelSummary {
            cell: self.netlist.module.clone(),
            clock: SummaryClock {
                name: self.clock_name.to_owned(),
                period_ps: self.clock.period,
                sources: self.clock.sources.clone(),
                propagated: self.clock.propagation == ClockPropagation::Propagated,
                capture_edge: (!self.registers.is_empty()).then_some(self.capture),
                launch_edge: (!self.registers.is_empty()).then_some(self.launch),
            },
            axes: MacroAxes {
                slews_ps: grid.slews.clone(),
                loads_ff: grid.loads.clone(),
            },
            libraries: views.each_ref().map(|view| view.library_name.clone()),
            inputs: self
                .inputs
                .iter()
                .enumerate()
                .map(|(ai, input)| InputModel {
                    name: input.name.clone(),
                    capacitance_ff: timing.loads[input.net.0].cap_ff,
                    clock: is_clock(&input.name),
                    checks: checks(&input.name),
                    combinational_outputs: self
                        .outputs
                        .iter()
                        .filter(|output| from_input(ai, output))
                        .filter(|_| Some(ai) != self.clock_input)
                        .map(|output| output.name.clone())
                        .collect(),
                })
                .collect(),
            outputs: self
                .outputs
                .iter()
                .map(|output| OutputModel {
                    name: output.name.clone(),
                    reference_load_ff: self.reference_loads[&output.name],
                    launched_by: clock_arc(&output.name).then_some(self.launch),
                    combinational_inputs: self
                        .inputs
                        .iter()
                        .enumerate()
                        .filter(|(ai, _)| from_input(*ai, output))
                        .filter(|(ai, _)| Some(*ai) != self.clock_input)
                        .map(|(_, input)| input.name.clone())
                        .collect(),
                })
                .collect(),
            hidden_checks: hidden,
        }
    }
}
/// The first of `checks`, the types of a pin's checks in graph order, that a
/// view states and [`sta`](crate::sta) times under `analysis`. STA also times
/// the non-sequential setup and hold checks, which no [`Family`] covers.
fn hidden_check_type(
    checks: impl IntoIterator<Item = TimingType>,
    analysis: Analysis,
) -> Option<TimingType> {
    checks.into_iter().find(|&timing_type| {
        Family::of(timing_type).is_some() && timed_under(timing_type, analysis)
    })
}

/// Whether a check of this type is a setup or a hold check.
fn is_data_check(timing_type: TimingType) -> bool {
    Family::of(timing_type).is_some_and(|family| !family.is_reset())
}

/// Whether a check of this type is a recovery or a removal check.
fn is_reset_check(timing_type: TimingType) -> bool {
    Family::of(timing_type).is_some_and(Family::is_reset)
}

/// Whether `timing_type` is that of a `clear` or `preset` arc.
fn is_clear_or_preset(timing_type: Option<TimingType>) -> bool {
    matches!(timing_type, Some(TimingType::Clear | TimingType::Preset))
}

/// The constraint table of the data edge `edge`.
fn constraint_table(arc: &TimingArc, edge: Transition) -> Option<&Table> {
    match edge {
        Transition::Rise => arc.rise_constraint.as_ref(),
        Transition::Fall => arc.fall_constraint.as_ref(),
    }
}

/// The two edges, the rising one first.
const EDGES: [Transition; 2] = [Transition::Rise, Transition::Fall];

/// Where `edge` comes in [`EDGES`].
fn edge_index(edge: Transition) -> usize {
    match edge {
        Transition::Rise => 0,
        Transition::Fall => 1,
    }
}

/// The edges a path carries at its end when it starts with `edge` and the
/// polarity of the paths is `mask`, as [`Block::parity`] states it.
fn carried(mask: u8, edge: Transition) -> Vec<Transition> {
    match mask {
        1 => vec![edge],
        2 => vec![other(edge)],
        3 => vec![other(edge), edge],
        _ => Vec::new(),
    }
}

/// The sense of an arc that the input edges `launched` carry to the output
/// edge `edge`.
fn sense(launched: &[bool; 2], edge: Transition) -> TimingSense {
    match (launched[0], launched[1]) {
        (true, true) => TimingSense::NonUnate,
        _ if launched[edge_index(edge)] => TimingSense::PositiveUnate,
        _ => TimingSense::NegativeUnate,
    }
}

/// One of the four kinds of input constraint a view states, each timed
/// under one analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Setup,
    Hold,
    Recovery,
    Removal,
}

impl Family {
    /// The family of a check of `timing_type`, if it is one a view states.
    fn of(timing_type: TimingType) -> Option<Self> {
        Some(match timing_type {
            TimingType::SetupRising | TimingType::SetupFalling => Self::Setup,
            TimingType::HoldRising | TimingType::HoldFalling => Self::Hold,
            TimingType::RecoveryRising | TimingType::RecoveryFalling => Self::Recovery,
            TimingType::RemovalRising | TimingType::RemovalFalling => Self::Removal,
            _ => return None,
        })
    }

    /// The analysis the family is timed under: the one
    /// [`sta`](crate::sta) times its checks under.
    fn analysis(self) -> Analysis {
        if timed_under(self.timing_type(Transition::Rise), Analysis::Max) {
            Analysis::Max
        } else {
            Analysis::Min
        }
    }

    /// Whether the family is that of a reset pin's check.
    fn is_reset(self) -> bool {
        matches!(self, Self::Recovery | Self::Removal)
    }

    /// The family a data check reached through a clear or preset arc is
    /// stated as: the reset asserts on one edge of its input alone, so the
    /// check has one edge alone, which only a recovery or removal group
    /// states.
    fn through_reset(self) -> Self {
        match self {
            Self::Setup => Self::Recovery,
            Self::Hold => Self::Removal,
            family => family,
        }
    }

    /// The `timing_type` of the family on a register capturing on `capture`.
    fn timing_type(self, capture: Transition) -> TimingType {
        match self {
            Self::Setup => setup_type(capture),
            Self::Hold => hold_type(capture),
            Self::Recovery => recovery_type(capture),
            Self::Removal => removal_type(capture),
        }
    }
}

/// The other edge.
fn other(edge: Transition) -> Transition {
    match edge {
        Transition::Rise => Transition::Fall,
        Transition::Fall => Transition::Rise,
    }
}

/// `Fall` if `fall`, else `Rise`.
fn edge_of(fall: bool) -> Transition {
    if fall {
        Transition::Fall
    } else {
        Transition::Rise
    }
}

/// Whether `timing_type` is that of a clock-to-output arc.
fn is_clock_to_output(timing_type: Option<TimingType>) -> bool {
    matches!(
        timing_type,
        Some(TimingType::RisingEdge | TimingType::FallingEdge)
    )
}

/// The `timing_type` of a timing group the model cannot state, if it is
/// one. The reset pin's groups are stated on a cell with an `ff` group alone.
fn unsupported(timing_type: Option<TimingType>, sequential: bool) -> Option<TimingType> {
    timing_type.filter(|timing_type| {
        !matches!(
            timing_type,
            TimingType::Combinational | TimingType::RisingEdge | TimingType::FallingEdge
        ) && Family::of(*timing_type).is_none()
            && !(sequential && is_clear_or_preset(Some(*timing_type)))
    })
}

/// The `timing_type` of the clock-to-output arcs: the edge the registers
/// launch on.
fn launch_type(edge: Transition) -> TimingType {
    match edge {
        Transition::Rise => TimingType::RisingEdge,
        Transition::Fall => TimingType::FallingEdge,
    }
}

/// The setup type that captures on `edge`.
fn setup_type(edge: Transition) -> TimingType {
    match edge {
        Transition::Rise => TimingType::SetupRising,
        Transition::Fall => TimingType::SetupFalling,
    }
}

/// The hold type that captures on `edge`.
fn hold_type(edge: Transition) -> TimingType {
    match edge {
        Transition::Rise => TimingType::HoldRising,
        Transition::Fall => TimingType::HoldFalling,
    }
}

/// The recovery type that captures on `edge`.
fn recovery_type(edge: Transition) -> TimingType {
    match edge {
        Transition::Rise => TimingType::RecoveryRising,
        Transition::Fall => TimingType::RecoveryFalling,
    }
}

/// The removal type that captures on `edge`.
fn removal_type(edge: Transition) -> TimingType {
    match edge {
        Transition::Rise => TimingType::RemovalRising,
        Transition::Fall => TimingType::RemovalFalling,
    }
}

/// The name of a `timing_type` as Liberty writes it.
fn timing_name(timing_type: TimingType) -> &'static str {
    match timing_type {
        TimingType::Combinational => "combinational",
        TimingType::CombinationalRise => "combinational_rise",
        TimingType::CombinationalFall => "combinational_fall",
        TimingType::ThreeStateStable => "three_state_stable",
        TimingType::ThreeStateRise => "three_state_rise",
        TimingType::ThreeStateFall => "three_state_fall",
        TimingType::ThreeStateDisable => "three_state_disable",
        TimingType::ThreeStateDisableRise => "three_state_disable_rise",
        TimingType::ThreeStateDisableFall => "three_state_disable_fall",
        TimingType::ThreeStateEnable => "three_state_enable",
        TimingType::RisingEdge => "rising_edge",
        TimingType::FallingEdge => "falling_edge",
        TimingType::SetupRising => "setup_rising",
        TimingType::SetupFalling => "setup_falling",
        TimingType::HoldRising => "hold_rising",
        TimingType::HoldFalling => "hold_falling",
        TimingType::RecoveryRising => "recovery_rising",
        TimingType::RecoveryFalling => "recovery_falling",
        TimingType::RemovalRising => "removal_rising",
        TimingType::RemovalFalling => "removal_falling",
        TimingType::NonUnate => "non_unate",
        TimingType::NonSeqSetupRising => "non_seq_setup_rising",
        TimingType::NonSeqHoldRising => "non_seq_hold_rising",
        TimingType::Clear => "clear",
        TimingType::Preset => "preset",
        TimingType::MinimumPeriod => "minimum_period",
        TimingType::MinPulseWidth => "min_pulse_width",
        TimingType::MaxClockTreePath => "max_clock_tree_path",
        TimingType::MinClockTreePath => "min_clock_tree_path",
        TimingType::NochangeHighHigh => "nochange_high_high",
        TimingType::NochangeHighLow => "nochange_high_low",
        TimingType::NochangeLowHigh => "nochange_low_high",
        TimingType::NochangeLowLow => "nochange_low_low",
    }
}

/// The name of a `timing_sense` as Liberty writes it.
fn sense_name(sense: TimingSense) -> &'static str {
    match sense {
        TimingSense::PositiveUnate => "positive_unate",
        TimingSense::NegativeUnate => "negative_unate",
        TimingSense::NonUnate => "non_unate",
    }
}

/// The name of an edge as the summary writes it.
fn edge_name(edge: Transition) -> &'static str {
    match edge {
        Transition::Rise => "rise",
        Transition::Fall => "fall",
    }
}

/// The command that stated an exception.
fn exception_command(exception: &crate::sdc::Exception) -> &'static str {
    match exception {
        crate::sdc::Exception::FalsePath(_) => "set_false_path",
        crate::sdc::Exception::MulticyclePath(_) => "set_multicycle_path",
        crate::sdc::Exception::MaxDelay(_) => "set_max_delay",
        crate::sdc::Exception::MinDelay(_) => "set_min_delay",
    }
}

/// A number as the views and the summary write it: the shortest decimal that
/// reads back as the same value.
fn number(value: f64) -> String {
    format!("{value}")
}

/// An axis as Liberty writes it.
fn axis(points: &[f64]) -> String {
    points
        .iter()
        .map(|point| number(*point))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The tables of a model, by analysis.
#[derive(Debug, Clone, PartialEq)]
struct Tables {
    min: AnalysisTables,
    max: AnalysisTables,
    /// Both views use the same constraint tables, with a rising and a
    /// falling data edge for each kind of check the block has, where an edge
    /// a check leaves out has none.
    constraints: BTreeMap<String, Constraints>,
}

impl Tables {
    fn new(grid: &Grid) -> Self {
        Self {
            min: AnalysisTables::new(grid),
            max: AnalysisTables::new(grid),
            constraints: BTreeMap::new(),
        }
    }

    fn of(&self, analysis: Analysis) -> &AnalysisTables {
        match analysis {
            Analysis::Min => &self.min,
            Analysis::Max => &self.max,
        }
    }

    fn of_mut(&mut self, analysis: Analysis) -> &mut AnalysisTables {
        match analysis {
            Analysis::Min => &mut self.min,
            Analysis::Max => &mut self.max,
        }
    }

    fn comb_arc(
        &mut self,
        analysis: Analysis,
        input: &str,
        output: &str,
        mask: u8,
    ) -> &mut DelayTables {
        let tables = self.of_mut(analysis);
        let grid = tables.grid;
        let sense = match mask {
            1 => TimingSense::PositiveUnate,
            2 => TimingSense::NegativeUnate,
            _ => TimingSense::NonUnate,
        };
        &mut tables
            .comb
            .entry((input.to_owned(), output.to_owned()))
            .or_insert_with(|| CombArc {
                input: input.to_owned(),
                output: output.to_owned(),
                sense,
                delay: DelayTables::zeros(&grid),
            })
            .delay
    }

    fn clock_arc(&mut self, analysis: Analysis, output: &str) -> &mut DelayTables {
        let tables = self.of_mut(analysis);
        let grid = tables.grid;
        tables
            .clock
            .entry(output.to_owned())
            .or_insert_with(|| DelayTables::zeros(&grid))
    }

    /// The tables of the `clear` or `preset` arc from `input` to `output`
    /// that drives the edge `edge`.
    fn reset_arc(
        &mut self,
        analysis: Analysis,
        input: &str,
        output: &str,
        edge: Transition,
        sense: TimingSense,
    ) -> &mut ResetArcTables {
        let tables = self.of_mut(analysis);
        let grid = tables.grid;
        tables
            .reset
            .entry((input.to_owned(), output.to_owned(), edge))
            .or_insert_with(|| ResetArcTables {
                sense,
                delay: Sampled::zeros(grid.0, grid.1),
                transition: Sampled::zeros(grid.0, grid.1),
            })
    }

    /// Keeps the tighter of `value` and the value at `at` in the table of
    /// `family` for the data edge `edge` of `input`.
    fn tighten(
        &mut self,
        input: &str,
        family: Family,
        edge: Transition,
        at: (usize, usize),
        value: f64,
    ) {
        let slews = self.max.grid.0;
        self.constraints
            .entry(input.to_owned())
            .or_default()
            .get_mut(family)[edge_index(edge)]
        .get_or_insert_with(|| Sampled::unfilled(slews, slews))
        .tighten(at, value);
    }
}

/// The constraint tables of one input: for each kind of check, the table of
/// each data edge that is checked.
#[derive(Debug, Clone, PartialEq, Default)]
struct Constraints {
    setup: [Option<Sampled>; 2],
    hold: [Option<Sampled>; 2],
    recovery: [Option<Sampled>; 2],
    removal: [Option<Sampled>; 2],
}

impl Constraints {
    /// The tables of `family`.
    fn of(&self, family: Family) -> &[Option<Sampled>; 2] {
        match family {
            Family::Setup => &self.setup,
            Family::Hold => &self.hold,
            Family::Recovery => &self.recovery,
            Family::Removal => &self.removal,
        }
    }

    fn get_mut(&mut self, family: Family) -> &mut [Option<Sampled>; 2] {
        match family {
            Family::Setup => &mut self.setup,
            Family::Hold => &mut self.hold,
            Family::Recovery => &mut self.recovery,
            Family::Removal => &mut self.removal,
        }
    }

    /// Whether a setup or a hold table is stated.
    fn has_data_tables(&self) -> bool {
        self.setup.iter().any(Option::is_some) || self.hold.iter().any(Option::is_some)
    }
}

/// The four tables of a delay arc that drives both edges, in the order a
/// view states them.
fn four(delay: &DelayTables) -> Vec<(&'static str, &Sampled)> {
    vec![
        ("cell_rise", &delay.cell_rise),
        ("cell_fall", &delay.cell_fall),
        ("rise_transition", &delay.rise_transition),
        ("fall_transition", &delay.fall_transition),
    ]
}

/// The tables of one analysis.
#[derive(Debug, Clone, PartialEq)]
struct AnalysisTables {
    grid: (usize, usize),
    comb: BTreeMap<(String, String), CombArc>,
    clock: BTreeMap<String, DelayTables>,
    /// The clear and preset arcs, by input, output and the edge driven.
    reset: BTreeMap<(String, String, Transition), ResetArcTables>,
}

impl AnalysisTables {
    fn new(grid: &Grid) -> Self {
        Self {
            grid: (grid.slews.len(), grid.loads.len()),
            comb: BTreeMap::new(),
            clock: BTreeMap::new(),
            reset: BTreeMap::new(),
        }
    }
}

/// The two tables of a `clear` or `preset` arc: the delay and the
/// transition of the one edge it drives.
#[derive(Debug, Clone, PartialEq)]
struct ResetArcTables {
    sense: TimingSense,
    delay: Sampled,
    transition: Sampled,
}

impl ResetArcTables {
    /// States the delay and the slew of the edge at `at`.
    fn set(&mut self, at: (usize, usize), [delay, transition]: [f64; 2]) {
        self.delay.set(at, delay);
        self.transition.set(at, transition);
    }
}

/// A combinational arc from an input to an output.
#[derive(Debug, Clone, PartialEq)]
struct CombArc {
    input: String,
    output: String,
    sense: TimingSense,
    delay: DelayTables,
}

/// The four tables of a delay arc, over the slew axis by the load axis.
#[derive(Debug, Clone, PartialEq)]
struct DelayTables {
    cell_rise: Sampled,
    cell_fall: Sampled,
    rise_transition: Sampled,
    fall_transition: Sampled,
}

impl DelayTables {
    fn zeros(grid: &(usize, usize)) -> Self {
        let zeros = || Sampled::zeros(grid.0, grid.1);
        Self {
            cell_rise: zeros(),
            cell_fall: zeros(),
            rise_transition: zeros(),
            fall_transition: zeros(),
        }
    }

    /// States the delay of the rising and of the falling edge and their
    /// slews at `at`.
    fn set(&mut self, at: (usize, usize), [rise, fall, rise_slew, fall_slew]: [f64; 4]) {
        self.cell_rise.set(at, rise);
        self.cell_fall.set(at, fall);
        self.rise_transition.set(at, rise_slew);
        self.fall_transition.set(at, fall_slew);
    }
}

/// A table sampled on a grid, row by row: `values[row * columns + column]`.
#[derive(Debug, Clone, PartialEq)]
struct Sampled {
    columns: usize,
    values: Vec<f64>,
}

impl Sampled {
    fn zeros(rows: usize, columns: usize) -> Self {
        Self {
            columns,
            values: vec![0.0; rows * columns],
        }
    }

    /// A table no sample has stated.
    fn unfilled(rows: usize, columns: usize) -> Self {
        Self {
            columns,
            values: vec![f64::NEG_INFINITY; rows * columns],
        }
    }

    fn get(&self, (row, column): (usize, usize)) -> f64 {
        self.values[row * self.columns + column]
    }

    fn set(&mut self, (row, column): (usize, usize), value: f64) {
        self.values[row * self.columns + column] = value;
    }

    /// Keeps the larger of `value` and the value at `at`.
    fn tighten(&mut self, at: (usize, usize), value: f64) {
        self.set(at, value.max(self.get(at)));
    }

    /// The `values` attribute of the table: one quoted row per point of the
    /// first axis, the points of a row separated by commas.
    fn rows(&self) -> String {
        self.values
            .chunks_exact(self.columns)
            .map(|row| {
                format!(
                    "\"{}\"",
                    row.iter()
                        .map(|value| number(*value))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(",\n           ")
    }
}

/// A JSON value, as the summary writes one.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn object() -> Self {
        Self::Object(Vec::new())
    }

    fn array(values: impl IntoIterator<Item = Json>) -> Self {
        Self::Array(values.into_iter().collect())
    }

    fn strings<S: AsRef<str>>(values: impl IntoIterator<Item = S>) -> Self {
        Self::Array(
            values
                .into_iter()
                .map(|value| Self::String(value.as_ref().to_owned()))
                .collect(),
        )
    }

    fn numbers(values: &[f64]) -> Self {
        Self::Array(values.iter().map(|value| Self::Number(*value)).collect())
    }

    fn with(mut self, key: &str, value: Self) -> Self {
        self.set(key, value);
        self
    }

    fn set(&mut self, key: &str, value: Self) {
        if let Self::Object(fields) = self {
            fields.push((key.to_owned(), value));
        }
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Self::Number(value) => out.push_str(&number(*value)),
            Self::String(value) => {
                out.push('"');
                for ch in value.chars() {
                    match ch {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        control if control.is_control() => {
                            out.push_str(&format!("\\u{:04x}", control as u32));
                        }
                        _ => out.push(ch),
                    }
                }
                out.push('"');
            }
            Self::Array(values) => {
                out.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    value.write(out);
                }
                out.push(']');
            }
            Self::Object(fields) => {
                out.push_str("{\n");
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push_str(",\n");
                    }
                    Self::String(key.clone()).write(out);
                    out.push_str(": ");
                    value.write(out);
                }
                out.push_str("\n}");
            }
        }
    }
}

impl From<bool> for Json {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for Json {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<String> for Json {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl<'s> From<&'s str> for Json {
    fn from(value: &'s str) -> Self {
        Self::String(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_check_is_the_first_a_view_states() {
        use TimingType::{
            HoldFalling, HoldRising, NonSeqHoldRising, NonSeqSetupRising, RecoveryRising,
            SetupRising,
        };
        let checks = [
            NonSeqSetupRising,
            NonSeqHoldRising,
            SetupRising,
            HoldFalling,
            RecoveryRising,
            HoldRising,
        ];
        assert_eq!(hidden_check_type(checks, Analysis::Max), Some(SetupRising));
        assert_eq!(hidden_check_type(checks, Analysis::Min), Some(HoldFalling));
        assert_eq!(
            hidden_check_type([NonSeqSetupRising, NonSeqHoldRising], Analysis::Max),
            None
        );
    }
}
