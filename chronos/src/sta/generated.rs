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

use std::borrow::Cow;
use std::collections::BTreeSet;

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
/// each analysis and each edge at that source, every pin before it, with how
/// much later the path reaches it late than early.
#[derive(Debug, Clone, Default)]
pub(super) struct SourcePath {
    pub(super) pins: [[Vec<(VertexId, f64)>; 2]; 2],
    /// The latency in ps under each analysis of each edge, where the
    /// master's path reaches the source.
    latency: [[Option<f64>; 2]; 2],
}

/// Where the master's path reaches a pin on one edge.
#[derive(Clone, Copy)]
struct Reached {
    /// The delay in ps from the edge of the master's waveform.
    latency: f64,
    /// The launch and the source edge of the master's waveform it left.
    waveform: (usize, Transition),
    from: From,
}

/// Paths reaching the same pin and pin transition can still differ in the
/// exception stages matched and the transition at the master's source.
#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    tag: Tag,
    master_edge: Transition,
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
        let latencies = {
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
                .filter(|(launch, _)| launch.clock.generated.is_some())
                .map(|(launch, path)| (launch.name.to_owned(), path.latency))
                .collect::<Vec<_>>()
        };
        let mut next = resolved.as_ref().clone();
        for (name, found) in latencies {
            let Some(clock) = next.clocks.get_mut(&name) else {
                continue;
            };
            let Some(source) = &clock.generated else {
                continue;
            };
            let stated = source.stated_latency.0;
            for (analysis, stated, values) in [
                (Analysis::Min, stated.min, &mut clock.latency.source.min),
                (Analysis::Max, stated.max, &mut clock.latency.source.max),
            ] {
                let [rise, fall] = found[analysis.index()];
                let stated = stated.unwrap_or_default();
                values.rise = stated.rise.or(rise).unwrap_or_default();
                values.fall = stated.fall.or(fall).unwrap_or_default();
            }
        }
        if next == *resolved {
            break;
        }
        resolved = Cow::Owned(next);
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
    pub(super) fn source_paths(&self) -> Result<Vec<SourcePath>, StaError> {
        let mut paths = vec![SourcePath::default(); self.launches.len()];
        let mut done = vec![false; self.launches.len()];
        for launch in 0..self.launches.len() {
            self.source_path(launch, &mut paths, &mut done)?;
        }
        Ok(paths)
    }

    /// Fills in `paths` for `launch`, after those of its master.
    fn source_path(
        &self,
        launch: usize,
        paths: &mut [SourcePath],
        done: &mut [bool],
    ) -> Result<(), StaError> {
        if std::mem::replace(&mut done[launch], true) {
            return Ok(());
        }
        let Some(source) = &self.launches[launch].clock.generated else {
            return Ok(());
        };
        let through = self.pin_or_port(&source.source).ok_or_else(|| {
            StaError::UnknownGeneratedMasterSource {
                clock: self.launches[launch].name.to_owned(),
                pin: source.source.clone(),
            }
        })?;
        let masters: Vec<usize> = (0..self.launches.len())
            .filter(|&at| self.launches[at].name == source.master)
            .collect();
        // An ideal master reaches every pin at its edge.
        let ideal = masters
            .iter()
            .all(|&at| self.launches[at].clock.propagation != ClockPropagation::Propagated);
        if ideal {
            return Ok(());
        }
        for &master in &masters {
            self.source_path(master, paths, done)?;
        }
        let mut reached = Vec::new();
        for analysis in ANALYSES {
            reached.push(self.reach(launch, source, through, analysis)?);
        }
        let target = self.launches[launch].port;
        let mut path = SourcePath::default();
        for edge in EDGES_BY_INDEX {
            let selected = source.master_edges.map(|edges| edges[edge.index()]);
            let ends = ANALYSES.map(|analysis| {
                worst(
                    analysis,
                    &reached[analysis.index()][target.0][edge.index()],
                    selected,
                )
            });
            let comparable =
                matches!(ends, [Some(early), Some(late)] if early.waveform.1 == late.waveform.1);
            for (analysis, end) in ANALYSES.into_iter().zip(ends) {
                let Some(end) = end else {
                    continue;
                };
                let at = &reached[analysis.index()];
                path.latency[analysis.index()][edge.index()] = Some(end.latency);
                // Walk back to the source of the master.
                let mut pins = Vec::new();
                let mut from = end.from;
                let mut here = (target, edge);
                loop {
                    match from {
                        From::Pin(v, edge, state) => {
                            let [early, late] = ANALYSES.map(|analysis| {
                                find(&reached[analysis.index()][v.0][edge.index()], state)
                                    .map(|at| (analysis, at.latency))
                            });
                            pins.push((v, spread(early, late)));
                            here = (v, edge);
                            match find(&at[v.0][edge.index()], state) {
                                Some(previous) => from = previous.from,
                                None => break,
                            }
                        }
                        From::Waveform => {
                            self.waveform_path(analysis, here, end.waveform, paths, &mut pins);
                            break;
                        }
                    }
                }
                // A ratio-based clock can select different master transitions
                // for the two bounds of this edge. Their upstream latencies
                // cannot be credited as the spread of a shared transition.
                if !comparable {
                    for (_, spread) in &mut pins {
                        *spread = 0.0;
                    }
                }
                pins.reverse();
                path.pins[analysis.index()][edge.index()] = pins;
            }
        }
        paths[launch] = path;
        Ok(())
    }

    /// Appends to `pins`, which runs from a generated clock's source back,
    /// the master's clock network before the pin and edge `here` and, where
    /// the master is generated too, the path to its own source.
    fn waveform_path(
        &self,
        analysis: Analysis,
        (v, edge): (VertexId, Transition),
        (master, source_edge): (usize, Transition),
        paths: &[SourcePath],
        pins: &mut Vec<(VertexId, f64)>,
    ) {
        let tag = ArrivalTag::Clock {
            launch: master,
            source_edge,
        };
        let Some(arrival) = self.arrivals[analysis.index()][v.0].get(tag, edge) else {
            return;
        };
        let Some(chain) = self.clock_chain(analysis, (v, edge, arrival)) else {
            return;
        };
        for at in chain.iter().rev().skip(1) {
            pins.push((at.0, self.spread_at(at)));
        }
        if let Some(&(_, first_edge, _)) = chain.first() {
            let before = &paths[master].pins[analysis.index()][first_edge.index()];
            pins.extend(before.iter().rev());
        }
    }

    /// How much later in ps the sweep reaches a pin of a clock network late
    /// than early.
    pub(super) fn spread_at(&self, at: &(VertexId, Transition, Arrival)) -> f64 {
        let [early, late] = ANALYSES.map(|analysis| {
            self.arrivals[analysis.index()][at.0 .0]
                .get(at.2.tag, at.1)
                .map(|kept| (analysis, kept.time))
        });
        spread(early, late)
    }

    /// The pins of the whole clock path of `launch` under `analysis` whose
    /// clock network is `chain`, from the source of its first master.
    pub(super) fn whole_clock_path(
        &self,
        analysis: Analysis,
        launch: usize,
        chain: &Trace,
    ) -> Vec<(VertexId, f64)> {
        let mut pins = chain.first().map_or_else(Vec::new, |&(_, edge, _)| {
            self.source_paths.get(launch).map_or_else(Vec::new, |path| {
                path.pins[analysis.index()][edge.index()].clone()
            })
        });
        pins.extend(chain.iter().map(|at| (at.0, self.spread_at(at))));
        pins
    }

    /// Where the master reaches each pin between its selected terminal
    /// `through` and the point where the generated clock starts. The clock
    /// waveforms already timed at `through` are the only seeds. A path that
    /// a false path naming only `-through` pins cuts is not followed. The
    /// slew at a pin is the one the sweep found there, the worst of every
    /// branch, whichever branch gives the latency.
    fn reach(
        &self,
        launch: usize,
        generated: &GeneratedSource,
        through: VertexId,
        analysis: Analysis,
    ) -> Result<Vec<[Slot; 2]>, StaError> {
        let target = self.launches[launch].port;
        let physical = &self.physical_slews[analysis.index()];
        let mut reached: Vec<[Slot; 2]> = vec![Default::default(); self.graph.vertices.len()];
        for edge in EDGES_BY_INDEX {
            let tag = self.exceptions.advance(0, through.0, edge);
            if self.exceptions.cuts_clock(tag) {
                continue;
            }
            for arrival in self.arrivals[analysis.index()][through.0].on_edge(edge) {
                let Some((clock, source_edge)) = arrival.tag.clock() else {
                    continue;
                };
                let at = &self.launches[clock];
                let Some(start) = at.clock.edge(source_edge) else {
                    continue;
                };
                if at.name == generated.master {
                    let state = State {
                        tag,
                        master_edge: source_edge,
                    };
                    let next = Reached {
                        latency: arrival.time - start,
                        waveform: (clock, source_edge),
                        from: From::Waveform,
                    };
                    keep(analysis, &mut reached[through.0][edge.index()], state, next);
                }
            }
        }
        for &v in &self.graph.order {
            if v == through {
                continue;
            }
            for to in EDGES_BY_INDEX {
                let mut slot = Slot::new();
                for &e in &self.graph.vertices[v.0].fanin {
                    let edge = &self.graph.edges[e.0];
                    if edge.is_three_state_control()
                        || (self.graph.latch_arc(edge).is_some() && !clock_to_output(edge))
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
                            let next = Reached {
                                latency: source.latency + delay,
                                waveform: source.waveform,
                                from: From::Pin(edge.from, from, state),
                            };
                            keep(
                                analysis,
                                &mut slot,
                                State {
                                    tag: next_tag,
                                    ..state
                                },
                                next,
                            );
                        }
                    }
                }
                reached[v.0][to.index()] = slot;
            }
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

fn worst(analysis: Analysis, slot: &Slot, selected: Option<Transition>) -> Option<Reached> {
    slot.iter()
        .filter(|(state, _)| selected.is_none_or(|edge| state.master_edge == edge))
        .map(|(_, reached)| *reached)
        .reduce(|kept, next| {
            if analysis.is_worse(kept.latency, next.latency) {
                kept
            } else {
                next
            }
        })
}

/// Merges `next` into the arrival of its state in `slot`.
fn keep(analysis: Analysis, slot: &mut Slot, state: State, next: Reached) {
    match slot.iter_mut().find(|at| at.0 == state) {
        Some(at) => {
            if !analysis.is_worse(at.1.latency, next.latency) {
                at.1 = next;
            }
        }
        None => slot.push((state, next)),
    }
}

/// How far apart the late and early times are, zero where either is missing.
fn spread(early: Option<(Analysis, f64)>, late: Option<(Analysis, f64)>) -> f64 {
    match (early, late) {
        (Some((_, early)), Some((_, late))) => (late - early).abs(),
        _ => 0.0,
    }
}
