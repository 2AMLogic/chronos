//! The checks inferred at the enables of clock gates.
//!
//! A gate here is a combinational cell with two input pins and an output
//! that depends on both. The function identifies that dependency, or the
//! timing arcs do when the function is missing. The cell gates a clock
//! when a clock arrives at one input, none at the other, the enable, and
//! the output feeds a sequential clock pin or a generated clock source. The
//! level of the clock at which the output does not depend on the enable says
//! which edges the enable must hold between: the low level of an AND or a
//! NAND, so that setup is checked against the rise of the clock and hold
//! against its fall, and the high level of an OR or a NOR, with the two edges
//! the other way round. Where hold is against the fall of the waveform, or
//! against a rise that an inverter turns into the fall at the gate, a launch
//! at or after the edge that opened the level is checked against the one that
//! closes it. A path delay bound that applies to the enable is timed in place
//! of the check, without its clock and margin. Each clocking output can
//! contribute a pair of checks. A missing function or one with no such level,
//! such as an exclusive OR, leaves that output unchecked unless
//! `set_clock_gating_check` states `-high` or `-low` for it.

use std::collections::BTreeMap;

use super::{
    clock_to_output, Analysis, Analyzer, CaptureEdge, Checked, End, Endpoint, Transition, VertexId,
    EDGES,
};
use crate::graph::{EdgeKind, Role};
use crate::liberty::{Cell, Direction, Expr};
use crate::netlist::Terminal;
use crate::sdc::{ActiveLevel, ClockGatingScope, ClockGatingSettings};

/// A clock gate with at least one clocking output whose active level could
/// not be determined from its function or an explicit override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncheckedClockGate {
    /// The enable pin, `instance/pin`.
    pub enable: String,
    /// The pin of the gate the clock arrives at, `instance/pin`.
    pub clock: String,
}

/// The checks inferred at one enable pin.
#[derive(Debug, Clone, Copy)]
pub(super) struct GatingCheck {
    /// The clock input of the gate.
    clock: VertexId,
    instance: usize,
    /// One flag per clock transition. Hold uses the opposite edge of each
    /// setup check.
    setup_edges: [bool; 2],
}

/// Whether `cell` is a latch-based integrated clock gate, whose enable the
/// library states checks for.
fn latch_gate(cell: &Cell) -> bool {
    cell.clock_gating_integrated_cell
        .as_deref()
        .is_some_and(|kind| kind.trim_start().starts_with("latch"))
}

/// The inputs of a two-input combinational cell.
fn gate_inputs(cell: &Cell) -> Option<[&str; 2]> {
    if cell.ff.is_some()
        || !cell.latches.is_empty()
        || latch_gate(cell)
        || cell.has_unmodeled_pins
        || cell.pins.iter().flat_map(|pin| &pin.timing).any(|arc| {
            match Role::of(arc.timing_type, true) {
                // A check between two pins of a gate does not make it
                // sequential.
                Some(Role::Check(check)) => !check.is_non_sequential(),
                Some(Role::ClockToOutput | Role::ClearPreset) => true,
                _ => false,
            }
        })
    {
        return None;
    }
    let mut inputs = cell
        .pins
        .iter()
        .filter(|pin| pin.direction == Direction::Input)
        .map(|pin| pin.name.as_str());
    let pair = [inputs.next()?, inputs.next()?];
    inputs.next().is_none().then_some(pair)
}

/// The level of the clock during which the enable must hold: the one opposite
/// to the level of `clock` at which `function` does not depend on `enable`.
/// `None` where there is no such level or both levels are.
fn active_level(function: &Expr, clock: &str, enable: &str) -> Option<ActiveLevel> {
    let value = |at_clock: bool, at_enable: bool| {
        function.eval(&|name| {
            if name == clock {
                Some(at_clock)
            } else {
                (name == enable).then_some(at_enable)
            }
        })
    };
    let controls = |level| value(level, false) == value(level, true);
    match (controls(false), controls(true)) {
        (true, false) => Some(ActiveLevel::High),
        (false, true) => Some(ActiveLevel::Low),
        _ => None,
    }
}

