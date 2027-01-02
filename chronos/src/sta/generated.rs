//! The source latency of a generated clock: the delay of its master's path
//! to the pin it starts at.
//!
//! The master's waveform reaches that pin through its clock network and the
//! divider, whose clock-to-output arc turns it into a signal the sweep
//! times as data. [`Analyzer::source_path`] therefore follows the netlist
//! on its own: from the master's waveform through the named `-source`
//! terminal and on to the pin, keeping the worst path under each analysis.
//! The analysis is run again with the latency found until it no longer
//! changes, which takes one more run for each clock in a chain of generated
//! clocks.
//!
//! Each selected insertion also records the clock spread at each of its
//! pins for reconvergence. Only master waveforms retained under both
//! analyses can contribute that spread.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::exceptions::Tag;
use super::{
    allow_missing_table, carries, clock_to_output, Analysis, AnalysisOptions, Analyzer, Arrival,
    ArrivalTag, ClockPropagation, GeneratedSource, StaError, TimingConstraints, Trace, Transition,
    VertexId, ANALYSES, EDGES_BY_INDEX,
};
use crate::graph::TimingGraph;
use crate::netlist::Netlist;
use crate::spef::Spef;

/// The pins of the master's path to the source of a generated clock: for
/// each analysis and each edge at that source, the path back to the
/// master, with the early/late spread on each pin transition.
#[derive(Debug, Clone, Default)]
pub(super) struct SourcePath {
    insertion: [[InsertionPath; 2]; 2],
    /// A required intermediate terminal restricts arrivals beyond it.
    through: Option<VertexId>,
    /// The latency in ps under each analysis of each edge, where the
    /// master's path reaches the source.
    latency: [[Option<f64>; 2]; 2],
}

/// One bound of a generated edge. The pins run from the generated source
/// back to its master, and the selected master waveform identifies the
/// preceding segment when that master is itself generated.
#[derive(Debug, Clone, Default)]
struct InsertionPath {
    pins: Vec<InsertionPin>,
    master: Option<Master>,
}

#[derive(Debug, Clone, Copy)]
struct InsertionPin {
    vertex: VertexId,
    edge: Transition,
    time: f64,
    /// Where the opposite bound would have to cross a sibling source.
    crossing: Option<Crossing>,
    /// This bound has itself crossed a sibling source.
    crossed: bool,
    spread: f64,
}

/// The last generated source crossed by an insertion and the clock
/// delay from that source to the current pin. An ordinary clock can
/// follow this segment only if an insertion retained it at the source.
#[derive(Debug, Clone, Copy)]
struct Crossing {
    vertex: VertexId,
    edge: Transition,
    delay: f64,
}

type Master = (usize, Transition);
type Retained = BTreeMap<(Master, VertexId), [MasterArrival; 2]>;

#[derive(Clone, Copy, Default)]
struct MasterArrival {
    time: Option<f64>,
    via_source: Option<f64>,
}

/// Master arrivals actually used by an insertion. The first pin starts
/// a new clock, so its own insertion only retains the master before it.
fn retained_arrivals(paths: &[SourcePath], analysis: Analysis) -> Retained {
    let mut retained = Retained::new();
    for source in paths {
        for path in &source.insertion[analysis.index()] {
            let Some(master) = path.master else { continue };
            let mut restricted = source.through.is_some();
            for pin in path.pins.iter().skip(1) {
                let arrivals = retained.entry((master, pin.vertex)).or_default();
                // Beyond a required intermediate terminal, keep the
                // constrained path separate. It can supply a missing
                // transition but cannot replace an ordinary master path.
                restricted &= source.through != Some(pin.vertex);
                let at = &mut arrivals[pin.edge.index()];
                let slot = if restricted {
                    &mut at.via_source
                } else {
                    &mut at.time
                };
                *slot = Some(slot.map_or(pin.time, |time| analysis.worst(time, pin.time)));
            }
        }
    }
    retained
}

