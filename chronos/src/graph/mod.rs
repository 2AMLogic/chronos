//! Timing graph: the vertices, the propagation edges and the timing checks
//! that [`build`] reads from a linked [`Netlist`], and a topological level for
//! every vertex.
//!
//! A vertex is a port bit of the module or a pin of an instance. A net bit
//! gives an edge from the terminal that drives it to each of its loads. A
//! delay arc of a cell gives an edge from its related pin to the pin it sits
//! on, and the edge carries the arc's sense and its tables. A combinational
//! arc is a delay arc, and so is the clock-to-output arc of a sequential cell,
//! `rising_edge` or `falling_edge`, and the `clear` or `preset` arc of one,
//! unless [`GraphOptions`] leaves it out. A timing group with no
//! `timing_type` is combinational, the attribute's default.
//!
//! A setup, hold, recovery or removal arc is not an edge: it propagates
//! nothing. It is kept as a [`TimingCheck`] on its pin, against the related
//! pin. The related pin of a check or of a clock-to-output arc is the clock
//! pin of a sequential cell. Timing starts at an input port and at such a
//! clock pin, and ends at an output port and at a pin with a check; an
//! `inout` port is both. Any other timing group — a three-state arc, a clock
//! period or path check — is passed over: it is neither an edge nor a check.
//!
//! The levels follow Kahn's algorithm (A. B. Kahn, "Topological sorting of
//! large networks", Communications of the ACM 5(11), 1962). A vertex that no
//! edge leads to is at level 0; any other is one level above the highest level
//! among its fan-in. [`TimingGraph::order`] lists the vertices by level and,
//! within a level, by index, so every edge leads forward in it. A cycle leaves
//! vertices unplaced: no graph is returned, and the error names the vertices
//! around a cycle. No loop is broken here, but one through the data-to-output
//! arc of a latch is not a combinational loop: the latch captures at its data
//! pin and launches from its enable, so [`LatchPins`] names the pins of each
//! latch the graph reads, and a cycle that passes through such an arc is
//! levelized with the arc left out of the ordering, for the analysis to
//! iterate over ([`crate::sta`]). A cycle through delay arcs alone, with no
//! latch arc in it, is still a [`GraphError::Loop`].
//!
//! A latch is read from its cell's `latch` group (Liberty Reference Manual
//! R-2020.09, ch. 2, "latch Group"): a cell with one group whose `enable`
//! and `data_in` each name one pin, the enable possibly inverted, and no
//! `clear`, `preset` or `enable_also`. The latch is open while the enable
//! holds, so the data pin launches through the data-to-output arc when the
//! enable rises for `enable : "E"`, and when it falls for `enable : "E'"`.
//!
//! The shape of the graph — its vertices, its edges, its checks, its levels
//! and its order — comes from the netlist and from what the cells state of
//! their pins and their timing groups, never from a table or a
//! capacitance. So one netlist linked against the libraries of several
//! corners can reuse a single [`CornerGraph`]. [`CornerGraph::rebind`] checks
//! the cells for compatibility and replaces the Liberty arc references in place.
//!
//! Nothing here panics on input. A netlist that cannot give a graph is a
//! [`GraphError`], and a library that cannot give the graph of another is a
//! [`TopologyError`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::ptr;

use crate::liberty::{Cell, Direction, Expr, Library, Pin, TimingArc, TimingSense, TimingType};
use crate::netlist::{CellInstance, InstancePin, LinkError, NetId, Netlist, Terminal};
use crate::sta::Transition;

/// Builds the timing graph of a netlist that [`link`](crate::netlist::link)
/// resolved against a library, with every delay arc the library states: what
/// [`build_with`] gives under [`GraphOptions::default`].
///
/// # Errors
///
/// Returns the errors of [`build_with`].
///
/// # Examples
///
/// ```
/// use chronos::graph::{build, EdgeKind};
/// use chronos::liberty::{parse as parse_library, Library, TimingSense};
/// use chronos::netlist::{link, parse};
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     cell (INV) {
///       pin (A) { direction : input; }
///       pin (ZN) { direction : output; timing () { related_pin : "A"; timing_sense : negative_unate; } }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
/// let graph = build(&netlist)?;
///
/// assert_eq!(graph.vertices.len(), 4);
/// assert_eq!(graph.edges.len(), 3);
/// let names: Vec<String> = graph
///     .order
///     .iter()
///     .map(|&v| netlist.name(graph.vertices[v.0].terminal))
///     .collect();
/// assert_eq!(names, ["a", "u1.A", "u1.ZN", "b"]);
/// let EdgeKind::Arc { sense, .. } = graph.edges[2].kind else {
///     panic!("the last edge is the cell's arc")
/// };
/// assert_eq!(sense, Some(TimingSense::NegativeUnate));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn build<'lib>(netlist: &Netlist<'lib>) -> Result<TimingGraph<'lib>, GraphError> {
    build_with(netlist, &GraphOptions::default())
}

/// What the graph reads of the timing groups of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphOptions {
    /// Whether the `clear` and `preset` arcs of a sequential cell are delay
    /// arcs, which an edge carries from the clear or preset pin to the pin
    /// it sits on. A `clear` arc drives a falling edge at that pin alone, a
    /// `preset` arc a rising one, and the arc's `timing_sense` says which
    /// edges of its related pin launch it, as for any other arc. The
    /// default reads them. Left out, a path through a reset or a set pin
    /// ends at the pin's recovery and removal checks, as a path through an
    /// arc the graph does not read does.
    pub clear_preset_arcs: bool,
}

impl Default for GraphOptions {
    /// The `clear` and `preset` arcs are delay arcs.
    fn default() -> Self {
        Self {
            clear_preset_arcs: true,
        }
    }
}

/// Builds the timing graph of a netlist that [`link`](crate::netlist::link)
/// resolved against a library, reading the timing groups of the library as
/// `options` says. [`build`] is this under [`GraphOptions::default`].
///
/// # Errors
///
/// Returns a [`GraphError::Loop`] when the propagation edges form a cycle, a
/// [`GraphError::NoRelatedPin`] or a [`GraphError::UnknownRelatedPin`] when a
/// delay arc or a check of an instantiated cell names no related pin, or one
/// its cell does not have.
///
/// # Examples
///
/// ```
/// use chronos::graph::{build, build_with, EdgeKind, GraphOptions};
/// use chronos::liberty::{parse as parse_library, Library, TimingType};
/// use chronos::netlist::{link, parse};
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     lu_table_template (t) {
///       variable_1 : input_net_transition;
///       index_1 ( "5.0, 50.0" );
///     }
///     cell (DFFRN) {
///       ff (IQ, IQN) { clocked_on : "CK"; next_state : "D"; clear : "RN'"; }
///       pin (CK) { direction : input; }
///       pin (D) { direction : input; }
///       pin (RN) { direction : input; }
///       pin (Q) {
///         direction : output;
///         timing () {
///           related_pin : "RN"; timing_sense : positive_unate; timing_type : clear;
///           cell_fall (t) { values ( "20.0, 35.0" ); }
///           fall_transition (t) { values ( "10.0, 20.0" ); }
///         }
///       }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (ck, d, rn, q);\n  input ck, d, rn;\n  output q;\n  DFFRN ff1 (.CK(ck), .D(d), .RN(rn), .Q(q));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
///
/// // By default the clear arc joins RN to Q, as a delay arc of the cell.
/// let graph = build(&netlist)?;
/// assert_eq!(graph.edges.len(), 5, "four net edges and the clear arc");
/// let EdgeKind::Arc { arc, .. } = graph.edges[4].kind else {
///     panic!("the last edge is the cell's arc")
/// };
/// assert_eq!(arc.timing_type, Some(TimingType::Clear));
///
/// // Told otherwise, the graph passes the arc over and has one edge less.
/// let graph = build_with(&netlist, &GraphOptions { clear_preset_arcs: false })?;
/// assert_eq!(graph.edges.len(), 4);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn build_with<'lib>(
    netlist: &Netlist<'lib>,
    options: &GraphOptions,
) -> Result<TimingGraph<'lib>, GraphError> {
    Builder::new(netlist, *options).run()
}

