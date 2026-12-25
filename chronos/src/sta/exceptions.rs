//! Timing exceptions in the analysis: how a `set_false_path` and a
//! `set_multicycle_path` are matched against the paths of a sweep, and which
//! of them applies where several match.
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
//! * Every `-through` stage matches one pin of the path, in the order the
//!   command writes them: the path passes through the first of them, then a
//!   later pin for the second, and so on. The start pin and the endpoint
//!   count. Two stages in the reverse order match nothing.
//! * A selector names pins, ports or cells, and a pin of the path matches it
//!   by its connection: a connection of an instance, the port, or any pin of
//!   the cell. A `-through` stage naming a cell is the exception: it matches
//!   only the pins the cell drives, so a path that ends at an input of the
//!   cell does not pass through it. `-rise_from`, `-rise_through`, `-rise_to` and their `-fall_`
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
//! stages have matched so far. Paths that differ in no state share an
//! arrival. The transition at a pin is chosen over all of them alike, as the
//! [module documentation](super) describes: a false path can set the
//! transition the paths behind it are timed with.
//!
//! An exception with `-from` and `n` stages puts the paths that reach a pin
//! through `n + 2` states, and one without `-from` through `n + 1`. A vertex
//! keeps at most the product of these numbers over all the exceptions, and
//! no more than a 64-bit word can tell apart. The analysis returns a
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
//! A false path wins over every multicycle path, whatever the selectors. A
//! path is false for the checks its exceptions name: `-setup`, `-hold`, or
//! both when the command names neither. Among the multicycle paths that match
//! a path and a check, the most specific applies: each `-from` object (a
//! pin, a port or a cell) scores 15, each `-to` object 8, any `-through`
//! stage 4, a `-from` clock 2 and a `-to` clock 1, and the scores add up. So
//! `-from` outranks `-to`, which outranks `-through`; a pin or a cell outranks
//! a clock; and a selector adds to the score of the others. Multicycle paths
//! of one score that name different objects apply side by side, and the
//! smallest multiplier is used. Those that name the same objects are one
//! exception, and the later command takes its place, a `-setup` command over
//! one that names neither check.
//!
//! # Multicycle paths
//!
//! A setup multiplier of N moves the capture edge of the setup check to N
//! periods after the launch edge; 1 is the default. A hold multiplier of M
//! moves the capture edge of the hold check M periods back; 0 is the default.
//! This is the convention of the SDC documentation for `set_multicycle_path`
//! (Synopsys, *Timing Constraints and Optimization User Guide*): without a
//! hold multiplier, the hold check of a setup multicycle of N is made one
//! period before the setup capture edge, N − 1 periods after the launch edge,
//! so that the data of the path does not disturb the capture before its own.
//! A command that names neither `-setup` nor `-hold` is a setup multiplier
//! and moves the hold check like one; `-hold` alone leaves the setup check
//! alone. `-start` and `-end` count the cycles of either clock, which is the
//! same for clocks of one period, the only paths the analysis times between
//! registers. The tests of `chronos-harness` check each of these rules
//! against OpenSTA.
//!
//! An exception that matches no path is not an error: the analysis lists it
//! in [`TimingResult::unmatched`](super::TimingResult::unmatched), so that a
//! mistyped name is seen.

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
    /// The checks a multiplier moves.
    Multicycle { checks: Checks, multiplier: u32 },
}

/// One exception, with the place its state takes in a [`Tag`].
struct Entry<'a> {
    path: &'a Path,
    effect: Effect,
    /// Where its state starts in a tag.
    offset: usize,
    /// The bits its state takes: one for `-from`, one per `-through` stage.
    bits: usize,
    /// How specific its selectors are.
    rank: u32,
}

impl Entry<'_> {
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
pub(super) struct Exceptions<'a> {
    entries: Vec<Entry<'a>>,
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

    /// The start of a path a register launches: at its clock pin, by the
    /// edge of the clock there.
    pub(super) fn register(pin: Terminal, clock: Option<&'a str>, edge: Transition) -> Self {
        Self {
            pin,
            clock,
            edge,
            launch: edge,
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

/// The multipliers in effect on a path: the setup multiplier, 1 when no
/// multicycle path applies, and the hold multiplier, 0 then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Multipliers {
    setup: u32,
    hold: u32,
}

impl Multipliers {
    /// How many periods a multicycle path moves the capture edge of a check
    /// under `analysis` from the edge it would capture on without one.
    pub(super) fn shift(self, analysis: Analysis) -> i64 {
        match analysis {
            Analysis::Max => i64::from(self.setup) - 1,
            Analysis::Min => i64::from(self.setup) - 1 - i64::from(self.hold),
        }
    }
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
        Effect::False(_) => 0,
        Effect::Multicycle { checks, .. } => match checks {
            Checks::Setup | Checks::Hold => 2,
            Checks::Both => 1,
        },
    }
}