/// The arrivals the insertion of one clock supplies beyond its named
/// `-source`, while it stays on the network of its master. OpenSTA 3.1.0
/// pairs the two bounds of one insertion this way where the generated
/// edge comes from the same edge of the master. Measurements with
/// inverting `-edges` follow the other arrivals at the pin instead.
fn constrained_arrivals(
    source: &SourcePath,
    analysis: Analysis,
) -> BTreeMap<(Master, VertexId, usize), f64> {
    let mut arrivals = BTreeMap::new();
    let Some(through) = source.through else {
        return arrivals;
    };
    for edge in EDGES_BY_INDEX {
        let path = &source.insertion[analysis.index()][edge.index()];
        let Some(master) = path.master.filter(|master| master.1 == edge) else {
            continue;
        };
        let beyond = path.pins.iter().take_while(|pin| pin.vertex != through);
        for pin in beyond.skip(1).filter(|pin| !pin.crossed) {
            arrivals
                .entry((master, pin.vertex, pin.edge.index()))
                .and_modify(|time| *time = analysis.worst(*time, pin.time))
                .or_insert(pin.time);
        }
    }
    arrivals
}

/// One pin on the clock network rooted at `source`. Two generated
/// siblings can share wires after one of them starts. Compare their
/// insertions only as far as they still belong to the same network.
pub(super) struct ClockPin {
    pub(super) vertex: VertexId,
    source: VertexId,
    spread: f64,
}

impl ClockPin {
    pub(super) fn common(&self, other: &Self) -> Option<f64> {
        if self.vertex != other.vertex || self.source != other.source {
            return None;
        }
        Some(self.spread.min(other.spread))
    }
}

/// Where the master's path reaches a pin on one edge.
#[derive(Clone, Copy)]
struct Reached {
    /// The delay in ps from the edge of the master's waveform.
    latency: f64,
    /// Arrival in the same frame as the propagated master. Accumulating
    /// it from the waveform avoids a spurious spread from subtracting
    /// and adding back the phase at a reconvergent pin.
    time: f64,
    crossing: Option<Crossing>,
    from: From,
}

/// Paths reaching the same pin and pin transition can still differ in the
/// exception stages matched and the transition at the master's source.
#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    tag: Tag,
    /// The physical source of the master and the transition that left it.
    waveform: Master,
}

/// The worst arrival of each state at one pin on one edge.
type Slot = Vec<(State, Reached)>;

#[derive(Clone, Copy)]
enum From {
    /// The master's waveform is here.
    Waveform,
    Pin(VertexId, Transition, State),
}

/// `constraints` with the source latency of every generated clock filled in.
pub(super) fn resolve<'c>(
    netlist: &Netlist<'_>,
    graph: &TimingGraph<'_>,
    constraints: &'c TimingConstraints,
    spef: Option<&Spef>,
    options: &AnalysisOptions,
) -> Result<Cow<'c, TimingConstraints>, StaError> {
    let generated = check(constraints)?;
    let mut resolved = Cow::Borrowed(constraints);
    // One run settles each clock of a chain in turn.
    for _ in 0..generated {
        // The source latency of each generated clock, as it is and as the
        // paths of this run make it.
        let updates = {
            let mut analyzer = Analyzer::new(netlist, graph, &resolved, spef, options)?;
            analyzer.check_numbers()?;
            analyzer.starts = analyzer.find_starts()?;
            let endpoints = analyzer.endpoints()?;
            analyzer.propagate(&endpoints, None)?;
            let paths = analyzer.source_paths()?;
            analyzer
                .launches
                .iter()
                .zip(paths)
                .filter_map(|(launch, path)| {
                    let stated = launch.clock.generated.as_ref()?.stated_latency.0;
                    let current = launch.clock.latency.source;
                    let mut next = current;
                    for (analysis, stated, values) in [
                        (Analysis::Min, stated.min, &mut next.min),
                        (Analysis::Max, stated.max, &mut next.max),
                    ] {
                        let [rise, fall] = path.latency[analysis.index()];
                        let stated = stated.unwrap_or_default();
                        values.rise = stated.rise.or(rise).unwrap_or_default();
                        values.fall = stated.fall.or(fall).unwrap_or_default();
                    }
                    Some((launch.name.to_owned(), current, next))
                })
                .collect::<Vec<_>>()
        };
        // Constraints holding a NaN do not equal themselves, and then never
        // count as settled.
        #[allow(clippy::eq_op)]
        let settled =
            updates.iter().all(|(_, current, next)| current == next) && *resolved == *resolved;
        if settled {
            break;
        }
        // Copies the caller's constraints on the first update only.
        let constraints = resolved.to_mut();
        for (name, _, next) in updates {
            if let Some(clock) = constraints.clocks.get_mut(&name) {
                clock.latency.source = next;
            }
        }
    }
    Ok(resolved)
}

