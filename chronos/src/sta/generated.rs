//! The source latency of a generated clock: the delay of its master's path
//! to the pin it starts at.
//!
//! The master's waveform reaches that pin through its clock network and the
//! divider, whose clock-to-output arc turns it into a signal the sweep
//! times as data. [`Analyzer::source_path`] therefore follows the netlist
//! on its own: from the arrivals of the master's waveform on, through every
//! arc to the pin, the worst of them under each analysis. The analysis is
//! run again with the latency found until it no longer changes, which takes
//! one more run for each clock in a chain of generated clocks.

use std::borrow::Cow;
use std::collections::BTreeSet;

use super::{
    allow_missing_table, carries, clock_to_output, Analysis, AnalysisOptions, Analyzer, Arrival,
    ArrivalTag, ClockPropagation, StaError, TimingConstraints, Trace, Transition, VertexId,
    ANALYSES, EDGES_BY_INDEX,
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
    slew: f64,
    from: From,
}

#[derive(Clone, Copy)]
enum From {
    /// The master's waveform is here: the launch and the source edge of its
    /// arrival in the sweep.
    Waveform(usize, Transition),
    Pin(VertexId, Transition),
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
                let found = found[analysis.index()];
                if stated.and_then(|stated| stated.rise).is_none() {
                    values.rise = found[Transition::Rise.index()].unwrap_or_default();
                }
                if stated.and_then(|stated| stated.fall).is_none() {
                    values.fall = found[Transition::Fall.index()].unwrap_or_default();
                }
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
            reached.push(self.reach(launch, &source.master, analysis)?);
        }
        let target = self.launches[launch].port;
        let mut path = SourcePath::default();
        for analysis in ANALYSES {
            for edge in EDGES_BY_INDEX {
                let at = &reached[analysis.index()];
                let Some(end) = at[target.0][edge.index()] else {
                    continue;
                };
                path.latency[analysis.index()][edge.index()] = Some(end.latency);
                // Walk back to the source of the master.
                let mut pins = Vec::new();
                let mut from = end.from;
                // The pin and the edge the walk back is at.
                let mut here = (target, edge);
                loop {
                    match from {
                        From::Pin(v, edge) => {
                            let [early, late] = ANALYSES.map(|analysis| {
                                reached[analysis.index()][v.0][edge.index()]
                                    .map(|at| (analysis, at.latency))
                            });
                            pins.push((v, spread(early, late)));
                            here = (v, edge);
                            match at[v.0][edge.index()] {
                                Some(previous) => from = previous.from,
                                None => break,
                            }
                        }
                        From::Waveform(clock, source_edge) => {
                            let waveform = (clock, source_edge);
                            self.waveform_path(
                                analysis, here, waveform, &masters, paths, &mut pins,
                            );
                            break;
                        }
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
        masters: &[usize],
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
            if masters.contains(&master) {
                let before = &paths[master].pins[analysis.index()][first_edge.index()];
                pins.extend(before.iter().rev());
            }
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

    /// Where the path of the master called `master` reaches each pin on the
    /// way to the source of the generated clock of `launch`.
    fn reach(
        &self,
        launch: usize,
        master: &str,
        analysis: Analysis,
    ) -> Result<Vec<[Option<Reached>; 2]>, StaError> {
        let target = self.launches[launch].port;
        let mut reached: Vec<[Option<Reached>; 2]> = vec![[None; 2]; self.graph.vertices.len()];
        for &v in &self.graph.order {
            for to in EDGES_BY_INDEX {
                // At the source itself the generated clock has taken the
                // place of its master.
                let waveform = self.arrivals[analysis.index()][v.0]
                    .on_edge(to)
                    .filter(|_| v != target)
                    .filter_map(|arrival| {
                        let (clock, source_edge) = arrival.tag.clock()?;
                        let at = &self.launches[clock];
                        (at.name == master).then_some(())?;
                        Some(Reached {
                            latency: arrival.time - at.clock.edge(source_edge)?,
                            slew: arrival.slew,
                            from: From::Waveform(clock, source_edge),
                        })
                    })
                    .reduce(|kept, next| worse(analysis, kept, next));
                if waveform.is_some() {
                    reached[v.0][to.index()] = waveform;
                    continue;
                }
                let mut worst: Option<Reached> = None;
                for &e in &self.graph.vertices[v.0].fanin {
                    let edge = &self.graph.edges[e.0];
                    if self.graph.latch_arc(edge).is_some() && !clock_to_output(edge) {
                        continue;
                    }
                    for from in EDGES_BY_INDEX {
                        if !carries(edge, from, to) {
                            continue;
                        }
                        let Some(source) = reached[edge.from.0][from.index()] else {
                            continue;
                        };
                        let timing = self.physical_timing(e, source.slew, to);
                        let Some((delay, out)) = allow_missing_table(timing)? else {
                            continue;
                        };
                        let slew = self.physical_slews[analysis.index()][v.0][to.index()];
                        let next = Reached {
                            latency: source.latency + delay,
                            slew: slew.unwrap_or(out),
                            from: From::Pin(edge.from, from),
                        };
                        worst = Some(worst.map_or(next, |kept| worse(analysis, kept, next)));
                    }
                }
                reached[v.0][to.index()] = worst;
            }
            if v == target {
                break;
            }
        }
        Ok(reached)
    }
}

fn worse(analysis: Analysis, kept: Reached, next: Reached) -> Reached {
    if analysis.is_worse(kept.latency, next.latency) {
        kept
    } else {
        next
    }
}

/// The late time less the early one, zero where either is missing.
fn spread(early: Option<(Analysis, f64)>, late: Option<(Analysis, f64)>) -> f64 {
    match (early, late) {
        (Some((_, early)), Some((_, late))) => late - early,
        _ => 0.0,
    }
}
