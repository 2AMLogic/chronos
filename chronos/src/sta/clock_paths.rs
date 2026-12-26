//! A clock waveform and a clock timed as data can traverse the same pin
//! with different slews. Find the consumers of each before reading delay
//! tables. A clock feeds physical slew at a data reconvergence even when
//! only the other input to the gate matches the timing exception.

use super::{
    carries, clock_to_output, exceptions, Analyzer, Edge, End, Endpoint, Exception, InputReference,
    Start, StartSource, Transition, VertexId, EDGES_BY_INDEX,
};
use crate::sdc::Path;

#[derive(Clone, Copy, Default)]
pub(super) struct ClockUses {
    pub(super) network: bool,
    pub(super) data: bool,
}

impl Analyzer<'_, '_> {
    fn fanin_transitions(
        &self,
        v: VertexId,
        to: Transition,
    ) -> impl Iterator<Item = (&Edge<'_>, Transition)> + '_ {
        self.graph.vertices[v.0]
            .fanin
            .iter()
            .map(|e| &self.graph.edges[e.0])
            .flat_map(move |edge| {
                EDGES_BY_INDEX
                    .into_iter()
                    .filter(move |&from| carries(edge, from, to))
                    .map(move |from| (edge, from))
            })
    }

    pub(super) fn clock_uses(
        &self,
        starts: &[Option<Start<'_>>],
        endpoints: &[Endpoint<'_>],
    ) -> Vec<[ClockUses; 2]> {
        // In graph order find where ordinary data and a clock meet. A
        // clock-to-Q edge takes a waveform as input and produces data.
        let mut uses = vec![[ClockUses::default(); 2]; starts.len()];
        for &v in &self.graph.order {
            for to in EDGES_BY_INDEX {
                let mut at = ClockUses::default();
                if let Some(start) =
                    starts[v.0].filter(|s| s.time[to.index()].iter().any(Option::is_some))
                {
                    match start.source {
                        StartSource::Clock(_) => at.network = true,
                        StartSource::Input(reference) => {
                            at.data = *reference != InputReference::PathDelayOnly
                        }
                    }
                }
                for (edge, from) in self.fanin_transitions(v, to) {
                    let source = uses[edge.from.0][from.index()];
                    if clock_to_output(edge) {
                        at.data |= source.network;
                    } else {
                        at.network |= source.network;
                        at.data |= source.data;
                    }
                }
                uses[v.0][to.index()] = at;
            }
        }
        // Only a clock-only output with no output delay needs a bound
        // to establish a data use. At a shared pin both inputs already
        // contribute physical slew, independently of timing exceptions.
        let mut clock_only_outputs = Vec::new();
        for endpoint in endpoints {
            let v = endpoint.vertex;
            for to in EDGES_BY_INDEX {
                let at = &mut uses[v.0][to.index()];
                match endpoint.kind {
                    End::Output(None) if at.network && !at.data => clock_only_outputs.push((v, to)),
                    End::Output(None) => {}
                    _ => at.data = true,
                }
            }
        }
        // Convert source reachability to demand for a data or network arrival.
        for at in uses.iter_mut().flatten() {
            at.data &= at.network;
            at.network = false;
        }
        if !clock_only_outputs.is_empty() {
            for exception in &self.constraints.exceptions {
                if let Exception::MaxDelay(bound) | Exception::MinDelay(bound) = exception {
                    self.mark_bounded_outputs(&bound.path, &clock_only_outputs, &mut uses);
                }
            }
        }

        // Walk back from the consumers. A register or an untimed branch
        // keeps its network waveform; a data consumer needs physical delays.
        for &v in self.graph.order.iter().rev() {
            for to in EDGES_BY_INDEX {
                let at = &mut uses[v.0][to.index()];
                at.network |= self.graph.vertices[v.0].clock || !at.data;
                let needed = *at;
                for (edge, from) in self.fanin_transitions(v, to) {
                    if !clock_to_output(edge) {
                        let source = &mut uses[edge.from.0][from.index()];
                        source.data |= needed.data;
                        source.network |= needed.network;
                    }
                }
            }
        }
        uses
    }

    /// An output without an output delay consumes a clock as data only if
    /// a bound can time a path to it. For each pin edge keep the longest
    /// prefix of the ordered through stages reached from a matching clock
    /// port. A longer prefix can take every suffix a shorter one can.
    fn mark_bounded_outputs(
        &self,
        path: &Path,
        outputs: &[(VertexId, Transition)],
        uses: &mut [[ClockUses; 2]],
    ) {
        let targets: Vec<_> = outputs
            .iter()
            .copied()
            .filter(|&(v, edge)| {
                path.to.as_ref().is_none_or(|to| {
                    exceptions::matches_endpoint(self.netlist, to, self.terminal(v.0), edge, None)
                })
            })
            .collect();
        if targets.is_empty() {
            return;
        }

        let mut matched = vec![[None; 2]; uses.len()];
        for launch in &self.launches {
            let port = self.terminal(launch.port.0);
            for edge in EDGES_BY_INDEX {
                if launch.clock.edge(edge).is_some()
                    && path.from.as_ref().is_none_or(|from| {
                        exceptions::matches_endpoint(
                            self.netlist,
                            from,
                            port,
                            edge,
                            Some((launch.name, edge)),
                        )
                    })
                {
                    matched[launch.port.0][edge.index()] = Some(0);
                }
            }
        }
        if matched.iter().flatten().all(Option::is_none) {
            return;
        }
        for &v in &self.graph.order {
            for to in EDGES_BY_INDEX {
                let prefix = self
                    .fanin_transitions(v, to)
                    .filter(|(edge, _)| !clock_to_output(edge))
                    .filter_map(|(edge, from)| matched[edge.from.0][from.index()])
                    .chain(matched[v.0][to.index()])
                    .max();
                matched[v.0][to.index()] = prefix.map(|n| {
                    let advances = path.through.get(n).is_some_and(|stage| {
                        exceptions::matches_stage(self.netlist, stage, self.terminal(v.0), to)
                    });
                    n + usize::from(advances)
                });
            }
        }
        for (v, edge) in targets {
            if matched[v.0][edge.index()] == Some(path.through.len()) {
                uses[v.0][edge.index()].data = true;
            }
        }
    }
}