/// The number of generated clocks, each with one source and a master that
/// leads back to a clock that is not generated.
fn check(constraints: &TimingConstraints) -> Result<usize, StaError> {
    let mut count = 0;
    for (name, clock) in &constraints.clocks {
        if clock.generated.is_none() {
            continue;
        }
        count += 1;
        if clock.sources.len() != 1 {
            return Err(StaError::GeneratedClockSources {
                clock: name.clone(),
            });
        }
        let mut seen = BTreeSet::from([name]);
        let mut at = clock;
        while let Some(source) = &at.generated {
            let Some((master, next)) = constraints.clocks.get_key_value(&source.master) else {
                return Err(StaError::UnknownMasterClock {
                    clock: name.clone(),
                    master: source.master.clone(),
                });
            };
            if !seen.insert(master) {
                return Err(StaError::GeneratedClockLoop {
                    clock: name.clone(),
                });
            }
            at = next;
        }
    }
    Ok(count)
}

impl Analyzer<'_, '_> {
    /// By launch, the master's path to the source of each generated clock,
    /// empty for any other clock.
    fn source_paths(&self) -> Result<Vec<SourcePath>, StaError> {
        (0..self.launches.len())
            .map(|launch| self.source_path(launch))
            .collect()
    }

    /// Filter only after the generated latencies have settled. Both the
    /// launch and capture walks use these same spreads at every generation.
    pub(super) fn reconvergence_paths(&self) -> Result<Vec<SourcePath>, StaError> {
        let mut paths = self.source_paths()?;
        if self.clock_reconvergence {
            self.retain_shared_spreads(&mut paths);
        }
        Ok(paths)
    }

    /// Pair each insertion arrival with the opposite bound on the same
    /// master and local transition. An ordinary arrival can differ from
    /// the insertion search because it stops at other clock sources.
    fn retain_shared_spreads(&self, paths: &mut [SourcePath]) {
        for analysis in ANALYSES {
            let opposite = analysis.opposite();
            let retained = retained_arrivals(paths, opposite);
            for source in paths.iter_mut() {
                let own = constrained_arrivals(source, opposite);
                let masters = source.insertion[opposite.index()]
                    .each_ref()
                    .map(|path| path.master);
                for path in &mut source.insertion[analysis.index()] {
                    let Some(master) = path.master else { continue };
                    let selected_by_clock = masters.contains(&Some(master));
                    let tag = ArrivalTag::Clock {
                        launch: master.0,
                        source_edge: master.1,
                    };
                    for pin in &mut path.pins {
                        // Either local transition retains the waveform,
                        // but only the matching one supplies a time.
                        let at_pin = retained.get(&(master, pin.vertex));
                        if at_pin.is_none() && !selected_by_clock {
                            continue;
                        }
                        let selected = at_pin
                            .map(|times| times[pin.edge.index()])
                            .unwrap_or_default();
                        let ordinary = self.arrivals[opposite.index()][pin.vertex.0]
                            .get(tag, pin.edge)
                            .map(|at| at.time);
                        // An earlier mux can feed another branch after a
                        // retained crossing. Never use the delay before
                        // that source from an unselected insertion.
                        let continued = pin.crossing.and_then(|crossing| {
                            let times = retained.get(&(master, crossing.vertex))?;
                            Some(times[crossing.edge.index()].time? + crossing.delay)
                        });
                        // Both bounds of one insertion pass through its
                        // -source. Other paths count only where it has no
                        // such counterpart on the master's network.
                        let other = own
                            .get(&(master, pin.vertex, pin.edge.index()))
                            .copied()
                            .or_else(|| {
                                [selected.time, ordinary, continued]
                                    .into_iter()
                                    .flatten()
                                    .reduce(|a, b| opposite.worst(a, b))
                            })
                            .or(selected.via_source);
                        pin.spread = other.map_or(0.0, |time| (pin.time - time).abs());
                    }
                }
            }
        }
    }