impl<'a> Exceptions<'a> {
    /// Lays out the exceptions `exceptions` over the pins `terminals`, the
    /// terminal of each vertex of the graph.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::UnsupportedException`] for a delay bound, for
    /// the `-rise` or `-fall` flag, for `-through` naming a clock, and for
    /// `-from` or `-to` naming a net that is not a port; and a
    /// [`StaError::ExceptionBudget`] when the states need more bits than a
    /// [`Tag`] holds.
    pub(super) fn new(
        exceptions: &'a [Exception],
        netlist: &Netlist<'_>,
        terminals: &[Terminal],
    ) -> Result<Self, StaError> {
        let mut entries = Vec::new();
        let mut bits = 0;
        for exception in exceptions {
            let (command, path, edge) = match exception {
                Exception::FalsePath(found) => ("set_false_path", &found.path, found.edge),
                Exception::MulticyclePath(found) => {
                    ("set_multicycle_path", &found.path, found.edge)
                }
                Exception::MaxDelay(_) | Exception::MinDelay(_) => {
                    return Err(StaError::UnsupportedException {
                        command: match exception {
                            Exception::MaxDelay(_) => "set_max_delay",
                            _ => "set_min_delay",
                        },
                        what: "a delay bound".to_owned(),
                    });
                }
            };
            let unsupported = |what: String| StaError::UnsupportedException { command, what };
            if let Some(edge) = edge {
                return Err(unsupported(format!("the {} flag", flag(edge))));
            }
            for (flag, selector) in [("from", path.from.as_ref()), ("to", path.to.as_ref())] {
                if let Some(PathObjects::Nets(nets)) = selector.map(|selector| &selector.objects) {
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
                .any(|selector| matches!(selector.objects, PathObjects::Clocks(_)))
            {
                return Err(unsupported("-through naming a clock".to_owned()));
            }
            let width = usize::from(path.from.is_some()) + path.through.len();
            bits += width;
            let effect = match exception {
                Exception::FalsePath(found) => Effect::False(found.checks),
                Exception::MulticyclePath(found) => Effect::Multicycle {
                    checks: found.checks,
                    multiplier: found.multiplier,
                },
                _ => unreachable!("a delay bound is refused above"),
            };
            entries.push(Entry {
                path,
                effect,
                offset: bits - width,
                bits: width,
                rank: rank(path),
            });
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

    /// The state of the exceptions where a path starts at `origin`: whether
    /// each `-from` has matched.
    pub(super) fn at_start(&self, netlist: &Netlist<'_>, origin: &Origin<'_>) -> Tag {
        self.entries
            .iter()
            .filter(|entry| {
                entry.path.from.as_ref().is_some_and(|from| {
                    matches_pin(netlist, &from.objects, origin.pin)
                        && edge_matches(from, origin.edge)
                        || clock_matches(from, origin.clock, origin.launch)
                })
            })
            .map(|entry| 1 << entry.offset)
            .fold(0, |tag, bit| tag | bit)
    }

    /// The state of the exceptions along a path in the state `tag` that
    /// reaches the vertex `vertex` with the edge `edge`.
    pub(super) fn advance(
        &self,
        netlist: &Netlist<'_>,
        tag: Tag,
        vertex: usize,
        terminal: Terminal,
        edge: Transition,
    ) -> Tag {
        self.stages[vertex]
            .iter()
            .filter(|&&(index, stage)| {
                let entry = &self.entries[index];
                entry.progress(tag) == Some(stage)
                    && edge_matches(&entry.path.through[stage], edge)
                    && matches_through(netlist, &entry.path.through[stage].objects, terminal)
            })
            .fold(tag, |tag, &(index, stage)| {
                let entry = &self.entries[index];
                tag | 1 << (entry.offset + usize::from(entry.path.from.is_some()) + stage)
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
    ) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.complete(tag)
                    && entry.path.to.as_ref().is_none_or(|to| {
                        matches_pin(netlist, &to.objects, terminal) && edge_matches(to, edge)
                            || capture.is_some_and(|capture| {
                                clock_matches(to, Some(capture.clock), capture.edge)
                            })
                    })
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// What the matched exceptions do to a path under `analysis`: `None` when
    /// a false path applies, else the multipliers in effect.
    pub(super) fn applied(&self, matched: &[usize], analysis: Analysis) -> Option<Multipliers> {
        let mut setup = Vec::new();
        let mut hold = Vec::new();
        let mut false_path = false;
        for &index in matched {
            match self.entries[index].effect {
                Effect::False(checks) => false_path |= applies(checks, analysis),
                Effect::Multicycle { checks, multiplier } => {
                    if checks == Checks::Hold {
                        hold.push((index, multiplier));
                    } else {
                        setup.push((index, multiplier));
                    }
                }
            }
        }
        (!false_path).then(|| Multipliers {
            setup: self.select(setup).unwrap_or(1),
            hold: self.select(hold).unwrap_or(0),
        })
    }

    /// The multiplier of the multicycle paths `candidates` that apply: those
    /// of the highest score, one per set of objects, the smallest multiplier.
    fn select(&self, candidates: Vec<(usize, u32)>) -> Option<u32> {
        let top = candidates
            .iter()
            .map(|&(index, _)| self.entries[index].rank)
            .max()?;
        let mut chosen: Vec<(usize, u32)> = Vec::new();
        for (index, multiplier) in candidates
            .into_iter()
            .filter(|&(index, _)| self.entries[index].rank == top)
        {
            let same = chosen.iter().position(|&(kept, _)| {
                same_objects(self.entries[index].path, self.entries[kept].path)
            });
            match same {
                Some(at) => {
                    if form(&self.entries[index].effect) >= form(&self.entries[chosen[at].0].effect)
                    {
                        chosen[at] = (index, multiplier);
                    }
                }
                None => chosen.push((index, multiplier)),
            }
        }
        chosen.into_iter().map(|(_, multiplier)| multiplier).min()
    }
}

/// The low `bits` bits, set; all of them when `bits` is the width of a tag.
fn mask(bits: usize) -> Tag {
    u32::try_from(bits)
        .ok()
        .and_then(|bits| Tag::MAX.checked_shr(Tag::BITS.saturating_sub(bits)))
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

/// Whether a selector that names clocks matches the clock `clock` on the edge
/// `edge`.
fn clock_matches(selector: &Selector, clock: Option<&str>, edge: Transition) -> bool {
    match (&selector.objects, clock) {
        (PathObjects::Clocks(clocks), Some(clock)) => {
            clocks.iter().any(|named| named == clock) && edge_matches(selector, edge)
        }
        _ => false,
    }
}

/// Whether the objects of a selector are those of the pin `terminal`, whatever
/// the edge: its connection, its port, or its cell.
pub(super) fn matches_pin(
    netlist: &Netlist<'_>,
    objects: &PathObjects,
    terminal: Terminal,
) -> bool {
    match objects {
        PathObjects::Pins(pins) => pins.contains(&terminal),
        PathObjects::Nets(nets) => net_of(netlist, terminal).is_some_and(|net| nets.contains(&net)),
        PathObjects::Cells(cells) => match terminal {
            Terminal::Pin { instance, .. } => cells.contains(&instance),
            Terminal::Port(_) => false,
        },
        PathObjects::Clocks(_) => false,
    }
}

/// Whether the pin `terminal` is one a `-through` stage naming `objects`
/// matches: as [`matches_pin`], except that a cell is passed through at the
/// pins it drives. A path that only ends at an input of the cell does not go
/// through it.
fn matches_through(netlist: &Netlist<'_>, objects: &PathObjects, terminal: Terminal) -> bool {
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
    text
}

/// The objects of a selector as the queries that name them.
fn objects(netlist: &Netlist<'_>, objects: &PathObjects) -> String {
    let name_of_net = |net: &NetId| {
        netlist
            .nets
            .get(net.0)
            .map_or_else(|| format!("net bit #{}", net.0), |bit| bit.name.clone())
    };
    match objects {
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
        PathObjects::Pins(pins) => format!(
            " [get_pins {}]",
            pins.iter()
                .map(|pin| match *pin {
                    Terminal::Port(net) => name_of_net(&net),
                    Terminal::Pin { instance, pin } => match netlist
                        .instances
                        .get(instance)
                        .and_then(|cell| cell.pins.get(pin))
                    {
                        Some(connection) => {
                            format!(
                                "{}/{}",
                                netlist.instances[instance].name, connection.pin.name
                            )
                        }
                        None => format!("pin #{pin} of instance #{instance}"),
                    },
                })
                .collect::<Vec<_>>()
                .join(" ")
        ),
    }
}
