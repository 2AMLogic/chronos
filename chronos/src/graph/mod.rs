//! Timing graph: the vertices, the propagation edges and the timing checks
//! that [`build`] reads from a linked [`Netlist`], and a topological level for
//! every vertex.
//!
//! A vertex is a port bit of the module or a pin of an instance. A net bit
//! gives an edge from the terminal that drives it to each of its loads. Net
//! bits that continuous assignments join share one driver
//! ([`Netlist::aliases`](crate::netlist::Netlist::aliases)), so an edge leads
//! from it to the loads of every name; a pin tied to a constant, or left open,
//! has a vertex and no edge, and keeps the checks on it. A delay arc of a cell
//! gives an edge from its related pin to the pin it sits on, and the edge
//! carries the arc's sense and its tables. A combinational
//! arc is a delay arc, and so is the clock-to-output arc of a sequential cell,
//! `rising_edge` or `falling_edge`, and the `clear` or `preset` arc of one,
//! unless [`GraphOptions`] leaves it out. A timing group with no
//! `timing_type` is combinational, the attribute's default.
//!
//! A setup, hold, recovery or removal arc is not an edge: it propagates
//! nothing. It is kept as a [`TimingCheck`] on its pin, against the related
//! pin. A sequential check or a clock-to-output arc makes its related pin
//! a clock pin and a timing startpoint. A non-sequential check
//! (`non_seq_setup_rising` or `non_seq_hold_rising`) checks against the
//! rising edge of a clock reaching its related pin, without making it a
//! startpoint. Timing also starts at input ports and ends at output ports
//! and pins with checks. An `inout` port is both.
//!
//! A `three_state_enable` or `three_state_disable` delay arc connects the
//! enable pin to the output. Its sense selects the input edges that can
//! produce either output edge. A net with several drivers is refused by
//! [`crate::netlist::link`], including one with two tri-state drivers.
//!
//! Other three-state groups, `max_clock_tree_path`, `min_clock_tree_path`
//! and the `nochange_*` checks are passed over. The analysis reads
//! `min_pulse_width` and `minimum_period` groups from the cell itself
//! ([`crate::sta`]).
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
//! Arcs that the constraints disable ([`DisabledTiming`], `set_disable_timing`
//! in SDC) are left out before the graph is levelized ([`build_without`]), so
//! a cycle that such an arc closes is no loop. A vertex whose transition
//! still reaches the loads of a disabled pin is levelized before them where
//! that closes no cycle.
//!
//! Nothing here panics on input. A netlist that cannot give a graph is a
//! [`GraphError`], and a library that cannot give the graph of another is a
//! [`TopologyError`].

mod case;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::ptr;

pub use case::CaseConflict;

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
    build_without(netlist, options, &[])
}

/// [`build_with`], leaving out what `disabled` names: each edge and each
/// check that one of its entries selects, as [`DisabledTiming`] states. An
/// entry that selects nothing in `netlist` leaves the graph as it is.
///
/// # Errors
///
/// Returns the errors of [`build_with`]. A cycle through an edge that is left
/// out is no [`GraphError::Loop`].
pub fn build_without<'lib>(
    netlist: &Netlist<'lib>,
    options: &GraphOptions,
    disabled: &[DisabledTiming],
) -> Result<TimingGraph<'lib>, GraphError> {
    build_with_case(netlist, options, disabled, &[])
}

/// [`build_without`], with the port bits and pins that `case` fixes to a logic
/// value, as `set_case_analysis` does; a later entry for a terminal replaces an
/// earlier one.
///
/// These values, and the constants of the netlist, which the other functions
/// here read too, propagate forward over the nets and through the `function`
/// of each output pin. A terminal with a value ([`Vertex::constant`]) has no
/// edge to or from it, and no check is timed against it; the checks on it
/// stay, though no arrival meets them. On an
/// instance with such a pin, a delay arc or a check whose `when` condition is
/// false is left out, as is one without a condition beside one whose condition
/// is true; a combinational arc keeps the sense that the output's `function`
/// still has from its related pin, and is left out where that function no
/// longer depends on the pin or has the sense opposite to the arc's.
///
/// # Errors
///
/// Returns the errors of [`build_with`].
pub fn build_with_case<'lib>(
    netlist: &Netlist<'lib>,
    options: &GraphOptions,
    disabled: &[DisabledTiming],
    case: &[(Terminal, bool)],
) -> Result<TimingGraph<'lib>, GraphError> {
    let values = case::Values::propagate(netlist, case);
    let mut graph = Builder::new(netlist, *options, disabled, values).build()?;
    if let Some(cycle) = graph.levelize() {
        let cycle = cycle
            .into_iter()
            .map(|v| netlist.name(graph.vertices[v.0].terminal))
            .collect();
        return Err(GraphError::Loop { cycle });
    }
    Ok(graph)
}

/// Connectivity for generated-clock master discovery. A case value can block
/// the master's insertion delay path while the clock still derives its
/// waveform from that master.
pub(crate) fn build_unlevelized<'lib>(
    netlist: &Netlist<'lib>,
    options: &GraphOptions,
    disabled: &[DisabledTiming],
) -> Result<TimingGraph<'lib>, GraphError> {
    Builder::new(netlist, *options, disabled, case::Values::default()).build()
}