    fn source_path(&self, launch: usize) -> Result<SourcePath, StaError> {
        let mut path = SourcePath::default();
        let Some(source) = &self.launches[launch].clock.generated else {
            return Ok(path);
        };
        let target = self.launches[launch].port;
        let through = self.pin_or_port(&source.source).ok_or_else(|| {
            StaError::UnknownGeneratedMasterSource {
                clock: self.launches[launch].name.to_owned(),
                pin: source.source.clone(),
            }
        })?;
        // A sibling generated clock can stop ordinary propagation on a
        // branch before -source. Trace the entire insertion from the
        // master's ports so the selected path includes that branch too.
        let seeds: BTreeSet<_> = self
            .launches
            .iter()
            .filter(|at| {
                at.name == source.master && at.clock.propagation == ClockPropagation::Propagated
            })
            .map(|at| at.port)
            .collect();
        if seeds.is_empty() {
            // An ideal master reaches every pin at its edge.
            return Ok(path);
        }
        if through != target
            && self.graph.vertices[through.0].level >= self.graph.vertices[target.0].level
        {
            return Ok(path);
        }
        if through != target && !seeds.contains(&through) {
            path.through = Some(through);
        }
        let mut reached = Vec::new();
        for analysis in ANALYSES {
            reached.push(self.reach(target, source, &seeds, through, analysis)?);
        }
        for edge in EDGES_BY_INDEX {
            let selected = source.master_edges.map(|edges| edges[edge.index()]);
            for analysis in ANALYSES {
                let at = &reached[analysis.index()];
                let Some((state, end)) = worst(analysis, &at[target.0][edge.index()], selected)
                else {
                    continue;
                };
                path.latency[analysis.index()][edge.index()] = Some(end.latency);
                // Walk back to the source of the master.
                let insertion = &mut path.insertion[analysis.index()][edge.index()];
                insertion.master = Some(state.waveform);
                let pins = &mut insertion.pins;
                // The source belongs to two networks. Keep its master
                // arrival too, for a check between sibling insertions.
                let (mut v, mut edge, mut state) = (target, edge, state);
                while let Some(here) = find(&at[v.0][edge.index()], state) {
                    let other = &reached[analysis.opposite().index()][v.0][edge.index()];
                    pins.push(InsertionPin {
                        vertex: v,
                        edge,
                        time: here.time,
                        crossing: find(other, state).and_then(|at| at.crossing),
                        crossed: here.crossing.is_some(),
                        spread: 0.0,
                    });
                    match here.from {
                        From::Pin(pin, transition, prior) => {
                            (v, edge, state) = (pin, transition, prior)
                        }
                        From::Waveform => break,
                    }
                }
            }
        }
        Ok(path)
    }

    /// How much later in ps the sweep reaches a pin of a clock network late
    /// than early.
    fn spread_at(&self, at: &(VertexId, Transition, Arrival)) -> f64 {
        let [early, late] = ANALYSES.map(|analysis| {
            self.arrivals[analysis.index()][at.0 .0]
                .get(at.2.tag, at.1)
                .map(|kept| kept.time)
        });
        spread(early, late)
    }