/// A vertex of a [`TimingGraph`]: its index among its `vertices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VertexId(pub usize);

/// An edge of a [`TimingGraph`]: its index among its `edges`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EdgeId(pub usize);

/// The timing graph of a linked netlist.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingGraph<'lib> {
    /// The vertices: first the port bits, in the order of [`Netlist::nets`],
    /// then the pins of each instance, in instance and source order.
    pub vertices: Vec<Vertex<'lib>>,
    /// The propagation edges: the net edges first, net bit by net bit and
    /// load by load, then the delay arcs, instance by instance and in the
    /// order the cell states them.
    pub edges: Vec<Edge<'lib>>,
    /// Every vertex once, by level and, within a level, by index. Every edge
    /// leads from an earlier vertex to a later one.
    pub order: Vec<VertexId>,
}

impl TimingGraph<'_> {
    /// Gives every vertex its level and lists them in [`TimingGraph::order`],
    /// or returns the vertices of a cycle among them.
    ///
    /// A vertex joins the queue when the last edge to it has left a placed
    /// vertex, and the queue is walked in nondecreasing level: that vertex sits
    /// at the highest level among the fan-in, so the level is known when the
    /// vertex joins, one above it. A vertex that no edge leads to starts at 0.
    ///
    /// A cycle is levelized again with the data-to-output arcs of latches left
    /// out, since the analysis iterates over those; a cycle that remains is
    /// combinational and is returned.
    fn levelize(&mut self) -> Option<Vec<VertexId>> {
        if let Some(cycle) = self.place(false) {
            if !self.edges.iter().any(|e| self.is_latch_arc(e)) {
                return Some(cycle);
            }
            if let Some(cycle) = self.place(true) {
                return Some(cycle);
            }
        }

        let deepest = self
            .vertices
            .iter()
            .map(|vertex| vertex.level)
            .max()
            .unwrap_or(0);
        let mut levels = vec![Vec::new(); deepest + 1];
        for (v, vertex) in self.vertices.iter().enumerate() {
            levels[vertex.level].push(VertexId(v));
        }
        self.order = levels.into_iter().flatten().collect();
        None
    }

    /// Kahn's algorithm over the fan-in edges, leaving the data-to-output
    /// arcs of latches out when `skip_latch_arcs`. Returns the vertices of a
    /// cycle where any stay unplaced.
    fn place(&mut self, skip_latch_arcs: bool) -> Option<Vec<VertexId>> {
        let mut unplaced_fanin: Vec<usize> = (0..self.vertices.len())
            .map(|v| {
                self.vertices[v]
                    .fanin
                    .iter()
                    .filter(|&&e| !(skip_latch_arcs && self.is_latch_arc(&self.edges[e.0])))
                    .count()
            })
            .collect();
        let mut queue: VecDeque<(VertexId, usize)> = unplaced_fanin
            .iter()
            .enumerate()
            .filter(|(_, &fanin)| fanin == 0)
            .map(|(v, _)| (VertexId(v), 0))
            .collect();
        let mut placed = 0;
        while let Some((v, level)) = queue.pop_front() {
            self.vertices[v.0].level = level;
            placed += 1;
            for &e in &self.vertices[v.0].fanout {
                if skip_latch_arcs && self.is_latch_arc(&self.edges[e.0]) {
                    continue;
                }
                let to = self.edges[e.0].to.0;
                unplaced_fanin[to] -= 1;
                if unplaced_fanin[to] == 0 {
                    queue.push_back((VertexId(to), level + 1));
                }
            }
        }
        (placed != self.vertices.len()).then(|| self.cycle(&unplaced_fanin, skip_latch_arcs))
    }

    /// Whether `edge` is the data-to-output arc of a latch the graph reads.
    fn is_latch_arc(&self, edge: &Edge<'_>) -> bool {
        matches!(edge.kind, EdgeKind::Arc { .. })
            && self.vertices[edge.to.0]
                .latch
                .is_some_and(|latch| latch.data == edge.from)
    }

    /// A cycle among the vertices that `pending` leaves unplaced, not
    /// following the data-to-output arcs of latches when `skip_latch_arcs`.
    ///
    /// The walk starts at the first unplaced vertex and follows fan-in edges
    /// among unplaced vertices. An unplaced vertex keeps an unplaced fan-in
    /// vertex, so the walk meets its own path; the path from there on is the
    /// cycle, backwards.
    fn cycle(&self, pending: &[usize], skip_latch_arcs: bool) -> Vec<VertexId> {
        let unplaced = |&v: &VertexId| pending[v.0] > 0;
        let mut at = vec![usize::MAX; self.vertices.len()];
        let mut path: Vec<VertexId> = Vec::new();
        let mut v = (0..self.vertices.len())
            .map(VertexId)
            .find(unplaced)
            .unwrap_or(VertexId(0));
        loop {
            if at[v.0] != usize::MAX {
                let mut cycle = path[at[v.0]..].to_vec();
                cycle.reverse();
                return turned(cycle);
            }
            at[v.0] = path.len();
            path.push(v);
            let from = self.vertices[v.0]
                .fanin
                .iter()
                .map(|&e| &self.edges[e.0])
                .filter(|edge| !(skip_latch_arcs && self.is_latch_arc(edge)))
                .map(|edge| edge.from)
                .find(unplaced);
            let Some(from) = from else { break };
            v = from;
        }
        turned(path)
    }
}

/// A port bit or an instance pin.
#[derive(Debug, Clone, PartialEq)]
pub struct Vertex<'lib> {
    /// The port bit or the pin the vertex stands for.
    pub terminal: Terminal,
    /// The direction of the port or of the pin.
    pub direction: Direction,
    /// Whether the pin is the clock of a sequential cell: the related pin of a
    /// clock-to-output arc or of a check of its cell. The enable of a latch
    /// is one. A port is never one.
    pub clock: bool,
    /// The latch of the cell this pin belongs to, on its data pin and on each
    /// output the latch's data-to-output arc sits on; `None` on any other
    /// pin, and on every pin of a cell whose latch the graph does not read.
    pub latch: Option<LatchPins>,
    /// The checks on the pin, in the order the cell states them.
    pub checks: Vec<TimingCheck<'lib>>,
    /// 0 for a vertex that no edge leads to, else one above the highest level
    /// among its fan-in.
    pub level: usize,
    /// The edges leading to the vertex, by index.
    pub fanin: Vec<EdgeId>,
    /// The edges leaving the vertex, by index.
    pub fanout: Vec<EdgeId>,
}

/// The pins of a latch the graph reads: the ones its cell's `latch` group
/// names, and the edge of the enable that opens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatchPins {
    /// The data pin, `data_in` of the `latch` group.
    pub data: VertexId,
    /// The enable pin, `enable` of the `latch` group.
    pub enable: VertexId,
    /// The edge of the enable that opens the latch: the rising edge where
    /// the latch is open while the enable is high, the falling edge where it
    /// is open while the enable is low. The other edge closes it.
    pub opens: Transition,
}

impl Vertex<'_> {
    fn new(terminal: Terminal, direction: Direction) -> Self {
        Self {
            terminal,
            direction,
            clock: false,
            latch: None,
            checks: Vec::new(),
            level: 0,
            fanin: Vec::new(),
            fanout: Vec::new(),
        }
    }

    /// Whether the vertex is a port bit, as opposed to an instance pin.
    pub fn is_port(&self) -> bool {
        matches!(self.terminal, Terminal::Port(_))
    }

    /// Whether timing starts here: at an `input` or `inout` port, or at the
    /// clock pin of a sequential cell.
    pub fn is_start_point(&self) -> bool {
        (self.is_port() && self.direction != Direction::Output) || self.clock
    }

    /// Whether timing ends here: at an `output` or `inout` port, or at a pin
    /// with a check.
    pub fn is_end_point(&self) -> bool {
        (self.is_port() && self.direction != Direction::Input) || !self.checks.is_empty()
    }
}

/// An edge a signal travels: from the driver of a net bit to one of its loads,
/// or along a delay arc of a cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge<'lib> {
    /// Where the edge starts: the driver, or the related pin of the arc.
    pub from: VertexId,
    /// Where it ends: the load, or the pin the arc sits on.
    pub to: VertexId,
    /// What makes the edge.
    pub kind: EdgeKind<'lib>,
}

