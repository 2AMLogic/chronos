//! Minimum pulse width and minimum period: the limits a pin states, against
//! the clock arrivals at it. The [module documentation](super) states the
//! forms read and the method.

use super::{Analysis, Analyzer, Arrival, ArrivalTag, ClockPropagation, Transition, VertexId};
use crate::graph::Role;
use crate::liberty::{Cell, Direction, Expr, Pin, Table, TimingType, Variable};
use crate::netlist::Terminal;
use crate::sdc::{DisabledTiming, PulseScope};
use std::collections::HashSet;

/// What a limit bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LimitKind {
    /// The time the pin stays high.
    HighPulse,
    /// The time the pin stays low.
    LowPulse,
    /// The period of the clock at the pin.
    Period,
}

impl std::fmt::Display for LimitKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::HighPulse => "high pulse width",
            Self::LowPulse => "low pulse width",
            Self::Period => "period",
        })
    }
}

/// One limit of one pin against one clock that reaches it.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitCheck {
    /// The pin, as `instance/pin`.
    pub pin: String,
    /// The clock.
    pub clock: String,
    /// What is bounded.
    pub kind: LimitKind,
    /// The least width or period the pin takes, in ps.
    pub required: f64,
    /// The width of the pulse or the period of the clock at the pin, in ps.
    pub actual: f64,
    /// `actual - required`, in ps: negative where the limit is broken.
    pub slack: f64,
}

/// A limit of a pin that was not checked, and so neither passes nor fails.
#[derive(Debug, Clone, PartialEq)]
pub struct UncheckedLimit {
    /// The pin, as `instance/pin`.
    pub pin: String,
    /// What is bounded.
    pub kind: LimitKind,
    /// The clock that reaches the pin, where the limit could not be checked
    /// against that clock.
    pub clock: Option<String>,
    /// Why.
    pub reason: UncheckedReason,
}

/// Why a limit was not checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UncheckedReason {
    /// The pin is not connected.
    Unconnected,
    /// No clock reaches the pin.
    NoClock,
    /// An edge of the clock the limit needs does not reach the pin, or the
    /// clock's waveform does not state it.
    MissingEdge,
    /// The timing group names another pin as its `related_pin`.
    OtherRelatedPin,
    /// A table of the timing group is along a variable the analysis has no
    /// value for.
    UnsupportedVariable,
    /// The two edges of the clock's waveform fall at the same point of its
    /// period, which leaves the pulse widths undefined.
    DegenerateWaveform,
}

impl std::fmt::Display for UncheckedReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unconnected => "the pin is not connected",
            Self::NoClock => "no clock reaches the pin",
            Self::MissingEdge => "an edge of the clock does not reach the pin",
            Self::OtherRelatedPin => "the timing group names another related pin",
            Self::UnsupportedVariable => "a table variable is not supported",
            Self::DegenerateWaveform => "the edges of the clock's waveform coincide",
        })
    }
}

/// The pulse width and period checks of a design.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClockLimits {
    /// The limits checked: by pin name, then kind, then clock, one entry for
    /// each, the worst where several paths bring the clock to the pin.
    pub checks: Vec<LimitCheck>,
    /// The limits not checked, in the same order.
    pub unchecked: Vec<UncheckedLimit>,
}

/// What [`ClockLimits`] says as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitStatus {
    /// No pin of the design states a limit: nothing was there to check.
    NoLimits,
    /// A check has a negative slack.
    Violated,
    /// No check fails, but some limit was not checked.
    Unchecked,
    /// Every limit of the design was checked and holds.
    Met,
}

impl ClockLimits {
    /// Whether the design has limits, and how they came out.
    pub fn status(&self) -> LimitStatus {
        if self.checks.is_empty() && self.unchecked.is_empty() {
            LimitStatus::NoLimits
        } else if self.checks.iter().any(|check| check.slack < 0.0) {
            LimitStatus::Violated
        } else if !self.unchecked.is_empty() {
            LimitStatus::Unchecked
        } else {
            LimitStatus::Met
        }
    }
}