    /// Follow the source edge of the clock network through each selected
    /// insertion, including when the edge at the register pin is inverted.
    pub(super) fn whole_clock_path(
        &self,
        analysis: Analysis,
        (mut clock, mut edge): (usize, Transition),
        chain: &Trace,
    ) -> Vec<ClockPin> {
        let mut pins: Vec<_> = chain
            .iter()
            .rev()
            .map(|at| ClockPin {
                vertex: at.0,
                source: self.launches[clock].port,
                spread: self.spread_at(at),
            })
            .collect();
        while let Some(source) = self.source_paths.get(clock) {
            let insertion = &source.insertion[analysis.index()][edge.index()];
            let Some(master) = insertion.master else {
                break;
            };
            pins.extend(insertion.pins.iter().map(|pin| ClockPin {
                vertex: pin.vertex,
                source: self.launches[master.0].port,
                spread: pin.spread,
            }));
            (clock, edge) = master;
        }
        pins.reverse();
        pins
    }

    /// The master waveforms at one of the master's source ports.
    fn seed_master(
        &self,
        master: &str,
        port: VertexId,
        analysis: Analysis,
        slots: &mut [Slot; 2],
    ) -> Result<(), StaError> {
        for edge in EDGES_BY_INDEX {
            let tag = self.exceptions.advance(0, port.0, edge);
            if self.exceptions.cuts_clock(tag) {
                continue;
            }
            for arrival in self.arrivals[analysis.index()][port.0].on_edge(edge) {
                let Some((clock, source_edge)) = arrival.tag.clock() else {
                    continue;
                };
                let at = &self.launches[clock];
                let Some(start) = self.constraints.clock_edge(at.clock, source_edge) else {
                    continue;
                };
                if at.name == master {
                    let state = State {
                        tag,
                        waveform: (clock, source_edge),
                    };
                    let next = Reached {
                        latency: arrival.time - start,
                        time: arrival.time,
                        crossing: None,
                        from: From::Waveform,
                    };
                    self.keep(port, analysis, slots, edge, state, next)?;
                }
            }
        }
        Ok(())
    }

    /// Merges `next` into the arrival of its state at `v`. A new state
    /// counts against the same limit as an arrival of the sweep.
    fn keep(
        &self,
        v: VertexId,
        analysis: Analysis,
        slots: &mut [Slot; 2],
        edge: Transition,
        state: State,
        next: Reached,
    ) -> Result<(), StaError> {
        let kept: usize = slots.iter().map(Vec::len).sum();
        let slot = &mut slots[edge.index()];
        match slot.iter_mut().find(|at| at.0 == state) {
            Some(at) => {
                if !analysis.is_worse(at.1.latency, next.latency) {
                    at.1 = next;
                }
            }
            None if kept >= self.max_arrivals_per_vertex => {
                return Err(StaError::ArrivalBudget {
                    pin: self.netlist.report_name(self.graph.vertices[v.0].terminal),
                    analysis,
                    arrivals: kept + 1,
                    limit: self.max_arrivals_per_vertex,
                });
            }
            None => slot.push((state, next)),
        }
        Ok(())
    }

    /// The pins with a path to `target`, itself included.
    fn leads_to(&self, target: VertexId) -> Vec<bool> {
        let mut leads = vec![false; self.graph.vertices.len()];
        let mut pending = vec![target];
        while let Some(v) = pending.pop() {
            if !std::mem::replace(&mut leads[v.0], true) {
                let fanin = &self.graph.vertices[v.0].fanin;
                pending.extend(fanin.iter().map(|e| self.graph.edges[e.0].from));
            }
        }
        leads
    }