/// What makes an [`Edge`].
#[derive(Debug, Clone, PartialEq)]
pub enum EdgeKind<'lib> {
    /// A net bit, from the terminal that drives it to one of its loads. It
    /// carries no arc of its own.
    Net(NetId),
    /// A delay arc of a cell, with its sense as the library states it and its
    /// tables.
    Arc {
        /// The arc's `timing_sense`.
        sense: Option<TimingSense>,
        /// The arc, whose tables give the delay and the transition.
        arc: &'lib TimingArc,
    },
}

/// A timing check kept on a pin: a setup, hold, recovery or removal arc.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingCheck<'lib> {
    /// The related pin the edge at this pin is checked against: the clock.
    pub related: VertexId,
    /// Which check it is.
    pub timing_type: TimingType,
    /// The arc, whose tables give the constraint.
    pub arc: &'lib TimingArc,
}

/// Why a linked netlist has no timing graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    /// A cycle of propagation edges.
    Loop {
        /// The vertices around a cycle, in the order a signal travels it: each
        /// drives the next, and the last drives the first. The first is the
        /// cycle's first vertex in the graph's order. A port is named for
        /// itself; a pin, `instance.pin`.
        cycle: Vec<String>,
    },
    /// A delay arc or a check with no `related_pin`.
    NoRelatedPin {
        /// The name of the cell.
        cell: String,
        /// The pin the timing group sits on.
        pin: String,
    },
    /// A delay arc or a check whose `related_pin` its cell does not have.
    UnknownRelatedPin {
        /// The name of the cell.
        cell: String,
        /// The pin the timing group sits on.
        pin: String,
        /// The related pin as the library names it.
        related_pin: String,
    },
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Loop { cycle } => {
                f.write_str("loop in the timing graph")?;
                for name in cycle.iter().chain(cycle.first()) {
                    write!(f, " -> {name}")?;
                }
                Ok(())
            }
            Self::NoRelatedPin { cell, pin } => {
                write!(f, "arc on pin {pin:?} of cell {cell:?} names no related pin")
            }
            Self::UnknownRelatedPin {
                cell,
                pin,
                related_pin,
            } => write!(
                f,
                "arc on pin {pin:?} of cell {cell:?} names related pin {related_pin:?}, which the cell does not have"
            ),
        }
    }
}

impl std::error::Error for GraphError {}

/// `cycle`, turned to start at its first vertex in the graph's order.
fn turned(mut cycle: Vec<VertexId>) -> Vec<VertexId> {
    let first = cycle
        .iter()
        .enumerate()
        .min_by_key(|&(at, &v)| (v, at))
        .map_or(0, |(at, _)| at);
    cycle.rotate_left(first);
    cycle
}

/// Validate the related pin even when the instance omits an endpoint.
fn related_pin<'a>(
    instance: &CellInstance<'_>,
    pin: &str,
    arc: &'a TimingArc,
) -> Result<&'a str, GraphError> {
    let related = match &arc.related_pin {
        Some(related) => related.as_str(),
        None => {
            return Err(GraphError::NoRelatedPin {
                cell: instance.cell.name.clone(),
                pin: pin.to_owned(),
            })
        }
    };
    if instance.cell.pin(related).is_none() {
        return Err(GraphError::UnknownRelatedPin {
            cell: instance.cell.name.clone(),
            pin: pin.to_owned(),
            related_pin: related.to_owned(),
        });
    }
    Ok(related)
}

/// Resolve the latch roles using the instance's connected pins. Internal
/// state names do not appear in the timing graph.
fn latch_pins(instance: &CellInstance<'_>, first_pin: VertexId) -> Option<LatchPins> {
    let [latch] = instance.cell.latches.as_slice() else {
        return None;
    };
    if latch.clear.is_some() || latch.preset.is_some() || latch.enable_also.is_some() {
        return None;
    }
    let (enable, inverted) = enable_pin(latch.enable.as_ref()?)?;
    let Expr::Var(data) = latch.data_in.as_ref()? else {
        return None;
    };
    Some(LatchPins {
        data: connected_pin(instance, first_pin, data)?,
        enable: connected_pin(instance, first_pin, enable)?,
        opens: if inverted {
            Transition::Fall
        } else {
            Transition::Rise
        },
    })
}

fn connected_pin(instance: &CellInstance<'_>, first_pin: VertexId, name: &str) -> Option<VertexId> {
    instance
        .pins
        .iter()
        .position(|connection| connection.pin.name == name)
        .map(|pin| VertexId(first_pin.0 + pin))
}

/// The pin an `enable` expression names, and whether it is inverted: `E`
/// opens the latch while high, `E'` or `!E` while low. `None` for any other
/// expression.
fn enable_pin(expr: &Expr) -> Option<(&str, bool)> {
    match expr {
        Expr::Var(name) => Some((name, false)),
        Expr::Not(inner) => match inner.as_ref() {
            Expr::Var(name) => Some((name, true)),
            _ => None,
        },
        _ => None,
    }
}

/// What a timing group of a cell is in the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A combinational delay arc, which an edge carries.
    Combinational,
    /// The clock-to-output arc of a sequential cell, which an edge carries.
    ClockToOutput,
    /// The `clear` or `preset` arc of a sequential cell, which an edge
    /// carries when the options read it.
    ClearPreset,
    /// A check, which stays on its pin.
    Check(TimingType),
}

impl Role {
    /// The role of a timing group with `timing_type`, or `None` for a group
    /// the graph does not read. A `clear` or `preset` arc is read when
    /// `clear_preset_arcs` says so.
    fn of(timing_type: Option<TimingType>, clear_preset_arcs: bool) -> Option<Self> {
        match timing_type {
            None
            | Some(
                TimingType::Combinational
                | TimingType::CombinationalRise
                | TimingType::CombinationalFall,
            ) => Some(Self::Combinational),
            Some(TimingType::RisingEdge | TimingType::FallingEdge) => Some(Self::ClockToOutput),
            Some(TimingType::Clear | TimingType::Preset) if clear_preset_arcs => {
                Some(Self::ClearPreset)
            }
            Some(
                timing_type @ (TimingType::SetupRising
                | TimingType::SetupFalling
                | TimingType::HoldRising
                | TimingType::HoldFalling
                | TimingType::RecoveryRising
                | TimingType::RecoveryFalling
                | TimingType::RemovalRising
                | TimingType::RemovalFalling),
            ) => Some(Self::Check(timing_type)),
            Some(_) => None,
        }
    }

    /// Whether the related pin of such an arc is the clock of a sequential
    /// cell.
    fn is_clocked(self) -> bool {
        matches!(self, Self::ClockToOutput | Self::Check(_))
    }
}

struct Builder<'net, 'lib> {
    netlist: &'net Netlist<'lib>,
    options: GraphOptions,
    /// The vertex of each port bit, by net bit. A net bit that is not a port
    /// holds the number of port bits before it, which nothing looks up: a
    /// terminal is a port exactly when a port declaration covers its net bit.
    port_vertex: Vec<VertexId>,
    /// The vertex of the first pin of each instance; a pin's vertex is this
    /// and the pin's index.
    first_pin: Vec<VertexId>,
    graph: TimingGraph<'lib>,
}

impl<'net, 'lib> Builder<'net, 'lib> {
    fn new(netlist: &'net Netlist<'lib>, options: GraphOptions) -> Self {
        Self {
            netlist,
            options,
            port_vertex: Vec::new(),
            first_pin: Vec::new(),
            graph: TimingGraph {
                vertices: Vec::new(),
                edges: Vec::new(),
                order: Vec::new(),
            },
        }
    }