const KINDS: [LimitKind; 3] = [LimitKind::HighPulse, LimitKind::LowPulse, LimitKind::Period];

/// Whether the pin states a limit in any form.
fn has_limits(pin: &Pin) -> bool {
    pin.min_pulse_width_high.is_some()
        || pin.min_pulse_width_low.is_some()
        || pin.min_period.is_some()
        || pin
            .min_pulse_width
            .iter()
            .any(|group| group.constraint_high.is_some() || group.constraint_low.is_some())
        || pin
            .minimum_period
            .iter()
            .any(|group| group.constraint.is_some())
        || pin.timing.iter().any(|arc| {
            matches!(
                arc.timing_type,
                Some(TimingType::MinPulseWidth | TimingType::MinimumPeriod)
            ) && (arc.rise_constraint.is_some() || arc.fall_constraint.is_some())
        })
}

/// Whether `pin` of `cell` is a sequential clock pin or a latch enable: where
/// the widths of `set_min_pulse_width` apply.
///
/// Any of these says so of an input pin: a clocked timing group that counts
/// from it; the `ff` or `latch` groups of the cell, which may name it directly
/// or through the `function`s of internal pins; its `clock` attribute, unless
/// a combinational arc counts from it that `disabled` does not name, as from
/// the input of a clock buffer.
/// An integrated clock gate has none: its clock passes through it to the pins
/// it clocks.
fn is_clock_pin(index: usize, cell: &Cell, pin: &Pin, disabled: &HashSet<&DisabledTiming>) -> bool {
    if cell.clock_gating_integrated_cell.is_some()
        || !matches!(pin.direction, Direction::Input | Direction::Inout)
    {
        return false;
    }
    let name = pin.name.as_str();
    let arc_from = |wanted: fn(Role) -> bool| {
        cell.pins.iter().flat_map(|pin| &pin.timing).any(|arc| {
            arc.related_pin.as_deref() == Some(name)
                && Role::of(arc.timing_type, false).is_some_and(wanted)
        })
    };
    let modeled = || {
        let flip_flop = cell
            .ff
            .iter()
            .flat_map(|ff| [Some(&ff.clocked_on), ff.clocked_on_also.as_ref()]);
        let latches = cell
            .latches
            .iter()
            .flat_map(|latch| [latch.enable.as_ref(), latch.enable_also.as_ref()]);
        flip_flop
            .chain(latches)
            .flatten()
            .any(|expr| names_pin(cell, expr, name, &mut HashSet::new()))
    };
    // An arc that `set_disable_timing` leaves out, by its pins or with its
    // whole instance, passes no clock on.
    let passes_on = || {
        cell.pins.iter().any(|to| {
            let counts = to.timing.iter().any(|arc| {
                arc.related_pin.as_deref() == Some(name)
                    && Role::of(arc.timing_type, false) == Some(Role::Combinational)
            });
            counts
                && !disabled.contains(&DisabledTiming::Instance(index))
                && !disabled.contains(&DisabledTiming::Arc {
                    instance: index,
                    from: name.to_owned(),
                    to: to.name.clone(),
                })
        })
    };
    let declared = || pin.clock && !passes_on();
    arc_from(Role::is_clocked) || modeled() || declared()
}

/// Whether `expr` names the pin `name` of `cell`, following the `function`s of
/// the internal pins it names. `seen` holds the internal pins already
/// followed, which ends a cycle of them.
fn names_pin<'a>(cell: &'a Cell, expr: &'a Expr, name: &str, seen: &mut HashSet<&'a str>) -> bool {
    match expr {
        Expr::Const(_) => false,
        Expr::Var(var) => {
            var == name
                || cell.pins.iter().any(|internal| {
                    internal.direction == Direction::Internal
                        && internal.name == *var
                        && seen.insert(&internal.name)
                        && internal
                            .function
                            .as_ref()
                            .is_some_and(|function| names_pin(cell, function, name, seen))
                })
        }
        Expr::Not(inner) => names_pin(cell, inner, name, seen),
        Expr::And(all) | Expr::Or(all) | Expr::Xor(all) => {
            all.iter().any(|expr| names_pin(cell, expr, name, seen))
        }
    }
}

