//! A clock waveform and a clock timed as data can traverse the same pin
//! with different slews. Find the consumers of each before reading delay
//! tables. A clock feeds physical slew at a data reconvergence even when
//! only the other input to the gate matches the timing exception.

use super::{
    carries, clock_to_output, exceptions, Analysis, Analyzer, Edge, End, Endpoint, Exception,
    StartSource, Transition, VertexId, EDGES_BY_INDEX,
};
use crate::graph::EdgeKind;
use crate::sdc::Path;

#[derive(Clone, Copy, Default)]
pub(super) struct ClockUses {
    /// Reachable from a clock port, including edges absent from its waveform.
    pub(super) clock_branch: bool,
    /// A clock branch reaches this polarity through a slew-only dependency.
    /// It can contribute to delay calculation without carrying a timing tag.
    slew_only_clock: bool,
    /// An edge of a clock waveform can reach this pin and polarity.
    pub(super) waveform: bool,
    /// An active clock edge can reach the pin as data, including through a
    /// three-state control arc that the clock network itself cannot cross.
    pub(super) clock_data: bool,
    pub(super) network: bool,
    pub(super) data: bool,
    /// Data reconvergence needs the physical slew along this branch.
    pub(super) physical: bool,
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

    /// Which edges of a clock waveform would reach each vertex if the graph
    /// still had the edges that disabled timing left out of it.
    pub(super) fn uncut_clocks(&self) -> Vec<[bool; 2]> {
        let mut removed = vec![Vec::new(); self.graph.vertices.len()];
        for edge in &self.graph.removed {
            removed[edge.from.0].push(edge);
        }
        let mut reached = vec![[false; 2]; removed.len()];
        let mut pending: Vec<_> = self
            .launches
            .iter()
            .flat_map(|launch| {
                EDGES_BY_INDEX
                    .into_iter()
                    .filter(|&edge| launch.clock.waveform.get(edge.index()).is_some())
                    .map(|edge| (launch.port, edge))
            })
            .collect();
        while let Some((v, from)) = pending.pop() {
            if std::mem::replace(&mut reached[v.0][from.index()], true) {
                continue;
            }
            let vertex = &self.graph.vertices[v.0];
            // A clock waveform crosses neither into a register's data nor
            // from the data pin of a latch.
            let data_pin = vertex.latch.is_some_and(|latch| latch.data == v);
            let kept = vertex.fanout.iter().map(|e| &self.graph.edges[e.0]);
            for edge in kept.chain(removed[v.0].iter().copied()) {
                if edge.is_three_state_control()
                    || clock_to_output(edge)
                    || (data_pin && matches!(edge.kind, EdgeKind::Arc { .. }))
                {
                    continue;
                }
                for to in EDGES_BY_INDEX {
                    if carries(edge, from, to) {
                        pending.push((edge.to, to));
                    }
                }
            }
        }
        reached
    }

    /// A non-sequential check only makes a timing endpoint when a waveform
    /// reaches the reference edge. Otherwise the pin can still carry data.
    pub(super) fn active_endpoint(&self, endpoint: &Endpoint<'_>, uses: &[[ClockUses; 2]]) -> bool {
        !matches!(endpoint.kind, End::Checks)
            || self.graph.vertices[endpoint.vertex.0]
                .checks
                .iter()
                .any(|check| {
                    !check.timing_type.is_non_sequential()
                        || uses
                            .get(check.related.0)
                            .is_some_and(|at| at[Transition::Rise.index()].waveform)
                })
    }

