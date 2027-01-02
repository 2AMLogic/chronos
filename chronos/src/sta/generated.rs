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
    ArrivalTag, ClockPropagation, GeneratedSource, StaError, StartSource, TimingConstraints, Trace,
    Transition, VertexId, ANALYSES, EDGES_BY_INDEX,
};
use crate::graph::TimingGraph;
use crate::netlist::Netlist;
use crate::spef::Spef;

/// The pins of the master's path to the source of a generated clock: for
/// each analysis and each edge at that source, every pin before it, with how
/// much later the path reaches it late than early.
#[derive(Debug, Clone, Default)]
pub(super) struct SourcePath {
    insertion: [[InsertionPath; 2]; 2],
    /// The latency in ps under each analysis of each edge, where the
    /// master's path reaches the source.
    latency: [[Option<f64>; 2]; 2],
}

/// One bound of a generated edge. The pins run from the generated source
/// back to its master, and the selected master waveform identifies the
/// preceding segment when that master is itself generated.
#[derive(Debug, Clone, Default)]
struct InsertionPath {
    pins: Vec<(VertexId, f64)>,
    master: Option<(usize, Transition)>,
}

/// Where the master's path reaches a pin on one edge.
#[derive(Clone, Copy)]
struct Reached {
    /// The delay in ps from the edge of the master's waveform.
    latency: f64,
    from: From,
}