/// The limit of one kind a pin states.
#[derive(Default)]
struct Stated<'a> {
    /// The largest of the constants.
    constant: Option<f64>,
    /// The tables of the timing groups, each with the pin edge whose slew it
    /// is read at.
    tables: Vec<(&'a Table, Transition)>,
    /// Why part of the limit cannot be read.
    unreadable: Option<UncheckedReason>,
}

impl<'a> Stated<'a> {
    fn of(pin: &'a Pin, kind: LimitKind) -> Self {
        let mut stated = Self::default();
        let constants: Vec<Option<f64>> = match kind {
            LimitKind::HighPulse => std::iter::once(pin.min_pulse_width_high)
                .chain(pin.min_pulse_width.iter().map(|g| g.constraint_high))
                .collect(),
            LimitKind::LowPulse => std::iter::once(pin.min_pulse_width_low)
                .chain(pin.min_pulse_width.iter().map(|g| g.constraint_low))
                .collect(),
            LimitKind::Period => {
                let groups: Vec<_> = pin.minimum_period.iter().map(|g| g.constraint).collect();
                if groups.iter().any(Option::is_some) {
                    groups
                } else {
                    vec![pin.min_period]
                }
            }
        };
        stated.constant = constants.into_iter().flatten().reduce(f64::max);
        let timing_type = match kind {
            LimitKind::Period => TimingType::MinimumPeriod,
            _ => TimingType::MinPulseWidth,
        };
        for arc in &pin.timing {
            if arc.timing_type != Some(timing_type) {
                continue;
            }
            let tables = [
                (&arc.rise_constraint, Transition::Rise),
                (&arc.fall_constraint, Transition::Fall),
            ];
            for (table, edge) in tables {
                let wanted = match kind {
                    LimitKind::HighPulse => edge == Transition::Rise,
                    LimitKind::LowPulse => edge == Transition::Fall,
                    LimitKind::Period => true,
                };
                let Some(table) = table.as_ref().filter(|_| wanted) else {
                    continue;
                };
                let readable = [table.variable_1(), table.variable_2()]
                    .into_iter()
                    .flatten()
                    .all(|variable| {
                        matches!(
                            variable,
                            Variable::RelatedPinTransition | Variable::ConstrainedPinTransition
                        )
                    });
                if arc
                    .related_pin
                    .as_ref()
                    .is_some_and(|name| *name != pin.name)
                {
                    stated.unreadable = Some(UncheckedReason::OtherRelatedPin);
                } else if !readable {
                    stated.unreadable = Some(UncheckedReason::UnsupportedVariable);
                } else {
                    stated.tables.push((table, edge));
                }
            }
        }
        stated
    }

    fn is_stated(&self) -> bool {
        self.constant.is_some() || !self.tables.is_empty() || self.unreadable.is_some()
    }

    /// The largest limit over the slews `slews` states for the pin's edges.
    /// Each table is read at every slew of its edge: it need not grow with
    /// the slew.
    fn required(&self, slews: &[(Transition, f64)]) -> Option<f64> {
        self.tables
            .iter()
            .flat_map(|&(table, edge)| {
                slews
                    .iter()
                    .filter(move |&&(at, _)| at == edge)
                    .map(move |&(_, slew)| {
                        let at = |variable: Option<Variable>| variable.map_or(0.0, |_| slew);
                        table.eval(at(table.variable_1()), at(table.variable_2()))
                    })
            })
            .chain(self.constant)
            .reduce(f64::max)
    }
}

