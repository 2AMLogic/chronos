//! The generated clocks of an SDC file: the master each derives from, found
//! in the netlist, and the period and waveform it takes from that master.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::{build_unlevelized, EdgeKind, GraphOptions, Role, TimingGraph, VertexId};
use crate::liberty::units::decimal_time_sum;
use crate::netlist::{Netlist, Terminal};
use crate::sdc::{self, ClockRatio, Constraints, GeneratedClock};

use super::super::{Clock, ClockLatency, ClockPropagation, GeneratedSource, Transition};
use super::{latency, uncertainty, SdcConversionError};

/// Adds to `clocks`, which holds the clocks of `create_clock`, the
/// `generated` clocks of `sdc`.
pub(super) fn convert(
    sdc: &Constraints<'_>,
    generated: &[&sdc::Clock],
    clocks: &mut BTreeMap<String, Clock>,
) -> Result<(), SdcConversionError> {
    let netlist = sdc.netlist();
    // Finding a master only walks nets and combinational arcs. The timing
    // sweep will levelize its own graph with the caller's analysis options.
    let graph = build_unlevelized(
        netlist,
        &GraphOptions {
            clear_preset_arcs: false,
        },
        &sdc.disabled,
    )
    .map_err(|error| SdcConversionError::ClockGraph {
        reason: error.to_string(),
    })?;
    let vertices: BTreeMap<Terminal, VertexId> = graph
        .vertices
        .iter()
        .enumerate()
        .map(|(v, vertex)| (vertex.terminal, VertexId(v)))
        .collect();
    let vertex = |clock: &str, role, terminal: Terminal| {
        vertices.get(&terminal).copied().ok_or_else(|| {
            SdcConversionError::InvalidGeneratedTerminal {
                clock: clock.to_owned(),
                role,
                terminal,
            }
        })
    };

    // Every clock a terminal starts, several where `-add` keeps them.
    let mut starts: BTreeMap<Terminal, Vec<&str>> = BTreeMap::new();
    for clock in sdc.clocks.iter().filter(|clock| clock.generated.is_none()) {
        for &port in &clock.sources {
            starts
                .entry(Terminal::Port(port))
                .or_default()
                .push(&clock.name);
        }
    }
    let mut targets = Vec::new();
    for &clock in generated {
        let Some(derived) = &clock.generated else {
            continue;
        };
        vertex(&clock.name, "target", derived.target)?;
        let source = vertex(&clock.name, "-source", derived.source)?;
        starts.entry(derived.target).or_default().push(&clock.name);
        targets.push((clock, derived, source));
    }

    // With nothing disabled, the graph above already joins all that the
    // netlist does.
    let joined = if sdc.disabled.is_empty() {
        None
    } else {
        let options = GraphOptions {
            clear_preset_arcs: false,
        };
        Some(build_unlevelized(netlist, &options, &[]).map_err(|error| {
            SdcConversionError::ClockGraph {
                reason: error.to_string(),
            }
        })?)
    };
    let mut pending = Vec::new();
    for (clock, derived, source) in targets {
        // A source that disabled timing cuts off from its target gives the
        // generated clock no master, as in OpenSTA 3.1.0.
        let target = vertex(&clock.name, "target", derived.target)?;
        if joined
            .as_ref()
            .is_some_and(|full| leads(full, source, target) && !leads(&graph, source, target))
        {
            return Err(SdcConversionError::MissingMaster {
                clock: clock.name.clone(),
            });
        }
        let master = master(&graph, &starts, source, &clock.name, derived)?;
        pending.push((clock, derived, master));
    }
    // Keep the relative spacing while deriving the chain. Subtracting
    // the reported timestamps of late edges can round away that spacing.
    let mut fall_offsets = BTreeMap::new();
    // A clock can be derived once its master is.
    while !pending.is_empty() {
        let before = pending.len();
        let mut at = 0;
        while at < pending.len() {
            let (clock, derived, master) = &pending[at];
            let Some(from) = clocks.get(master) else {
                at += 1;
                continue;
            };
            let (converted, fall_offset) = derive(
                clock,
                derived,
                master,
                from,
                fall_offsets.get(master.as_str()).copied(),
                netlist,
            )?;
            if clocks.insert(clock.name.clone(), converted).is_some() {
                return Err(SdcConversionError::DuplicateClock {
                    clock: clock.name.clone(),
                });
            }
            fall_offsets.insert(clock.name.as_str(), fall_offset);
            pending.remove(at);
        }
        if pending.len() == before {
            return Err(SdcConversionError::GeneratedClockLoop {
                clocks: pending
                    .iter()
                    .map(|(clock, _, _)| clock.name.clone())
                    .collect(),
            });
        }
    }
    Ok(())
}