/// Timing that a graph leaves out, as `set_disable_timing` selects it. The
/// objects are named by their place in the netlist.
///
/// Only the timing is left out: a pin still loads the net it is on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DisabledTiming {
    /// Every delay arc of an instance, by its index in
    /// [`Netlist::instances`]. Its timing checks stay.
    Instance(usize),
    /// Every delay arc and every timing check of one instance from its cell's
    /// pin `from` to its pin `to`. The arc of a check leads from the related
    /// pin, the clock, to the checked pin.
    Arc {
        /// The instance, by its index in [`Netlist::instances`].
        instance: usize,
        /// The related pin of the arc.
        from: String,
        /// The pin the arc sits on.
        to: String,
    },
    /// Everything that leaves a port bit or an instance pin: the net edges it
    /// drives, the delay arcs it is the related pin of and the checks that
    /// are timed against it. What leads to it stays, so a checked data pin
    /// keeps its check and an output port its path, as in OpenSTA 3.1.0.
    Terminal(Terminal),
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
    /// The edges that [`DisabledTiming`] left out: what tells a clock that
    /// was cut off on purpose from one that never reached a pin.
    pub(crate) removed: Vec<Edge<'lib>>,
    /// Delay arcs as the library states them, for those between two terminals
    /// with no value that the constants removed or narrowed. No path crosses
    /// them, but delay calculation still merges the transition each one gives,
    /// as in OpenSTA 3.1.0. [`Vertex::slew_arcs`] indexes them.
    pub(crate) slew_edges: Vec<Edge<'lib>>,
    /// The case values that differ from what the logic before them gives.
    pub case_conflicts: Vec<CaseConflict>,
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
        // A disabled pin is placed before the loads its transition reaches,
        // unless that would close the cycle that disabling it cut.
        if let Some(cycle) = self.order_vertices() {
            // A cycle with only timing predecessors survives every slew cut.
            if !cycle.iter().any(|v| {
                let vertex = &self.vertices[v.0];
                vertex.slew_from.is_some() || !vertex.slew_arcs.is_empty()
            }) {
                return Some(cycle);
            }
            self.drop_cyclic_slews();
            if let Some(cycle) = self.order_vertices() {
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

    /// Forgets each [`Vertex::slew_from`] and each of the
    /// [`Vertex::slew_arcs`] that would close a cycle: one whose driver the
    /// load already leads to, along the edges other than the data-to-output
    /// arcs of latches and the transitions kept so far. Every other load still
    /// receives the transition.
    fn drop_cyclic_slews(&mut self) {
        let mut kept = vec![Vec::new(); self.vertices.len()];
        for v in 0..self.vertices.len() {
            if let Some(from) = self.vertices[v].slew_from {
                if self.leads_to(VertexId(v), from, &kept) {
                    self.vertices[v].slew_from = None;
                } else {
                    kept[from.0].push(VertexId(v));
                }
            }
            let mut arcs = std::mem::take(&mut self.vertices[v].slew_arcs);
            arcs.retain(|&arc| {
                let from = self.slew_edges[arc].from;
                let cyclic = self.leads_to(VertexId(v), from, &kept);
                if !cyclic {
                    kept[from.0].push(VertexId(v));
                }
                !cyclic
            });
            self.vertices[v].slew_arcs = arcs;
        }
    }

    /// Whether `start` leads to `goal` along the edges other than latch arcs
    /// and along `kept`.
    fn leads_to(&self, start: VertexId, goal: VertexId, kept: &[Vec<VertexId>]) -> bool {
        let mut seen = vec![false; self.vertices.len()];
        let mut pending = vec![start];
        while let Some(at) = pending.pop() {
            if at == goal {
                return true;
            }
            if std::mem::replace(&mut seen[at.0], true) {
                continue;
            }
            let fanout = self.vertices[at.0]
                .fanout
                .iter()
                .map(|&e| &self.edges[e.0])
                .filter(|edge| self.latch_arc(edge).is_none())
                .map(|edge| edge.to);
            pending.extend(fanout.chain(kept[at.0].iter().copied()));
        }
        false
    }

    /// Places the vertices, leaving the latch arcs out if a cycle needs it.
    fn order_vertices(&mut self) -> Option<Vec<VertexId>> {
        let cycle = self.place(false)?;
        if !self.edges.iter().any(|edge| self.latch_arc(edge).is_some()) {
            return Some(cycle);
        }
        self.place(true)
    }

    /// All predecessors counted for levelization, including a disabled pin
    /// whose electrical transition the receiver still needs.
    fn predecessors(
        &self,
        v: VertexId,
        skip_latch_arcs: bool,
    ) -> impl Iterator<Item = VertexId> + '_ {
        let vertex = &self.vertices[v.0];
        vertex
            .fanin
            .iter()
            .map(|&e| &self.edges[e.0])
            .filter(move |edge| !(skip_latch_arcs && self.latch_arc(edge).is_some()))
            .map(|edge| edge.from)
            .chain(vertex.slew_from)
            .chain(vertex.slew_arcs.iter().map(|&e| self.slew_edges[e].from))
    }

    /// Kahn's algorithm over the fan-in edges, leaving the data-to-output
    /// arcs of latches out when `skip_latch_arcs`. Returns the vertices of a
    /// cycle where any stay unplaced.
    fn place(&mut self, skip_latch_arcs: bool) -> Option<Vec<VertexId>> {
        // The loads that wait for a transition that no edge carries.
        let mut waiting = vec![Vec::new(); self.vertices.len()];
        for (v, vertex) in self.vertices.iter().enumerate() {
            if let Some(from) = vertex.slew_from {
                waiting[from.0].push(v);
            }
            for &arc in &vertex.slew_arcs {
                waiting[self.slew_edges[arc].from.0].push(v);
            }
        }
        let mut unplaced_fanin: Vec<usize> = (0..self.vertices.len())
            .map(|v| self.predecessors(VertexId(v), skip_latch_arcs).count())
            .collect();
        let mut queue: VecDeque<(VertexId, usize)> = unplaced_fanin
            .iter()
            .enumerate()
            .filter(|(_, &fanin)| fanin == 0)
            .map(|(v, _)| (VertexId(v), 0))
            .collect();
        while let Some((v, level)) = queue.pop_front() {
            self.vertices[v.0].level = level;
            let fanout = self.vertices[v.0]
                .fanout
                .iter()
                .map(|&e| &self.edges[e.0])
                .filter(|edge| !(skip_latch_arcs && self.latch_arc(edge).is_some()))
                .map(|edge| edge.to.0);
            for to in fanout.chain(waiting[v.0].iter().copied()) {
                unplaced_fanin[to] -= 1;
                if unplaced_fanin[to] == 0 {
                    queue.push_back((VertexId(to), level + 1));
                }
            }
        }
        self.cycle(&unplaced_fanin, skip_latch_arcs)
    }

    /// The latch whose data-to-output arc `edge` is: `edge` is then a delay
    /// arc of a cell from the data pin of a latch the graph reads to one of
    /// its outputs. `None` for any other edge. Levelization leaves such an
    /// arc out of the ordering, and the analysis ([`crate::sta`]) times the
    /// crossing of it by the latch returned here.
    pub(crate) fn latch_arc(&self, edge: &Edge<'_>) -> Option<LatchPins> {
        if !matches!(edge.kind, EdgeKind::Arc { .. }) {
            return None;
        }
        self.vertices[edge.to.0]
            .latch
            .filter(|latch| latch.data == edge.from)
    }

    /// A cycle among the vertices that `pending` leaves unplaced, not
    /// following the data-to-output arcs of latches when `skip_latch_arcs`.
    ///
    /// The walk starts at the first unplaced vertex and follows fan-in edges
    /// among unplaced vertices. An unplaced vertex keeps an unplaced fan-in
    /// vertex, so the walk meets its own path; the path from there on is the
    /// cycle, backwards.
    fn cycle(&self, pending: &[usize], skip_latch_arcs: bool) -> Option<Vec<VertexId>> {
        let unplaced = |&v: &VertexId| pending[v.0] > 0;
        let mut v = VertexId(pending.iter().position(|&n| n > 0)?);
        let mut at = vec![usize::MAX; self.vertices.len()];
        let mut path: Vec<VertexId> = Vec::new();
        loop {
            if at[v.0] != usize::MAX {
                let mut cycle = path[at[v.0]..].to_vec();
                cycle.reverse();
                return Some(turned(cycle));
            }
            at[v.0] = path.len();
            path.push(v);
            v = self.predecessors(v, skip_latch_arcs).find(unplaced)?;
        }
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
    /// clock-to-output arc or of a sequential check of its cell. The enable of a latch
    /// is one. A port is never one.
    pub clock: bool,
    /// A clock reaching this pin can capture a non-sequential check.
    pub(crate) non_seq_reference: bool,
    /// The logic value that case analysis or a constant of the netlist fixes
    /// the terminal to. Such a terminal never switches.
    pub constant: Option<bool>,
    /// The latch of the cell this pin belongs to, on its data pin and on each
    /// output the latch's data-to-output arc sits on; `None` on any other
    /// pin, and on every pin of a cell whose latch the graph does not read.
    pub latch: Option<LatchPins>,
    /// The checks on the pin, in the order the cell states them.
    pub checks: Vec<TimingCheck<'lib>>,
    /// Whether an edge to this pin was left out, its driver being disabled or
    /// a constant removing it: the pin is no root of delay calculation.
    pub(crate) cut: bool,
    /// The disabled output pin that drives the net of this pin. Its
    /// transition still reaches this pin, though no arrival does.
    pub(crate) slew_from: Option<VertexId>,
    /// The arcs of [`TimingGraph::slew_edges`] that lead to this pin.
    pub(crate) slew_arcs: Vec<usize>,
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
            non_seq_reference: false,
            constant: None,
            latch: None,
            checks: Vec::new(),
            cut: false,
            slew_from: None,
            slew_arcs: Vec::new(),
            level: 0,
            fanin: Vec::new(),
            fanout: Vec::new(),
        }
    }

    /// Whether an arriving clock waveform is consumed at this pin.
    pub(crate) fn takes_clock(&self, edge: Transition) -> bool {
        self.clock || (self.non_seq_reference && edge == Transition::Rise)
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

impl Edge<'_> {
    pub(crate) fn is_three_state_control(&self) -> bool {
        matches!(&self.kind, EdgeKind::Arc { arc, .. } if arc.timing_type.is_some_and(TimingType::is_three_state_control))
    }
}