/// The widths `set_min_pulse_width` states for one kind of limit at one pin.
#[derive(Default)]
struct SdcWidths {
    /// The width that holds whatever clock reaches the pin.
    any_clock: Option<f64>,
    /// The width against the clock of each launch.
    clocks: Vec<Option<f64>>,
}

impl SdcWidths {
    fn is_stated(&self) -> bool {
        self.any_clock.is_some() || self.clocks.iter().any(Option::is_some)
    }
}

impl Analyzer<'_, '_> {
    /// Which vertices are pins with a limit, stated by the library or by
    /// `set_min_pulse_width`.
    pub(super) fn limited_vertices(&self) -> Vec<bool> {
        let sdc = !self.constraints.min_pulse_widths.is_empty();
        let disabled: HashSet<_> = self.constraints.disabled.iter().collect();
        self.graph
            .vertices
            .iter()
            .map(|vertex| match vertex.terminal {
                Terminal::Port(_) => false,
                Terminal::Pin { instance, pin } => {
                    let cell = self.netlist.instances[instance].cell;
                    let pin = self.netlist.instances[instance].pins[pin].pin;
                    has_limits(pin) || (sdc && is_clock_pin(instance, cell, pin, &disabled))
                }
            })
            .collect()
    }

    /// The checks of every limit of every instance, once both analyses have
    /// propagated.
    pub(super) fn clock_limits(&self) -> ClockLimits {
        let mut limits = ClockLimits::default();
        let mut vertex_of = std::collections::HashMap::new();
        for (v, vertex) in self.graph.vertices.iter().enumerate() {
            if let Terminal::Pin { instance, pin } = vertex.terminal {
                let name = &self.netlist.instances[instance].pins[pin].pin.name;
                vertex_of.insert((instance, name.as_str()), VertexId(v));
            }
        }
        let widths = &self.constraints.min_pulse_widths;
        let disabled: HashSet<_> = self.constraints.disabled.iter().collect();
        for (index, instance) in self.netlist.instances.iter().enumerate() {
            for pin in &instance.cell.pins {
                // SDC widths are checked at sequential clock pins and latch
                // enables alone.
                let sdc = !widths.is_empty() && is_clock_pin(index, instance.cell, pin, &disabled);
                if !sdc && !has_limits(pin) {
                    continue;
                }
                let connection = instance.pins.iter().position(|at| at.pin.name == pin.name);
                // A connection left open, as `.CK()`, is no connection, the
                // same as one that is not written.
                let connected = connection.is_some_and(|at| {
                    instance.pins[at].net.is_some() || instance.pins[at].constant.is_some()
                });
                let v = vertex_of
                    .get(&(index, pin.name.as_str()))
                    .copied()
                    .filter(|_| connected);
                let name = format!("{}/{}", instance.name, pin.name);
                for kind in KINDS {
                    let stated = Stated::of(pin, kind);
                    // SDC states no minimum period.
                    let required = match v {
                        _ if !sdc || kind == LimitKind::Period => SdcWidths::default(),
                        Some(v) => self.sdc_widths(v, kind),
                        // Nothing connects the pin to a clock, so no clock's
                        // width is one of it.
                        None => SdcWidths {
                            any_clock: connection
                                .and_then(|pin| {
                                    let terminal = Terminal::Pin {
                                        instance: index,
                                        pin,
                                    };
                                    self.width_of(&PulseScope::Pin(terminal), kind)
                                })
                                .or_else(|| self.width_of(&PulseScope::Instance(index), kind))
                                .or_else(|| self.width_of(&PulseScope::Global, kind)),
                            clocks: Vec::new(),
                        },
                    };
                    if stated.is_stated() || required.is_stated() {
                        self.check_limit(&name, v, kind, &stated, &required, &mut limits);
                    }
                }
            }
        }
        // The worst check of a clock over the source ports it is defined on.
        limits.checks.sort_by(|a, b| {
            (&a.pin, a.kind, &a.clock)
                .cmp(&(&b.pin, b.kind, &b.clock))
                .then(a.slack.total_cmp(&b.slack))
        });
        limits
            .checks
            .dedup_by(|a, b| (&a.pin, a.kind, &a.clock) == (&b.pin, b.kind, &b.clock));
        limits.unchecked.sort_by(|a, b| {
            (&a.pin, a.kind, &a.clock, a.reason).cmp(&(&b.pin, b.kind, &b.clock, b.reason))
        });
        limits.unchecked.dedup();
        limits
    }

