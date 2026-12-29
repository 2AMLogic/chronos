//! Matching false paths, multicycle paths and delay bounds to paths of a
//! sweep. See the [analysis](super) for the required-time equations.
//!
//! # The path an exception matches
//!
//! The exceptions of the [`TimingConstraints`](super::TimingConstraints) name
//! paths with `-from`, `-through` and `-to`. A path is matched by its pins,
//! from the pin it starts at to the pin it ends at, each with the edge of the
//! signal there:
//!
//! * A path a register launches starts at the clock pin of the register; the
//!   clock network before it is not part of the path. A path an input port
//!   launches starts at the port. The clock network that captures a check is
//!   not part of the path either.
//! * `-from` matches the pin the path starts at, `-to` the pin it ends at.
//! * A port selector matches the port terminal alone, not the pins of the
//!   instances on its net. A clock source that reaches a data endpoint starts
//!   a path at the port and pays the physical delays along that path.
//! * Every `-through` stage matches one pin of the path, in the order the
//!   command writes them: the path passes through the first of them, then a
//!   later pin for the second, and so on. The start pin and the endpoint
//!   count. Two stages in the reverse order match nothing.
//! * A selector names pins, ports or cells, and a pin of the path matches it
//!   by its connection: a connection of an instance, the port, or any pin of
//!   the cell. A `-through` stage naming a cell is the exception: it matches
//!   only the pins the cell drives, so a path that ends at an input of the
//!   cell does not pass through it. A `-through` net selector matches and
//!   compares by physical wire, so any alias can name its wire.
//!   `-rise_from`, `-rise_through`, `-rise_to` and their `-fall_`
//!   forms match the rising or the falling edge at that pin. At the clock pin
//!   of a register the edge is the edge that launches the path.
//! * `-from` and `-to` can also name clocks. `-from` a clock matches the paths
//!   it launches: those of the registers its network reaches, and those of the
//!   input ports whose arrival counts from its edge, launched as they are by
//!   its rising edge. `-to` a clock matches the paths it captures: the checks
//!   whose clock pin its network reaches and the output ports checked against
//!   it. The edge is then the launch or the capture edge.
//!
//! # What a sweep keeps apart
//!
//! The worst arrival at a pin can be the start of a false path, with the
//! worst timed path behind it. So a vertex keeps one arrival per edge and
//! analysis for each state of the exceptions along the path, the state being,
//! for every exception, whether `-from` matched and how many `-through`
//! stages have matched so far. The launch edge is also part of the state,
//! with the period of its clock: paths launched on different edges, or by
//! clocks of different periods, have different required times, so data
//! launched by clocks that share a phase but not a period never merges.
//! Paths with the same state share an arrival. As the [module documentation](super)
//! describes, the transition can come from a
//! false path that shares the pin.
//!
//! An exception with `-from` and `n` stages puts the paths that reach a pin
//! through `n + 2` states, and one without `-from` through `n + 1`. A vertex
//! keeps at most the product of these numbers over all the exceptions
//! for each phase. A 64-bit word holds the selector state. The analysis returns a
//! [`StaError::ExceptionBudget`] for exceptions that need more.
//!
//! That product bounds the states a vertex *can* keep, not what a sweep can
//! afford. Where paths reconverge, a vertex keeps a state for every subset of
//! the exceptions the paths reaching it have matched, so the states double
//! with every `-through` exception the paths branch on; the sweep merges the
//! arrivals of one state by a search that is linear in the states. So a
//! vertex keeps at most
//! [`max_arrivals_per_vertex`](super::AnalysisOptions::max_arrivals_per_vertex)
//! arrivals under one analysis, one per edge in each state, and the analysis
//! returns a [`StaError::ArrivalBudget`], which names the vertex, for one
//! that would keep more: it refuses the netlist rather than drop a state. No
//! state is dropped or merged on any other ground.
//!
//! # Which exception applies
//!
//! A false path wins over a delay bound, and a delay bound wins over a
//! multicycle path, whatever the selectors. A false path removes the checks
//! its exceptions name (`-setup`, `-hold` or both). A `set_max_delay` takes
//! the place of the setup or recovery edge, a `set_min_delay` the hold or
//! removal edge. Each leaves the other analysis alone.
//!
//! Among bounds or among multicycle paths that match a path and a check,
//! the most specific applies. Each `-from` object (a
//! pin, a port or a cell) scores 15, each `-to` object 8, any `-through`
//! stage 4, a `-from` clock 2 and a `-to` clock 1, and the scores add up. So
//! `-from` outranks `-to`, which outranks `-through`; a pin or a cell outranks
//! a clock. Among equally specific commands on different objects, use the
//! smallest maximum, largest minimum or smallest multiplier. A later delay
//! bound replaces an earlier one on the members they share, when both write
//! the same selectors with the same edge qualifiers and through stages in
//! the same order. The earlier bound keeps its value on the other members.
//! Each part it is split into takes its own bits of the selector state. For multicycle paths on the same objects the
//! later command takes precedence, with explicit `-setup` taking precedence
//! over a command that names neither check.
//!
//! # Multicycle paths
//!
//! A setup multiplier of N moves the ordinary setup and hold capture edges
//! forward by N − 1 cycles. A hold multiplier of M moves the hold capture
//! edge back by M cycles. The defaults are N = 1 and M = 0. This follows
//! the SDC convention for `set_multicycle_path` (Synopsys, *Timing
//! Constraints and Optimization User Guide*).
//! A command that names neither `-setup` nor `-hold` is a setup multiplier
//! and moves the hold check like one; `-hold` alone leaves the setup check
//! alone. The cycles are those of the capture clock under `-end` and of the
//! launch clock under `-start`; between clocks of one period that makes no
//! difference. Between clocks of two periods OpenSTA 3.1.0 counts a setup
//! multiplier in cycles of the capture clock under `-end` and of the launch
//! clock under `-start`, and a hold multiplier in cycles of the launch clock
//! unless `-end` is stated, so the analysis does the same. The moved edge is
//! then not always an edge of the capture clock, and the report states its
//! time as it is. [`CycleOffset`] says which clock is counted;
//! [`Analyzer::times`](super::Analyzer::times) turns the cycles into ps.
//! The tests of `chronos-harness` check each of these rules against
//! OpenSTA.
//!
//! An exception that matches no path is not an error: the analysis lists it
//! in [`TimingResult::unmatched`](super::TimingResult::unmatched), so that a
//! mistyped name is seen. A delay bound matches only checked endpoint edges
//! in its own analysis, including when another exception takes precedence.

