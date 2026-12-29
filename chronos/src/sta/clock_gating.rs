//! The checks inferred at the enables of clock gates.
//!
//! A gate here is a combinational cell with two input pins whose output is a
//! function of both. It gates a clock when a clock arrives at one input, none
//! at the other, the enable, and the clock goes on from the output to the
//! clock pin of a sequential cell or to the source of a generated clock. The
//! level of the clock at which the output does not depend on the enable says
//! which edges the enable must hold between: the low level of an AND or a
//! NAND, so that setup is checked against the rise of the clock and hold
//! against its fall, and the high level of an OR or a NOR, with the two edges
//! the other way round. A function with no such level, such as an exclusive
//! OR, leaves the gate unchecked unless `set_clock_gating_check` states
//! `-high` or `-low` for it.

use std::collections::BTreeMap;

use super::{
    clock_to_output, Analysis, Analyzer, CaptureEdge, Checked, End, Endpoint, Transition, VertexId,
};
use crate::graph::EdgeKind;
use crate::liberty::{Cell, Direction, Expr};
use crate::netlist::Terminal;
use crate::sdc::{ActiveLevel, ClockGatingScope, ClockGatingSettings};

/// A clock gate whose enable is not checked: the function of the gate passes
/// the clock at no one level, and no `set_clock_gating_check -high` or `-low`
/// says which is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncheckedClockGate {
    /// The enable pin, `instance/pin`.
    pub enable: String,
    /// The pin of the gate the clock arrives at, `instance/pin`.
    pub clock: String,
}

/// The check inferred at one enable pin.
#[derive(Debug, Clone, Copy)]
pub(super) struct GatingCheck {
    /// The clock input of the gate.
    clock: VertexId,
    instance: usize,
    /// The level of the clock during which the enable must hold.
    active: ActiveLevel,
}

/// The pins of a two-input gate, by their index among the instance's `pins`,
/// and the functions of its outputs.
struct Gate<'a> {
    inputs: [usize; 2],
    outputs: Vec<(usize, &'a Expr)>,
}

/// Whether `cell` is a latch-based integrated clock gate, whose enable the
/// library states checks for.
fn latch_gate(cell: &Cell) -> bool {
    cell.clock_gating_integrated_cell
        .as_deref()
        .is_some_and(|kind| kind.trim_start().starts_with("latch"))
}

/// The two-input gate `cell` is, its pins numbered as `pins` lists them.
fn gate<'a>(cell: &'a Cell, pins: &[&str]) -> Option<Gate<'a>> {
    if cell.ff.is_some()
        || !cell.latches.is_empty()
        || latch_gate(cell)
        || cell.has_unmodeled_pins
        || cell
            .pins
            .iter()
            .any(|pin| pin.timing.iter().any(|arc| arc.rise_constraint.is_some()))
    {
        return None;
    }
    let inputs: Vec<&str> = cell
        .pins
        .iter()
        .filter(|pin| pin.direction == Direction::Input)
        .map(|pin| pin.name.as_str())
        .collect();
    let [a, b] = inputs.as_slice() else {
        return None;
    };
    let at = |name: &str| pins.iter().position(|pin| *pin == name);
    let outputs = cell
        .pins
        .iter()
        .filter(|pin| pin.direction == Direction::Output && !pin.tristate)
        .filter_map(|pin| {
            let function = pin.function.as_ref()?;
            let both = function.all_variables(&|name| name == *a || name == *b)
                && !function.all_variables(&|name| name != *a)
                && !function.all_variables(&|name| name != *b);
            both.then(|| at(&pin.name).map(|at| (at, function)))?
        })
        .collect();
    Some(Gate {
        inputs: [at(a)?, at(b)?],
        outputs,
    })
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
                || self.generated_at(v).is_some()
                || vertex.fanout.iter().any(|e| {
                    let edge = &self.graph.edges[e.0];
                    let data_arc = matches!(edge.kind, EdgeKind::Arc { .. })
                        && (clock_to_output(edge) || self.graph.latch_arc(edge).is_some());
                    !data_arc && feeds[edge.to.0]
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
            let pins: Vec<&str> = instance.pins.iter().map(|c| c.pin.name.as_str()).collect();
            let (Some(first), Some(gate)) = (first[index], gate(instance.cell, &pins)) else {
                continue;
            };
            let vertex = |pin: usize| VertexId(first + pin);
            let [a, b] = gate.inputs;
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
            // The first output that carries the clock to a clock pin.
            let Some(&(_, function)) = gate.outputs.iter().find(|&&(output, _)| {
                feeds[vertex(output).0]
                    && self.graph.vertices[vertex(clock).0]
                        .fanout
                        .iter()
                        .any(|e| self.graph.edges[e.0].to == vertex(output))
            }) else {
                continue;
            };
            let (enable, clock) = (vertex(enable), vertex(clock));
            let name = |v: VertexId| self.netlist.report_name(self.graph.vertices[v.0].terminal);
            let stated = self
                .gating_settings(enable, clock, index, None)
                .find_map(|settings| settings.active);
            let active = stated
                .or_else(|| active_level(function, pins[clock.0 - first], pins[enable.0 - first]));
            match active {
                Some(active) => {
                    gating.insert(
                        enable,
                        GatingCheck {
                            clock,
                            instance: index,
                            active,
                        },
                    );
                }
                None => unchecked.push(UncheckedClockGate {
                    enable: name(enable),
                    clock: name(clock),
                }),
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
            active,
        }) = self.gating.get(&v)
        else {
            return;
        };
        let clock_edge = match (active, analysis) {
            (ActiveLevel::High, Analysis::Max) | (ActiveLevel::Low, Analysis::Min) => {
                Transition::Rise
            }
            _ => Transition::Fall,
        };
        for arrival in self.arrivals[analysis.opposite().index()][clock.0].on_edge(clock_edge) {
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
                window: None,
                slew: arrival.slew,
            });
        }
    }
}