    /// Where the master reaches each pin between the seeds and the point
    /// where the generated clock starts. A false path naming only `-through`
    /// pins cuts the insertion path. The slew at a pin is the worst the
    /// sweep found there, whichever branch gives the latency. A pin that
    /// would keep more arrivals than the options allow is an error.
    fn reach(
        &self,
        target: VertexId,
        generated: &GeneratedSource,
        seeds: &BTreeSet<VertexId>,
        through: VertexId,
        analysis: Analysis,
    ) -> Result<Vec<[Slot; 2]>, StaError> {
        let source_level = self.graph.vertices[through.0].level;
        let physical = &self.physical_slews[analysis.index()];
        let mut reached: Vec<[Slot; 2]> = vec![Default::default(); self.graph.vertices.len()];
        // A pin off the way to the target must not use up the limit.
        let leads = self.leads_to(target);
        for &v in self.graph.order.iter().filter(|v| leads[v.0]) {
            let vertex = &self.graph.vertices[v.0];
            let downstream = vertex.level > source_level;
            if !downstream && seeds.contains(&v) {
                self.seed_master(&generated.master, v, analysis, &mut reached[v.0])?;
                continue;
            }
            // Only the clock network can feed a separate -source pin.
            // Beyond it, a divider may also contribute clock-to-output
            // delay unless the insertion is explicitly combinational.
            let network_only = generated.combinational || (!downstream && through != target);
            let starts_clock = self.generated_at(v);
            let mut slots: [Slot; 2] = Default::default();
            for to in EDGES_BY_INDEX {
                for &e in &vertex.fanin {
                    let edge = &self.graph.edges[e.0];
                    // Every arc advances a level. The first arc past
                    // -source's level must leave that very terminal.
                    if downstream
                        && edge.from != through
                        && self.graph.vertices[edge.from.0].level <= source_level
                    {
                        continue;
                    }
                    if edge.is_three_state_control()
                        || (self.graph.latch_arc(edge).is_some() && !clock_to_output(edge))
                        || (network_only && clock_to_output(edge))
                    {
                        continue;
                    }
                    for from in EDGES_BY_INDEX {
                        if !carries(edge, from, to) {
                            continue;
                        }
                        let Some(slew) = physical[edge.from.0][from.index()] else {
                            continue;
                        };
                        for &(state, source) in &reached[edge.from.0][from.index()] {
                            let next_tag = self.exceptions.advance(state.tag, v.0, to);
                            if self.exceptions.cuts_clock(next_tag) {
                                continue;
                            }
                            let timing = self.physical_timing(edge, slew, to);
                            let Some((delay, _)) = allow_missing_table(timing)? else {
                                continue;
                            };
                            // The whole insertion path is a clock path,
                            // the clock-to-output arc of a divider too.
                            let delay = self.finite_at(
                                v,
                                "scaled delay",
                                delay * self.path_derate(e, analysis, true),
                            )?;
                            let crossing = if starts_clock {
                                Some(Crossing {
                                    vertex: v,
                                    edge: to,
                                    delay: 0.0,
                                })
                            } else if clock_to_output(edge) {
                                None
                            } else {
                                source.crossing.map(|at| Crossing {
                                    delay: at.delay + delay,
                                    ..at
                                })
                            };
                            let next = Reached {
                                latency: source.latency + delay,
                                time: source.time + delay,
                                crossing,
                                from: From::Pin(edge.from, from, state),
                            };
                            let state = State {
                                tag: next_tag,
                                ..state
                            };
                            self.keep(v, analysis, &mut slots, to, state, next)?;
                        }
                    }
                }
            }
            reached[v.0] = slots;
            if v == target {
                break;
            }
        }
        Ok(reached)
    }
}

fn find(slot: &Slot, state: State) -> Option<Reached> {
    slot.iter().find(|at| at.0 == state).map(|at| at.1)
}

fn worst(
    analysis: Analysis,
    slot: &Slot,
    selected: Option<Transition>,
) -> Option<(State, Reached)> {
    slot.iter()
        .filter(|(state, _)| selected.is_none_or(|edge| state.waveform.1 == edge))
        .copied()
        .reduce(|kept, next| {
            if analysis.is_worse(kept.1.latency, next.1.latency) {
                kept
            } else {
                next
            }
        })
}

/// How far apart the late and early times are, zero where either is missing.
fn spread(early: Option<f64>, late: Option<f64>) -> f64 {
    match (early, late) {
        (Some(early), Some(late)) => (late - early).abs(),
        _ => 0.0,
    }
}