use std::collections::HashSet;
use std::hash::Hash;

use crate::liberty::Direction;
use crate::netlist::{NetId, Netlist, Terminal};
use crate::sdc::{Checks, Edge, Exception, Path, PathObjects, Reference, Selector};

use super::{Analysis, StaError, Transition};

/// The state of the exceptions along a path, as a vertex keeps arrivals
/// apart by it.
pub(super) type Tag = u64;

/// The score of a `-from` object: a pin, a port or a cell.
const FROM_OBJECT: u32 = 15;

/// The score of a `-from` clock.
const FROM_CLOCK: u32 = 2;

/// The score of a `-to` object: a pin, a port or a cell.
const TO_OBJECT: u32 = 8;

/// The score of a `-to` clock.
const TO_CLOCK: u32 = 1;

/// The score of any `-through` stage.
const THROUGH: u32 = 4;

/// What an exception does to the paths it matches.
enum Effect {
    /// The checks that are not made.
    False(Checks),
    /// A replacement for the clock requirement in one analysis, in ps.
    Delay(Analysis, f64),
    /// The checks a multiplier moves.
    Multicycle { checks: Checks, multiplier: u32 },
}

/// One exception, with the place its state takes in a [`Tag`].
struct Entry {
    /// The selectors of the command, or for a delay bound the members of
    /// them that this entry stands for.
    path: Path,
    effect: Effect,
    /// The clock a multicycle path counts its cycles of; `None` for the
    /// other exceptions and for a command that names neither flag.
    reference: Option<Reference>,
    /// The exception of the constraints it comes from.
    source: usize,
    /// A later delay bound replaced this one on these members: they match,
    /// and the value does not apply.
    replaced: bool,
    /// Where its state starts in a tag.
    offset: usize,
    /// The bits its state takes: one for `-from`, one per `-through` stage.
    bits: usize,
    /// How specific its selectors are.
    rank: u32,
}

impl Entry {
    /// How many `-through` stages have matched, or `None` while `-from` can
    /// no longer match.
    fn progress(&self, tag: Tag) -> Option<usize> {
        // An exception that takes no bits can sit just past the last one.
        let shifted = u32::try_from(self.offset)
            .ok()
            .and_then(|offset| tag.checked_shr(offset))
            .unwrap_or(0);
        let raw = shifted & mask(self.bits);
        let from = usize::from(self.path.from.is_some());
        if from == 1 && raw & 1 == 0 {
            return None;
        }
        Some((raw >> from).count_ones() as usize)
    }

    /// Whether every selector of the exception has matched along a path in
    /// the state `tag`.
    fn complete(&self, tag: Tag) -> bool {
        self.progress(tag) == Some(self.path.through.len())
    }
}

/// The exceptions of the constraints, laid out for matching.
pub(super) struct Exceptions {
    entries: Vec<Entry>,
    /// For each vertex, the exception and the number of the `-through` stage
    /// its pin matches, whatever the edge.
    stages: Vec<Vec<(usize, usize)>>,
}

/// Where a data path starts, for `-from`: the pin, the clock that launches
/// it, if any, the edge of the signal at the pin, and the edge of the clock.
#[derive(Debug, Clone, Copy)]
pub(super) struct Origin<'a> {
    pin: Terminal,
    clock: Option<&'a str>,
    edge: Transition,
    launch: Transition,
}

