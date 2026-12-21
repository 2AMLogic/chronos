//! Static timing analysis of a combinational netlist: what [`analyze`]
//! computes from a linked [`Netlist`], the [`TimingGraph`] that
//! [`build`](crate::graph::build) made of it, and a [`TimingConstraints`].
//!
//! # The model
//!
//! A net bit is one lumped capacitance: the capacitance of the pins that load
//! it, the wire capacitance stated for it, and the pin load of an output port
//! it reaches. Its fanout is its number of load terminals, an output port
//! included. A net delays nothing: the edge from the driver of a net bit to one
//! of its loads passes the arrival and the slew on unchanged.
//!
//! Timing starts at an input port with an [`InputConstraint`]. A delay arc
//! reads its delay and its output transition from its tables, at the
//! transition on its related pin and the capacitance of the net that the pin
//! it sits on drives. Which input edges give which output edge follows the
//! arc's `timing_sense`; an arc that states none is read as `non_unate`.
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
//! An output port with an [`OutputConstraint`] is an endpoint. Its required
//! time is the external delay taken from time zero of its clock under `Min`
//! (`-delay`), and from one period under `Max` (`period - delay`). The
//! slack of a path is its arrival less its required time under `Min` and the
//! reverse under `Max`, so that a negative slack fails under both.
//!
//! Sequential timing is not analyzed: a clock pin, a clock-to-output arc or a
//! timing check is a [`StaError::Sequential`].
//!
//! Nothing here panics on input. What cannot be analyzed is a [`StaError`].

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::graph::{build, EdgeId, EdgeKind, TimingGraph, VertexId};
use crate::liberty::{Direction, Pin, Table, TimingArc, TimingSense, TimingType, Variable};
use crate::netlist::{NetId, Netlist, Terminal};

/// Analyzes the combinational timing of the netlist that `graph` was built
/// from, under `constraints`.
///
/// The result holds the worst path to every output port that is constrained
/// and that a constrained input port reaches, under both analyses.
///
/// # Errors
///
/// Returns a [`StaError::ForeignGraph`] when a vertex, an edge or an order
/// entry of `graph` does not fit `netlist` or the graph; a
/// [`StaError::Sequential`] when the netlist has a clock pin, a
/// clock-to-output arc or a timing check; a [`StaError::NoEdges`] or a
/// [`StaError::NonFinite`] when a constraint states no usable number; a
/// [`StaError::UnknownInputPort`], a [`StaError::UnknownOutputPort`], a
/// [`StaError::UnknownNet`] or a [`StaError::UnknownClock`] when a constraint
/// names what the design does not have; and a [`StaError::MissingTable`] when
/// a path needs a table an arc does not state.
///
/// # Examples
///
/// ```
/// use chronos::graph::build;
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::sta::{
///     analyze, Analysis, Clock, ClockPropagation, InputConstraint, OutputConstraint,
///     TimingConstraints, Transition,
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
    Analyzer {
        netlist,
        graph,
        constraints,
        driven: Vec::new(),
        caps: Vec::new(),
        fanout: Vec::new(),
        arrivals: Vec::new(),
    }
    .run()
}

/// The timing constraints of a design, stated programmatically and
/// independently of any SDC reader. Every time is in picoseconds and every
/// capacitance in femtofarads; a port or a net is named as the Verilog writes
/// it.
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
    /// falling edge for a clock with a 50 % duty cycle.
    pub waveform: Vec<f64>,
    /// How the clock reaches the pins it is defined on. It does not change a
    /// combinational analysis, which has no clocked pin to arrive at.
    pub propagation: ClockPropagation,
}

/// How a clock reaches the pins it is defined on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockPropagation {
    /// An ideal clock: every pin sees the waveform as stated.
    Ideal,
    /// A propagated clock: the waveform travels through the clock network.
    Propagated,
}