/// Paths reaching the same pin and pin transition can still differ in the
/// exception stages matched and the transition at the master's source.
#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    tag: Tag,
    /// The physical source of the master and the transition that left it.
    waveform: (usize, Transition),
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
    pub(super) fn source_paths(&self) -> Result<Vec<SourcePath>, StaError> {
        (0..self.launches.len())
            .map(|launch| self.source_path(launch))
            .collect()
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
        // The sweep stops the master at the generated clock's target. If
        // that pin is also -source, start at every port of the master.
        // Otherwise all its launches must pass the one selected terminal.
        let seeds: BTreeSet<_> = self
            .launches
            .iter()
            .filter(|at| {
                at.name == source.master && at.clock.propagation == ClockPropagation::Propagated
            })
            .map(|at| if through == target { at.port } else { through })
            .collect();
        if seeds.is_empty() {
            // An ideal master reaches every pin at its edge.
            return Ok(path);
        }
        let mut reached = Vec::new();
        for analysis in ANALYSES {
            reached.push(self.reach(launch, source, &seeds, analysis)?);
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
                let mut from = end.from;
                let mut here = (target, edge);
                loop {
                    match from {
                        From::Pin(v, edge, state) => {
                            let [early, late] = ANALYSES.map(|analysis| {
                                find(&reached[analysis.index()][v.0][edge.index()], state)
                                    .map(|at| at.latency)
                            });
                            pins.push((v, spread(early, late)));
                            here = (v, edge);
                            match find(&at[v.0][edge.index()], state) {
                                Some(previous) => from = previous.from,
                                None => break,
                            }
                        }
                        From::Waveform => {
                            self.waveform_path(analysis, here, state.waveform, pins);
                            break;
                        }
                    }
                }
            }
        }
        Ok(path)
    }

    /// Appends the master's own clock network before the pin and edge `here`.
    fn waveform_path(
        &self,
        analysis: Analysis,
        (v, edge): (VertexId, Transition),
        (master, source_edge): (usize, Transition),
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
    }

    /// How much later in ps the sweep reaches a pin of a clock network late
    /// than early.
    pub(super) fn spread_at(&self, at: &(VertexId, Transition, Arrival)) -> f64 {
        let [early, late] = ANALYSES.map(|analysis| {
            self.arrivals[analysis.index()][at.0 .0]
                .get(at.2.tag, at.1)
                .map(|kept| kept.time)
        });
        spread(early, late)
    }

    /// At a driven clock port the common path ends before the driver.
    /// Read the same reference that starts the sweep, including any
    /// explicit arrival on a primary clock, before adding the cell delay.
    fn driver_input_spread(&self, launch: usize, edge: Transition) -> Option<f64> {
        let port = self.launches[launch].port;
        self.drivers[port.0].as_ref()?;
        let start = self.starts[port.0]
            .iter()
            .find(|start| matches!(start.source, StartSource::Clock(id, _) if id == launch))?;
        let [early, late] = ANALYSES.map(|analysis| {
            self.start_reference(*start, analysis, edge)
                .map(|r| r.time())
        });
        Some(spread(early, late))
    }

    /// The pins of the whole clock path of `launch` under `analysis` whose
    /// clock network is `chain`, from the source of its first master.
    pub(super) fn whole_clock_path(
        &self,
        analysis: Analysis,
        launch: usize,
        other: usize,
        chain: &Trace,
    ) -> Vec<(VertexId, f64)> {
        let mut pins: Vec<_> = chain
            .iter()
            .rev()
            .map(|at| (at.0, self.spread_at(at)))
            .collect();
        let mut waveform = chain.first().map(|&(_, edge, _)| (launch, edge));
        let mut opposite = waveform;
        while let Some((clock, edge)) = waveform {
            // Apply the source spread on both paths, including a master
            // reached through a child clock. Downstream pins still include
            // the driver when the paths share more of the network.
            if let Some(value) = self.driver_input_spread(clock, edge) {
                if let Some((_, spread)) = pins
                    .last_mut()
                    .filter(|(pin, _)| *pin == self.launches[clock].port)
                {
                    *spread = value;
                }
            }
            let Some(source) = self.source_paths.get(clock) else {
                break;
            };
            let insertion = &source.insertion[analysis.index()][edge.index()];
            let Some(master) = insertion.master else {
                break;
            };
            opposite = opposite.and_then(|(clock, edge)| {
                self.source_paths.get(clock)?.insertion[analysis.opposite().index()][edge.index()]
                    .master
            });
            // Against the master network itself, the spread must refer to
            // one master waveform under both bounds. Two generated paths
            // can instead meet on their actual insertion paths, each with
            // its own selected transition and spread at the shared pin.
            if master.0 == other && opposite != Some(master) {
                break;
            }
            pins.extend(&insertion.pins);
            waveform = Some(master);
        }
        pins.reverse();
        pins
    }

    /// The master waveforms already timed at one starting terminal.
    fn seed_master(
        &self,
        master: &str,
        through: VertexId,
        analysis: Analysis,
        slots: &mut [Slot; 2],
    ) {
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
                        from: From::Waveform,
                    };
                    keep(analysis, &mut slots[edge.index()], state, next);
                }
            }
        }
    }

    /// Where the master reaches each pin between the seeds and the point
    /// where the generated clock starts. A false path naming only `-through`
    /// pins cuts the insertion path. The slew at a pin is the worst the
    /// sweep found there, whichever branch gives the latency.
    fn reach(
        &self,
        launch: usize,
        generated: &GeneratedSource,
        seeds: &BTreeSet<VertexId>,
        analysis: Analysis,
    ) -> Result<Vec<[Slot; 2]>, StaError> {
        let target = self.launches[launch].port;
        let physical = &self.physical_slews[analysis.index()];
        let mut reached: Vec<[Slot; 2]> = vec![Default::default(); self.graph.vertices.len()];
        for &v in &self.graph.order {
            if seeds.contains(&v) {
                self.seed_master(&generated.master, v, analysis, &mut reached[v.0]);
                continue;
            }
            for to in EDGES_BY_INDEX {
                let mut slot = Slot::new();
                for &e in &self.graph.vertices[v.0].fanin {
                    let edge = &self.graph.edges[e.0];
                    // `-combinational` leaves the clock-to-output arc of a
                    // register on the path out of the clock's latency.
                    if edge.is_three_state_control()
                        || (self.graph.latch_arc(edge).is_some() && !clock_to_output(edge))
                        || (generated.combinational && clock_to_output(edge))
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
fn spread(early: Option<f64>, late: Option<f64>) -> f64 {
    match (early, late) {
        (Some(early), Some(late)) => (late - early).abs(),
        _ => 0.0,
    }
}