impl<'a> Origin<'a> {
    /// The start of a path an input port launches: at the port, launched by
    /// the rising edge of its clock.
    pub(super) fn input(pin: Terminal, clock: Option<&'a str>, edge: Transition) -> Self {
        Self {
            pin,
            clock,
            edge,
            launch: Transition::Rise,
        }
    }

    /// The pin selector sees the register's clock pin edge. The clock
    /// selector sees the source edge, whose polarity can differ.
    pub(super) fn register(
        pin: Terminal,
        edge: Transition,
        clock: Option<(&'a str, Transition)>,
    ) -> Self {
        Self {
            pin,
            clock: clock.map(|(name, _)| name),
            edge,
            launch: clock.map_or(edge, |(_, source_edge)| source_edge),
        }
    }
}

/// The clock that captures a path, for `-to` a clock.
pub(super) struct Capture<'a> {
    clock: &'a str,
    edge: Transition,
}

impl<'a> Capture<'a> {
    /// A capture by the clock `clock` on its edge `edge`.
    pub(super) fn new(clock: &'a str, edge: Transition) -> Self {
        Self { clock, edge }
    }
}

/// The reference for the endpoint check, before clock latency and the
/// library check or external delay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Requirement {
    /// Move the ordinary capture edge as a multicycle path says.
    CycleOffset(CycleOffset),
    /// Use a path delay in ps, independent of the clock waveform.
    Delay(f64),
}

/// How a multicycle path moves the capture edge of a check, by the cycles
/// of the launch or of the capture clock: see the [module
/// documentation](self#multicycle-paths). The analysis turns it into ps
/// with the periods of the clocks of the check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CycleOffset {
    /// The cycles the setup multiplier N moves the capture edge forward:
    /// N − 1 of them, under `Max` and under `Min` alike.
    pub(super) setup: u32,
    /// Whether those are cycles of the launch clock, as `-start` states,
    /// rather than of the capture clock, as `-end` and a command naming
    /// neither flag state.
    pub(super) setup_start: bool,
    /// The cycles the hold multiplier M moves the capture edge back, under
    /// `Min` alone.
    pub(super) hold: u32,
    /// Whether those are cycles of the capture clock, as an explicit `-end`
    /// states, rather than of the launch clock, as `-start` and a command
    /// naming neither flag state.
    pub(super) hold_end: bool,
}

/// The checks an exception names, whether `-setup`, `-hold` or both, timed
/// under `analysis`.
fn applies(checks: Checks, analysis: Analysis) -> bool {
    matches!(
        (checks, analysis),
        (Checks::Setup, Analysis::Max) | (Checks::Hold, Analysis::Min) | (Checks::Both, _)
    )
}

/// The form a multicycle path is written in, where the higher takes the place
/// of the lower on the same objects: `-setup` and `-hold` over neither.
fn form(effect: &Effect) -> u32 {
    match effect {
        Effect::False(_) | Effect::Delay(..) => 0,
        Effect::Multicycle { checks, .. } => match checks {
            Checks::Setup | Checks::Hold => 2,
            Checks::Both => 1,
        },
    }
}