/// What constrains an input port: when its signal arrives and how fast it
/// switches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputConstraint {
    /// The earliest arrival of either edge in ps: the `-min` input delay.
    pub arrival_min: f64,
    /// The latest arrival of either edge in ps: the `-max` input delay.
    pub arrival_max: f64,
    /// The transition of the rising edge in ps.
    pub transition_rise: f64,
    /// The transition of the falling edge in ps.
    pub transition_fall: f64,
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
    /// The worst path to each output port that a constrained input reaches,
    /// under each analysis: by port name, the earliest paths before the latest
    /// ones. Empty when no constrained input reaches a constrained output.
    pub paths: Vec<Path>,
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

/// The worst path to one output port under one analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// The analysis the path was timed with.
    pub analysis: Analysis,
    /// The input port the path starts at.
    pub startpoint: String,
    /// The output port the path ends at.
    pub endpoint: String,
    /// The name of the clock the endpoint is checked against.
    pub clock: String,
    /// The arrival time at the endpoint in ps.
    pub arrival: f64,
    /// The required time at the endpoint in ps.
    pub required: f64,
    /// The slack in ps; negative when the check fails.
    pub slack: f64,
    /// The external delay of the endpoint in ps, as this analysis reads it.
    pub output_delay: f64,
    /// The pins from the startpoint to the endpoint.
    pub points: Vec<PathPoint>,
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
    /// The delay in ps of the arc that produced the edge: zero at the
    /// startpoint and at a pin that only receives a net.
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
    /// A pin that needs sequential timing: a clock pin, or a pin with a
    /// timing check.
    Sequential {
        /// The port, or `instance.pin`.
        pin: String,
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
    /// A path needs a table an arc does not state.
    MissingTable {
        /// The name of the cell.
        cell: String,
        /// The pin the arc sits on, as `instance.pin`.
        pin: String,
        /// The related pin of the arc, as the library names it.
        related_pin: String,
        /// The missing table: `cell_rise`, `cell_fall`, `rise_transition` or
        /// `fall_transition`.
        table: &'static str,
    },
}

impl fmt::Display for StaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignGraph => f.write_str("the timing graph does not describe the netlist"),
            Self::Sequential { pin } => {
                write!(f, "{pin} needs sequential timing, which is not analyzed")
            }
            Self::NoEdges { clock } => write!(f, "clock {clock:?} states no edges"),
            Self::NonFinite { what } => write!(f, "{what} is not a finite number"),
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
            Self::MissingTable {
                cell,
                pin,
                related_pin,
                table,
            } => write!(
                f,
                "the arc from {related_pin:?} to {pin:?} of cell {cell:?} has no {table} table"
            ),
        }
    }
}

impl std::error::Error for StaError {}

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
}

/// How an arrival reached a vertex.
#[derive(Debug, Clone, Copy)]
struct Via {
    /// The edge of the graph the arrival came along.
    edge: EdgeId,
    /// The edge at the vertex the edge starts from.
    from: Transition,
    /// The delay the edge added: zero for a net.
    delay: f64,
}

/// What an input port launches: the arrival by analysis, the slew by edge.
#[derive(Debug, Clone, Copy)]
struct Start {
    arrival: [f64; 2],
    slew: [f64; 2],
}

/// An output port that is checked, and the clock edges its required time
/// counts from.
struct Endpoint<'a> {
    port: &'a str,
    constraint: &'a OutputConstraint,
    vertex: VertexId,
    /// The time zero of its clock under `Min`, and one period after it under
    /// `Max`.
    capture: [f64; 2],
}

struct Analyzer<'a, 'lib> {
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    constraints: &'a TimingConstraints,
    /// The net bit each vertex drives, if it is the driver of one.
    driven: Vec<Option<NetId>>,
    /// The lumped capacitance in fF of each net bit.
    caps: Vec<f64>,
    /// The load terminals of each net bit.
    fanout: Vec<u32>,
    /// For each analysis, the arrival at every vertex on each edge.
    arrivals: Vec<Vec<[Option<Arrival>; 2]>>,
}