    fn run(mut self) -> Result<TimingGraph<'lib>, GraphError> {
        self.add_vertices();
        self.add_net_edges();
        self.add_arcs()?;
        self.add_latches();
        if let Some(cycle) = self.graph.levelize() {
            let cycle = cycle
                .into_iter()
                .map(|v| self.netlist.name(self.graph.vertices[v.0].terminal))
                .collect();
            return Err(GraphError::Loop { cycle });
        }
        Ok(self.graph)
    }

    fn add_vertices(&mut self) {
        self.port_vertex.reserve(self.netlist.nets.len());
        for (net, bit) in self.netlist.nets.iter().enumerate() {
            self.port_vertex.push(VertexId(self.graph.vertices.len()));
            if let Some(direction) = bit.port {
                self.graph
                    .vertices
                    .push(Vertex::new(Terminal::Port(NetId(net)), direction));
            }
        }
        self.first_pin.reserve(self.netlist.instances.len());
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            self.first_pin.push(VertexId(self.graph.vertices.len()));
            for (pin, connection) in instance.pins.iter().enumerate() {
                self.graph.vertices.push(Vertex::new(
                    Terminal::Pin {
                        instance: index,
                        pin,
                    },
                    connection.pin.direction,
                ));
            }
        }
    }

    /// Adds an edge from the driver of each net bit to each of its loads. An
    /// `inout` port is both the driver and a load of its net bit, and no edge
    /// leads from it to itself.
    fn add_net_edges(&mut self) {
        for (net, bit) in self.netlist.nets.iter().enumerate() {
            let Some(driver) = bit.driver else {
                continue;
            };
            for load in &bit.loads {
                if *load == driver {
                    continue;
                }
                let kind = EdgeKind::Net(NetId(net));
                let (from, to) = (self.vertex_of(driver), self.vertex_of(*load));
                self.add_edge(from, to, kind);
            }
        }
    }

    fn add_arcs(&mut self) -> Result<(), GraphError> {
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            for pin in &instance.cell.pins {
                for arc in &pin.timing {
                    self.add_arc(index, &pin.name, arc)?;
                }
            }
        }
        Ok(())
    }

    /// Marks the data pin and the outputs of each latch the graph reads, as
    /// the [module documentation](self) states the conditions. A cell whose
    /// `latch` group fails one of them keeps its arcs as it states them: its
    /// data-to-output arc is a combinational arc, and a loop through it is a
    /// [`GraphError::Loop`].
    fn add_latches(&mut self) {
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            let Some(pins) = latch_pins(instance, self.first_pin[index]) else {
                continue;
            };
            let data_pin = pins.data;
            self.graph.vertices[data_pin.0].latch = Some(pins);
            for edge in self.graph.vertices[data_pin.0].fanout.clone() {
                let to = self.graph.edges[edge.0].to;
                if matches!(self.graph.edges[edge.0].kind, EdgeKind::Arc { .. }) {
                    self.graph.vertices[to.0].latch = Some(pins);
                }
            }
        }
    }

    /// Joins the pins of the instance at `index` along `arc`, the timing group
    /// that sits on its cell's pin `pin`, and marks the pin the arc makes a
    /// clock.
    fn add_arc(&mut self, index: usize, pin: &str, arc: &'lib TimingArc) -> Result<(), GraphError> {
        let Some(role) = Role::of(arc.timing_type, self.options.clear_preset_arcs) else {
            return Ok(());
        };
        let instance = &self.netlist.instances[index];
        let related = related_pin(instance, pin, arc)?;
        let first_pin = self.first_pin[index];
        let from = connected_pin(instance, first_pin, related);
        let to = connected_pin(instance, first_pin, pin);
        if role.is_clocked() {
            if let Some(from) = from {
                self.graph.vertices[from.0].clock = true;
            }
        }
        let (Some(from), Some(to)) = (from, to) else {
            return Ok(());
        };
        match role {
            Role::Combinational | Role::ClockToOutput | Role::ClearPreset => self.add_edge(
                from,
                to,
                EdgeKind::Arc {
                    sense: arc.timing_sense,
                    arc,
                },
            ),
            Role::Check(timing_type) => self.graph.vertices[to.0].checks.push(TimingCheck {
                related: from,
                timing_type,
                arc,
            }),
        }
        Ok(())
    }

    /// The vertex of `terminal`: a port bit has one whenever a port
    /// declaration covers its net bit, and a pin has one for its connection.
    fn vertex_of(&self, terminal: Terminal) -> VertexId {
        match terminal {
            Terminal::Port(net) => self.port_vertex[net.0],
            Terminal::Pin { instance, pin } => VertexId(self.first_pin[instance].0 + pin),
        }
    }

    fn add_edge(&mut self, from: VertexId, to: VertexId, kind: EdgeKind<'lib>) {
        let id = EdgeId(self.graph.edges.len());
        self.graph.edges.push(Edge { from, to, kind });
        self.graph.vertices[from.0].fanout.push(id);
        self.graph.vertices[to.0].fanin.push(id);
    }
}

/// One timing graph and its currently linked netlist. Each call to
/// [`rebind`](Self::rebind) replaces the library data used by the graph,
/// preserving its vertices, connectivity, levels and order.
///
/// # Examples
///
/// ```
/// use chronos::graph::{CornerGraph, EdgeKind, GraphOptions};
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
///
/// let library_src = |delay: f64| format!(r#"
///   library (demo) {{
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     lu_table_template (t) {{ variable_1 : input_net_transition; index_1 ( "5.0, 50.0" ); }}
///     cell (INV) {{
///       pin (A) {{ direction : input; capacitance : 2.0; }}
///       pin (ZN) {{ direction : output; timing () {{
///         related_pin : "A"; timing_sense : negative_unate;
///         cell_rise (t) {{ values ( "{delay}, {delay}" ); }}
///       }} }}
///     }}
///   }}
/// "#);
/// let typical = Library::from_ast(&parse_library(&library_src(22.0))?)?;
/// let slow = Library::from_ast(&parse_library(&library_src(27.5))?)?;
/// let src = "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
/// let module = &parse(src)?.modules[0];
///
/// let first = link(module, &typical)?;
/// let mut corner = CornerGraph::build(first, GraphOptions::default())?;
/// corner.rebind(link(module, &slow)?)?;
///
/// // The arc is the one the slow library states.
/// let EdgeKind::Arc { arc, .. } = &corner.graph().edges[2].kind else {
///     panic!("the last edge is the cell's arc")
/// };
/// let slow_arc = &slow.cell("INV").unwrap().pin("ZN").unwrap().timing[0];
/// assert!(std::ptr::eq(*arc, slow_arc));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct CornerGraph<'lib> {
    netlist: Netlist<'lib>,
    graph: TimingGraph<'lib>,
    options: GraphOptions,
}

impl<'lib> CornerGraph<'lib> {
    /// Builds and levelizes the graph for the first corner.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`build_with`].
    pub fn build(netlist: Netlist<'lib>, options: GraphOptions) -> Result<Self, GraphError> {
        let graph = build_with(&netlist, &options)?;
        Ok(Self {
            netlist,
            graph,
            options,
        })
    }

    /// The netlist with the current corner's cells and pin capacitances.
    pub fn netlist(&self) -> &Netlist<'lib> {
        &self.netlist
    }

    /// The shared topology with the current corner's delay and check arcs.
    pub fn graph(&self) -> &TimingGraph<'lib> {
        &self.graph
    }

    /// Binds the graph to the same module linked against another library.
    /// Each cell must agree on the names and directions of its pins, on its
    /// connected latch roles, and on the delay and check arcs read under the build
    /// options: each pin must state the same related pins, timing types and
    /// senses, as often. The order in which a library declares its pins and
    /// `timing` groups may differ; the edges and checks take the order of the
    /// new library, so the graph is the one [`build_with`] makes of
    /// `netlist`.
    ///
    /// # Errors
    ///
    /// Returns [`TopologyError::OtherNetlist`] for a different module or
    /// connection, or a [`TopologyError`] naming the incompatible cell.
    /// On error the graph still describes the previous corner.
    pub fn rebind(&mut self, netlist: Netlist<'lib>) -> Result<(), TopologyError> {
        self.rebind_with(netlist, self.options)
    }

    /// [`rebind`](Self::rebind), reading the arcs of the new library after
    /// `options`, which need not be those of the previous corner as long as
    /// the arcs read are the same.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`rebind`](Self::rebind).
    pub fn rebind_with(
        &mut self,
        netlist: Netlist<'lib>,
        options: GraphOptions,
    ) -> Result<(), TopologyError> {
        let bindings = arc_bindings(&self.netlist, &netlist, &self.options, &options)?;
        // Every graph arc came from a timing group matched above. `keys`
        // places each edge as a build from the new library would: the net
        // edges first, then the arcs by instance, cell pin and timing group.
        let mut keys = Vec::with_capacity(self.graph.edges.len());
        for edge in &mut self.graph.edges {
            keys.push(match &mut edge.kind {
                EdgeKind::Arc { arc, .. } => {
                    let binding = bindings[&ptr::from_ref(*arc)];
                    *arc = binding.arc;
                    let Terminal::Pin { instance, .. } = self.graph.vertices[edge.to.0].terminal
                    else {
                        unreachable!("a delay arc ends at an instance pin")
                    };
                    Some((instance, binding.pin, binding.group))
                }
                EdgeKind::Net(_) => None,
            });
        }
        for vertex in &mut self.graph.vertices {
            // The checks of a vertex all sit on one cell pin.
            vertex
                .checks
                .sort_by_key(|check| bindings[&ptr::from_ref(check.arc)].group);
            for check in &mut vertex.checks {
                check.arc = bindings[&ptr::from_ref(check.arc)].arc;
            }
        }
        if !keys.is_sorted() {
            self.graph.reorder_edges(&keys);
        }
        self.netlist = netlist;
        self.options = options;
        Ok(())
    }

    /// The options the arcs of the current corner were read after.
    pub fn options(&self) -> GraphOptions {
        self.options
    }
}