impl Exceptions {
    /// Lays out the exceptions `exceptions` over the pins `terminals`, the
    /// terminal of each vertex of the graph.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::UnsupportedException`] for a multiplier of
    /// zero, the `-rise` or `-fall` flag, for `-through` naming a clock, and for
    /// `-from` or `-to` naming a net that is not a port; and a
    /// [`StaError::ExceptionBudget`] when the states need more bits than a
    /// [`Tag`] holds.
    pub(super) fn new(
        exceptions: &[Exception],
        netlist: &Netlist<'_>,
        terminals: &[Terminal],
    ) -> Result<Self, StaError> {
        let mut entries = Vec::new();
        for (source, exception) in exceptions.iter().enumerate() {
            // The clock a multicycle path counts the cycles of, if it says.
            let reference = match exception {
                Exception::MulticyclePath(found) => found.reference,
                _ => None,
            };
            let (command, path, edge, effect) = match exception {
                Exception::FalsePath(found) => (
                    "set_false_path",
                    &found.path,
                    found.edge,
                    Effect::False(found.checks),
                ),
                Exception::MulticyclePath(found) => (
                    "set_multicycle_path",
                    &found.path,
                    found.edge,
                    Effect::Multicycle {
                        checks: found.checks,
                        multiplier: found.multiplier,
                    },
                ),
                Exception::MaxDelay(found) => (
                    "set_max_delay",
                    &found.path,
                    found.edge,
                    Effect::Delay(Analysis::Max, found.value),
                ),
                Exception::MinDelay(found) => (
                    "set_min_delay",
                    &found.path,
                    found.edge,
                    Effect::Delay(Analysis::Min, found.value),
                ),
            };
            if let Effect::Delay(_, value) = effect {
                super::finite(value, command)?;
            }
            let unsupported = |what: String| StaError::UnsupportedException { command, what };
            // The SDC setter refuses it; constraints built by hand may not.
            if let Effect::Multicycle { multiplier: 0, .. } = effect {
                return Err(unsupported("a multiplier of 0".to_owned()));
            }
            if let Some(edge) = edge {
                return Err(unsupported(format!("the {} flag", flag(edge))));
            }
            for (flag, selector) in [("from", path.from.as_ref()), ("to", path.to.as_ref())] {
                for members in selector
                    .into_iter()
                    .flat_map(|selector| selector.objects.members())
                {
                    let (PathObjects::Nets(nets) | PathObjects::Ports(nets)) = members else {
                        continue;
                    };
                    for &net in nets {
                        let bit = netlist.nets.get(net.0);
                        if !bit.is_some_and(|bit| bit.port.is_some()) {
                            let net = bit.map_or_else(
                                || format!("net bit #{}", net.0),
                                |bit| bit.name.clone(),
                            );
                            return Err(unsupported(format!("-{flag} naming net {net:?}")));
                        }
                    }
                }
            }
            if path
                .through
                .iter()
                .flat_map(|selector| selector.objects.members())
                .any(|objects| matches!(objects, PathObjects::Clocks(_)))
            {
                return Err(unsupported("-through naming a clock".to_owned()));
            }
            let path = wire_selectors(netlist, path);
            if let Effect::Delay(analysis, _) = effect {
                replace_members(&mut entries, &path, analysis);
            }
            let rank = rank(&path);
            entries.push(Entry {
                path,
                effect,
                reference,
                source,
                replaced: false,
                offset: 0,
                bits: 0,
                rank,
            });
        }
        let mut bits = 0;
        for entry in &mut entries {
            entry.offset = bits;
            entry.bits = usize::from(entry.path.from.is_some()) + entry.path.through.len();
            bits += entry.bits;
        }
        if bits > usize::try_from(u64::BITS).expect("a 64-bit word") {
            return Err(StaError::ExceptionBudget { needed: bits });
        }
        let stages = terminals
            .iter()
            .map(|terminal| {
                entries
                    .iter()
                    .enumerate()
                    .flat_map(|(index, entry)| {
                        entry
                            .path
                            .through
                            .iter()
                            .enumerate()
                            .filter(|(_, selector)| {
                                matches_through(netlist, &selector.objects, *terminal)
                            })
                            .map(move |(stage, _)| (index, stage))
                    })
                    .collect()
            })
            .collect();
        Ok(Self { entries, stages })
    }

    /// Match the start of a data path against its `-from` selectors and first
    /// `-through` stages.
    pub(super) fn at_start(
        &self,
        netlist: &Netlist<'_>,
        vertex: usize,
        origin: &Origin<'_>,
    ) -> Tag {
        let tag = self
            .entries
            .iter()
            .filter(|entry| {
                entry.path.from.as_ref().is_some_and(|from| {
                    matches_endpoint(
                        netlist,
                        from,
                        origin.pin,
                        origin.edge,
                        origin.clock.map(|name| (name, origin.launch)),
                    )
                })
            })
            .map(|entry| 1 << entry.offset)
            .fold(0, |tag, bit| tag | bit);
        self.advance(tag, vertex, origin.edge)
    }

    /// The state of the exceptions along a path in the state `tag` that
    /// reaches the vertex `vertex` with the edge `edge`. Only the edge is
    /// matched here: the `-through` stages its pin matches are
    /// [`stages`](Self::stages).
    pub(super) fn advance(&self, tag: Tag, vertex: usize, edge: Transition) -> Tag {
        self.stages[vertex]
            .iter()
            .filter(|&&(index, stage)| {
                let entry = &self.entries[index];
                entry.progress(tag) == Some(stage) && edge_matches(&entry.path.through[stage], edge)
            })
            .fold(tag, |tag, &(index, stage)| {
                let entry = &self.entries[index];
                tag | 1 << (entry.offset + usize::from(entry.path.from.is_some()) + stage)
            })
    }

    /// Whether a path in the state `tag` is cut from the insertion delay of
    /// a generated clock: it has crossed every `-through` stage of a false
    /// path of both checks that names neither `-from` nor `-to`.
    pub(super) fn cuts_clock(&self, tag: Tag) -> bool {
        self.entries.iter().any(|entry| {
            matches!(entry.effect, Effect::False(Checks::Both))
                && entry.path.from.is_none()
                && entry.path.to.is_none()
                && !entry.path.through.is_empty()
                && entry.complete(tag)
        })
    }

