//! Timing graph: the vertices, the propagation edges and the timing checks
//! that [`build`] reads from a linked [`Netlist`], and a topological level for
//! every vertex.
//!
//! A vertex is a port bit of the module or a pin of an instance. A net bit
//! gives an edge from the terminal that drives it to each of its loads. A
//! delay arc of a cell gives an edge from its related pin to the pin it sits
//! on, and the edge carries the arc's sense and its tables. A combinational
//! arc is a delay arc, and so is the clock-to-output arc of a sequential cell,
//! `rising_edge` or `falling_edge`. A timing group with no `timing_type` is
//! combinational, the attribute's default.
//!
//! A setup, hold, recovery or removal arc is not an edge: it propagates
//! nothing. It is kept as a [`TimingCheck`] on its pin, against the related
//! pin. The related pin of a check or of a clock-to-output arc is the clock
//! pin of a sequential cell. Timing starts at an input port and at such a
//! clock pin, and ends at an output port and at a pin with a check; an
//! `inout` port is both. Any other timing group — a three-state, clear or
//! preset arc, a clock period or path check — is passed over: it is neither
//! an edge nor a check.
//!
//! The levels follow Kahn's algorithm (A. B. Kahn, "Topological sorting of
//! large networks", Communications of the ACM 5(11), 1962). A vertex that no
//! edge leads to is at level 0; any other is one level above the highest level
//! among its fan-in. [`TimingGraph::order`] lists the vertices by level and,
//! within a level, by index, so every edge leads forward in it. A cycle leaves
//! vertices unplaced: no graph is returned, and the error names the vertices
//! around a cycle. No loop is broken here.
//!
//! Nothing here panics on input. A netlist that cannot give a graph is a
//! [`GraphError`].

use std::collections::VecDeque;
use std::fmt;

use crate::liberty::{Direction, TimingArc, TimingSense, TimingType};
use crate::netlist::{NetId, Netlist, Terminal};

/// Builds the timing graph of a netlist that [`link`](crate::netlist::link)
/// resolved against a library.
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
    Builder::new(netlist).run()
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
    fn levelize(&mut self) -> Option<Vec<VertexId>> {
        let count = self.vertices.len();
        let mut unplaced_fanin: Vec<usize> = self
            .vertices
            .iter()
            .map(|vertex| vertex.fanin.len())
            .collect();
        let mut queue: VecDeque<(VertexId, usize)> = (0..count)
            .filter(|&v| unplaced_fanin[v] == 0)
            .map(|v| (VertexId(v), 0))
            .collect();
        let mut placed = 0;
        while let Some((v, level)) = queue.pop_front() {
            self.vertices[v.0].level = level;
            placed += 1;
            for &e in &self.vertices[v.0].fanout {
                let to = self.edges[e.0].to.0;
                unplaced_fanin[to] -= 1;
                if unplaced_fanin[to] == 0 {
                    queue.push_back((VertexId(to), level + 1));
                }
            }
        }
        if placed != count {
            return Some(self.cycle(&unplaced_fanin));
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

    /// A cycle among the vertices that `pending` leaves unplaced.
    ///
    /// The walk starts at the first unplaced vertex and follows fan-in edges
    /// among unplaced vertices. An unplaced vertex keeps an unplaced fan-in
    /// vertex, so the walk meets its own path; the path from there on is the
    /// cycle, backwards.
    fn cycle(&self, pending: &[usize]) -> Vec<VertexId> {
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
                .map(|&e| self.edges[e.0].from)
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
    /// clock-to-output arc or of a check of its cell. A port is never one.
    pub clock: bool,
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

impl Vertex<'_> {
    fn new(terminal: Terminal, direction: Direction) -> Self {
        Self {
            terminal,
            direction,
            clock: false,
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

/// What a timing group of a cell is in the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A combinational delay arc, which an edge carries.
    Combinational,
    /// The clock-to-output arc of a sequential cell, which an edge carries.
    ClockToOutput,
    /// A check, which stays on its pin.
    Check(TimingType),
}

impl Role {
    /// The role of a timing group with `timing_type`, or `None` for a group
    /// the graph does not read.
    fn of(timing_type: Option<TimingType>) -> Option<Self> {
        match timing_type {
            None
            | Some(
                TimingType::Combinational
                | TimingType::CombinationalRise
                | TimingType::CombinationalFall,
            ) => Some(Self::Combinational),
            Some(TimingType::RisingEdge | TimingType::FallingEdge) => Some(Self::ClockToOutput),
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
    fn new(netlist: &'net Netlist<'lib>) -> Self {
        Self {
            netlist,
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

    /// Joins the pins of the instance at `index` along `arc`, the timing group
    /// that sits on its cell's pin `pin`, and marks the pin the arc makes a
    /// clock.
    fn add_arc(&mut self, index: usize, pin: &str, arc: &'lib TimingArc) -> Result<(), GraphError> {
        let Some(role) = Role::of(arc.timing_type) else {
            return Ok(());
        };
        let instance = &self.netlist.instances[index];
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
        let first_pin = self.first_pin[index];
        let connected = |name: &str| {
            instance
                .pins
                .iter()
                .position(|connection| connection.pin.name == name)
                .map(|pin| VertexId(first_pin.0 + pin))
        };
        let from = connected(related);
        let to = connected(pin);
        if role.is_clocked() {
            if let Some(from) = from {
                self.graph.vertices[from.0].clock = true;
            }
        }
        let (Some(from), Some(to)) = (from, to) else {
            return Ok(());
        };
        match role {
            Role::Combinational | Role::ClockToOutput => self.add_edge(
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

#[cfg(test)]
mod tests {
    use super::{Role, TimingType};

    #[test]
    fn each_timing_type_has_its_role() {
        use TimingType::*;
        for combinational in [Combinational, CombinationalRise, CombinationalFall] {
            assert_eq!(Role::of(Some(combinational)), Some(Role::Combinational));
        }
        assert_eq!(Role::of(None), Some(Role::Combinational));
        for clock_to_output in [RisingEdge, FallingEdge] {
            assert_eq!(Role::of(Some(clock_to_output)), Some(Role::ClockToOutput));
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
            assert_eq!(Role::of(Some(check)), Some(Role::Check(check)));
        }
        for passed in [
            ThreeStateStable,
            ThreeStateRise,
            ThreeStateFall,
            ThreeStateDisable,
            ThreeStateDisableRise,
            ThreeStateDisableFall,
            NonUnate,
            Clear,
            Preset,
            MinimumPeriod,
            MaxClockTreePath,
            MinClockTreePath,
            NochangeHighHigh,
            NochangeHighLow,
            NochangeLowHigh,
            NochangeLowLow,
        ] {
            assert_eq!(Role::of(Some(passed)), None);
        }
    }

    #[test]
    fn only_clock_arcs_and_checks_have_a_clock() {
        assert!(Role::ClockToOutput.is_clocked());
        assert!(Role::Check(TimingType::SetupRising).is_clocked());
        assert!(!Role::Combinational.is_clocked());
    }
}