impl TimingGraph<'_> {
    /// Sorts the edges by `keys`, one per edge, renumbering the fan-in and
    /// fan-out lists, which are in ascending order as a build leaves them.
    fn reorder_edges<K: Ord>(&mut self, keys: &[K]) {
        let mut order: Vec<usize> = (0..self.edges.len()).collect();
        order.sort_by_key(|&edge| &keys[edge]);
        let mut renumbered = vec![EdgeId(0); order.len()];
        for (new, &old) in order.iter().enumerate() {
            renumbered[old] = EdgeId(new);
        }
        let edges: Vec<_> = order.iter().map(|&old| self.edges[old].clone()).collect();
        self.edges.clone_from_slice(&edges);
        for vertex in &mut self.vertices {
            for list in [&mut vertex.fanin, &mut vertex.fanout] {
                for edge in list.iter_mut() {
                    *edge = renumbered[edge.0];
                }
                list.sort_by_key(|edge| edge.0);
            }
        }
    }
}

/// `netlist` with its instances bound to the cells of `library`: the same
/// instances, connections and nets. Every connected pin must keep its
/// direction, which is what the drivers and loads of the nets rest on.
pub(crate) fn relink<'lib>(
    netlist: &Netlist<'_>,
    library: &'lib Library,
) -> Result<Netlist<'lib>, RelinkError> {
    let instances = netlist
        .instances
        .iter()
        .map(|instance| {
            let name = &instance.cell.name;
            let cell = library.cell(name).ok_or_else(|| {
                RelinkError::Link(Box::new(LinkError::UnknownCell {
                    cell: name.clone(),
                    span: instance.name_span,
                }))
            })?;
            let pins = instance
                .pins
                .iter()
                .map(|connection| {
                    let pin = cell
                        .pin(&connection.pin.name)
                        .filter(|pin| pin.direction == connection.pin.direction)
                        .ok_or_else(|| {
                            RelinkError::Topology(TopologyError::Pins {
                                cell: name.clone(),
                                pin: connection.pin.name.clone(),
                            })
                        })?;
                    Ok(InstancePin {
                        pin,
                        net: connection.net,
                        span: connection.span,
                    })
                })
                .collect::<Result<Vec<_>, RelinkError>>()?;
            Ok(CellInstance {
                name: instance.name.clone(),
                name_span: instance.name_span,
                cell,
                pins,
                span: instance.span,
            })
        })
        .collect::<Result<Vec<_>, RelinkError>>()?;
    Ok(Netlist {
        module: netlist.module.clone(),
        instances,
        nets: netlist.nets.clone(),
    })
}

/// Why [`relink`] could not bind a netlist to a library.
pub(crate) enum RelinkError {
    /// The library lacks a cell the netlist instantiates.
    Link(Box<LinkError>),
    /// A connected pin is missing or has another direction.
    Topology(TopologyError),
}

/// Why a netlist cannot take the topology of a [`TimingGraph`] built from
/// the same module linked against another library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopologyError {
    /// The netlist is not the module the graph was built from: it has
    /// other nets or other instances.
    OtherNetlist,
    /// A pin differs from the currently bound cell in name or direction.
    /// `pin` is the first the new cell states otherwise, or else the first
    /// it lacks.
    Pins {
        /// The name of the cell.
        cell: String,
        /// The first pin where the two cells differ.
        pin: String,
    },
    /// The cell lacks a delay arc or check present in the bound library.
    MissingArc {
        /// The name of the cell.
        cell: String,
        /// The pin the timing group sits on.
        pin: String,
        /// Where the timing group is among the pin's `timing` groups, from
        /// zero, in the currently bound library.
        arc: usize,
    },
    /// The cell adds a delay arc or check absent from the bound library.
    ExtraArc {
        /// The name of the cell.
        cell: String,
        /// The pin the timing group sits on.
        pin: String,
        /// Where the timing group is among the pin's `timing` groups, from
        /// zero, in the library of the cell.
        arc: usize,
    },
    /// A matched delay arc or check differs in its related pin,
    /// `timing_sense` or `timing_type`.
    Arc {
        /// The name of the cell.
        cell: String,
        /// The pin the timing group sits on.
        pin: String,
        /// Where the timing group is among the pin's `timing` groups, from
        /// zero, in the library of the cell.
        arc: usize,
    },
    /// The connected latch pins or opening edge differ from the bound library.
    Latch {
        /// The name of the cell.
        cell: String,
    },
}

impl fmt::Display for TopologyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherNetlist => {
                f.write_str("the netlist is not the one the graph was built from")
            }
            Self::Pins { cell, pin } => write!(
                f,
                "cell {cell:?} and the one of the library of the graph differ at pin {pin:?}, \
                 by name or by direction"
            ),
            Self::MissingArc { cell, pin, arc } => write!(
                f,
                "cell {cell:?} states no delay arc or check {arc} on pin {pin:?}, which the \
                 library of the graph states"
            ),
            Self::ExtraArc { cell, pin, arc } => write!(
                f,
                "cell {cell:?} states a delay arc or check {arc} on pin {pin:?}, which the \
                 library of the graph does not"
            ),
            Self::Arc { cell, pin, arc } => write!(
                f,
                "the delay arc or check {arc} on pin {pin:?} of cell {cell:?} differs from the \
                 one the library of the graph states: in its related pin, its timing sense or \
                 its timing type"
            ),
            Self::Latch { cell } => write!(
                f,
                "the latch roles of cell {cell:?} differ from those the library of the graph \
                 states"
            ),
        }
    }
}

impl std::error::Error for TopologyError {}

/// Each instantiated cell type contributes its arc bindings once, even if
/// many instances use the same timing table. Addresses identify individual
/// timing groups, including groups with identical roles and different tables.
type ArcBindings<'lib> = HashMap<*const TimingArc, Binding<'lib>>;

/// The timing group of the new library matched to one of the old.
#[derive(Debug, Clone, Copy)]
struct Binding<'lib> {
    arc: &'lib TimingArc,
    /// Where its pin is among the pins of its cell.
    pin: usize,
    /// Where it is among the `timing` groups of its pin.
    group: usize,
}