    /// The exceptions that match a path in the state `tag` ending at `terminal`
    /// with the edge `edge`, captured by the clock of `capture` if it names one.
    pub(super) fn matched(
        &self,
        netlist: &Netlist<'_>,
        tag: Tag,
        terminal: Terminal,
        edge: Transition,
        capture: Option<&Capture<'_>>,
        analysis: Analysis,
    ) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                !matches!(entry.effect, Effect::Delay(kind, _) if kind != analysis)
                    && entry.complete(tag)
                    && entry.path.to.as_ref().is_none_or(|to| {
                        matches_endpoint(
                            netlist,
                            to,
                            terminal,
                            edge,
                            capture.map(|c| (c.clock, c.edge)),
                        )
                    })
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// A false path disables the check. Otherwise a bound for this analysis
    /// replaces the cycle count, including any multicycle shift.
    pub(super) fn applied(
        &self,
        matched: &[usize],
        analysis: Analysis,
        needs_bound: bool,
        seen: &mut [bool],
    ) -> Option<Requirement> {
        let mut setup = Vec::new();
        let mut hold = Vec::new();
        let mut bounds = Vec::new();
        let mut false_path = false;
        for &index in matched {
            match self.entries[index].effect {
                Effect::Delay(..) if self.entries[index].replaced => {}
                Effect::False(checks) => false_path |= applies(checks, analysis),
                Effect::Delay(_, value) => bounds.push((index, value)),
                Effect::Multicycle {
                    checks: Checks::Hold,
                    multiplier,
                } => hold.push((index, (multiplier, self.entries[index].reference))),
                Effect::Multicycle { multiplier, .. } => {
                    setup.push((index, (multiplier, self.entries[index].reference)))
                }
            }
        }
        let bounded = matched
            .iter()
            .any(|&index| matches!(self.entries[index].effect, Effect::Delay(..)));
        if needs_bound && !bounded {
            return None;
        }
        for &index in matched {
            seen[self.entries[index].source] = true;
        }
        if false_path {
            return None;
        }
        let tighter = match analysis {
            Analysis::Max => f64::min,
            Analysis::Min => f64::max,
        };
        if let Some(value) = self.select(bounds, tighter) {
            return Some(Requirement::Delay(value));
        }
        // Among the multipliers that apply, the smallest of each kind; of
        // two that are equal, the one stated first.
        let smallest = |a: (u32, Option<Reference>), b: (u32, Option<Reference>)| {
            if b.0 < a.0 {
                b
            } else {
                a
            }
        };
        let setup = self.select(setup, smallest).unwrap_or((1, None));
        let hold = self.select(hold, smallest).unwrap_or((0, None));
        Some(Requirement::CycleOffset(CycleOffset {
            setup: setup.0 - 1,
            setup_start: setup.1 == Some(Reference::Start),
            hold: hold.0,
            hold_end: hold.1 == Some(Reference::End),
        }))
    }

    /// Keep the most specific candidates, one per multicycle path on the same
    /// objects. Among
    /// those use the smallest multiplier or the tightest delay bound.
    fn select<T>(&self, candidates: Vec<(usize, T)>, combine: impl Fn(T, T) -> T) -> Option<T> {
        let top = candidates
            .iter()
            .map(|&(index, _)| self.entries[index].rank)
            .max()?;
        let mut chosen: Vec<(usize, T)> = Vec::new();
        for (index, value) in candidates
            .into_iter()
            .filter(|&(index, _)| self.entries[index].rank == top)
        {
            let same = chosen.iter().position(|&(kept, _)| {
                let candidate = &self.entries[index];
                !matches!(candidate.effect, Effect::Delay(..))
                    && same_objects(&candidate.path, &self.entries[kept].path)
            });
            match same {
                Some(at) => {
                    if form(&self.entries[index].effect) >= form(&self.entries[chosen[at].0].effect)
                    {
                        chosen[at] = (index, value);
                    }
                }
                None => chosen.push((index, value)),
            }
        }
        chosen.into_iter().map(|(_, value)| value).reduce(combine)
    }
}

/// The low `bits` bits, set; all of them when `bits` is the width of a tag.
fn mask(bits: usize) -> u64 {
    u32::try_from(bits)
        .ok()
        .and_then(|bits| u64::MAX.checked_shr(u64::BITS.saturating_sub(bits)))
        .unwrap_or(0)
}

/// Whether the edge a selector names is `edge`, or it names none.
fn edge_matches(selector: &Selector, edge: Transition) -> bool {
    selector.edge.is_none_or(|named| edge == transition(named))
}

/// The edge of the analysis model.
fn transition(edge: Edge) -> Transition {
    match edge {
        Edge::Rise => Transition::Rise,
        Edge::Fall => Transition::Fall,
    }
}

/// Match a start or endpoint by its pin edge or by its launching/capturing
/// clock edge. A bound at an unconstrained output has no capture clock.
pub(super) fn matches_endpoint(
    netlist: &Netlist<'_>,
    selector: &Selector,
    pin: Terminal,
    edge: Transition,
    clock: Option<(&str, Transition)>,
) -> bool {
    match &selector.objects {
        PathObjects::Clocks(names) => clock.is_some_and(|(name, active)| {
            names.iter().any(|candidate| candidate == name) && edge_matches(selector, active)
        }),
        objects => matches_end(netlist, objects, pin) && edge_matches(selector, edge),
    }
}