    /// What `set_min_pulse_width` requires of the pulses of `kind` at the
    /// clock pin `v`: the pin's own width, else its instance's, else that of
    /// the clock that brings the pulse, else the design's.
    fn sdc_widths(&self, v: VertexId, kind: LimitKind) -> SdcWidths {
        let Terminal::Pin { instance, .. } = self.graph.vertices[v.0].terminal else {
            return SdcWidths::default();
        };
        let of = |scope: &PulseScope| self.width_of(scope, kind);
        let own = of(&PulseScope::Pin(self.graph.vertices[v.0].terminal))
            .or_else(|| of(&PulseScope::Instance(instance)));
        let design = of(&PulseScope::Global);
        SdcWidths {
            any_clock: own.or(design),
            clocks: self
                .launches
                .iter()
                .map(|launch| {
                    own.or_else(|| of(&PulseScope::Clock(launch.name.to_owned())))
                        .or(design)
                })
                .collect(),
        }
    }

    /// The width `scope` states for the pulses of `kind`.
    fn width_of(&self, scope: &PulseScope, kind: LimitKind) -> Option<f64> {
        let widths = self.constraints.min_pulse_widths.get(scope)?;
        match kind {
            LimitKind::HighPulse => widths.high,
            LimitKind::LowPulse => widths.low,
            LimitKind::Period => None,
        }
    }