/// Whether the edges of `graph` lead from `source` to `target`.
fn leads(graph: &TimingGraph<'_>, source: VertexId, target: VertexId) -> bool {
    let mut visited = BTreeSet::new();
    let mut next = vec![target];
    while let Some(v) = next.pop() {
        if v == source {
            return true;
        }
        if visited.insert(v) {
            next.extend(
                graph.vertices[v.0]
                    .fanin
                    .iter()
                    .map(|e| graph.edges[e.0].from),
            );
        }
    }
    false
}

/// The clock that reaches `source`: the clocks whose sources the netlist
/// leads back to from there, through nets and combinational arcs.
fn master(
    graph: &TimingGraph<'_>,
    starts: &BTreeMap<Terminal, Vec<&str>>,
    source: VertexId,
    clock: &str,
    derived: &GeneratedClock,
) -> Result<String, SdcConversionError> {
    let mut reached = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut next = vec![source];
    while let Some(v) = next.pop() {
        if !visited.insert(v) {
            continue;
        }
        // The clocks that start here take over; none passes them. The
        // clock resolved is one of them where its pin is its own `-source`,
        // as `-add` on a pin allows: the clocks added beside it are modes
        // of the pin, not masters, and the walk goes on to what drives it.
        let at = &graph.vertices[v.0];
        if let Some(names) = starts.get(&at.terminal) {
            if !names.contains(&clock) {
                reached.extend(names.iter().copied());
                continue;
            }
        }
        for edge in &at.fanin {
            let edge = &graph.edges[edge.0];
            let passes = match &edge.kind {
                EdgeKind::Arc { arc, .. } => {
                    Role::of(arc.timing_type, false) == Some(Role::Combinational)
                }
                _ => true,
            };
            if passes && graph.latch_arc(edge).is_none() {
                next.push(edge.from);
            }
        }
    }
    let missing = || SdcConversionError::MissingMaster {
        clock: clock.to_owned(),
    };
    if let Some(named) = &derived.master {
        return reached
            .contains(named.as_str())
            .then(|| named.clone())
            .ok_or_else(missing);
    }
    let masters: Vec<String> = reached.into_iter().map(str::to_owned).collect();
    match masters.as_slice() {
        [] => Err(missing()),
        [master] => Ok(master.clone()),
        _ => Err(SdcConversionError::AmbiguousMaster {
            clock: clock.to_owned(),
            masters,
        }),
    }
}