pub(super) fn matches_stage(
    netlist: &Netlist<'_>,
    selector: &Selector,
    pin: Terminal,
    edge: Transition,
) -> bool {
    edge_matches(selector, edge) && matches_through(netlist, &selector.objects, pin)
}

/// Use the same identity for matching a through-stage and comparing it with
/// another exception. Endpoint selectors keep the original port identities.
pub(super) fn wire_selectors(netlist: &Netlist<'_>, path: &Path) -> Path {
    let mut path = path.clone();
    for selector in &mut path.through {
        let members = match &mut selector.objects {
            PathObjects::Any(members) => members.as_mut_slice(),
            one => std::slice::from_mut(one),
        };
        for objects in members {
            let PathObjects::Nets(nets) = objects else {
                continue;
            };
            *nets = nets
                .iter()
                .filter_map(|&net| netlist.wire_head(net))
                .collect();
            nets.sort_unstable();
            nets.dedup();
        }
    }
    path
}

/// Whether the objects of a selector are those of the pin `terminal`, whatever
/// the edge: its connection, its port, or its cell.
fn matches_pin(netlist: &Netlist<'_>, objects: &PathObjects, terminal: Terminal) -> bool {
    match objects {
        PathObjects::Pins(pins) => pins.contains(&terminal),
        // Through-stage net selectors contain sorted wire heads.
        PathObjects::Nets(nets) => net_of(netlist, terminal)
            .and_then(|net| netlist.wire_head(net))
            .is_some_and(|head| nets.binary_search(&head).is_ok()),
        PathObjects::Ports(ports) => {
            matches!(terminal, Terminal::Port(net) if ports.contains(&net))
        }
        PathObjects::Cells(cells) => match terminal {
            Terminal::Pin { instance, .. } => cells.contains(&instance),
            Terminal::Port(_) => false,
        },
        PathObjects::Clocks(_) => false,
        PathObjects::Any(members) => members
            .iter()
            .any(|member| matches_pin(netlist, member, terminal)),
    }
}

/// Whether a path that starts or ends at `terminal` matches the objects of
/// its `-from` or `-to`. A net there is a port, so it matches the port alone.
fn matches_end(netlist: &Netlist<'_>, objects: &PathObjects, terminal: Terminal) -> bool {
    match objects {
        PathObjects::Nets(nets) => {
            matches!(terminal, Terminal::Port(net) if nets.contains(&net))
        }
        PathObjects::Any(members) => members
            .iter()
            .any(|member| matches_end(netlist, member, terminal)),
        _ => matches_pin(netlist, objects, terminal),
    }
}

/// Whether the pin `terminal` is one a `-through` stage naming `objects`
/// matches: as [`matches_pin`], except that a cell is passed through at the
/// pins it drives. A path that only ends at an input of the cell does not go
/// through it.
fn matches_through(netlist: &Netlist<'_>, objects: &PathObjects, terminal: Terminal) -> bool {
    if let PathObjects::Any(members) = objects {
        return members
            .iter()
            .any(|member| matches_through(netlist, member, terminal));
    }
    let driving = match (objects, terminal) {
        (PathObjects::Cells(_), Terminal::Pin { instance, pin }) => netlist
            .instances
            .get(instance)
            .and_then(|cell| cell.pins.get(pin))
            .is_some_and(|pin| matches!(pin.pin.direction, Direction::Output | Direction::Inout)),
        _ => true,
    };
    driving && matches_pin(netlist, objects, terminal)
}

/// The net bit a terminal is tied to, if any.
fn net_of(netlist: &Netlist<'_>, terminal: Terminal) -> Option<NetId> {
    match terminal {
        Terminal::Port(net) => Some(net),
        Terminal::Pin { instance, pin } => netlist
            .instances
            .get(instance)
            .and_then(|cell| cell.pins.get(pin))
            .and_then(|pin| pin.net),
    }
}

/// Whether two exceptions name the same objects in the same selectors,
/// whatever edges they name.
fn same_objects(a: &Path, b: &Path) -> bool {
    fn objects(selector: &Selector) -> &PathObjects {
        &selector.objects
    }
    a.from.as_ref().map(objects) == b.from.as_ref().map(objects)
        && a.through
            .iter()
            .map(objects)
            .eq(b.through.iter().map(objects))
        && a.to.as_ref().map(objects) == b.to.as_ref().map(objects)
}

/// Lets the delay bound on `later` replace the earlier bounds of `analysis`
/// on the members they share. Two bounds share paths this way when they write
/// the same selectors with the same edges, through stages in the same order,
/// and every pair of collections has a member in common. The earlier entry is
/// split into the part the later command replaces, which still counts as
/// matched, and the parts that keep its value.
fn replace_members(entries: &mut Vec<Entry>, later: &Path, analysis: Analysis) {
    let mut split = Vec::with_capacity(entries.len());
    for mut entry in entries.drain(..) {
        let earlier =
            !entry.replaced && matches!(entry.effect, Effect::Delay(kind, _) if kind == analysis);
        let Some((shared, kept)) = earlier.then(|| divide(&entry.path, later)).flatten() else {
            split.push(entry);
            continue;
        };
        for path in kept {
            let Effect::Delay(kind, value) = entry.effect else {
                unreachable!("only a delay bound is divided");
            };
            split.push(Entry {
                rank: entry.rank,
                path,
                effect: Effect::Delay(kind, value),
                reference: None,
                source: entry.source,
                replaced: false,
                offset: 0,
                bits: 0,
            });
        }
        entry.path = shared;
        entry.replaced = true;
        split.push(entry);
    }
    *entries = split;
}