impl<'a, 'lib> Analyzer<'a, 'lib> {
    /// Whether `v` is an enable pin of a latch-based integrated clock gate.
    pub(super) fn is_gate_enable(&self, v: VertexId) -> bool {
        let Terminal::Pin { instance, pin } = self.graph.vertices[v.0].terminal else {
            return false;
        };
        let instance = &self.netlist.instances[instance];
        latch_gate(instance.cell) && instance.pins[pin].pin.clock_gate_enable
    }

    /// Whether a clock network arrives at `v`.
    fn has_clock_at(&self, v: VertexId) -> bool {
        self.arrivals
            .iter()
            .any(|arrivals| arrivals[v.0].has_clock())
    }

    /// For each vertex, whether what arrives there goes on to the clock pin
    /// of a sequential cell or to the source of a generated clock.
    fn feeds_clocking(&self) -> Vec<bool> {
        let mut feeds = vec![false; self.graph.vertices.len()];
        for &v in self.graph.order.iter().rev() {
            let vertex = &self.graph.vertices[v.0];
            feeds[v.0] = vertex.clock
                || self.generated_at(v)
                || vertex.fanout.iter().any(|e| {
                    let edge = &self.graph.edges[e.0];
                    let data_arc = matches!(edge.kind, EdgeKind::Arc { .. })
                        && (clock_to_output(edge) || self.graph.latch_arc(edge).is_some());
                    !data_arc && !edge.is_three_state_control() && feeds[edge.to.0]
                });
        }
        feeds
    }

