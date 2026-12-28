//! The generated clocks of an SDC file: the master each derives from, found
//! in the netlist, and the period and waveform it takes from that master.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::{build, EdgeKind, TimingGraph, VertexId};
use crate::liberty::TimingType;
use crate::netlist::{Netlist, Terminal};
use crate::sdc::{self, ClockRatio, Constraints, GeneratedClock};

use super::super::{Clock, ClockLatency, ClockPropagation, GeneratedSource};
use super::{latency, uncertainty, SdcConversionError};

/// Adds to `clocks`, which holds the clocks of `create_clock`, the
/// `generated` clocks of `sdc`.
pub(super) fn convert(
    sdc: &Constraints<'_>,
    generated: &[&sdc::Clock],
    clocks: &mut BTreeMap<String, Clock>,
) -> Result<(), SdcConversionError> {
    let netlist = sdc.netlist();
    let graph = build(netlist).map_err(|error| SdcConversionError::ClockGraph {
        reason: error.to_string(),
    })?;
    let vertices: BTreeMap<String, VertexId> = graph
        .vertices
        .iter()
        .enumerate()
        .map(|(v, vertex)| (netlist.report_name(vertex.terminal), VertexId(v)))
        .collect();
    let vertex = |clock: &str, terminal: Terminal| {
        vertices
            .get(&netlist.report_name(terminal))
            .copied()
            .ok_or_else(|| SdcConversionError::MissingMaster {
                clock: clock.to_owned(),
            })
    };

    // The vertex each clock starts at.
    let mut starts: BTreeMap<VertexId, &str> = BTreeMap::new();
    for (name, clock) in clocks.iter() {
        for port in &clock.sources {
            if let Some(&at) = vertices.get(port) {
                starts.insert(at, name);
            }
        }
    }
    let mut targets = Vec::new();
    for &clock in generated {
        let Some(derived) = &clock.generated else {
            continue;
        };
        let target = vertex(&clock.name, derived.target)?;
        if starts.insert(target, &clock.name).is_some() {
            return Err(SdcConversionError::SharedGeneratedSource {
                clock: clock.name.clone(),
                pin: netlist.report_name(derived.target),
            });
        }
        targets.push((clock, derived));
    }

    let mut pending = Vec::new();
    for (clock, derived) in targets {
        let source = vertex(&clock.name, derived.source)?;
        let master = master(&graph, &starts, source, &clock.name, derived)?;
        pending.push((clock, derived, master));
    }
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
            let converted = derive(clock, derived, master, from, netlist);
            if clocks.insert(clock.name.clone(), converted).is_some() {
                return Err(SdcConversionError::DuplicateClock {
                    clock: clock.name.clone(),
                });
            }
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

/// The clock that reaches `source`: the clocks whose sources the netlist
/// leads back to from there, through nets and combinational arcs.
fn master(
    graph: &TimingGraph<'_>,
    starts: &BTreeMap<VertexId, &str>,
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
        // Another clock takes over where it starts.
        if let Some(&name) = starts.get(&v) {
            reached.insert(name);
            continue;
        }
        for edge in &graph.vertices[v.0].fanin {
            let edge = &graph.edges[edge.0];
            let passes = match &edge.kind {
                EdgeKind::Arc { arc, .. } => matches!(
                    arc.timing_type,
                    None | Some(
                        TimingType::Combinational
                            | TimingType::CombinationalRise
                            | TimingType::CombinationalFall
                    )
                ),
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

/// The clock `derived` makes of the clock `from`, called `master`.
fn derive(
    clock: &sdc::Clock,
    derived: &GeneratedClock,
    master: &str,
    from: &Clock,
    netlist: &Netlist<'_>,
) -> Clock {
    let period = from.period;
    let rise = from.waveform.first().copied().unwrap_or_default();
    let fall = from.waveform.get(1).copied().unwrap_or(rise + period / 2.0);
    let (rise, fall, period) = match derived.ratio {
        ClockRatio::Divide(n) => {
            let factor = f64::from(n);
            // A power of two counts edges of the master; any other factor
            // scales its waveform. OpenSTA 3.1.0 does both.
            if n > 1 && n.is_power_of_two() {
                (rise, rise + factor / 2.0 * period, factor * period)
            } else {
                (factor * rise, factor * fall, factor * period)
            }
        }
        ClockRatio::Multiply(n) => {
            let factor = f64::from(n);
            (rise / factor, fall / factor, period / factor)
        }
    };
    let waveform = if derived.invert {
        vec![fall, rise + period]
    } else {
        vec![rise, fall]
    };
    Clock {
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
        uncertainty: uncertainty(clock.uncertainty),
        port_uncertainty: BTreeMap::new(),
        generated: Some(GeneratedSource {
            master: master.to_owned(),
            stated_latency: clock.latency.source,
        }),
    }
}