/// The clock `derived` makes of `from` and its fall offset from the rise.
fn derive(
    clock: &sdc::Clock,
    derived: &GeneratedClock,
    master: &str,
    from: &Clock,
    fall_offset: Option<f64>,
    netlist: &Netlist<'_>,
) -> Result<(Clock, f64), SdcConversionError> {
    let period = from.period;
    let rise = from.waveform.first().copied().unwrap_or_default();
    let fall = from.waveform.get(1).copied().unwrap_or(rise + period / 2.0);
    let fall_offset = fall_offset.unwrap_or_else(|| decimal_time_sum(&[(fall, 1), (-rise, 1)]));
    let invalid = |reason| SdcConversionError::InvalidGeneratedWaveform {
        clock: clock.name.clone(),
        reason,
    };
    let multiply = |factor: u32, percent: f64| {
        let factor = f64::from(factor);
        let rise = rise / factor;
        let period = period / factor;
        let (fall, fall_offset) = if percent == 0.0 {
            (fall / factor, fall_offset / factor)
        } else {
            // Divide last, so that 55% of 100 ps is 55 ps: a child clock
            // may take the small difference of this and its edge shifts.
            let fall_offset = period * percent / 100.0;
            (
                decimal_time_sum(&[(rise, 1), (fall_offset, 1)]),
                fall_offset,
            )
        };
        (rise, fall, period, fall_offset)
    };
    let mut selected = None;
    let (rise, fall, period, fall_offset) = match derived.ratio {
        ClockRatio::Divide(n) => {
            let factor = f64::from(n);
            // A power of two counts edges of the master; any other factor
            // scales its waveform. OpenSTA 3.1.0 does both.
            if n > 1 && n.is_power_of_two() {
                let fall_offset = factor / 2.0 * period;
                (rise, rise + fall_offset, factor * period, fall_offset)
            } else {
                (
                    factor * rise,
                    factor * fall,
                    factor * period,
                    factor * fall_offset,
                )
            }
        }
        ClockRatio::Multiply(n) => multiply(n, 0.0),
        ClockRatio::MultiplyWithDutyCycle { factor, percent } => {
            if !(0.0..=100.0).contains(&percent) {
                return Err(invalid("-duty_cycle must be a percentage from 0 to 100"));
            }
            multiply(factor, percent)
        }
        ClockRatio::Edges { indices, shifts } => {
            let [a, b, c] = indices;
            if derived.invert {
                return Err(invalid("-invert is incompatible with -edges"));
            }
            if !(0 < a && a < b && b < c) {
                return Err(invalid("-edges must be positive and strictly increasing"));
            }
            let [first, middle, last] = indices.map(|index| index - 1);
            let transition = |edge| {
                if edge % 2 == 0 {
                    Transition::Rise
                } else {
                    Transition::Fall
                }
            };
            let phase = |edge| match transition(edge) {
                Transition::Rise => rise,
                Transition::Fall => fall,
            };
            let at =
                |edge, shift| decimal_time_sum(&[(phase(edge), 1), (period, edge / 2), (shift, 1)]);
            let interval = |edge, shift| {
                let phase_delta = match (transition(first), transition(edge)) {
                    (Transition::Rise, Transition::Fall) => fall_offset,
                    (Transition::Fall, Transition::Rise) => -fall_offset,
                    _ => 0.0,
                };
                decimal_time_sum(&[
                    (period, edge / 2 - first / 2),
                    (phase_delta, 1),
                    (shift, 1),
                    (-shifts[0], 1),
                ])
            };
            selected = Some(([transition(first), transition(middle)], at(last, shifts[2])));
            (
                at(first, shifts[0]),
                at(middle, shifts[1]),
                interval(last, shifts[2]),
                interval(middle, shifts[1]),
            )
        }
    };
    let waveform = if derived.invert && rise >= period {
        // Inversion takes the preceding fall when the original rise
        // starts in a later period.
        vec![fall - period, rise]
    } else if derived.invert {
        vec![fall, rise + period]
    } else {
        vec![rise, fall]
    };
    if !period.is_finite() || period <= 0.0 {
        return Err(invalid("the derived period must be finite and positive"));
    }
    if waveform.iter().any(|edge| !edge.is_finite())
        || selected.is_some_and(|(_, next)| !next.is_finite())
    {
        return Err(invalid("the derived edge times must be finite"));
    }
    let fall_offset = if derived.invert {
        decimal_time_sum(&[(period, 1), (-fall_offset, 1)])
    } else {
        fall_offset
    };
    // An undivided combinational clock follows the master's polarity.
    // At a mux the two input paths can drive the same target transition
    // from opposite master edges. OpenSTA 3.1.0 selects one for this form,
    // keeps both for multiplication and honors explicit -edges.
    let master_edges = if derived.combinational && derived.ratio == ClockRatio::Divide(1) {
        Some(if derived.invert {
            [Transition::Fall, Transition::Rise]
        } else {
            [Transition::Rise, Transition::Fall]
        })
    } else {
        selected.map(|(edges, _)| edges)
    };
    let converted = Clock {
        period,
        waveform,
        propagation: if clock.propagated {
            ClockPropagation::Propagated
        } else {
            ClockPropagation::Ideal
        },
        sources: vec![netlist.report_name(derived.target)],
        latency: ClockLatency {
            source: latency(clock.latency.source),
            network: latency(clock.latency.network),
        },
        transition: latency(clock.transition),
        uncertainty: uncertainty(clock.uncertainty),
        port_uncertainty: BTreeMap::new(),
        generated: Some(GeneratedSource {
            master: master.to_owned(),
            source: netlist.report_name(derived.source),
            stated_latency: clock.latency.source,
            master_edges,
            explicit_edges: selected.is_some(),
            combinational: derived.combinational,
        }),
    };
    Ok((converted, fall_offset))
}