    /// What `set_clock_gating_check` states on the scopes of the gate
    /// `instance`, the most specific first: the enable pin, the instance,
    /// the clock input pin, the capturing clock and the design.
    fn gating_settings<'s>(
        &'s self,
        enable: VertexId,
        clock: VertexId,
        instance: usize,
        capture: Option<&str>,
    ) -> impl Iterator<Item = &'s ClockGatingSettings> {
        let terminal = |v: VertexId| self.graph.vertices[v.0].terminal;
        [
            Some(ClockGatingScope::Pin(terminal(enable))),
            Some(ClockGatingScope::Instance(instance)),
            Some(ClockGatingScope::Pin(terminal(clock))),
            capture.map(|name| ClockGatingScope::Clock(name.to_owned())),
            Some(ClockGatingScope::Global),
        ]
        .into_iter()
        .flatten()
        .filter_map(|scope| self.constraints.clock_gating.get(&scope))
    }

    /// The margin in ps of the inferred check under `analysis` for the
    /// transition `edge` of the enable, against the clock `capture`: that of
    /// the most specific scope that states one, else zero.
    pub(super) fn gating_margin(
        &self,
        enable: VertexId,
        clock: VertexId,
        instance: usize,
        capture: Option<&str>,
        analysis: Analysis,
        edge: Transition,
    ) -> f64 {
        self.gating_settings(enable, clock, instance, capture)
            .find_map(|settings| {
                let margins = match analysis {
                    Analysis::Max => settings.setup,
                    Analysis::Min => settings.hold,
                };
                match edge {
                    Transition::Rise => margins.rise,
                    Transition::Fall => margins.fall,
                }
            })
            .unwrap_or(0.0)
    }

    /// Finds the clock gates once the clock network has been swept, adds
    /// their enable pins to `endpoints`, and returns the gates that cannot
    /// be checked.
    pub(super) fn infer_gating(
        &mut self,
        endpoints: &mut Vec<Endpoint<'a>>,
    ) -> Vec<UncheckedClockGate> {
        let mut gating = BTreeMap::new();
        let mut unchecked = Vec::new();
        if self.launches.is_empty() {
            return unchecked;
        }
        let feeds = self.feeds_clocking();
        let mut first = vec![None; self.netlist.instances.len()];
        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            if let Terminal::Pin { instance, pin: 0 } = vertex.terminal {
                first[instance] = Some(v);
            }
        }
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            let (Some(first), Some([a, b])) = (first[index], gate_inputs(instance.cell)) else {
                continue;
            };
            let at = |name: &str| instance.pins.iter().position(|p| p.pin.name == name);
            let (Some(a), Some(b)) = (at(a), at(b)) else {
                continue;
            };
            let vertex = |pin: usize| VertexId(first + pin);
            let (clock, enable) = match (self.has_clock_at(vertex(a)), self.has_clock_at(vertex(b)))
            {
                (true, false) => (a, b),
                (false, true) => (b, a),
                _ => continue,
            };
            let at_enable = &self.graph.vertices[vertex(enable).0];
            if at_enable.fanin.is_empty() || self.is_constant(at_enable) {
                continue;
            }
            let clock_name = instance.pins[clock].pin.name.as_str();
            let enable_name = instance.pins[enable].pin.name.as_str();
            let (enable, clock) = (vertex(enable), vertex(clock));
            let stated = self
                .gating_settings(enable, clock, index, None)
                .find_map(|settings| settings.active);
            let mut setup_edges = [false; 2];
            let mut has_unchecked_output = false;
            for (output, connection) in instance.pins.iter().enumerate() {
                let pin = connection.pin;
                let output = vertex(output);
                let arc_from = |input| {
                    self.graph.vertices[output.0]
                        .fanin
                        .iter()
                        .any(|e| self.graph.edges[e.0].from == input)
                };
                if pin.direction != Direction::Output
                    || pin.tristate
                    || !feeds[output.0]
                    || !arc_from(clock)
                {
                    continue;
                }

                let inferred = match &pin.function {
                    Some(function)
                        if function
                            .all_variables(&|name| name == clock_name || name == enable_name)
                            && !function.all_variables(&|name| name != clock_name)
                            && !function.all_variables(&|name| name != enable_name) =>
                    {
                        active_level(function, clock_name, enable_name)
                    }
                    None if arc_from(enable) => None,
                    _ => continue,
                };
                match stated.or(inferred) {
                    Some(ActiveLevel::High) => setup_edges[Transition::Rise.index()] = true,
                    Some(ActiveLevel::Low) => setup_edges[Transition::Fall.index()] = true,
                    None => has_unchecked_output = true,
                }
            }
            if has_unchecked_output {
                let name =
                    |v: VertexId| self.netlist.report_name(self.graph.vertices[v.0].terminal);
                unchecked.push(UncheckedClockGate {
                    enable: name(enable),
                    clock: name(clock),
                });
            }
            if setup_edges.contains(&true) {
                gating.insert(
                    enable,
                    GatingCheck {
                        clock,
                        instance: index,
                        setup_edges,
                    },
                );
            }
        }
        for &enable in gating.keys() {
            let pin = self
                .netlist
                .report_name(self.graph.vertices[enable.0].terminal);
            if let Err(at) = endpoints.binary_search_by(|endpoint| endpoint.pin.cmp(&pin)) {
                endpoints.insert(
                    at,
                    Endpoint {
                        pin,
                        vertex: enable,
                        kind: End::Checks,
                    },
                );
            }
        }
        self.gating = gating;
        unchecked.sort_by(|a, b| a.enable.cmp(&b.enable));
        unchecked
    }

    /// Adds to `captures` the edges of the clock an inferred check at `v`
    /// is made against under `analysis`.
    pub(super) fn gating_captures(
        &self,
        v: VertexId,
        analysis: Analysis,
        captures: &mut Vec<CaptureEdge<'a, 'lib>>,
    ) {
        let Some(&GatingCheck {
            clock,
            instance,
            setup_edges,
        }) = self.gating.get(&v)
        else {
            return;
        };
        let arrivals = &self.arrivals[analysis.opposite().index()][clock.0];
        for clock_edge in EDGES {
            let setup_edge = match analysis {
                Analysis::Max => clock_edge,
                Analysis::Min => clock_edge.opposite(),
            };
            if !setup_edges[setup_edge.index()] {
                continue;
            }
            for arrival in arrivals.on_edge(clock_edge) {
                let Some((launch, source_edge)) = arrival.tag.clock() else {
                    continue;
                };
                captures.push(CaptureEdge {
                    check: Checked::Gating {
                        clock,
                        instance,
                        analysis,
                    },
                    clock_edge,
                    clock: Some((arrival, self.launches[launch], source_edge)),
                    latch: None,
                    slew: arrival.slew,
                });
            }
        }
    }
}