/// A timing check kept on a pin: a setup, hold, recovery or removal arc.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingCheck<'lib> {
    /// The related pin at which the capture edge is measured.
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
fn related_pin<'a>(cell: &Cell, pin: &str, arc: &'a TimingArc) -> Result<&'a str, GraphError> {
    let related = match &arc.related_pin {
        Some(related) => related.as_str(),
        None => {
            return Err(GraphError::NoRelatedPin {
                cell: cell.name.clone(),
                pin: pin.to_owned(),
            })
        }
    };
    if cell.pin(related).is_none() {
        return Err(GraphError::UnknownRelatedPin {
            cell: cell.name.clone(),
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
pub(crate) enum Role {
    /// A combinational delay arc, which an edge carries.
    Combinational,
    /// A delay from a three-state control pin to its output.
    ThreeState,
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
    pub(crate) fn of(timing_type: Option<TimingType>, clear_preset_arcs: bool) -> Option<Self> {
        match timing_type {
            None
            | Some(
                TimingType::Combinational
                | TimingType::CombinationalRise
                | TimingType::CombinationalFall,
            ) => Some(Self::Combinational),
            Some(TimingType::RisingEdge | TimingType::FallingEdge) => Some(Self::ClockToOutput),
            Some(t) if t.is_three_state_control() => Some(Self::ThreeState),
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
                | TimingType::RemovalFalling
                | TimingType::NonSeqSetupRising
                | TimingType::NonSeqHoldRising),
            ) => Some(Self::Check(timing_type)),
            Some(_) => None,
        }
    }

    /// Whether the related pin of such an arc is the clock of a sequential
    /// cell.
    pub(crate) fn is_clocked(self) -> bool {
        matches!(self, Self::ClockToOutput)
            || matches!(self, Self::Check(t) if !t.is_non_sequential())
    }
}

/// Whether the netlist ties the pin `name` of the instance to a constant,
/// on its connection or by an assignment to its wire.
fn is_tied(netlist: &Netlist<'_>, index: usize, name: &str) -> bool {
    netlist.instances[index].pins.iter().any(|connection| {
        connection.pin.name == name
            && (connection.constant.is_some()
                || connection
                    .net
                    .is_some_and(|net| netlist.nets[net.0].constant.is_some()))
    })
}

/// Whether the arc is the data-to-output arc of a latch whose enable is
/// constant at the level that closes it.
fn latch_closed(
    netlist: &Netlist<'_>,
    values: &case::Values,
    index: usize,
    pin: &str,
    related: &str,
    role: Role,
) -> bool {
    let instance = &netlist.instances[index];
    let [latch] = instance.cell.latches.as_slice() else {
        return false;
    };
    let Some((enable, inverted)) = latch.enable.as_ref().and_then(enable_pin) else {
        return false;
    };
    let data = matches!(&latch.data_in, Some(Expr::Var(data)) if data == related);
    let stores = instance
        .cell
        .pin(pin)
        .and_then(|pin| pin.function.as_ref())
        .is_some_and(|function| {
            !function.all_variables(&|n| n != latch.variable1 && n != latch.variable2)
        });
    let level = instance
        .pins
        .iter()
        .position(|connection| connection.pin.name == enable)
        .and_then(|pin| {
            values.get(Terminal::Pin {
                instance: index,
                pin,
            })
        });
    role == Role::Combinational && data && stores && level == Some(inverted)
}

/// What the constants leave of the timing group `arc` on the pin `pin` of the
/// instance at `index`, both of whose ends are connected: `None` when the
/// group times nothing, else the sense it has now.
fn arc_sense(
    netlist: &Netlist<'_>,
    values: &case::Values,
    index: usize,
    pin: &str,
    arc: &TimingArc,
    role: Role,
    base: Option<TimingSense>,
) -> Option<Option<TimingSense>> {
    let instance = &netlist.instances[index];
    let related = arc.related_pin.as_deref()?;
    let constant = |name: &str| {
        instance
            .pins
            .iter()
            .position(|connection| connection.pin.name == name)
            .is_some_and(|pin| {
                values
                    .get(Terminal::Pin {
                        instance: index,
                        pin,
                    })
                    .is_some()
            })
    };
    // A constant pin keeps the checks on it, which no arrival ever meets.
    // A clock that the logic holds constant makes none. A clock pin tied
    // in the netlist itself keeps its checks, so that the analysis reports
    // that no clock captures them.
    let check = matches!(role, Role::Check(_));
    if (constant(related) && !(check && is_tied(netlist, index, related)))
        || (!check && constant(pin))
        || latch_closed(netlist, values, index, pin, related, role)
    {
        None
    } else {
        values.arc(index, instance, pin, arc, role, base)
    }
}

struct Builder<'net, 'lib> {
    netlist: &'net Netlist<'lib>,
    options: GraphOptions,
    disabled: HashSet<&'net DisabledTiming>,
    values: case::Values,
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
    fn new(
        netlist: &'net Netlist<'lib>,
        options: GraphOptions,
        disabled: &'net [DisabledTiming],
        values: case::Values,
    ) -> Self {
        Self {
            netlist,
            options,
            disabled: disabled.iter().collect(),
            values,
            port_vertex: Vec::new(),
            first_pin: Vec::new(),
            graph: TimingGraph {
                vertices: Vec::new(),
                edges: Vec::new(),
                order: Vec::new(),
                removed: Vec::new(),
                slew_edges: Vec::new(),
                case_conflicts: Vec::new(),
            },
        }
    }

    fn build(mut self) -> Result<TimingGraph<'lib>, GraphError> {
        self.add_vertices();
        self.add_net_edges();
        self.add_arcs()?;
        self.add_latches();
        self.graph.case_conflicts = self.values.conflicts;
        Ok(self.graph)
    }

    fn add_vertices(&mut self) {
        self.port_vertex.reserve(self.netlist.nets.len());
        for (net, bit) in self.netlist.nets.iter().enumerate() {
            self.port_vertex.push(VertexId(self.graph.vertices.len()));
            if let Some(direction) = bit.port {
                let terminal = Terminal::Port(NetId(net));
                let mut vertex = Vertex::new(terminal, direction);
                vertex.constant = self.values.get(terminal);
                self.graph.vertices.push(vertex);
            }
        }
        self.first_pin.reserve(self.netlist.instances.len());
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            self.first_pin.push(VertexId(self.graph.vertices.len()));
            for (pin, connection) in instance.pins.iter().enumerate() {
                let terminal = Terminal::Pin {
                    instance: index,
                    pin,
                };
                let mut vertex = Vertex::new(terminal, connection.pin.direction);
                vertex.constant = self.values.get(terminal);
                self.graph.vertices.push(vertex);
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
            let disabled = self.disabled.contains(&DisabledTiming::Terminal(driver));
            for load in &bit.loads {
                if *load == driver {
                    continue;
                }
                // No transition leaves or reaches a constant.
                if self.values.get(driver).is_some() || self.values.get(*load).is_some() {
                    self.graph.removed.push(Edge {
                        from: self.vertex_of(driver),
                        to: self.vertex_of(*load),
                        kind: EdgeKind::Net(NetId(net)),
                    });
                    continue;
                }
                if disabled {
                    let to = self.vertex_of(*load);
                    // A pin passes its transition on, a port does not, as in
                    // OpenSTA 3.1.0.
                    let from = matches!(driver, Terminal::Pin { .. });
                    let from = from.then(|| self.vertex_of(driver));
                    let vertex = &mut self.graph.vertices[to.0];
                    (vertex.cut, vertex.slew_from) = (true, from);
                    self.graph.removed.push(Edge {
                        from: self.vertex_of(driver),
                        to,
                        kind: EdgeKind::Net(NetId(net)),
                    });
                    continue;
                }
                let kind = EdgeKind::Net(NetId(net));
                let (from, to) = (self.vertex_of(driver), self.vertex_of(*load));
                self.add_edge(from, to, kind);
            }
        }
    }

    /// Whether the arc of `role` from `related` to `pin` of the instance at
    /// `index` is disabled, `from` being the vertex of `related`.
    fn is_disabled(
        &self,
        index: usize,
        related: &str,
        pin: &str,
        from: VertexId,
        role: Role,
    ) -> bool {
        if self.disabled.is_empty() {
            return false;
        }
        let whole = !matches!(role, Role::Check(_))
            && self.disabled.contains(&DisabledTiming::Instance(index));
        whole
            || self.disabled.contains(&DisabledTiming::Arc {
                instance: index,
                from: related.to_owned(),
                to: pin.to_owned(),
            })
            || self.disabled.contains(&DisabledTiming::Terminal(
                self.graph.vertices[from.0].terminal,
            ))
    }

    fn add_arcs(&mut self) -> Result<(), GraphError> {
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            for pin in &instance.cell.pins {
                for arc in &pin.timing {
                    self.add_arc(index, pin, arc)?;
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
            // A latch whose enable is constant is a wire or is closed.
            if self.graph.vertices[pins.enable.0].constant.is_some() {
                continue;
            }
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
    fn add_arc(
        &mut self,
        index: usize,
        cell_pin: &Pin,
        arc: &'lib TimingArc,
    ) -> Result<(), GraphError> {
        let Some(role) = Role::of(arc.timing_type, self.options.clear_preset_arcs) else {
            return Ok(());
        };
        let pin = cell_pin.name.as_str();
        let instance = &self.netlist.instances[index];
        let related = related_pin(instance.cell, pin, arc)?;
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
        let Some(base) = cell_pin.arc_sense(arc) else {
            return Ok(());
        };
        let fixed = [from, to].map(|v| self.graph.vertices[v.0].constant.is_some());
        let constant = |v: VertexId| if v == from { fixed[0] } else { fixed[1] };
        let check = matches!(role, Role::Check(_));
        let sense = arc_sense(self.netlist, &self.values, index, pin, arc, role, base);
        // A pin whose arcs the constants remove is no root of delay
        // calculation.
        if sense.is_none() && !check {
            self.graph.vertices[to.0].cut = true;
        }
        let disabled = self.is_disabled(index, related, pin, from, role);
        if !check && !disabled && sense != Some(base) && !constant(from) && !constant(to) {
            let id = self.graph.slew_edges.len();
            let kind = EdgeKind::Arc { sense: base, arc };
            self.graph.slew_edges.push(Edge { from, to, kind });
            self.graph.vertices[to.0].slew_arcs.push(id);
        }
        let Some(sense) = sense.filter(|_| !disabled) else {
            if !matches!(role, Role::Check(_)) {
                let kind = EdgeKind::Arc { sense: base, arc };
                self.graph.removed.push(Edge { from, to, kind });
            }
            return Ok(());
        };
        match role {
            Role::Combinational | Role::ThreeState | Role::ClockToOutput | Role::ClearPreset => {
                self.add_edge(from, to, EdgeKind::Arc { sense, arc })
            }
            Role::Check(timing_type) => {
                self.graph.vertices[from.0].non_seq_reference |= timing_type.is_non_sequential();
                self.graph.vertices[to.0].checks.push(TimingCheck {
                    related: from,
                    timing_type,
                    arc,
                });
            }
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
    case: Vec<(Terminal, bool)>,
}

impl<'lib> CornerGraph<'lib> {
    /// Builds and levelizes the graph for the first corner.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`build_with`].
    pub fn build(netlist: Netlist<'lib>, options: GraphOptions) -> Result<Self, GraphError> {
        Self::build_with_case(netlist, options, &[], &[])
    }

    /// [`build`](Self::build), leaving out what `disabled` names and fixing
    /// the values of `case`, as [`build_with_case`] does. Each later corner
    /// keeps both.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`build_with_case`].
    pub fn build_with_case(
        netlist: Netlist<'lib>,
        options: GraphOptions,
        disabled: &[DisabledTiming],
        case: &[(Terminal, bool)],
    ) -> Result<Self, GraphError> {
        let graph = build_with_case(&netlist, &options, disabled, case)?;
        Ok(Self {
            netlist,
            graph,
            options,
            case: case.to_vec(),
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
    /// options: each pin must state the same related pins, `when` conditions,
    /// timing types and senses, as often, an omitted type or sense being the
    /// one it stands for. A `clear` or `preset` arc that no instance joins is
    /// not compared. The constants of the netlist and of case analysis must
    /// leave the same values and arcs under both. The order in which a library declares its pins and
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
        mut netlist: Netlist<'lib>,
        options: GraphOptions,
    ) -> Result<(), TopologyError> {
        self.swap_netlist(&mut netlist, options)
    }

    /// Swaps in the new corner on success. On failure the caller retains
    /// the incoming netlist for diagnostics and the graph keeps its corner.
    pub(crate) fn swap_netlist(
        &mut self,
        netlist: &mut Netlist<'lib>,
        options: GraphOptions,
    ) -> Result<(), TopologyError> {
        let (bindings, conflicts) = self.bindings_for(netlist, options)?;
        // Every graph arc came from a timing group matched above.
        self.graph.rebind_arcs(&bindings);
        self.graph.case_conflicts = conflicts;
        std::mem::swap(&mut self.netlist, netlist);
        self.options = options;
        Ok(())
    }

    /// Checks whether a rebind would succeed, keeping this corner as the
    /// reference for a second check with different options.
    pub(crate) fn check_rebind(
        &self,
        netlist: &Netlist<'lib>,
        options: GraphOptions,
    ) -> Result<(), TopologyError> {
        self.bindings_for(netlist, options).map(|_| ())
    }

    fn bindings_for(
        &self,
        netlist: &Netlist<'lib>,
        options: GraphOptions,
    ) -> Result<(ArcBindings<'lib>, Vec<CaseConflict>), TopologyError> {
        let bindings = arc_bindings(&self.netlist, netlist, &self.options, &options)?;
        let conflicts = check_constants(&self.netlist, netlist, &self.case, &bindings)?;
        Ok((bindings, conflicts))
    }

    /// The options the arcs of the current corner were read after.
    pub fn options(&self) -> GraphOptions {
        self.options
    }
}

impl<'lib> TimingGraph<'lib> {
    /// Replaces each arc by the one `bindings` gives for it, and puts the
    /// edges and checks in the order a build from the new library leaves them.
    fn rebind_arcs(&mut self, bindings: &ArcBindings<'lib>) {
        let renumbered = rebind_edges(&mut self.edges, &self.vertices, bindings);
        for vertex in &mut self.vertices {
            for list in [&mut vertex.fanin, &mut vertex.fanout] {
                for edge in list.iter_mut() {
                    edge.0 = renumbered[edge.0];
                }
                list.sort_by_key(|edge| edge.0);
            }
        }
        rebind_edges(&mut self.removed, &self.vertices, bindings);
        let renumbered = rebind_edges(&mut self.slew_edges, &self.vertices, bindings);
        for vertex in &mut self.vertices {
            for edge in &mut vertex.slew_arcs {
                *edge = renumbered[*edge];
            }
            vertex.slew_arcs.sort_unstable();
            // The checks of a vertex all sit on one cell pin.
            vertex
                .checks
                .sort_by_key(|check| bindings[&ptr::from_ref(check.arc)].group);
            for check in &mut vertex.checks {
                check.arc = bindings[&ptr::from_ref(check.arc)].arc;
            }
        }
    }
}

/// Rebinds the arcs of `edges` and sorts them, in place, as a build adds
/// them: the net edges first, then the arcs by instance, cell pin and timing
/// group. Returns the new place of each edge.
fn rebind_edges<'lib>(
    edges: &mut [Edge<'lib>],
    vertices: &[Vertex<'lib>],
    bindings: &ArcBindings<'lib>,
) -> Vec<usize> {
    let keys: Vec<_> = edges
        .iter_mut()
        .map(|edge| {
            let EdgeKind::Arc { sense, arc } = &mut edge.kind else {
                return None;
            };
            let binding = bindings[&ptr::from_ref(*arc)];
            // Compatible arcs have the same effective sense, but a corner
            // can spell non-unate explicitly or leave it implicit. Keep
            // any positive or negative sense selected by case analysis.
            if matches!(sense, None | Some(TimingSense::NonUnate)) {
                *sense = binding.sense;
            }
            *arc = binding.arc;
            let Terminal::Pin { instance, .. } = vertices[edge.to.0].terminal else {
                unreachable!("a delay arc ends at an instance pin")
            };
            Some((instance, binding.pin, binding.group))
        })
        .collect();
    let mut renumbered: Vec<usize> = (0..edges.len()).collect();
    if !keys.is_sorted() {
        let mut order = renumbered.clone();
        // Stable, so the net edges keep their order.
        order.sort_by_key(|&edge| keys[edge]);
        let sorted: Vec<_> = order.iter().map(|&old| edges[old].clone()).collect();
        edges.clone_from_slice(&sorted);
        for (new, &old) in order.iter().enumerate() {
            renumbered[old] = new;
        }
    }
    renumbered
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
                        constant: connection.constant,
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
    Ok(netlist.with_instances(instances, library))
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
    /// An active timing group failed the same related-pin validation as a
    /// standalone graph build.
    InvalidArc(GraphError),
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
    /// The constants of the netlist and of case analysis leave other values
    /// or other arcs under the cell's `function` and `when` conditions.
    Case {
        /// The name of the cell.
        cell: String,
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
            Self::InvalidArc(error) => error.fmt(f),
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
            Self::Case { cell } => write!(
                f,
                "the constants leave other values or other arcs at cell {cell:?} than under \
                 the library of the graph"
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
    /// The sense at the new corner before case analysis.
    sense: Option<TimingSense>,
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
            || before.pins.iter().zip(&instance.pins).any(|(p, q)| {
                p.pin.name != q.pin.name || p.net != q.net || p.constant != q.constant
            })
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
        if checked.insert((ptr::from_ref(before.cell), ptr::from_ref(instance.cell))) {
            // Whether any instance of the cell joins the two pins, which is
            // the same under every corner.
            let joined = |from: &str, to: &str| {
                reference
                    .instances
                    .iter()
                    .filter(|other| other.cell.name == instance.cell.name)
                    .any(|other| {
                        connected_pin(other, VertexId(0), from).is_some()
                            && connected_pin(other, VertexId(0), to).is_some()
                    })
            };
            match_cell(
                before.cell,
                instance.cell,
                [before_options, options].map(|options| options.clear_preset_arcs),
                &joined,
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

/// The constants must give the same values under both libraries, and leave
/// the same of each matched arc. The warnings belong to the new library.
fn check_constants(
    reference: &Netlist<'_>,
    netlist: &Netlist<'_>,
    case: &[(Terminal, bool)],
    bindings: &ArcBindings<'_>,
) -> Result<Vec<CaseConflict>, TopologyError> {
    let before = case::Values::propagate(reference, case);
    let after = case::Values::propagate(netlist, case);
    if before.is_empty() && after.is_empty() {
        return Ok(after.conflicts);
    }
    for (index, (old, new)) in reference
        .instances
        .iter()
        .zip(&netlist.instances)
        .enumerate()
    {
        let differs = || TopologyError::Case {
            cell: new.cell.name.clone(),
        };
        if (0..old.pins.len()).any(|pin| {
            let terminal = Terminal::Pin {
                instance: index,
                pin,
            };
            before.get(terminal) != after.get(terminal)
        }) {
            return Err(differs());
        }
        for pin in &old.cell.pins {
            for arc in &pin.timing {
                let (Some(binding), Some(role)) = (
                    bindings.get(&ptr::from_ref(arc)),
                    Role::of(arc.timing_type, true),
                ) else {
                    continue;
                };
                let Some(related) = arc.related_pin.as_deref() else {
                    continue;
                };
                if connected_pin(old, VertexId(0), related).is_none()
                    || connected_pin(old, VertexId(0), &pin.name).is_none()
                {
                    continue;
                }
                let Some(base) = pin.arc_sense(arc) else {
                    continue;
                };
                let left = |netlist, values, arc: &TimingArc, base| {
                    arc_sense(netlist, values, index, &pin.name, arc, role, base)
                        .map(|sense| sense.unwrap_or(TimingSense::NonUnate))
                };
                if left(reference, &before, arc, base)
                    != left(netlist, &after, binding.arc, binding.sense)
                {
                    return Err(differs());
                }
            }
        }
    }
    Ok(after.conflicts)
}

fn match_cell<'lib>(
    before: &Cell,
    cell: &'lib Cell,
    [before_clear, clear]: [bool; 2],
    joined: &dyn Fn(&str, &str) -> bool,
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
        let mut unmatched = read_arcs(before, other, before_clear, joined)?;
        let mut extra = None;
        for (group, arc) in read_arcs(cell, pin, clear, joined)? {
            // Arcs of one identity pair up in the order they are stated.
            match unmatched
                .iter()
                .position(|(_, a)| same_arc(other, a, pin, arc))
            {
                Some(found) => {
                    let (_, a) = unmatched.remove(found);
                    let binding = Binding {
                        arc,
                        sense: pin.arc_sense(arc).flatten(),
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

/// The timing groups of `pin` that are compared under `clear_preset_arcs`,
/// each with its place among the pin's `timing` groups: those the graph reads,
/// but for a `clear` or `preset` arc that no instance joins, which puts
/// nothing in any corner's graph.
fn read_arcs<'a>(
    cell: &Cell,
    pin: &'a Pin,
    clear_preset_arcs: bool,
    joined: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<(usize, &'a TimingArc)>, TopologyError> {
    let mut arcs = Vec::new();
    for (group, arc) in pin.timing.iter().enumerate() {
        let Some(role) = Role::of(arc.timing_type, clear_preset_arcs) else {
            continue;
        };
        let related = related_pin(cell, &pin.name, arc).map_err(TopologyError::InvalidArc)?;
        if role != Role::ClearPreset || joined(related, &pin.name) {
            arcs.push((group, arc));
        }
    }
    Ok(arcs)
}

/// Whether two timing groups are the same arc in two libraries: whether they
/// state the same related pin and `when` condition, and the graph and the
/// analysis read the same `timing_sense` and `timing_type` from them.
fn same_arc(first: &Pin, a: &TimingArc, second: &Pin, b: &TimingArc) -> bool {
    let sense = |pin: &Pin, arc: &TimingArc| {
        pin.arc_sense(arc)
            .map(|s| s.unwrap_or(TimingSense::NonUnate))
    };
    let kind = |arc: &TimingArc| arc.timing_type.unwrap_or(TimingType::Combinational);
    a.related_pin == b.related_pin
        && a.when == b.when
        && sense(first, a) == sense(second, b)
        && kind(a) == kind(b)
}

#[cfg(test)]
mod tests {
    use super::{
        build, build_with, build_with_case, CornerGraph, DisabledTiming, EdgeKind, GraphOptions,
        Role, TimingType, TopologyError, VertexId,
    };
    use crate::liberty::{parse as parse_library, Library, Table, TimingSense};
    use crate::netlist::{link, parse, NetId, Terminal};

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
            for control in [ThreeStateEnable, ThreeStateDisable] {
                assert_eq!(
                    Role::of(Some(control), clear_preset_arcs),
                    Some(Role::ThreeState)
                );
            }
            for clock_to_output in [RisingEdge, FallingEdge] {
                assert_eq!(
                    Role::of(Some(clock_to_output), clear_preset_arcs),
                    Some(Role::ClockToOutput)
                );
            }
            for check in [
                SetupRising,
                SetupFalling,
                NonSeqSetupRising,
                NonSeqHoldRising,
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
                ThreeStateDisableRise,
                ThreeStateDisableFall,
                NonUnate,
                MinimumPeriod,
                MinPulseWidth,
                MaxClockTreePath,
                MinClockTreePath,
                NochangeHighHigh,
                NochangeHighLow,
                NochangeLowHigh,
                NochangeLowLow,
            ] {
                assert_eq!(
                    Role::of(Some(passed), clear_preset_arcs),
                    None,
                    "{passed:?}"
                );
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
        assert!(!Role::ThreeState.is_clocked());
        for kind in [TimingType::NonSeqSetupRising, TimingType::NonSeqHoldRising] {
            assert!(!Role::Check(kind).is_clocked());
        }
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
    fn a_stated_default_is_the_same_arc_in_either_order() -> R<()> {
        let omitted = with_arc("clear", "positive_unate");
        for (stated, silent) in [
            (
                omitted.replacen(
                    "timing_sense : negative_unate;",
                    "timing_sense : non_unate;",
                    1,
                ),
                omitted.replacen("timing_sense : negative_unate;", "", 1),
            ),
            (
                omitted.clone(),
                omitted.replacen("timing_type : combinational;", "", 1),
            ),
        ] {
            let stated = Library::from_ast(&parse_library(&stated)?)?;
            let silent = Library::from_ast(&parse_library(&silent)?)?;
            let module = &parse(NETLIST)?.modules[0];
            for (first, second) in [(&stated, &silent), (&silent, &stated)] {
                let mut corner = CornerGraph::build(link(module, first)?, GraphOptions::default())?;
                corner.rebind(link(module, second)?)?;
                assert_eq!(corner.graph(), &build(&link(module, second)?)?);
            }
        }
        Ok(())
    }

    #[test]
    fn a_disconnected_clear_arc_does_not_depend_on_the_corner_order() -> R<()> {
        let with = Library::from_ast(&parse_library(&with_arc("clear", "positive_unate"))?)?;
        let mut without = with.clone();
        without
            .cells
            .iter_mut()
            .flat_map(|cell| &mut cell.pins)
            .for_each(|pin| {
                pin.timing
                    .retain(|arc| arc.timing_type != Some(TimingType::Clear));
            });
        let source = NETLIST.replace(", .RN(rn)", "");
        let module = &parse(&source)?.modules[0];
        let on = GraphOptions::default();
        let off = GraphOptions {
            clear_preset_arcs: false,
        };
        let corners = [(&with, on), (&with, off), (&without, on)];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let (library, options) = corners[order[0]];
            let mut corner = CornerGraph::build(link(module, library)?, options)?;
            for at in &order[1..] {
                let (library, options) = corners[*at];
                let netlist = link(module, library)?;
                corner.rebind_with(netlist.clone(), options)?;
                assert_eq!(corner.graph(), &build_with(&netlist, &options)?);
            }
        }
        Ok(())
    }

    #[test]
    fn rebinding_keeps_case_values_and_disabled_arcs() -> R<()> {
        let first = Library::from_ast(&parse_library(&with_arc("clear", "positive_unate"))?)?;
        let second = Library::from_ast(&parse_library(&scaled(1.25))?)?;
        let module = &parse(NETLIST)?.modules[0];
        let netlist = link(module, &first)?;
        let rn = netlist
            .nets
            .iter()
            .position(|net| net.name == "rn")
            .expect("the net rn");
        let case = [(Terminal::Port(NetId(rn)), true)];
        let disabled = [DisabledTiming::Instance(0)];
        let options = GraphOptions::default();
        for (disabled, case) in [(&disabled[..], &[][..]), (&[][..], &case[..])] {
            let mut corner =
                CornerGraph::build_with_case(netlist.clone(), options, disabled, case)?;
            let next = link(module, &second)?;
            let standalone = build_with_case(&next, &options, disabled, case)?;
            corner.rebind(next)?;
            assert_eq!(corner.graph(), &standalone);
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