fn arc_bindings<'lib>(
    reference: &Netlist<'_>,
    netlist: &Netlist<'lib>,
    before_options: &GraphOptions,
    options: &GraphOptions,
) -> Result<ArcBindings<'lib>, TopologyError> {
    if reference.module != netlist.module || reference.instances.len() != netlist.instances.len() {
        return Err(TopologyError::OtherNetlist);
    }
    let mut bindings = HashMap::new();
    let mut checked = HashSet::new();
    for (before, instance) in reference.instances.iter().zip(&netlist.instances) {
        if before.name != instance.name
            || before.cell.name != instance.cell.name
            || before.pins.len() != instance.pins.len()
            || before
                .pins
                .iter()
                .zip(&instance.pins)
                .any(|(p, q)| p.pin.name != q.pin.name || p.net != q.net)
        {
            return Err(TopologyError::OtherNetlist);
        }
        // Connections vary even among instances of a single cell type.
        // Compare vertex offsets relative to the same first pin.
        if latch_pins(before, VertexId(0)) != latch_pins(instance, VertexId(0)) {
            return Err(TopologyError::Latch {
                cell: instance.cell.name.clone(),
            });
        }
        if before_options.clear_preset_arcs != options.clear_preset_arcs {
            let enabled = if options.clear_preset_arcs {
                instance
            } else {
                before
            };
            check_disconnected_resets(enabled, options.clear_preset_arcs)?;
        }
        if checked.insert((ptr::from_ref(before.cell), ptr::from_ref(instance.cell))) {
            match_cell(
                before.cell,
                instance.cell,
                before_options.clear_preset_arcs && options.clear_preset_arcs,
                &mut bindings,
            )?;
        }
    }
    // Pin directions determine drivers and loads. Check the cells first so
    // that a direction change is reported at the pin responsible.
    if reference.nets.len() != netlist.nets.len()
        || reference.nets.iter().zip(&netlist.nets).any(|(a, b)| {
            a.name != b.name || a.port != b.port || a.driver != b.driver || a.loads != b.loads
        })
    {
        return Err(TopologyError::OtherNetlist);
    }
    Ok(bindings)
}

/// When the option differs, only the enabled corner can contribute a
/// clear or preset edge. Once every instance passes this check, both
/// libraries can omit those groups from the shared arc bindings.
fn check_disconnected_resets(
    instance: &CellInstance<'_>,
    added: bool,
) -> Result<(), TopologyError> {
    for pin in &instance.cell.pins {
        for (arc, group) in pin.timing.iter().enumerate() {
            if !matches!(
                group.timing_type,
                Some(TimingType::Clear | TimingType::Preset)
            ) {
                continue;
            }
            if let Ok(name) = related_pin(instance, &pin.name, group) {
                if connected_pin(instance, VertexId(0), name).is_none()
                    || connected_pin(instance, VertexId(0), &pin.name).is_none()
                {
                    continue;
                }
            }
            let cell = instance.cell.name.clone();
            let pin = pin.name.clone();
            return Err(if added {
                TopologyError::ExtraArc { cell, pin, arc }
            } else {
                TopologyError::MissingArc { cell, pin, arc }
            });
        }
    }
    Ok(())
}

fn match_cell<'lib>(
    before: &Cell,
    cell: &'lib Cell,
    clear_preset_arcs: bool,
    bindings: &mut ArcBindings<'lib>,
) -> Result<(), TopologyError> {
    let differs = cell
        .pins
        .iter()
        .find(|pin| {
            before
                .pin(&pin.name)
                .is_none_or(|other| other.direction != pin.direction)
        })
        .or_else(|| before.pins.iter().find(|pin| cell.pin(&pin.name).is_none()));
    if let Some(pin) = differs {
        return Err(TopologyError::Pins {
            cell: cell.name.clone(),
            pin: pin.name.clone(),
        });
    }
    for (at, pin) in cell.pins.iter().enumerate() {
        let Some(other) = before.pin(&pin.name) else {
            continue;
        };
        let mut unmatched: Vec<_> = read_arcs(other, clear_preset_arcs).collect();
        let mut extra = None;
        for (group, arc) in read_arcs(pin, clear_preset_arcs) {
            // Arcs of one identity pair up in the order they are stated.
            match unmatched.iter().position(|(_, a)| same_arc(a, arc)) {
                Some(found) => {
                    let (_, a) = unmatched.remove(found);
                    let binding = Binding {
                        arc,
                        pin: at,
                        group,
                    };
                    bindings.insert(ptr::from_ref(a), binding);
                }
                None => extra = extra.or(Some(group)),
            }
        }
        let (cell, pin) = (cell.name.clone(), pin.name.clone());
        match (unmatched.first(), extra) {
            (Some(_), Some(arc)) => return Err(TopologyError::Arc { cell, pin, arc }),
            (Some(&(arc, _)), None) => return Err(TopologyError::MissingArc { cell, pin, arc }),
            (None, Some(arc)) => return Err(TopologyError::ExtraArc { cell, pin, arc }),
            (None, None) => {}
        }
    }
    Ok(())
}

