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
//! The pins each bound passes, with the early and the late arrival on the
//! edge it has there, serve the clock reconvergence pessimism too
//! ([`Analyzer::insertion_agrees`]): where the two bounds leave the master
//! on different edges, the late bound read like the launch must reach the
//! last pin the launch shares with it within 1 ps of the launch.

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
/// each analysis and each edge at that source, every pin before it, with
/// its early and late arrival on the edge the path has there.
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
    pins: Vec<(VertexId, Bounds)>,
    master: Option<(usize, Transition)>,
}

/// The early and the late arrival of a clock at a pin in ps, by
/// [`Analysis::index`], each on the edge the path has there, and `None`
/// where the sweep kept no arrival under that analysis.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Bounds([Option<f64>; 2]);

impl std::convert::From<[Option<f64>; 2]> for Bounds {
    fn from([early, late]: [Option<f64>; 2]) -> Self {
        Self([early, late])
    }
}

impl Bounds {
    /// How far apart the late and the early arrival are, zero where either
    /// is missing.
    pub(super) fn spread(self) -> f64 {
        spread(self.0[0], self.0[1])
    }

    fn get(self, analysis: Analysis) -> Option<f64> {
        self.0[analysis.index()]
    }
}

/// How much later in ps than the launch the late insertion path of a
/// generated capture clock may reach the last pin the two share before
/// the credit is witheld, as OpenSTA 3.1.0 withelds it.
const INSERTION_TOLERANCE_PS: f64 = 1.0;

/// The margin in ps either side of [`INSERTION_TOLERANCE_PS`] that keeps
/// a difference stated exactly at the tolerance on the side the oracle
/// puts it: an early arrival exactly 1 ps later than the launch fails, a
/// late one exactly 1 ps later passes.
const TOLERANCE_MARGIN_PS: f64 = 1e-9;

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
                            pins.push((v, Bounds::from([early, late])));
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
        pins: &mut Vec<(VertexId, Bounds)>,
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
            pins.push((at.0, self.bounds_at(at)));
        }
    }

    /// The early and the late arrival of a clock at the pin of `at`, on
    /// the edge the path has there.
    pub(super) fn bounds_at(&self, at: &(VertexId, Transition, Arrival)) -> Bounds {
        Bounds::from(ANALYSES.map(|analysis| {
            self.arrivals[analysis.index()][at.0 .0]
                .get(at.2.tag, at.1)
                .map(|kept| kept.time)
        }))
    }

    /// The pins of the whole clock path of `launch` under `analysis` whose
    /// clock network is `chain`, from the source of its first master, each
    /// with its early and late arrival on the edge the path has there.
    pub(super) fn whole_clock_path(
        &self,
        analysis: Analysis,
        launch: usize,
        chain: &Trace,
    ) -> Vec<(VertexId, Bounds)> {
        let mut pins: Vec<_> = chain
            .iter()
            .rev()
            .map(|at| (at.0, self.bounds_at(at)))
            .collect();
        let mut waveform = chain.first().map(|&(_, edge, _)| (launch, edge));
        while let Some((clock, edge)) = waveform {
            let Some(source) = self.source_paths.get(clock) else {
                break;
            };
            let insertion = &source.insertion[analysis.index()][edge.index()];
            let Some(master) = insertion.master else {
                break;
            };
            // The pins of the bound selected under `analysis`, each with
            // the spread on the edge that path has there: two generated
            // paths can meet on their actual insertion paths.
            pins.extend(insertion.pins.iter().copied());
            waveform = Some(master);
        }
        pins.reverse();
        pins
    }

    /// Whether the credit a check gives back stands where the two bounds
    /// of the insertion of the generated clock `capture` on `edge` leave
    /// the master on different edges. Both reach the last pin the launch
    /// path shares with the capture path, `at`, so the late bound, read
    /// like the launch under `analysis` of the check, must reach `at` no
    /// more than 1 ps after the launch path does: OpenSTA 3.1.0 states no
    /// credit beyond that, an early arrival exactly 1 ps later refused
    /// and a late one exactly 1 ps later accepted. A launch by a primary
    /// clock is read under `analysis` alone; a hold check launched by a
    /// generated clock reads both bounds. A launch from a pin the late
    /// bound does not cross behind the generated pin keeps the credit
    /// whatever the bounds say: the generated pin itself, whose clocks
    /// share their source latency, or a pin on the early bound alone,
    /// where the launch meets the capture on that bound.
    pub(super) fn insertion_agrees(
        &self,
        analysis: Analysis,
        launch: usize,
        launch_path: &[(VertexId, Bounds)],
        capture: usize,
        edge: Transition,
        at: VertexId,
    ) -> bool {
        let Some(source) = self.source_paths.get(capture) else {
            return true;
        };
        let [early, late] = &source.insertion;
        let (early, late) = (&early[edge.index()], &late[edge.index()]);
        let (Some(early), Some(late_master)) = (early.master, late.master) else {
            return true;
        };
        if early == late_master {
            return true;
        }
        // A launch from the generated pin itself, as the other mode of a
        // mux output is, shares the clock's own early and late source
        // latency; a launch by a generated clock from a pin the late bound
        // does not cross meets the capture elsewhere. Neither is read
        // against the late bound.
        let launch_port = self.launches[launch].port;
        if self.launches[launch].clock.generated.is_some()
            && !late
                .pins
                .get(1..)
                .is_some_and(|pins| pins.iter().any(|pin| pin.0 == launch_port))
        {
            return true;
        }
        let Some(late_at) = late.pins.iter().find(|pin| pin.0 == at) else {
            return false;
        };
        let Some(&(_, launch_at)) = launch_path.iter().find(|pin| pin.0 == at) else {
            return false;
        };
        let bounds: Vec<Analysis> =
            if self.launches[launch].clock.generated.is_some() && analysis == Analysis::Min {
                ANALYSES.to_vec()
            } else {
                vec![analysis]
            };
        bounds.iter().all(
            |&bound| match (late_at.1.get(bound), launch_at.get(bound)) {
                (Some(late), Some(launch)) => {
                    let later = late - launch;
                    if bound == Analysis::Min {
                        later < INSERTION_TOLERANCE_PS - TOLERANCE_MARGIN_PS
                    } else {
                        later <= INSERTION_TOLERANCE_PS + TOLERANCE_MARGIN_PS
                    }
                }
                _ => false,
            },
        )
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