impl<'a, 'lib> Analyzer<'a, 'lib> {
    fn run(mut self) -> Result<TimingResult, StaError> {
        self.check_graph()?;
        self.check_combinational()?;
        self.check_numbers()?;
        let starts = self.starts()?;
        let endpoints = self.endpoints()?;
        let wire = self.wire()?;
        self.find_driven();
        self.find_loads(&wire);
        let sweeps = ANALYSES.map(|analysis| self.sweep(analysis, &starts));
        self.arrivals = sweeps.into_iter().collect::<Result<Vec<_>, StaError>>()?;
        let paths = endpoints
            .iter()
            .flat_map(|endpoint| {
                ANALYSES
                    .iter()
                    .filter_map(|&analysis| self.path(endpoint, analysis))
            })
            .collect();
        Ok(TimingResult { paths })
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

    /// Checks that the graph has no clock pin and no timing check: the two
    /// marks a sequential cell leaves on it.
    fn check_combinational(&self) -> Result<(), StaError> {
        self.graph
            .vertices
            .iter()
            .enumerate()
            .find(|(_, vertex)| vertex.clock || !vertex.checks.is_empty())
            .map_or(Ok(()), |(v, _)| {
                Err(StaError::Sequential {
                    pin: self.netlist.name(self.graph.vertices[v].terminal),
                })
            })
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

    /// What each vertex launches, at the vertices of the constrained input
    /// ports.
    fn starts(&self) -> Result<Vec<Option<Start>>, StaError> {
        let mut starts = vec![None; self.graph.vertices.len()];
        for (name, input) in &self.constraints.inputs {
            let Some((vertex, _)) = self
                .port(name)
                .filter(|(_, direction)| *direction != Direction::Output)
            else {
                return Err(StaError::UnknownInputPort { port: name.clone() });
            };
            starts[vertex.0] = Some(Start {
                arrival: [input.arrival_min, input.arrival_max],
                slew: [input.transition_rise, input.transition_fall],
            });
        }
        Ok(starts)
    }

    /// The constrained output ports, in name order.
    fn endpoints(&self) -> Result<Vec<Endpoint<'a>>, StaError> {
        let mut endpoints = Vec::new();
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
            endpoints.push(Endpoint {
                port: name.as_str(),
                constraint,
                vertex,
                capture: [0.0, clock.period],
            });
        }
        Ok(endpoints)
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

    /// Finds the lumped capacitance and the fanout of every net bit.
    fn find_loads(&mut self, wire: &[f64]) {
        let netlist = self.netlist;
        let outputs = &self.constraints.outputs;
        for (bit, wire) in netlist.nets.iter().zip(wire) {
            let mut cap = *wire;
            let mut fanout = 0;
            let mut seen = HashSet::new();
            for &load in &bit.loads {
                if bit.loads.len() > 1 && !seen.insert(load) {
                    continue;
                }
                fanout += 1;
                cap += match load {
                    Terminal::Pin { instance, pin } => {
                        pin_cap(netlist.instances[instance].pins[pin].pin)
                    }
                    Terminal::Port(net) => outputs
                        .get(&netlist.nets[net.0].name)
                        .map_or(0.0, |output| output.pin_load),
                };
            }
            self.caps.push(cap);
            self.fanout.push(fanout);
        }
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
                    [Transition::Rise, Transition::Fall].map(|edge| {
                        Some(Arrival {
                            time: start.arrival[analysis.index()],
                            slew: start.slew[edge.index()],
                            via: None,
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
                            EdgeKind::Net(_) if from == to => {
                                on(to).map(|source| (source, source.slew, 0.0))
                            }
                            EdgeKind::Arc { sense, arc }
                                if propagates(*sense, arc.timing_type, from, to) =>
                            {
                                match on(from) {
                                    Some(source) => {
                                        let delay =
                                            eval(self.table(v, arc, to, false)?, source.slew, load);
                                        let slew =
                                            eval(self.table(v, arc, to, true)?, source.slew, load);
                                        Some((source, slew, delay))
                                    }
                                    None => None,
                                }
                            }
                            _ => None,
                        };
                        let Some((source, slew, delay)) = carried else {
                            continue;
                        };
                        offer(
                            &mut arrivals[v.0][to.index()],
                            analysis,
                            source.time + delay,
                            slew,
                            Via {
                                edge: e,
                                from,
                                delay,
                            },
                        );
                    }
                }
            }
        }
        Ok(arrivals)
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
        table.as_ref().ok_or_else(|| StaError::MissingTable {
            cell: match self.graph.vertices[v.0].terminal {
                Terminal::Pin { instance, .. } => {
                    self.netlist.instances[instance].cell.name.clone()
                }
                Terminal::Port(_) => String::new(),
            },
            pin: self.netlist.name(self.graph.vertices[v.0].terminal),
            related_pin: arc.related_pin.clone().unwrap_or_default(),
            table: name,
        })
    }