    fn check_limit(
        &self,
        pin: &str,
        v: Option<VertexId>,
        kind: LimitKind,
        stated: &Stated<'_>,
        sdc: &SdcWidths,
        limits: &mut ClockLimits,
    ) {
        let mut unchecked = |clock: Option<&str>, reason| {
            limits.unchecked.push(UncheckedLimit {
                pin: pin.to_owned(),
                kind,
                clock: clock.map(str::to_owned),
                reason,
            });
        };
        let library = stated.constant.is_some() || !stated.tables.is_empty();
        let Some(v) = v else {
            // What cannot be read of a limit SDC replaces says nothing.
            if let Some(reason) = stated.unreadable.filter(|_| sdc.any_clock.is_none()) {
                unchecked(None, reason);
            }
            if library || sdc.any_clock.is_some() {
                unchecked(None, UncheckedReason::Unconnected);
            }
            return;
        };
        let mut reached = false;
        // Whether a clock is left to the library's limit.
        let mut uses_library = false;
        for (launch, waveform) in self.launches.iter().enumerate() {
            let at = |analysis: Analysis, edge: Transition, source_edge: Transition| {
                let tag = ArrivalTag::Clock {
                    launch,
                    source_edge,
                };
                self.arrivals[analysis.index()][v.0].get(tag, edge)
            };
            // The time of a clock arrival, with the network latency of an
            // ideal clock that no register clock pin before it has paid.
            let time = |arrival: Arrival, analysis: Analysis, source_edge| {
                let clock = waveform.clock;
                let unpaid = clock.propagation == ClockPropagation::Ideal && arrival.network == 0.0;
                arrival.time
                    + if unpaid {
                        clock.latency.network.get(analysis, source_edge)
                    } else {
                        0.0
                    }
            };
            let edges = [Transition::Rise, Transition::Fall];
            if !edges
                .iter()
                .any(|&edge| edges.iter().any(|&s| at(Analysis::Max, edge, s).is_some()))
            {
                continue;
            }
            reached = true;
            let stated_by_sdc = sdc.clocks.get(launch).copied().flatten();
            if stated_by_sdc.is_none() {
                uses_library = true;
                // Nothing states a limit against this clock.
                if !library {
                    continue;
                }
            }
            let period = waveform.clock.period;
            let mut add = |required: f64, actual: f64| {
                limits.checks.push(LimitCheck {
                    pin: pin.to_owned(),
                    clock: waveform.name.to_owned(),
                    kind,
                    required,
                    actual,
                    slack: actual - required,
                });
            };
            if kind == LimitKind::Period {
                let slews: Vec<_> = edges
                    .iter()
                    .flat_map(|&edge| edges.map(|source_edge| (edge, source_edge)))
                    .filter_map(|(edge, source_edge)| {
                        Some((edge, at(Analysis::Max, edge, source_edge)?.slew))
                    })
                    .collect();
                // A table of an edge that does not reach the pin gives no
                // limit: what the others give does not stand for it.
                let missing = stated
                    .tables
                    .iter()
                    .any(|&(_, edge)| slews.iter().all(|&(at, _)| at != edge));
                if missing {
                    unchecked(Some(waveform.name), UncheckedReason::MissingEdge);
                }
                if let Some(required) = stated.required(&slews) {
                    add(required, period);
                }
                continue;
            }
            if let (Some(rise), Some(fall)) = (
                self.constraints
                    .clock_edge(waveform.clock, Transition::Rise),
                self.constraints
                    .clock_edge(waveform.clock, Transition::Fall),
            ) {
                // Rounding of the times keeps coincident edges this close.
                let phase = (fall - rise).rem_euclid(period);
                if phase.min(period - phase) <= period * 1e-9 {
                    unchecked(Some(waveform.name), UncheckedReason::DegenerateWaveform);
                    continue;
                }
            }
            let opens = if kind == LimitKind::HighPulse {
                Transition::Rise
            } else {
                Transition::Fall
            };
            let mut paired = false;
            for source_edge in edges {
                let next = source_edge.opposite();
                let (Some(open), Some(close)) = (
                    at(Analysis::Max, opens, source_edge),
                    at(Analysis::Min, opens.opposite(), next),
                ) else {
                    continue;
                };
                let (Some(from), Some(to)) = (
                    self.constraints.clock_edge(waveform.clock, source_edge),
                    self.constraints.clock_edge(waveform.clock, next),
                ) else {
                    continue;
                };
                paired = true;
                let Some(required) =
                    stated_by_sdc.or_else(|| stated.required(&[(opens, open.slew)]))
                else {
                    continue;
                };
                // The pin is the last one the two edges' paths share. As at
                // a check between two registers, the lesser of what the late
                // and the early arrival of either edge differ by there is
                // given back.
                let spread = |edge, source_edge| match (
                    at(Analysis::Max, edge, source_edge),
                    at(Analysis::Min, edge, source_edge),
                ) {
                    (Some(late), Some(early)) => late.time - early.time,
                    _ => 0.0,
                };
                let credit = if self.clock_reconvergence
                    && waveform.clock.propagation == ClockPropagation::Propagated
                {
                    spread(opens, source_edge)
                        .min(spread(opens.opposite(), next))
                        .max(0.0)
                } else {
                    0.0
                };
                // The closing edge is the first of its kind after the source
                // edge that opened the pulse.
                let cycles = ((from - to) / period).floor() + 1.0;
                let width = time(close, Analysis::Min, next) + cycles * period
                    - time(open, Analysis::Max, source_edge)
                    + credit;
                add(required, width);
            }
            if !paired {
                unchecked(Some(waveform.name), UncheckedReason::MissingEdge);
            }
        }
        // What cannot be read of the library's limit matters unless SDC
        // replaces it for every clock.
        if let Some(reason) = stated.unreadable {
            if uses_library || (!reached && sdc.any_clock.is_none()) {
                unchecked(None, reason);
            }
        }
        if !reached && (library || sdc.any_clock.is_some()) {
            unchecked(None, UncheckedReason::NoClock);
        }
    }
}