/// The selectors of a path in order, when `a` and `b` write the same ones.
fn selectors(a: &Path, b: &Path) -> bool {
    a.from.is_some() == b.from.is_some()
        && a.to.is_some() == b.to.is_some()
        && a.through.len() == b.through.len()
}

fn selector_at(path: &mut Path, at: usize) -> &mut Selector {
    path.from
        .iter_mut()
        .chain(&mut path.through)
        .chain(&mut path.to)
        .nth(at)
        .expect("a selector of the path")
}

/// The paths `earlier` names, as those `later` names too and the disjoint
/// rest; `None` when they share none.
fn divide(earlier: &Path, later: &Path) -> Option<(Path, Vec<Path>)> {
    if !selectors(earlier, later) {
        return None;
    }
    let mut shared = earlier.clone();
    let mut kept = Vec::new();
    let others = later.from.iter().chain(&later.through).chain(&later.to);
    for (at, other) in others.enumerate() {
        let selector = selector_at(&mut shared, at);
        if selector.edge != other.edge {
            return None;
        }
        let (both, rest) = divide_objects(&selector.objects, &other.objects)?;
        if let Some(rest) = rest {
            let mut path = shared.clone();
            selector_at(&mut path, at).objects = rest;
            kept.push(path);
        }
        selector_at(&mut shared, at).objects = both;
    }
    Some((shared, kept))
}

/// The members of `a` that are in `b`, and those that are not, if any; `None`
/// when they have none in common.
fn divide_objects(a: &PathObjects, b: &PathObjects) -> Option<(PathObjects, Option<PathObjects>)> {
    fn split<T: Clone + Eq + Hash>(
        a: &[T],
        b: &[T],
        wrap: fn(Vec<T>) -> PathObjects,
    ) -> Option<(PathObjects, Option<PathObjects>)> {
        let b: HashSet<&T> = b.iter().collect();
        let (both, rest): (Vec<T>, Vec<T>) =
            a.iter().cloned().partition(|member| b.contains(member));
        (!both.is_empty()).then(|| (wrap(both), (!rest.is_empty()).then(|| wrap(rest))))
    }

    if matches!(a, PathObjects::Any(_)) || matches!(b, PathObjects::Any(_)) {
        let (mut both, mut rest) = (Vec::new(), Vec::new());
        for member in a.members() {
            let shared = b
                .members()
                .iter()
                .find_map(|other| divide_objects(member, other));
            match shared {
                Some((shared, kept)) => {
                    both.push(shared);
                    rest.extend(kept);
                }
                None => rest.push(member.clone()),
            }
        }
        // Parts of the members of a list, which holds no clocks.
        let union = |parts| PathObjects::union(parts).expect("members of a list");
        return (!both.is_empty()).then(|| (union(both), (!rest.is_empty()).then(|| union(rest))));
    }
    match (a, b) {
        (PathObjects::Nets(a), PathObjects::Nets(b)) => split(a, b, PathObjects::Nets),
        (PathObjects::Ports(a), PathObjects::Ports(b)) => split(a, b, PathObjects::Ports),
        (PathObjects::Clocks(a), PathObjects::Clocks(b)) => split(a, b, PathObjects::Clocks),
        (PathObjects::Cells(a), PathObjects::Cells(b)) => split(a, b, PathObjects::Cells),
        (PathObjects::Pins(a), PathObjects::Pins(b)) => split(a, b, PathObjects::Pins),
        _ => None,
    }
}

/// How specific the selectors of a path are.
fn rank(path: &Path) -> u32 {
    path.from
        .iter()
        .map(|selector| match selector.objects {
            PathObjects::Clocks(_) => FROM_CLOCK,
            _ => FROM_OBJECT,
        })
        .sum::<u32>()
        + path
            .to
            .iter()
            .map(|selector| match selector.objects {
                PathObjects::Clocks(_) => TO_CLOCK,
                _ => TO_OBJECT,
            })
            .sum::<u32>()
        + u32::from(!path.through.is_empty()) * THROUGH
}

/// `-rise` or `-fall`, as written.
fn flag(edge: Edge) -> &'static str {
    match edge {
        Edge::Rise => "-rise",
        Edge::Fall => "-fall",
    }
}