    /// The worst path to `endpoint` under `analysis`, or `None` when no
    /// constrained input port reaches it.
    fn path(&self, endpoint: &Endpoint<'_>, analysis: Analysis) -> Option<Path> {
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
            Analysis::Min => endpoint.constraint.delay_min,
            Analysis::Max => endpoint.constraint.delay_max,
        };
        let required = endpoint.capture[analysis.index()] - output_delay;
        let mut points = Vec::new();
        let mut at = (endpoint.vertex, edge, arrival);
        loop {
            points.push(self.point(at));
            let Some(via) = at.2.via else {
                break;
            };
            let from = self.graph.edges[via.edge.0].from;
            at = (from, via.from, arrivals[from.0][via.from.index()]?);
        }
        points.reverse();
        Some(Path {
            analysis,
            startpoint: points[0].pin.clone(),
            endpoint: endpoint.port.to_owned(),
            clock: endpoint.constraint.clock.clone(),
            arrival: arrival.time,
            required,
            slack: analysis.slack(arrival.time, required),
            output_delay,
            points,
        })
    }

    /// The point of a path at `v`, which it reaches with `edge` by `arrival`.
    fn point(&self, (v, edge, arrival): (VertexId, Transition, Arrival)) -> PathPoint {
        let net = self.driven[v.0];
        PathPoint {
            pin: pin_name(self.netlist, self.graph.vertices[v.0].terminal),
            transition: edge,
            arrival: arrival.time,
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
fn offer(slot: &mut Option<Arrival>, analysis: Analysis, time: f64, slew: f64, via: Via) {
    match slot {
        None => {
            *slot = Some(Arrival {
                time,
                slew,
                via: Some(via),
            })
        }
        Some(kept) => {
            if !analysis.is_worse(kept.time, time) {
                kept.time = time;
                kept.via = Some(via);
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
        _ => true,
    };
    let sensed = match sense {
        Some(TimingSense::PositiveUnate) => from == to,
        Some(TimingSense::NegativeUnate) => from != to,
        Some(TimingSense::NonUnate) | None => true,
    };
    launched && sensed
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
    fn a_sequential_element_is_refused() -> R<()> {
        let cells = r#"
  cell (DFF) {
    pin (CK) { direction : input; capacitance : 1.5; }
    pin (D) {
      direction : input;
      timing () { related_pin : "CK"; timing_type : setup_rising; }
    }
    pin (Q) {
      direction : output;
      timing () { related_pin : "CK"; timing_type : rising_edge; timing_sense : non_unate; }
    }
  }
"#;
        let library = library(cells)?;
        let src = "module top (ck, d, q);\n  input ck, d;\n  output q;\n  DFF ff1 (.CK(ck), .D(d), .Q(q));\nendmodule\n";
        let (netlist, graph) = design(src, &library)?;
        let error = analyze(&netlist, &graph, &TimingConstraints::default())
            .expect_err("a flip-flop needs sequential timing");
        assert_eq!(
            error,
            StaError::Sequential {
                pin: "ff1.CK".to_owned()
            }
        );
        assert_eq!(
            error.to_string(),
            "ff1.CK needs sequential timing, which is not analyzed"
        );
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
}