    pub(super) fn clock_uses(&self, endpoints: &[Endpoint<'_>]) -> Vec<[ClockUses; 2]> {
        // In graph order find where ordinary data and a clock meet. A
        // clock-to-Q edge takes a waveform as input and produces data.
        let mut uses = vec![[ClockUses::default(); 2]; self.starts.len()];
        for &v in &self.graph.order {
            let starts = &self.starts[v.0];
            // A generated clock's pin takes nothing from what drives it.
            let generated = self.generated_at(v).is_some();
            let clock_port = starts
                .first()
                .is_some_and(|s| matches!(s.source, StartSource::Clock(..)));
            let physical_root = !clock_port && self.delay_root(&self.graph.vertices[v.0]);
            for to in EDGES_BY_INDEX {
                let mut at = ClockUses {
                    clock_branch: clock_port,
                    physical: physical_root,
                    ..ClockUses::default()
                };
                for start in starts {
                    match start.source {
                        StartSource::Clock(launch, _) => {
                            at.waveform = self.launches[launch]
                                .clock
                                .waveform
                                .get(to.index())
                                .is_some();
                            at.clock_data = at.waveform;
                        }
                        StartSource::Delay(delay, _) => {
                            at.data |= [Analysis::Min, Analysis::Max].iter().any(|&a| {
                                delay
                                    .value(super::sdc_edge(to), super::sdc_bound(a))
                                    .is_some()
                            });
                        }
                        StartSource::Unclocked(_) => at.data = true,
                        StartSource::PathDelayOnly => {}
                    }
                }
                // A disabled output passes a transition to its load without
                // launching a data path or a clock waveform there.
                if let Some(driver) = self.graph.vertices[v.0].slew_from {
                    let source = uses[driver.0][to.index()];
                    at.physical |= source.physical;
                    at.slew_only_clock |= source.clock_branch || source.slew_only_clock;
                }
                let fanin = (!generated).then(|| self.fanin_transitions(v, to));
                for (edge, from) in fanin.into_iter().flatten() {
                    let source = uses[edge.from.0][from.index()];
                    if clock_to_output(edge) {
                        at.data |= source.waveform;
                        // Q supplies a physical slew only if its clock pin can switch.
                        at.physical |= source.waveform || source.physical || source.slew_only_clock;
                    } else {
                        at.clock_branch |= source.clock_branch;
                        at.slew_only_clock |= source.slew_only_clock;
                        at.clock_data |= source.clock_data;
                        at.waveform |= source.waveform
                            && !edge.is_three_state_control()
                            && self.graph.latch_arc(edge).is_none();
                        at.data |= source.data;
                        at.physical |= source.physical;
                    }
                }
                uses[v.0][to.index()] = at;
            }
        }
        // A generated clock starts with the transition of the arcs that
        // drive its pin, also where its master is ideal.
        for (v, at) in uses.iter_mut().enumerate() {
            if self.generated_at(VertexId(v)).is_some() {
                at.iter_mut().for_each(|at| at.physical = true);
            }
        }
        // A clock-only output with no output delay needs a matching bound
        // before a clock can launch a timed data path to it.
        let mut clock_only_outputs = Vec::new();
        for endpoint in endpoints {
            let v = endpoint.vertex;
            if !self.active_endpoint(endpoint, &uses) {
                continue;
            }
            for to in EDGES_BY_INDEX {
                let at = &mut uses[v.0][to.index()];
                match endpoint.kind {
                    End::Output([]) if at.clock_data && !at.data => {
                        clock_only_outputs.push((v, to))
                    }
                    End::Output([]) => {}
                    _ => at.data = true,
                }
            }
        }
        // Reconvergence with any data input creates a demand for the
        // clock branch's physical slew, even if only a delay bound times
        // that data path. Timing tags still follow the endpoint rules.
        for at in uses.iter_mut().flatten() {
            at.data &= at.clock_data;
            // A retained slew can bring either side of a data/clock meeting
            // across the cut. It can also meet a live clock branch as a
            // physical transition with no waveform of its own.
            let data_meets_clock = at.physical && (at.clock_branch || at.slew_only_clock);
            at.physical = data_meets_clock || (at.slew_only_clock && at.clock_branch);
        }
        if !clock_only_outputs.is_empty() {
            for exception in &self.constraints.exceptions {
                if let Exception::MaxDelay(bound) | Exception::MinDelay(bound) = exception {
                    let path = exceptions::wire_selectors(self.netlist, &bound.path);
                    self.mark_bounded_outputs(&path, &clock_only_outputs, &mut uses);
                }
            }
        }

        // Walk back from the consumers. A register or an untimed branch
        // keeps its network waveform. A data endpoint consumes reachable
        // waveform edges, while reconvergent data can need either polarity.
        // A pin with a pulse width or period limit consumes the waveform.
        let limited = self.limited_vertices();
        for &v in self.graph.order.iter().rev() {
            for to in EDGES_BY_INDEX {
                let at = &mut uses[v.0][to.index()];
                at.network |= self.graph.vertices[v.0].takes_clock(to) || limited[v.0] || !at.data;
                let needed = *at;
                let generated = self.generated_at(v).is_some();
                if let Some(driver) = self.graph.vertices[v.0].slew_from {
                    uses[driver.0][to.index()].physical |= needed.physical;
                }
                for (edge, from) in self.fanin_transitions(v, to) {
                    if !clock_to_output(edge) {
                        let source = &mut uses[edge.from.0][from.index()];
                        source.data |= needed.data && source.clock_data && !generated;
                        // A generated clock starts a new waveform, but its
                        // incoming master can still capture a gating check.
                        source.network |=
                            (needed.network || generated) && !edge.is_three_state_control();
                        source.physical |= needed.physical;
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
                if launch.clock.waveform.get(edge.index()).is_some()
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