/// The timing groups of `pin` the graph reads under `clear_preset_arcs`,
/// each with its place among the pin's `timing` groups.
fn read_arcs<'a>(
    pin: &'a Pin,
    clear_preset_arcs: bool,
) -> impl Iterator<Item = (usize, &'a TimingArc)> + 'a {
    pin.timing
        .iter()
        .enumerate()
        .filter(move |(_, arc)| Role::of(arc.timing_type, clear_preset_arcs).is_some())
}

/// Whether two timing groups are the same arc in two libraries: whether
/// they state the same related pin, `timing_sense` and `timing_type`.
fn same_arc(a: &TimingArc, b: &TimingArc) -> bool {
    a.related_pin == b.related_pin
        && a.timing_sense == b.timing_sense
        && a.timing_type == b.timing_type
}

#[cfg(test)]
mod tests {
    use super::{
        build, build_with, CornerGraph, EdgeKind, GraphOptions, Role, TimingType, TopologyError,
        VertexId,
    };
    use crate::liberty::{parse as parse_library, Library, Table, TimingSense};
    use crate::netlist::{link, parse, Terminal};

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn each_timing_type_has_its_role() {
        use TimingType::*;
        for clear_preset_arcs in [true, false] {
            for combinational in [Combinational, CombinationalRise, CombinationalFall] {
                assert_eq!(
                    Role::of(Some(combinational), clear_preset_arcs),
                    Some(Role::Combinational)
                );
            }
            assert_eq!(Role::of(None, clear_preset_arcs), Some(Role::Combinational));
            for clock_to_output in [RisingEdge, FallingEdge] {
                assert_eq!(
                    Role::of(Some(clock_to_output), clear_preset_arcs),
                    Some(Role::ClockToOutput)
                );
            }
            for check in [
                SetupRising,
                SetupFalling,
                HoldRising,
                HoldFalling,
                RecoveryRising,
                RecoveryFalling,
                RemovalRising,
                RemovalFalling,
            ] {
                assert_eq!(
                    Role::of(Some(check), clear_preset_arcs),
                    Some(Role::Check(check))
                );
            }
            for passed in [
                ThreeStateStable,
                ThreeStateRise,
                ThreeStateFall,
                ThreeStateDisable,
                ThreeStateDisableRise,
                ThreeStateDisableFall,
                NonUnate,
                MinimumPeriod,
                MaxClockTreePath,
                MinClockTreePath,
                NochangeHighHigh,
                NochangeHighLow,
                NochangeLowHigh,
                NochangeLowLow,
            ] {
                assert_eq!(Role::of(Some(passed), clear_preset_arcs), None);
            }
        }
        // A clear or preset arc is a delay arc of its own kind, or nothing.
        for arc in [Clear, Preset] {
            assert_eq!(Role::of(Some(arc), true), Some(Role::ClearPreset));
            assert_eq!(Role::of(Some(arc), false), None);
        }
    }

    #[test]
    fn only_clock_arcs_and_checks_have_a_clock() {
        assert!(Role::ClockToOutput.is_clocked());
        assert!(Role::Check(TimingType::SetupRising).is_clocked());
        assert!(!Role::Combinational.is_clocked());
        assert!(!Role::ClearPreset.is_clocked());
    }

    /// A flop with a `clear` or a `preset` arc of `timing_type` and `sense`
    /// from `RN` to `Q`, stating every table.
    fn with_arc(timing_type: &str, sense: &str) -> String {
        format!(
            "library (demo) {{\n    time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\n    current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n    lu_table_template (t) {{\n      variable_1 : input_net_transition;\n      index_1 ( \"5.0, 50.0\" );\n    }}\n    cell (DFFRN) {{\n      ff (IQ, IQN) {{ clocked_on : \"CK\"; next_state : \"D\"; clear : \"RN'\"; }}\n      pin (CK) {{ direction : input; }}\n      pin (D) {{ direction : input; }}\n      pin (RN) {{ direction : input; }}\n      pin (Q) {{\n        direction : output;\n        timing () {{\n          related_pin : \"RN\"; timing_sense : {sense}; timing_type : {timing_type};\n          cell_rise (t) {{ values ( \"20.0, 35.0\" ); }}\n          cell_fall (t) {{ values ( \"20.0, 35.0\" ); }}\n          rise_transition (t) {{ values ( \"10.0, 20.0\" ); }}\n          fall_transition (t) {{ values ( \"10.0, 20.0\" ); }}\n        }}\n      }}\n    }}\n  }}\n"
        )
    }

    const NETLIST: &str = "module top (ck, d, rn, q);\n  input ck, d, rn;\n  output q;\n  DFFRN ff1 (.CK(ck), .D(d), .RN(rn), .Q(q));\nendmodule\n";

    #[test]
    fn clear_option_only_affects_connected_arcs() -> R<()> {
        let on = GraphOptions {
            clear_preset_arcs: true,
        };
        let off = GraphOptions {
            clear_preset_arcs: false,
        };
        for kind in ["clear", "preset"] {
            let library = Library::from_ast(&parse_library(&with_arc(kind, "positive_unate"))?)?;
            for connection in [".RN(rn), ", ", .Q(q)"] {
                let source = NETLIST.replace(connection, "");
                assert_ne!(source, NETLIST);
                let design = parse(&source)?;
                let module = &design.modules[0];
                let mut graph = CornerGraph::build(link(module, &library)?, on)?;
                for options in [off, on] {
                    graph.rebind_with(link(module, &library)?, options)?;
                    assert_eq!(graph.graph(), &build_with(graph.netlist(), &options)?);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_clear_or_preset_arc_is_an_edge_unless_the_options_leave_it_out() -> R<()> {
        for (timing_type, sense) in [
            ("clear", "positive_unate"),
            ("preset", "positive_unate"),
            ("clear", "negative_unate"),
        ] {
            let library = Library::from_ast(&parse_library(&with_arc(timing_type, sense))?)?;
            let netlist = link(&parse(NETLIST)?.modules[0], &library)?;

            let graph = build(&netlist)?;
            // Four net edges, then the arc from RN to Q with its sense.
            let vertex_of = |pin: usize| {
                graph
                    .vertices
                    .iter()
                    .position(|v| v.terminal == Terminal::Pin { instance: 0, pin })
                    .unwrap()
            };
            let (from, to) = (VertexId(vertex_of(2)), VertexId(vertex_of(3)));
            assert_eq!(graph.edges.len(), 5);
            let EdgeKind::Arc { sense: stated, arc } = &graph.edges[4].kind else {
                panic!("the last edge is the cell's arc")
            };
            assert_eq!((graph.edges[4].from, graph.edges[4].to), (from, to));
            assert_eq!(*stated, TimingSense::from_name(sense));
            assert_eq!(arc.timing_type, TimingType::from_name(timing_type));
            assert!(!graph.vertices[from.0].clock, "the clear pin is no clock");

            let graph = build_with(
                &netlist,
                &GraphOptions {
                    clear_preset_arcs: false,
                },
            )?;
            assert_eq!(graph.edges.len(), 4, "{timing_type} left out");
            assert!(graph
                .edges
                .iter()
                .all(|edge| matches!(edge.kind, EdgeKind::Net(_))));
        }
        Ok(())
    }

    /// `with_arc` with the clear arc's tables and the capacitance of `D`
    /// scaled by `scale`.
    fn scaled(scale: f64) -> String {
        with_arc("clear", "positive_unate")
            .replace(
                "pin (D) { direction : input; }",
                &format!(
                    "pin (D) {{ direction : input; capacitance : {:.3}; }}",
                    2.0 * scale
                ),
            )
            .replace(
                "20.0, 35.0",
                &format!("{:.3}, {:.3}", 20.0 * scale, 35.0 * scale),
            )
    }

    #[test]
    fn a_rebound_graph_shares_the_topology_and_reads_the_other_library() -> R<()> {
        let first = Library::from_ast(&parse_library(&with_arc("clear", "positive_unate"))?)?;
        let second = Library::from_ast(&parse_library(&scaled(1.25))?)?;
        let module = &parse(NETLIST)?.modules[0];
        let mut corner = CornerGraph::build(link(module, &first)?, GraphOptions::default())?;
        let vertices = corner.graph().vertices.as_ptr();
        let edges = corner.graph().edges.as_ptr();
        let order = corner.graph().order.as_ptr();

        let netlist = link(module, &second)?;
        let standalone = build(&netlist)?;
        corner.rebind(netlist)?;
        let graph = corner.graph();
        assert_eq!(graph.vertices.as_ptr(), vertices);
        assert_eq!(graph.edges.as_ptr(), edges);
        assert_eq!(graph.order.as_ptr(), order);
        assert_eq!(graph, &standalone);
        let EdgeKind::Arc { arc, .. } = &graph.edges[4].kind else {
            panic!("the last edge is the cell's arc")
        };
        let Table::One { table, .. } = arc.cell_fall.as_ref().expect("a cell_fall table") else {
            panic!("the template has one axis")
        };
        assert_eq!(table.eval(5.0), 25.0);
        // The pin capacitance the analysis reads is the second library's.
        assert_eq!(
            corner.netlist().instances[0].pins[1].pin.capacitance,
            Some(2.5)
        );
        Ok(())
    }

    #[test]
    fn another_netlist_is_refused_before_its_cells() -> R<()> {
        let library = Library::from_ast(&parse_library(&with_arc("clear", "positive_unate"))?)?;
        let reference_netlist = link(&parse(NETLIST)?.modules[0], &library)?;
        let mut graph = CornerGraph::build(reference_netlist, GraphOptions::default())?;
        for src in [
            "module top (ck, d, rn, q);\n  input ck, d, rn;\n  output q;\n  DFFRN ff1 (.CK(ck), .D(rn), .RN(d), .Q(q));\nendmodule\n",
            "module other (ck, d, rn, q);\n  input ck, d, rn;\n  output q;\n  DFFRN ff1 (.CK(ck), .D(d), .RN(rn), .Q(q));\nendmodule\n",
        ] {
            let netlist = link(&parse(src)?.modules[0], &library)?;
            assert_eq!(
                graph.rebind(netlist),
                Err(TopologyError::OtherNetlist)
            );
        }
        Ok(())
    }

    #[test]
    fn a_cell_with_other_pins_is_refused_by_the_first_pin_that_differs() -> R<()> {
        let library = Library::from_ast(&parse_library(&with_arc("clear", "positive_unate"))?)?;
        let module = &parse(NETLIST)?.modules[0];
        let src = with_arc("clear", "positive_unate");
        // An extra pin and a pin with another direction.
        for (src, pin) in [
            (
                src.replace(
                    "      pin (RN) { direction : input; }",
                    "      pin (RN) { direction : input; }\n      pin (X) { direction : input; }",
                ),
                "X",
            ),
            (
                src.replace("direction : output;", "direction : inout;"),
                "Q",
            ),
        ] {
            let mut graph = CornerGraph::build(link(module, &library)?, GraphOptions::default())?;
            let other = Library::from_ast(&parse_library(&src)?)?;
            let netlist = link(module, &other)?;
            assert_eq!(
                graph.rebind(netlist),
                Err(TopologyError::Pins {
                    cell: "DFFRN".to_owned(),
                    pin: pin.to_owned(),
                }),
                "{src}"
            );
        }
        Ok(())
    }

    #[test]
    fn declaration_order_may_differ_and_the_graph_takes_the_new_one() -> R<()> {
        // A second delay arc on Q, from D, beside the clear arc from RN.
        let second = "        timing () {\n          related_pin : \"D\"; timing_sense : negative_unate;\n          cell_rise (t) { values ( \"21.0, 36.0\" ); }\n        }\n";
        let src = with_arc("clear", "positive_unate");
        let first = src.replace(&clear_group(), &format!("{}{second}", clear_group()));
        let reordered = src
            .replace(&clear_group(), &format!("{second}{}", clear_group()))
            .replace(
                "      pin (D) { direction : input; }\n      pin (RN) { direction : input; }",
                "      pin (RN) { direction : input; }\n      pin (D) { direction : input; }",
            );
        let first = Library::from_ast(&parse_library(&first)?)?;
        let reordered = Library::from_ast(&parse_library(&reordered)?)?;
        let module = &parse(NETLIST)?.modules[0];

        let mut graph = CornerGraph::build(link(module, &first)?, GraphOptions::default())?;
        for library in [&reordered, &first] {
            let netlist = link(module, library)?;
            let standalone = build(&netlist)?;
            graph.rebind(netlist)?;
            assert_eq!(graph.graph(), &standalone);
        }
        Ok(())
    }

    /// The timing group of the clear arc of `with_arc`.
    fn clear_group() -> String {
        "        timing () {\n          related_pin : \"RN\"; timing_sense : positive_unate; timing_type : clear;\n          cell_rise (t) { values ( \"20.0, 35.0\" ); }\n          cell_fall (t) { values ( \"20.0, 35.0\" ); }\n          rise_transition (t) { values ( \"10.0, 20.0\" ); }\n          fall_transition (t) { values ( \"10.0, 20.0\" ); }\n        }\n".to_owned()
    }

    #[test]
    fn the_arcs_the_graph_reads_must_agree_in_number_order_and_identity() -> R<()> {
        let src = with_arc("clear", "positive_unate");
        let library = Library::from_ast(&parse_library(&src)?)?;
        let module = &parse(NETLIST)?.modules[0];
        let options = GraphOptions::default();
        let missing_arc = |arc: usize| TopologyError::MissingArc {
            cell: "DFFRN".to_owned(),
            pin: "Q".to_owned(),
            arc,
        };
        let extra_arc = |arc: usize| TopologyError::ExtraArc {
            cell: "DFFRN".to_owned(),
            pin: "Q".to_owned(),
            arc,
        };
        let other_arc = |arc: usize| TopologyError::Arc {
            cell: "DFFRN".to_owned(),
            pin: "Q".to_owned(),
            arc,
        };
        let extra = "        timing () {\n          related_pin : \"D\"; timing_sense : negative_unate;\n          cell_rise (t) { values ( \"20.0, 35.0\" ); }\n          cell_fall (t) { values ( \"20.0, 35.0\" ); }\n          rise_transition (t) { values ( \"10.0, 20.0\" ); }\n          fall_transition (t) { values ( \"10.0, 20.0\" ); }\n        }\n";
        for (src, expected) in [
            // No clear arc at all.
            (src.replace(&clear_group(), ""), missing_arc(0)),
            // A combinational arc after it, at the place the first library
            // states none.
            (
                src.replace(&clear_group(), &format!("{}{extra}", clear_group())),
                extra_arc(1),
            ),
            // Another sense, another type, another related pin.
            (
                src.replace(
                    "positive_unate; timing_type : clear",
                    "negative_unate; timing_type : clear",
                ),
                other_arc(0),
            ),
            (
                src.replace("timing_type : clear", "timing_type : preset"),
                other_arc(0),
            ),
            (
                src.replace(
                    "related_pin : \"RN\"; timing_sense",
                    "related_pin : \"D\"; timing_sense",
                ),
                other_arc(0),
            ),
        ] {
            let mut graph = CornerGraph::build(link(module, &library)?, options)?;
            let other = Library::from_ast(&parse_library(&src)?)?;
            let netlist = link(module, &other)?;
            assert_eq!(graph.rebind(netlist), Err(expected), "{src}");
            // A rejected binding leaves the graph usable at the previous corner.
            assert_eq!(graph.graph(), &build(graph.netlist())?);
            graph.rebind(link(module, &library)?)?;
        }
        Ok(())
    }

    #[test]
    fn groups_the_graph_does_not_read_are_not_compared() -> R<()> {
        let src = with_arc("clear", "positive_unate");
        let library = Library::from_ast(&parse_library(&src)?)?;
        let module = &parse(NETLIST)?.modules[0];
        let reference_netlist = link(module, &library)?;
        // A group the graph passes over is stated by the other library alone.
        let passed = "        timing () {\n          related_pin : \"CK\"; timing_type : minimum_period;\n        }\n";
        let other = Library::from_ast(&parse_library(
            &src.replace(&clear_group(), &format!("{passed}{}", clear_group())),
        )?)?;
        let netlist = link(module, &other)?;
        let options = GraphOptions::default();
        let mut graph = CornerGraph::build(reference_netlist, options)?;
        graph.rebind(netlist)?;
        let EdgeKind::Arc { arc, .. } = &graph.graph().edges[4].kind else {
            panic!("expected the clear arc")
        };
        assert!(std::ptr::eq(
            *arc,
            &other.cell("DFFRN").unwrap().pin("Q").unwrap().timing[1]
        ));

        // A disabled clear arc can be absent altogether from the next library.
        let off = GraphOptions {
            clear_preset_arcs: false,
        };
        let mut graph = CornerGraph::build(link(module, &library)?, off)?;
        let bare = Library::from_ast(&parse_library(&src.replace(&clear_group(), ""))?)?;
        graph.rebind(link(module, &bare)?)?;
        assert_eq!(graph.graph().edges.len(), 4);
        Ok(())
    }

    /// A library of a transparent latch `DLATCH`: the data pin launches
    /// `Q` through its data-to-output arc, which the graph reads as a latch
    /// arc when the cell has exactly one `latch` group of the form it reads.
    fn latch_library(latch_groups: &str) -> String {
        format!(
            "library (demo) {{\n    time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\n    current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n    lu_table_template (t) {{\n      variable_1 : input_net_transition;\n      index_1 ( \"5.0, 50.0\" );\n    }}\n    cell (DLATCH) {{\n{latch_groups}      pin (E) {{ direction : input; }}\n      pin (D) {{ direction : input; }}\n      pin (Q) {{\n        direction : output;\n        timing () {{\n          related_pin : \"D\"; timing_sense : non_unate;\n          cell_rise (t) {{ values ( \"20.0, 35.0\" ); }}\n          cell_fall (t) {{ values ( \"20.0, 35.0\" ); }}\n          rise_transition (t) {{ values ( \"10.0, 20.0\" ); }}\n          fall_transition (t) {{ values ( \"10.0, 20.0\" ); }}\n        }}\n      }}\n    }}\n  }}\n"
        )
    }

    const LATCH_NETLIST: &str = "module top (e, d, q);\n  input e, d;\n  output q;\n  DLATCH l1 (.E(e), .D(d), .Q(q));\nendmodule\n";

    #[test]
    fn latch_roles_must_agree_independently_of_state_names() -> R<()> {
        let one = "      latch (IQ, IQN) { enable : \"E\"; data_in : \"D\"; }\n";
        let library = Library::from_ast(&parse_library(&latch_library(one))?)?;
        let module = &parse(LATCH_NETLIST)?.modules[0];
        let reference_netlist = link(module, &library)?;
        let mut graph = CornerGraph::build(reference_netlist, GraphOptions::default())?;
        assert!(graph
            .graph()
            .vertices
            .iter()
            .any(|vertex| vertex.latch.is_some()));

        let renamed = Library::from_ast(&parse_library(&latch_library(&one.replace("IQ", "ST")))?)?;
        graph.rebind(link(module, &renamed)?)?;
        assert_eq!(graph.graph(), &build(graph.netlist())?);

        let inverted = Library::from_ast(&parse_library(&latch_library(
            &one.replace("\"E\"", "\"!E\""),
        ))?)?;
        assert!(matches!(
            graph.rebind(link(module, &inverted)?),
            Err(TopologyError::Latch { .. })
        ));

        // Two `latch` groups are none the graph reads: the data-to-output
        // arc is a combinational arc, and the latch pins differ.
        let two = Library::from_ast(&parse_library(&latch_library(&format!("{one}{one}")))?)?;
        let netlist = link(module, &two)?;
        assert_eq!(
            graph.rebind(netlist),
            Err(TopologyError::Latch {
                cell: "DLATCH".to_owned()
            })
        );
        Ok(())
    }
}