/// An exception as its command writes it, with its objects by name.
pub(super) fn describe(netlist: &Netlist<'_>, exception: &Exception) -> String {
    let (command, path, checks, edge, reference, multiplier) = match exception {
        Exception::FalsePath(found) => (
            "set_false_path",
            &found.path,
            Some(found.checks),
            found.edge,
            None,
            None,
        ),
        Exception::MulticyclePath(found) => (
            "set_multicycle_path",
            &found.path,
            Some(found.checks),
            found.edge,
            found.reference,
            Some(found.multiplier),
        ),
        Exception::MaxDelay(bound) => ("set_max_delay", &bound.path, None, bound.edge, None, None),
        Exception::MinDelay(bound) => ("set_min_delay", &bound.path, None, bound.edge, None, None),
    };
    let mut text = String::from(command);
    match checks {
        Some(Checks::Setup) => text.push_str(" -setup"),
        Some(Checks::Hold) => text.push_str(" -hold"),
        Some(Checks::Both) | None => {}
    }
    if let Some(edge) = edge {
        text.push(' ');
        text.push_str(flag(edge));
    }
    let selector = |name: &str, selector: &Selector| {
        let qualified = |suffix: &str| match selector.edge {
            Some(Edge::Rise) => format!(" -rise_{suffix}"),
            Some(Edge::Fall) => format!(" -fall_{suffix}"),
            None => format!(" {name}"),
        };
        format!(
            "{}{}",
            qualified(name.trim_start_matches('-')),
            objects(netlist, &selector.objects)
        )
    };
    if let Some(from) = &path.from {
        text.push_str(&selector("-from", from));
    }
    for through in &path.through {
        text.push_str(&selector("-through", through));
    }
    if let Some(to) = &path.to {
        text.push_str(&selector("-to", to));
    }
    match reference {
        Some(Reference::Start) => text.push_str(" -start"),
        Some(Reference::End) => text.push_str(" -end"),
        None => {}
    }
    if let Some(multiplier) = multiplier {
        text.push_str(&format!(" {multiplier}"));
    }
    if let Exception::MaxDelay(bound) | Exception::MinDelay(bound) = exception {
        text.push_str(&format!(" {}", bound.value));
    }
    text
}

/// The objects of a selector as the queries that name them.
fn objects(netlist: &Netlist<'_>, named: &PathObjects) -> String {
    if let PathObjects::Any(members) = named {
        let queries: String = members
            .iter()
            .map(|member| objects(netlist, member))
            .collect();
        return format!(" [list{queries}]");
    }
    let name_of_net = |net: &NetId| {
        netlist
            .nets
            .get(net.0)
            .map_or_else(|| format!("net bit #{}", net.0), |bit| bit.name.clone())
    };
    match named {
        PathObjects::Ports(ports) => format!(
            " [get_ports {}]",
            ports.iter().map(&name_of_net).collect::<Vec<_>>().join(" ")
        ),
        PathObjects::Nets(nets) => {
            let is_port = |net: &NetId| {
                netlist
                    .nets
                    .get(net.0)
                    .is_some_and(|bit| bit.port.is_some())
            };
            let ports = nets
                .iter()
                .filter(|net| is_port(net))
                .map(&name_of_net)
                .collect::<Vec<_>>();
            let wires = nets
                .iter()
                .filter(|net| !is_port(net))
                .map(&name_of_net)
                .collect::<Vec<_>>();
            let mut queries = Vec::new();
            if !ports.is_empty() {
                queries.push(format!(" [get_ports {}]", ports.join(" ")));
            }
            if !wires.is_empty() {
                queries.push(format!(" [get_nets {}]", wires.join(" ")));
            }
            queries.join("")
        }
        PathObjects::Clocks(clocks) => format!(" [get_clocks {}]", clocks.join(" ")),
        PathObjects::Cells(cells) => format!(
            " [get_cells {}]",
            cells
                .iter()
                .map(|&cell| {
                    netlist.instances.get(cell).map_or_else(
                        || format!("instance #{cell}"),
                        |instance| instance.name.clone(),
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        ),
        PathObjects::Pins(terminals) => {
            let mut ports = Vec::new();
            let mut pins = Vec::new();
            for &terminal in terminals {
                match terminal {
                    Terminal::Port(net) => ports.push(name_of_net(&net)),
                    Terminal::Pin { instance, pin } => {
                        let name = netlist.instances.get(instance).and_then(|cell| {
                            cell.pins
                                .get(pin)
                                .map(|p| format!("{}/{}", cell.name, p.pin.name))
                        });
                        pins.push(
                            name.unwrap_or_else(|| format!("pin #{pin} of instance #{instance}")),
                        );
                    }
                }
            }
            if ports.is_empty() {
                format!(" [get_pins {}]", pins.join(" "))
            } else if pins.is_empty() {
                format!(" [get_ports {}]", ports.join(" "))
            } else {
                format!(
                    " [concat [get_ports {}] [get_pins {}]]",
                    ports.join(" "),
                    pins.join(" ")
                )
            }
        }
        PathObjects::Any(_) => unreachable!("written above"),
    }
}
