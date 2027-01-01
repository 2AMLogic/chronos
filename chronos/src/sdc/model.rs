//! The constraint model: what an SDC file says, in the units `chronos` keeps.
//!
//! Every time is in picoseconds and every capacitance in femtofarads, whatever
//! units the numbers were written in: the reader scales each one once, with
//! the units of the library, as the Liberty model does. A net bit is named by
//! its [`NetId`] in the netlist the [`Constraints`] were made for, so a port
//! and the net behind it are one object, as they are in a linked netlist.
//!
//! The early and the late bound of a constraint are kept apart, and each stays
//! unset until a command sets it. A command that names one bound leaves the
//! other as it was, and a delay of zero is a value, not the absence of one.
//! A clock latency is kept apart by analysis and by the edge of the clock's
//! source in the same way ([`Latency`]), and an uncertainty by the check
//! that pays it. A timing derate is a factor for each analysis, for the
//! clock and the data paths and for the cell and the net delays
//! ([`TimingDerate`]); one that no command sets is 1.0, not unset.
//!
//! The methods that change the constraints are the ones the reader uses, so
//! constraints built in Rust without a file follow the same rules. Each
//! returns the kind of problem it found, which the reader reports with the
//! span of the command at fault.
//!
//! Nothing here panics on input.

use std::collections::BTreeMap;
use std::collections::HashMap;

use crate::graph::{DisabledTiming, Role};
use crate::liberty::{Direction, Library, Pin, TimingArc, TimingType};
use crate::netlist::{NetId, Netlist, Terminal};

use super::SdcErrorKind;

/// A clock, as `create_clock` defines it.
#[derive(Debug, Clone, PartialEq)]
pub struct Clock {
    /// The name `-name` gives, or else the name of the first port the clock
    /// is defined on.
    pub name: String,
    /// The period, in picoseconds.
    pub period: f64,
    /// The rising and the falling edge of one period, in picoseconds.
    pub waveform: [f64; 2],
    /// The ports the clock is defined on, in the order the command names
    /// them. A clock with no port is virtual.
    pub sources: Vec<NetId>,
    /// Whether the clock travels through the clock network, as
    /// `set_propagated_clock` says, or reaches every source at its edge.
    pub propagated: bool,
    /// What `set_clock_latency` states for the clock.
    pub latency: ClockLatency,
    /// What `set_clock_transition` states: the transition of the clock while
    /// it is ideal, in picoseconds.
    pub transition: Latency,
    /// `set_clock_uncertainty` on the clock itself: the setup uncertainty in
    /// `max` and the hold uncertainty in `min`. The checks it captures pay
    /// it unless their capture source port has an override
    /// ([`Constraints::set_port_clock_uncertainty`]). I/O references always
    /// use the clock's margins.
    pub uncertainty: MinMax<f64>,
    /// How `create_generated_clock` derives the clock from another one, or
    /// `None` for a clock of `create_clock`. A generated clock has no
    /// [`Clock::sources`], and its [`Clock::period`] and [`Clock::waveform`]
    /// are zero here: they come from its master, which is found in the
    /// netlist when the constraints are converted for
    /// [`chronos::sta`](crate::sta).
    pub generated: Option<GeneratedClock>,
}

/// What `create_generated_clock` states of a clock.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedClock {
    /// The port or pin the clock is defined on.
    pub target: Terminal,
    /// `-source`: a port or pin that the master clock reaches.
    pub source: Terminal,
    /// `-master_clock`: which clock at `-source` is the master.
    pub master: Option<String>,
    /// The ratio or selected master edges that define the generated waveform.
    pub ratio: ClockRatio,
    /// `-invert`.
    pub invert: bool,
    /// `-combinational`: the insertion path from `-source` to the target
    /// passes through combinational arcs alone, so the clock-to-output arc
    /// of a register between them is no part of the clock's latency.
    pub combinational: bool,
}

/// How a generated clock takes its period and waveform from its master.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClockRatio {
    /// `-divide_by`.
    Divide(u32),
    /// `-multiply_by`.
    Multiply(u32),
    /// `-multiply_by` with an explicit duty cycle in percent.
    MultiplyWithDutyCycle { factor: u32, percent: f64 },
    /// One-based master edges for rise, fall and next rise, with shifts in ps.
    Edges { indices: [u32; 3], shifts: [f64; 3] },
}

impl Clock {
    /// The ports or the pin the clock is defined on: its [`sources`](Self::sources)
    /// for a clock of `create_clock`, its target for a generated clock.
    pub fn targets(&self) -> impl Iterator<Item = Terminal> + '_ {
        self.sources
            .iter()
            .copied()
            .map(Terminal::Port)
            .chain(self.generated.iter().map(|derived| derived.target))
    }

    /// An ideal clock called `name`, with the waveform `{0, period / 2}` and
    /// no port.
    pub fn new(name: impl Into<String>, period: f64) -> Self {
        Self {
            name: name.into(),
            period,
            waveform: [0.0, period / 2.0],
            sources: Vec::new(),
            propagated: false,
            latency: ClockLatency::default(),
            transition: Latency::default(),
            uncertainty: MinMax::default(),
            generated: None,
        }
    }
}

/// A clock latency in picoseconds for each analysis and each edge of the
/// clock's source, as `set_clock_latency` states it. Each of the four
/// values stays unset until a command sets it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Latency(pub MinMax<RiseFall<Option<f64>>>);

impl Latency {
    /// Sets the values that `bound` and `edge` name to `value`, leaving the
    /// others as they were; `None` names both analyses, or both edges.
    pub fn set(&mut self, bound: Option<Bound>, edge: Option<Edge>, value: f64) {
        for analysis in [Bound::Min, Bound::Max]
            .into_iter()
            .filter(|analysis| bound.is_none_or(|bound| bound == *analysis))
        {
            let values = match analysis {
                Bound::Min => self.0.min.get_or_insert_with(RiseFall::default),
                Bound::Max => self.0.max.get_or_insert_with(RiseFall::default),
            };
            if edge != Some(Edge::Fall) {
                values.rise = Some(value);
            }
            if edge != Some(Edge::Rise) {
                values.fall = Some(value);
            }
        }
    }
}

/// What `set_clock_latency` states for a clock.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockLatency {
    /// `-source`: the latency from the clock's source to where the clock is
    /// defined. Every clock pays it.
    pub source: Latency,
    /// Without `-source`: the latency of the clock network, which an ideal
    /// clock pays in place of the delay of its network, and a propagated
    /// clock does not: its timed network takes the place of it.
    pub network: Latency,
}

/// What `set_timing_derate` states for the design: a factor for the early
/// and for the late analysis, for the delays of the clock paths and for
/// those of the data paths. A factor is dimensionless, and every one is
/// 1.0 until a command sets it.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingDerate {
    /// The factors of the early analysis, which `-early` states.
    pub early: PathDerate,
    /// The factors of the late analysis, which `-late` states.
    pub late: PathDerate,
    /// What the commands naming cells state, by the index of the instance in
    /// [`Netlist::instances`]: its cell delay arcs and its library checks.
    pub instances: BTreeMap<usize, ObjectDerate>,
    /// Factors for every instance of a Liberty cell, keyed by library name
    /// and then cell name so a different corner library can have its own factors.
    pub lib_cells: BTreeMap<String, BTreeMap<String, ObjectDerate>>,
    /// What the commands naming nets state: the delay of each net's
    /// extracted wire.
    pub nets: BTreeMap<NetId, ObjectDerate>,
}

/// The factors stated on one cell instance, Liberty cell or net, for each analysis.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ObjectDerate {
    /// What `-early` states.
    pub early: LocalDerate,
    /// What `-late` states.
    pub late: LocalDerate,
}

/// The factors of one analysis on one object. Each is `None` until a command
/// naming the object sets it. Each unset factor falls back to the next
/// enclosing scope: the Liberty cell for an instance, then the design.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LocalDerate {
    /// The delay on a clock path: the cell delay of an instance, or the wire
    /// delay of a net.
    pub clock: Option<f64>,
    /// The same delay on a data path.
    pub data: Option<f64>,
    /// The library check values of an instance. Unused on a net.
    pub check: Option<f64>,
}

impl Default for TimingDerate {
    /// No factor set: 1.0 everywhere.
    fn default() -> Self {
        Self {
            early: PathDerate::default(),
            late: PathDerate::default(),
            instances: BTreeMap::new(),
            lib_cells: BTreeMap::new(),
            nets: BTreeMap::new(),
        }
    }
}

impl TimingDerate {
    /// Sets the factors on the analyses `bound` names, or on both where it
    /// is `None`: on the paths `clock` and `data` name, and on the delays
    /// `cell` and `net` name. Where neither path is named, both are; where
    /// neither kind of delay is named, both are. A later setting replaces
    /// what an earlier one set there and leaves the rest.
    pub fn set(
        &mut self,
        bound: Option<Bound>,
        clock: bool,
        data: bool,
        cell: bool,
        net: bool,
        factor: f64,
    ) {
        let (clock, data) = if clock || data {
            (clock, data)
        } else {
            (true, true)
        };
        let (cell, net) = if cell || net {
            (cell, net)
        } else {
            (true, true)
        };
        for analysis in [Bound::Min, Bound::Max]
            .into_iter()
            .filter(|analysis| bound.is_none_or(|bound| bound == *analysis))
        {
            let paths = match analysis {
                Bound::Min => &mut self.early,
                Bound::Max => &mut self.late,
            };
            for (named, path) in [(clock, &mut paths.clock), (data, &mut paths.data)] {
                if named {
                    if cell {
                        path.cell = factor;
                    }
                    if net {
                        path.net = factor;
                    }
                }
            }
        }
    }

    /// Sets the factor on the library checks of every instance, for the
    /// analyses `bound` names, or for both.
    pub fn set_check(&mut self, bound: Option<Bound>, factor: f64) {
        if bound != Some(Bound::Max) {
            self.early.check = factor;
        }
        if bound != Some(Bound::Min) {
            self.late.check = factor;
        }
    }
}

impl ObjectDerate {
    /// Sets on the analyses `bound` names, or on both, the factor of the
    /// delays on the paths `clock` and `data` name (both where neither is
    /// named) if `delay`, and of the data-path checks if `check`.
    fn set(
        &mut self,
        bound: Option<Bound>,
        clock: bool,
        data: bool,
        delay: bool,
        check: bool,
        factor: f64,
    ) {
        for (skipped, local) in [(Bound::Max, &mut self.early), (Bound::Min, &mut self.late)] {
            if bound == Some(skipped) {
                continue;
            }
            if delay && (clock || !data) {
                local.clock = Some(factor);
            }
            if delay && (data || !clock) {
                local.data = Some(factor);
            }
            if check && (data || !clock) {
                local.check = Some(factor);
            }
        }
    }
}

/// The factors of one analysis: for the delays of the clock network and
/// for those of the data paths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathDerate {
    /// `-clock`: the cell and the net delays of the clock network, from a
    /// clock's source port to the clock pins of the registers.
    pub clock: DelayDerate,
    /// `-data`: the cell and the net delays of the data paths, the
    /// clock-to-output arcs of the registers included.
    pub data: DelayDerate,
    /// `-cell_check`: the values of the library checks, which belong to the
    /// data paths.
    pub check: f64,
}

impl Default for PathDerate {
    /// No factor set: 1.0 everywhere.
    fn default() -> Self {
        Self {
            clock: DelayDerate::default(),
            data: DelayDerate::default(),
            check: 1.0,
        }
    }
}

/// The factors for the cell delays and for the net delays of the paths a
/// derate names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DelayDerate {
    /// `-cell_delay`: the delay arcs of the cells.
    pub cell: f64,
    /// `-net_delay`: the wires of the nets with extracted parasitics.
    pub net: f64,
}

impl Default for DelayDerate {
    /// No factor set: 1.0 for each.
    fn default() -> Self {
        Self {
            cell: 1.0,
            net: 1.0,
        }
    }
}

/// What one `set_clock_groups` command states: groups of clocks that have no
/// timing relation. The `-asynchronous`, `-physically_exclusive` and
/// `-logically_exclusive` forms time alike, so which one was written is not
/// kept.
///
/// No check is made between two clocks of different groups, in either
/// direction. A command of a single group cuts its clocks off from every
/// clock outside it. Checks within a group are made, and with two or more
/// groups so are those of a clock in none of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClockGroups {
    /// What `-name` states.
    pub name: Option<String>,
    /// The clocks of each `-group`, by name.
    pub groups: Vec<Vec<String>>,
}

impl ClockGroups {
    /// Whether the command cuts the checks between the clocks `a` and `b`.
    pub fn separates(&self, a: &str, b: &str) -> bool {
        let group = |name: &str| {
            self.groups
                .iter()
                .position(|group| group.iter().any(|clock| clock == name))
        };
        match (group(a), group(b)) {
            (Some(a), Some(b)) => a != b,
            (Some(_), None) | (None, Some(_)) => self.groups.len() == 1,
            (None, None) => false,
        }
    }
}

/// An input or an output delay: a time relative to a clock edge. An input
/// delay is how long after the edge data reaches an input port; an output
/// delay is how long before the edge that captures it data has to leave an
/// output port.
#[derive(Debug, Clone, PartialEq)]
pub struct Delay {
    /// The delay, in picoseconds; negative for a time before the edge.
    pub value: f64,
    /// The clock of `-clock`, whose edge the delay is measured from, or `None`
    /// when the command names none.
    pub clock: Option<String>,
}

/// Delays relative to one clock edge, in ps. An unset bound contributes
/// no arrival or requirement for that data transition.
#[derive(Debug, Clone, PartialEq)]
pub struct IoDelay<C = String> {
    /// The reference clock. The SDC reader permits an unnamed clock.
    pub clock: C,
    /// The reference edge, independent of the data transition.
    pub clock_edge: Edge,
    /// The stated delays for each data transition and analysis.
    pub values: RiseFall<MinMax<f64>>,
}

impl<C> IoDelay<C> {
    /// Constructs a rising-clock reference with the same bounds on both data edges.
    pub fn both(clock: C, min: f64, max: f64) -> Self {
        let bounds = MinMax {
            min: Some(min),
            max: Some(max),
        };
        Self {
            clock,
            clock_edge: Edge::Rise,
            values: RiseFall {
                rise: bounds,
                fall: bounds,
            },
        }
    }

    /// The delay for a data edge and analysis.
    pub fn value(&self, edge: Edge, bound: Bound) -> Option<f64> {
        let values = match edge {
            Edge::Rise => self.values.rise,
            Edge::Fall => self.values.fall,
        };
        match bound {
            Bound::Min => values.min,
            Bound::Max => values.max,
        }
    }
}

/// How a port delay command selects and updates the stored delays.
#[derive(Debug, Clone, Copy)]
pub struct DelayOptions {
    /// The analysis to update, or both.
    pub bound: Option<Bound>,
    /// The data transition to update, or both.
    pub data_edge: Option<Edge>,
    /// The reference edge selected by the command.
    pub clock_edge: Edge,
    /// Whether to retain other references and widen bounds (-add_delay).
    pub add: bool,
}

impl Default for DelayOptions {
    fn default() -> Self {
        Self {
            bound: None,
            data_edge: None,
            clock_edge: Edge::Rise,
            add: false,
        }
    }
}

impl From<Option<Bound>> for DelayOptions {
    fn from(bound: Option<Bound>) -> Self {
        Self {
            bound,
            ..Self::default()
        }
    }
}

/// The early and the late bound of a constraint, as `-min` and `-max` set
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinMax<T> {
    /// The early bound. Unset until a command with `-min`, or with neither
    /// flag, sets it.
    pub min: Option<T>,
    /// The late bound. Unset until a command with `-max`, or with neither
    /// flag, sets it.
    pub max: Option<T>,
}

impl<T> Default for MinMax<T> {
    fn default() -> Self {
        Self {
            min: None,
            max: None,
        }
    }
}

impl<T: Clone> MinMax<T> {
    /// Sets the bounds that `bound` names to `value`, leaving any other as it
    /// was; `None` sets both.
    pub fn set(&mut self, bound: Option<Bound>, value: T) {
        match bound {
            Some(Bound::Min) => self.min = Some(value),
            Some(Bound::Max) => self.max = Some(value),
            None => {
                self.max = Some(value.clone());
                self.min = Some(value);
            }
        }
    }
}

/// One value for the rising and one for the falling edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RiseFall<T> {
    pub rise: T,
    pub fall: T,
}

/// What `set_clock_gating_check` states its settings on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockGatingScope {
    /// No object: the whole design.
    Global,
    /// A clock, by name: the gates it is checked against.
    Clock(String),
    /// A gate, by its index in [`Netlist::instances`].
    Instance(usize),
    /// An input pin of a gate: its enable or its clock input.
    Pin(Terminal),
}

/// The level of a gated clock during which the enable of its gate must hold,
/// as `-high` and `-low` state it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveLevel {
    /// `-high`: setup against the clock's rise and hold against its fall.
    High,
    /// `-low`: setup against the clock's fall and hold against its rise.
    Low,
}

/// The settings one scope states, each `None` where no command stated it.
/// The margins are in ps, by the transition of the enable.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockGatingSettings {
    /// The `-setup` margin.
    pub setup: RiseFall<Option<f64>>,
    /// The `-hold` margin.
    pub hold: RiseFall<Option<f64>>,
    /// What `-high` or `-low` states.
    pub active: Option<ActiveLevel>,
}

/// What `set_clock_gating_check` states, one entry per scope.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClockGating {
    /// Each scope once, in the order it was first named.
    pub scopes: Vec<(ClockGatingScope, ClockGatingSettings)>,
}

impl ClockGating {
    /// What `scope` states, where a command named it.
    pub fn get(&self, scope: &ClockGatingScope) -> Option<&ClockGatingSettings> {
        self.scopes
            .iter()
            .find(|(at, _)| at == scope)
            .map(|(_, settings)| settings)
    }

    /// The settings of `scope`, empty where no command named it yet.
    pub fn entry(&mut self, scope: ClockGatingScope) -> &mut ClockGatingSettings {
        let index = match self.scopes.iter().position(|(at, _)| *at == scope) {
            Some(index) => index,
            None => {
                self.scopes.push((scope, ClockGatingSettings::default()));
                self.scopes.len() - 1
            }
        };
        &mut self.scopes[index].1
    }
}

/// What `set_min_pulse_width` states its requirement on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PulseScope {
    /// No object: the whole design.
    Global,
    /// A clock, by name: the pulses it brings to a pin.
    Clock(String),
    /// A leaf instance, by its index in [`Netlist::instances`].
    Instance(usize),
    /// A leaf instance pin.
    Pin(Terminal),
}

/// The least high and low pulse widths one scope states, in ps, each `None`
/// where no command stated it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PulseWidths {
    pub high: Option<f64>,
    pub low: Option<f64>,
}

/// What `set_min_pulse_width` states, one entry per scope.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MinPulseWidths {
    /// Each scope once, in the order it was first named.
    scopes: Vec<(PulseScope, PulseWidths)>,
    /// Where each scope is in `scopes`: a constraints file may name one for
    /// every register.
    index: HashMap<PulseScope, usize>,
}

impl MinPulseWidths {
    /// What `scope` states, where a command named it.
    pub fn get(&self, scope: &PulseScope) -> Option<&PulseWidths> {
        self.index.get(scope).map(|&at| &self.scopes[at].1)
    }

    /// Each scope once with what it states, in the order first named.
    pub fn iter(&self) -> impl Iterator<Item = (&PulseScope, &PulseWidths)> {
        self.scopes.iter().map(|(scope, widths)| (scope, widths))
    }

    /// Whether no command stated a width.
    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    /// Forgets the clock `name`: what a command stated for its pulses no
    /// longer applies, as the clock no longer exists.
    pub(super) fn forget_clock(&mut self, name: &str) {
        self.scopes
            .retain(|(scope, _)| scope != &PulseScope::Clock(name.to_owned()));
        self.index.clear();
        self.index.extend(
            self.scopes
                .iter()
                .enumerate()
                .map(|(at, (scope, _))| (scope.clone(), at)),
        );
    }

    /// States `value` for the pulses of `level`, or for both levels where it
    /// is `None`, replacing what `scope` stated for them.
    pub fn set(&mut self, scope: PulseScope, level: Option<ActiveLevel>, value: f64) {
        let index = *self.index.entry(scope).or_insert_with_key(|scope| {
            self.scopes.push((scope.clone(), PulseWidths::default()));
            self.scopes.len() - 1
        });
        let widths = &mut self.scopes[index].1;
        if level != Some(ActiveLevel::Low) {
            widths.high = Some(value);
        }
        if level != Some(ActiveLevel::High) {
            widths.low = Some(value);
        }
    }
}

/// The analysis a command applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// The early analysis, which `-min` names.
    Min,
    /// The late analysis, which `-max` names.
    Max,
}

/// The edge of a signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Edge {
    Rise,
    Fall,
}

/// What `set_clock_uncertainty` states between one launch and one capture
/// clock, for each edge of either waveform: the setup uncertainty in `max`
/// and the hold uncertainty in `min`, each `None` where no command stated it.
/// The edges are those of the waveforms, whatever an inverter on a clock
/// network makes of them at a pin.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EdgeUncertainty {
    /// By the launch edge, then the capture edge: rise before fall.
    margins: [[MinMax<f64>; 2]; 2],
}

impl EdgeUncertainty {
    /// The margins from the launch edge `launch` to the capture edge
    /// `capture`.
    pub fn get(&self, launch: Edge, capture: Edge) -> MinMax<f64> {
        self.margins[launch as usize][capture as usize]
    }

    /// Replaces the margin in picoseconds for the given launch and capture
    /// waveform edges and analysis bound. Each `None` selects both values
    /// on that axis, and other margins keep their values.
    pub fn set(
        &mut self,
        launch: Option<Edge>,
        capture: Option<Edge>,
        bound: Option<Bound>,
        value: f64,
    ) {
        for (from, row) in [Edge::Rise, Edge::Fall].into_iter().zip(&mut self.margins) {
            for (to, margins) in [Edge::Rise, Edge::Fall].into_iter().zip(row) {
                if launch.is_none_or(|edge| edge == from) && capture.is_none_or(|edge| edge == to) {
                    margins.set(bound, value);
                }
            }
        }
    }
}

/// An electrical design rule checked by placement and routing guidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Limit {
    /// Maximum capacitance driven, in fF.
    MaxCapacitance,
    /// Maximum transition at a terminal, in ps.
    MaxTransition,
    /// Maximum sum of fanout loads driven.
    MaxFanout,
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::MaxCapacitance => "max_capacitance",
            Self::MaxTransition => "max_transition",
            Self::MaxFanout => "max_fanout",
        })
    }
}

/// SDC electrical limits. A later command replaces the limit of the same
/// kind on the same object. Port and design scopes remain independent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DriveLimits {
    /// Limits set on `[current_design]`.
    pub design: BTreeMap<Limit, f64>,
    /// Limits set on individual port bits.
    pub ports: BTreeMap<NetId, BTreeMap<Limit, f64>>,
}

/// The load `set_load` sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadKind {
    /// The capacitance of the wire of a net: `set_load -wire_load`, or a
    /// `set_load` that names neither kind.
    Wire,
    /// The capacitance outside the design that a port drives, from
    /// `set_load -pin_load`.
    Pin,
}

/// What `set_load` has put on a net bit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Loads {
    /// The wire load, in femtofarads. Unset until a command sets it.
    pub wire: Option<f64>,
    /// The external pin load, in femtofarads. Unset until a command sets it.
    pub pin: Option<f64>,
}

/// The constraints on one port of the netlist.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PortConstraints {
    /// `set_input_delay`: how long after the clock edge data arrives.
    pub input_delay: Vec<IoDelay<Option<String>>>,
    /// `set_output_delay`: how long before the clock edge data has to leave.
    pub output_delay: Vec<IoDelay<Option<String>>>,
    /// `set_input_transition`: the transition at the port, in picoseconds,
    /// for each edge and each analysis.
    pub input_transition: RiseFall<MinMax<f64>>,
    /// `set_driving_cell`: the cell that drives the port, for each edge and
    /// each analysis ([`DrivingCells`]).
    pub driving_cell: DrivingCells,
    /// `set_clock_uncertainty` on the port, which has to be the source of a
    /// clock: the setup uncertainty in `max` and the hold uncertainty in
    /// `min`. Checks captured from this port use each stated margin and
    /// inherit the other from the clock. I/O delays use the clock's margins.
    pub clock_uncertainty: MinMax<f64>,
}

/// What `set_driving_cell` states for one edge of a port under one analysis:
/// a Liberty cell whose output drives the port in place of the design
/// outside the block.
#[derive(Debug, Clone, PartialEq)]
pub struct DrivingCell {
    /// The Liberty cell, by name: `-lib_cell`.
    pub lib_cell: String,
    /// The output pin of the cell that drives the port, by name: `-pin`, or
    /// the one output pin of the cell where the command names none.
    pub pin: String,
    /// The input pin whose arc to [`pin`](Self::pin) drives the port, by
    /// name: `-from_pin`, or else the first input pin of the cell, in the
    /// order the library states its pins, that has a delay arc to `pin`.
    pub from_pin: String,
    /// The transition at `from_pin`, in picoseconds: `-input_transition_rise`
    /// and `-input_transition_fall`, zero where the command states neither.
    pub input_transition: RiseFall<f64>,
}

/// The driving cells of an input port: one for each edge and each analysis,
/// each set apart until a command names it. A command with `-rise` sets the
/// rising edge under both analyses, one with `-min` the early analysis on
/// both edges, and one with neither both edges under both analyses. A later
/// command replaces what an earlier one set on the edges and analyses it
/// names and leaves the rest. Where an edge is set under an analysis, the
/// driving cell takes the place of `set_input_transition` there, whatever
/// the order of the commands; where none is, the transition is
/// `set_input_transition`'s.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrivingCells(pub RiseFall<MinMax<DrivingCell>>);

impl DrivingCells {
    /// The driving cell of `edge` under `bound`, if the port has one there.
    pub fn get(&self, edge: Edge, bound: Bound) -> Option<&DrivingCell> {
        let values = match edge {
            Edge::Rise => &self.0.rise,
            Edge::Fall => &self.0.fall,
        };
        match bound {
            Bound::Min => values.min.as_ref(),
            Bound::Max => values.max.as_ref(),
        }
    }

    /// Whether a command set a driving cell on any edge or analysis.
    pub fn is_set(&self) -> bool {
        [
            self.0.rise.min.is_some(),
            self.0.rise.max.is_some(),
            self.0.fall.min.is_some(),
            self.0.fall.max.is_some(),
        ]
        .into_iter()
        .any(|set| set)
    }

    /// Sets the cell of the edges `edge` names, or both, under the analyses
    /// `bound` names, or both, to `cell`, leaving the others as they were.
    pub fn set(&mut self, bound: Option<Bound>, edge: Option<Edge>, cell: DrivingCell) {
        for analysis in [Bound::Min, Bound::Max] {
            if bound.is_some_and(|named| named != analysis) {
                continue;
            }
            if edge != Some(Edge::Fall) {
                self.0.rise.set(Some(analysis), cell.clone());
            }
            if edge != Some(Edge::Rise) {
                self.0.fall.set(Some(analysis), cell.clone());
            }
        }
    }
}

/// The objects a query names, resolved at once against the netlist the
/// constraints belong to or against the clocks defined so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathObjects {
    /// Net bits, each once, in the order the query names them: what
    /// `get_nets` names. A `-through` naming them matches every terminal on
    /// the net; `-from` and `-to` match the port of the net.
    Nets(Vec<NetId>),
    /// Port bits, each once, by their net bit, in the order the query names
    /// them: what `get_ports`, `all_inputs` and `all_outputs` name. They match
    /// the port terminal alone, not the pins on its net.
    Ports(Vec<NetId>),
    /// Clocks by name, each once, in the order the query names them: what
    /// `get_clocks` names.
    Clocks(Vec<String>),
    /// Instances, each once, by their index in [`Netlist::instances`]: what
    /// `get_cells` names.
    Cells(Vec<usize>),
    /// Connections of instances, each once, as [`Terminal::Pin`]: what
    /// `get_pins` names by the instance and by the connection. In a `-through`
    /// stage a module pin expands to the loads reached across the boundary,
    /// which may include [`Terminal::Port`].
    Pins(Vec<Terminal>),
    /// Objects of several kinds, as a `[list ...]` of queries names them:
    /// each member one of the variants above, of a kind of its own, and
    /// none of them [`Clocks`](Self::Clocks).
    /// An object is named when a member names it.
    Any(Vec<PathObjects>),
}

impl PathObjects {
    /// What the queries of a list name together: one member for each kind,
    /// each object once, or that member alone where there is one kind.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::MixedList`] for clocks beside other objects,
    /// or for a member that is itself [`Any`](Self::Any).
    pub(crate) fn union(queries: Vec<PathObjects>) -> Result<Self, SdcErrorKind> {
        fn append<T: PartialEq>(into: &mut Vec<T>, from: Vec<T>) {
            for item in from {
                if !into.contains(&item) {
                    into.push(item);
                }
            }
        }
        let mut members: Vec<PathObjects> = Vec::new();
        for query in queries {
            let same = members
                .iter_mut()
                .find(|member| std::mem::discriminant(*member) == std::mem::discriminant(&query));
            match (same, query) {
                (_, Self::Any(_)) => return Err(SdcErrorKind::MixedList),
                (None, query) => members.push(query),
                (Some(Self::Nets(into)), Self::Nets(from))
                | (Some(Self::Ports(into)), Self::Ports(from)) => append(into, from),
                (Some(Self::Clocks(into)), Self::Clocks(from)) => append(into, from),
                (Some(Self::Cells(into)), Self::Cells(from)) => append(into, from),
                (Some(Self::Pins(into)), Self::Pins(from)) => append(into, from),
                _ => unreachable!("members of one kind"),
            }
        }
        if members.len() == 1 {
            return Ok(members.swap_remove(0));
        }
        if members.iter().any(|m| matches!(m, Self::Clocks(_))) {
            return Err(SdcErrorKind::MixedList);
        }
        Ok(Self::Any(members))
    }

    /// The kinds of objects named: the members of [`Any`](Self::Any), or
    /// these objects themselves.
    pub(crate) fn members(&self) -> &[PathObjects] {
        match self {
            Self::Any(members) => members,
            one => std::slice::from_ref(one),
        }
    }
}

/// One `-from`, `-through` or `-to` of a timing exception: the objects it
/// names and the edge its flag qualifies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    /// The objects the query named.
    pub objects: PathObjects,
    /// The edge of `-rise_from`, `-rise_through` and `-rise_to`, or of their
    /// `-fall_` forms; `None` for the flag that names no edge.
    pub edge: Option<Edge>,
}

/// The paths a timing exception applies to: where they start, what they pass
/// through and where they end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    /// `-from`, `-rise_from` or `-fall_from`.
    pub from: Option<Selector>,
    /// Each `-through`, `-rise_through` or `-fall_through`, in the order the
    /// command writes them: a path passes through the first of them, then the
    /// second, and so on.
    pub through: Vec<Selector>,
    /// `-to`, `-rise_to` or `-fall_to`.
    pub to: Option<Selector>,
}

impl Path {
    pub(super) fn has_selector(&self) -> bool {
        self.from.is_some() || !self.through.is_empty() || self.to.is_some()
    }
}

/// The timing checks an exception applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    /// The setup check alone, which `-setup` names.
    Setup,
    /// The hold check alone, which `-hold` names.
    Hold,
    /// Both checks: neither flag, or both.
    Both,
}

/// The clock a multicycle path counts its cycles from, as `-start` and
/// `-end` name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    /// The clock where the path starts: `-start`.
    Start,
    /// The clock where the path ends: `-end`.
    End,
}

/// `set_false_path`: the paths are not timed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FalsePath {
    /// The paths.
    pub path: Path,
    /// The checks that are not made on the paths: `-setup`, `-hold` or both.
    pub checks: Checks,
    /// The edge of `-rise` or `-fall`; `None` when the command names neither,
    /// or both.
    pub edge: Option<Edge>,
}

/// `set_multicycle_path`: a path takes `multiplier` clock cycles where it
/// would take one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MulticyclePath {
    /// The paths.
    pub path: Path,
    /// The checks the multiplier is for: `-setup`, `-hold` or both.
    pub checks: Checks,
    /// The edge of `-rise` or `-fall`; `None` when the command names neither,
    /// or both.
    pub edge: Option<Edge>,
    /// `-start` or `-end`; `None` when the command names neither.
    pub reference: Option<Reference>,
    /// The path multiplier: a positive integer, not a time, so it is not
    /// scaled.
    pub multiplier: u32,
}

/// `set_max_delay` or `set_min_delay`: a bound on the delay of the paths.
#[derive(Debug, Clone, PartialEq)]
pub struct PathDelayBound {
    /// The paths.
    pub path: Path,
    /// The edge of `-rise` or `-fall`; `None` when the command names neither,
    /// or both.
    pub edge: Option<Edge>,
    /// The bound, in picoseconds.
    pub value: f64,
}

/// A timing exception, as one of the exception commands defines it.
#[derive(Debug, Clone, PartialEq)]
pub enum Exception {
    /// `set_false_path`.
    FalsePath(FalsePath),
    /// `set_multicycle_path`.
    MulticyclePath(MulticyclePath),
    /// `set_max_delay`.
    MaxDelay(PathDelayBound),
    /// `set_min_delay`.
    MinDelay(PathDelayBound),
}

/// The timing constraints of a linked netlist: its clocks, and the arrival,
/// transition and load constraints on its ports and nets.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse, NetId};
/// use chronos::sdc::{
///     Bound, Checks, Clock, Constraints, Delay, DelayDerate, Exception, LoadKind, Loads,
///     MulticyclePath, Path, PathObjects, PathDerate, SdcErrorKind, Selector, TimingDerate,
/// };
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ns"; capacitive_load_unit (1, pf); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 0.002; }
///       pin (ZN) { direction : output; }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
///
/// // The numbers are already in picoseconds and femtofarads here.
/// let mut sdc = Constraints::new(&netlist);
/// sdc.create_clock(Clock::new("clk", 100.0))?;
/// let delay = Delay { value: 50.0, clock: Some("clk".to_owned()) };
/// sdc.set_input_delay(NetId(0), Some(Bound::Max), delay)?;
/// sdc.set_load(NetId(2), LoadKind::Wire, 4.0)?;
/// // A derate is a factor of the late clock cells alone; the rest stays 1.0.
/// sdc.set_timing_derate(Some(Bound::Max), true, false, true, false, 1.1)?;
/// assert_eq!(
///     sdc.derate,
///     TimingDerate {
///         early: PathDerate::default(),
///         late: PathDerate {
///             clock: DelayDerate { cell: 1.1, net: 1.0 },
///             data: DelayDerate::default(),
///             check: 1.0,
///         },
///         ..TimingDerate::default()
///     }
/// );
/// assert_eq!(
///     sdc.set_timing_derate(None, false, false, false, false, 0.0),
///     Err(SdcErrorKind::InvalidDerate { text: "0".to_owned() })
/// );
/// // An exception names its path by the objects a query resolves to, and is
/// // kept in the order it was added.
/// let from = Selector {
///     objects: PathObjects::Clocks(vec!["clk".to_owned()]),
///     edge: None,
/// };
/// let exception = MulticyclePath {
///     path: Path {
///         from: Some(from),
///         through: Vec::new(),
///         to: None,
///     },
///     checks: Checks::Setup,
///     edge: None,
///     reference: None,
///     multiplier: 2,
/// };
/// sdc.set_multicycle_path(exception.clone())?;
///
/// let input = sdc.port(NetId(0)).expect("a is a port");
/// assert_eq!(input.input_delay[0].values.rise.max, Some(50.0));
/// assert_eq!(input.input_delay[0].values.rise.min, None);
/// assert_eq!(sdc.loads(NetId(2)), Some(Loads { wire: Some(4.0), pin: None }));
/// assert!(matches!(
///     &sdc.exceptions[..],
///     [Exception::MulticyclePath(MulticyclePath { multiplier: 2, checks: Checks::Setup, .. })]
/// ));
/// // What the reader would report at a span is the error itself.
/// let again = sdc.create_clock(Clock::new("clk", 0.0));
/// assert_eq!(again, Err(SdcErrorKind::InvalidPeriod { text: "0".to_owned() }));
/// let mut zero = exception;
/// zero.multiplier = 0;
/// assert_eq!(
///     sdc.set_multicycle_path(zero),
///     Err(SdcErrorKind::InvalidMultiplier { text: "0".to_owned() })
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Constraints<'n> {
    netlist: &'n Netlist<'n>,
    /// The electrical limits used by timing guidance.
    pub drive_limits: DriveLimits,
    /// The clocks, in the order they were defined.
    pub clocks: Vec<Clock>,
    /// The constraints of each net bit, by [`NetId`]; `None` for a net bit
    /// that is not a port.
    ports: Vec<Option<PortConstraints>>,
    /// Pin loads by net bit and wire loads by the first bit of each wire.
    net_loads: Vec<Loads>,
    /// What `set_clock_groups` states, one entry per command still in force,
    /// in the order the commands were read.
    pub clock_groups: Vec<ClockGroups>,
    /// What `set_clock_uncertainty -from -to` and its edge-qualified forms
    /// state, by the launch and the capture clock.
    pub interclock_uncertainty: BTreeMap<(String, String), EdgeUncertainty>,
    /// The timing exceptions, in the order their commands were read. Which
    /// of them applies where they overlap is not decided here.
    pub exceptions: Vec<Exception>,
    /// What `set_timing_derate` states for the design: 1.0 everywhere until
    /// a command sets a factor.
    pub derate: TimingDerate,
    /// What `set_disable_timing` leaves out of the timing graph, each entry
    /// once, in the order it was first named.
    pub disabled: Vec<DisabledTiming>,
    /// What `set_case_analysis` fixes: each port bit or pin once, with the
    /// value of the last command that names it.
    pub case_values: Vec<(Terminal, bool)>,
    /// What `set_clock_gating_check` states, each field of a scope with the
    /// value of the last command that sets it.
    pub clock_gating: ClockGating,
    /// What `set_min_pulse_width` states, each level of a scope with the
    /// value of the last command that sets it.
    pub min_pulse_widths: MinPulseWidths,
}

/// A derate factor scales a delay or a margin, which must keep its sign.
fn derate_factor(factor: f64) -> Result<(), SdcErrorKind> {
    if factor.is_finite() && factor > 0.0 {
        Ok(())
    } else {
        Err(SdcErrorKind::InvalidDerate {
            text: factor.to_string(),
        })
    }
}

impl<'n> Constraints<'n> {
    /// Constraints for every net bit of `netlist`, with nothing set.
    pub fn new(netlist: &'n Netlist<'_>) -> Self {
        let ports = netlist
            .nets
            .iter()
            .map(|bit| bit.port.is_some().then(PortConstraints::default))
            .collect();
        Self {
            netlist,
            drive_limits: DriveLimits::default(),
            clocks: Vec::new(),
            ports,
            net_loads: vec![Loads::default(); netlist.nets.len()],
            clock_groups: Vec::new(),
            interclock_uncertainty: BTreeMap::new(),
            exceptions: Vec::new(),
            derate: TimingDerate::default(),
            disabled: Vec::new(),
            case_values: Vec::new(),
            clock_gating: ClockGating::default(),
            min_pulse_widths: MinPulseWidths::default(),
        }
    }

    /// The netlist the constraints belong to.
    pub fn netlist(&self) -> &'n Netlist<'n> {
        self.netlist
    }

    /// The clock called `name`.
    pub fn clock(&self, name: &str) -> Option<&Clock> {
        self.clocks.iter().find(|clock| clock.name == name)
    }

    /// The constraints on the port of net bit `net`, or `None` when the netlist
    /// has no such net bit or it is not a port.
    pub fn port(&self, net: NetId) -> Option<&PortConstraints> {
        self.ports.get(net.0)?.as_ref()
    }

    /// The pin load of net bit `net` and the wire load shared by its aliases,
    /// or `None` when the netlist has no such net bit.
    pub fn loads(&self, net: NetId) -> Option<Loads> {
        let head = self.netlist.wire_head(net)?;
        Some(Loads {
            wire: self.net_loads[head.0].wire,
            pin: self.net_loads[net.0].pin,
        })
    }

    /// Defines `clock`, as `create_clock` does without `-add`.
    ///
    /// A clock of the same name is redefined in place: it takes the period,
    /// the waveform and the targets of the new definition and keeps what
    /// other commands stated on it. Otherwise the clock is added, and its
    /// ports or pin leave every other clock: a clock left with no target
    /// is removed with the constraints that name it, as OpenSTA 3.1.0 does.
    /// [`add_clock`](Self::add_clock) keeps the other clocks where they are.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidPeriod`] unless the period is finite and
    /// positive, [`SdcErrorKind::InvalidWaveform`] for an edge that is not
    /// finite, and [`SdcErrorKind::NotAPort`] for a source that is not a port
    /// of the netlist.
    pub fn create_clock(&mut self, clock: Clock) -> Result<(), SdcErrorKind> {
        self.define_clock(clock, false)
    }

    /// Defines `clock` as `create_clock -add` does: as
    /// [`create_clock`](Self::create_clock), except that the ports or pin it
    /// is defined on stay the targets of the clocks defined on them, so two
    /// clocks of different names coexist on one target.
    ///
    /// # Errors
    ///
    /// As [`create_clock`](Self::create_clock).
    pub fn add_clock(&mut self, clock: Clock) -> Result<(), SdcErrorKind> {
        self.define_clock(clock, true)
    }

    fn define_clock(&mut self, clock: Clock, add: bool) -> Result<(), SdcErrorKind> {
        if clock.generated.is_none() && (!clock.period.is_finite() || clock.period <= 0.0) {
            return Err(SdcErrorKind::InvalidPeriod {
                text: clock.period.to_string(),
            });
        }
        if let Some(edge) = clock.waveform.iter().find(|edge| !edge.is_finite()) {
            return Err(SdcErrorKind::InvalidWaveform {
                text: edge.to_string(),
            });
        }
        for net in &clock.sources {
            let bit = self
                .netlist
                .nets
                .get(net.0)
                .ok_or_else(|| SdcErrorKind::NotAPort {
                    name: format!("net bit #{}", net.0),
                })?;
            if bit.port.is_none() {
                return Err(SdcErrorKind::NotAPort {
                    name: bit.name.to_owned(),
                });
            }
        }
        let name = clock.name.clone();
        let targets = clock.targets().collect::<Vec<_>>();
        if let Some(at) = self.clocks.iter().position(|at| at.name == clock.name) {
            let at = &mut self.clocks[at];
            at.period = clock.period;
            at.waveform = clock.waveform;
            at.sources = clock.sources;
            at.generated = clock.generated;
        } else {
            self.clocks.push(clock);
        }
        if !add {
            self.take_targets(&name, &targets);
        }
        Ok(())
    }

    /// Removes `targets` from every clock but `name`, and every clock that
    /// is left with none, with all that names it.
    fn take_targets(&mut self, name: &str, targets: &[Terminal]) {
        let mut gone = Vec::new();
        self.clocks.retain_mut(|clock| {
            if clock.name == name {
                return true;
            }
            let left = match &clock.generated {
                // The pin or port of a generated clock is its one target.
                Some(derived) => !targets.contains(&derived.target),
                None => {
                    // A virtual clock has no port to lose.
                    let before = clock.sources.len();
                    clock
                        .sources
                        .retain(|net| !targets.contains(&Terminal::Port(*net)));
                    !(before > 0 && clock.sources.is_empty())
                }
            };
            if !left {
                gone.push(clock.name.clone());
            }
            left
        });
        for clock in gone {
            self.forget_clock(&clock);
        }
    }

    /// Removes what names the clock `name`, which no longer exists: the I/O
    /// delays, the clock groups, the interclock uncertainties, the exceptions
    /// and the pulse widths that name it.
    fn forget_clock(&mut self, name: &str) {
        for port in self.ports.iter_mut().flatten() {
            let names = |delay: &IoDelay<Option<String>>| delay.clock.as_deref() == Some(name);
            port.input_delay.retain(|delay| !names(delay));
            port.output_delay.retain(|delay| !names(delay));
        }
        for group in &mut self.clock_groups {
            for clocks in &mut group.groups {
                clocks.retain(|clock| clock != name);
            }
        }
        self.clock_groups
            .retain(|group| group.groups.iter().any(|clocks| !clocks.is_empty()));
        self.interclock_uncertainty
            .retain(|(from, to), _| from != name && to != name);
        self.exceptions.retain_mut(|exception| {
            let path = match exception {
                Exception::FalsePath(at) => &mut at.path,
                Exception::MulticyclePath(at) => &mut at.path,
                Exception::MaxDelay(at) | Exception::MinDelay(at) => &mut at.path,
            };
            // A selector naming the clock alone selects nothing any more.
            let forget = |selector: &mut Option<Selector>| {
                *selector = selector.take().and_then(|mut selector| {
                    if let PathObjects::Clocks(clocks) = &mut selector.objects {
                        clocks.retain(|clock| clock != name);
                        if clocks.is_empty() {
                            return None;
                        }
                    }
                    Some(selector)
                });
            };
            forget(&mut path.from);
            forget(&mut path.to);
            path.has_selector()
        });
        self.min_pulse_widths.forget_clock(name);
    }

    /// Lets the clock called `name` travel through the clock network.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] when no clock has the name.
    pub fn set_propagated_clock(&mut self, name: &str) -> Result<(), SdcErrorKind> {
        let clock = self
            .clocks
            .iter_mut()
            .find(|clock| clock.name == name)
            .ok_or_else(|| SdcErrorKind::UnknownClock {
                name: name.to_owned(),
            })?;
        clock.propagated = true;
        Ok(())
    }

    /// The clocks the port of net bit `port` is a source of, in the order
    /// they were defined.
    pub fn clocks_from(&self, port: NetId) -> impl Iterator<Item = &Clock> {
        self.clocks
            .iter()
            .filter(move |clock| clock.sources.contains(&port))
    }

    /// Sets a latency of the clock called `name`: its source latency when
    /// `source`, else its network latency, on the analyses `bound` names and
    /// the edges `edge` names, or on all of them. A later command replaces
    /// what an earlier one set there and leaves the rest.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] when no clock has the name and
    /// [`SdcErrorKind::NotANumber`] for a latency that is not finite.
    pub fn set_clock_latency(
        &mut self,
        name: &str,
        source: bool,
        bound: Option<Bound>,
        edge: Option<Edge>,
        value: f64,
    ) -> Result<(), SdcErrorKind> {
        let value = finite(value)?;
        let clock = self
            .clocks
            .iter_mut()
            .find(|clock| clock.name == name)
            .ok_or_else(|| SdcErrorKind::UnknownClock {
                name: name.to_owned(),
            })?;
        let latency = if source {
            &mut clock.latency.source
        } else {
            &mut clock.latency.network
        };
        latency.set(bound, edge, value);
        Ok(())
    }

    /// Sets the ideal transition of the clock called `name`, on the analyses
    /// `bound` names and the edges `edge` names, or on all of them.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] when no clock has the name and
    /// [`SdcErrorKind::NotANumber`] for a transition that is not finite.
    pub fn set_clock_transition(
        &mut self,
        name: &str,
        bound: Option<Bound>,
        edge: Option<Edge>,
        value: f64,
    ) -> Result<(), SdcErrorKind> {
        let value = finite(value)?;
        let clock = self
            .clocks
            .iter_mut()
            .find(|clock| clock.name == name)
            .ok_or_else(|| SdcErrorKind::UnknownClock {
                name: name.to_owned(),
            })?;
        clock.transition.set(bound, edge, value);
        Ok(())
    }

    /// Sets the uncertainty of the clock called `name` on the checks `bound`
    /// names, or on both: `max` is the setup uncertainty and `min` the hold
    /// uncertainty. A later command replaces what an earlier one set there.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] when no clock has the name and
    /// [`SdcErrorKind::NotANumber`] for an uncertainty that is not finite.
    pub fn set_clock_uncertainty(
        &mut self,
        name: &str,
        bound: Option<Bound>,
        value: f64,
    ) -> Result<(), SdcErrorKind> {
        let value = finite(value)?;
        let clock = self
            .clocks
            .iter_mut()
            .find(|clock| clock.name == name)
            .ok_or_else(|| SdcErrorKind::UnknownClock {
                name: name.to_owned(),
            })?;
        clock.uncertainty.set(bound, value);
        Ok(())
    }

    /// Sets the uncertainty of the paths the clock `from` launches and the
    /// clock `to` captures, on the checks `bound` names, or on both, as
    /// [`set_clock_uncertainty`](Self::set_clock_uncertainty) does for one
    /// clock. Each of `from` and `to` is a clock and one edge of its
    /// waveform, or `None` for both. A later command replaces what an
    /// earlier one set on the same edge pairs and checks.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] when no clock has either name
    /// and [`SdcErrorKind::NotANumber`] for an uncertainty that is not
    /// finite.
    pub fn set_interclock_uncertainty(
        &mut self,
        (from, launch): (&str, Option<Edge>),
        (to, capture): (&str, Option<Edge>),
        bound: Option<Bound>,
        value: f64,
    ) -> Result<(), SdcErrorKind> {
        let value = finite(value)?;
        for name in [from, to] {
            self.check_clock(Some(name))?;
        }
        self.interclock_uncertainty
            .entry((from.to_owned(), to.to_owned()))
            .or_default()
            .set(launch, capture, bound, value);
        Ok(())
    }

    /// Adds what a `set_clock_groups` command states. One with the name of an
    /// earlier command takes its place. A clock a group names twice is kept
    /// once.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] for a name no clock has and
    /// [`SdcErrorKind::ClockInTwoGroups`] for a clock in two of the groups.
    pub fn set_clock_groups(&mut self, mut groups: ClockGroups) -> Result<(), SdcErrorKind> {
        let mut seen = BTreeMap::new();
        for (at, group) in groups.groups.iter_mut().enumerate() {
            let mut kept: Vec<String> = Vec::new();
            for name in group.drain(..) {
                self.check_clock(Some(&name))?;
                match seen.insert(name.clone(), at) {
                    None => kept.push(name),
                    Some(other) if other == at => {}
                    Some(_) => return Err(SdcErrorKind::ClockInTwoGroups { name }),
                }
            }
            *group = kept;
        }
        if groups.name.is_some() {
            self.clock_groups
                .retain(|earlier| earlier.name != groups.name);
        }
        self.clock_groups.push(groups);
        Ok(())
    }

    /// Sets the uncertainty of the port of net bit `port` on the checks
    /// `bound` names, or on both. The port has to be the source of a clock:
    /// checks whose capture clock arrives from this port pay the uncertainty.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::NotAClockSource`] when no clock is defined on
    /// the port, [`SdcErrorKind::NotANumber`] for an uncertainty that is not
    /// finite, and [`SdcErrorKind::NotAPort`] for a net bit that is not a
    /// port.
    pub fn set_port_clock_uncertainty(
        &mut self,
        port: NetId,
        bound: Option<Bound>,
        value: f64,
    ) -> Result<(), SdcErrorKind> {
        let value = finite(value)?;
        let name = self
            .netlist
            .nets
            .get(port.0)
            .filter(|bit| bit.port.is_some())
            .ok_or_else(|| SdcErrorKind::NotAPort {
                name: format!("net bit #{}", port.0),
            })?
            .name
            .to_owned();
        if self.clocks_from(port).next().is_none() {
            return Err(SdcErrorKind::NotAClockSource { port: name });
        }
        let constraints = self
            .ports
            .get_mut(port.0)
            .and_then(Option::as_mut)
            .ok_or(SdcErrorKind::NotAPort { name })?;
        constraints.clock_uncertainty.set(bound, value);
        Ok(())
    }

    /// Sets what `set_timing_derate` states for the design: the factor
    /// `factor` on the analyses `bound` names, or on both, for the paths
    /// `clock` and `data` name and the delays `cell` and `net` name, as
    /// [`TimingDerate::set`] places it. A later command replaces what an
    /// earlier one set there and leaves the rest.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidDerate`] for a factor that is not
    /// finite or not positive.
    pub fn set_timing_derate(
        &mut self,
        bound: Option<Bound>,
        clock: bool,
        data: bool,
        cell: bool,
        net: bool,
        factor: f64,
    ) -> Result<(), SdcErrorKind> {
        derate_factor(factor)?;
        self.derate.set(bound, clock, data, cell, net, factor);
        Ok(())
    }

    /// Sets the design-wide factor on the library checks, as `set_timing_derate
    /// -cell_check` states it, on the analyses `bound` names, or on both.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidDerate`] for a factor that is not
    /// finite or not positive.
    pub fn set_timing_check_derate(
        &mut self,
        bound: Option<Bound>,
        factor: f64,
    ) -> Result<(), SdcErrorKind> {
        derate_factor(factor)?;
        self.derate.set_check(bound, factor);
        Ok(())
    }

    /// Sets the factor on the cell instances `cells`: on their delay arcs on
    /// the paths `clock` and `data` name if `delay`, and on their library
    /// checks if `check`. Where neither path is named, both are. A check
    /// belongs to the data paths, so `check` sets nothing when `clock` alone
    /// is named.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidDerate`] for a factor that is not
    /// finite or not positive, and [`SdcErrorKind::UnknownCell`] for an index
    /// the netlist does not hold. Nothing is set on an error.
    #[allow(clippy::too_many_arguments)]
    pub fn set_cell_derate(
        &mut self,
        cells: &[usize],
        bound: Option<Bound>,
        clock: bool,
        data: bool,
        delay: bool,
        check: bool,
        factor: f64,
    ) -> Result<(), SdcErrorKind> {
        derate_factor(factor)?;
        self.check_objects(&PathObjects::Cells(cells.to_vec()))?;
        for &cell in cells {
            let object = self.derate.instances.entry(cell).or_default();
            object.set(bound, clock, data, delay, check, factor);
        }
        Ok(())
    }

    /// Sets a delay or check factor on every instance of `qualified` in the
    /// linked library. Path and analysis selection follow [`Self::set_cell_derate`].
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidDerate`] for a nonpositive or nonfinite
    /// factor and [`SdcErrorKind::UnknownLibCell`] for an unresolved `library/cell`.
    #[allow(clippy::too_many_arguments)]
    pub fn set_lib_cell_derate(
        &mut self,
        qualified: &str,
        bound: Option<Bound>,
        clock: bool,
        data: bool,
        delay: bool,
        check: bool,
        factor: f64,
    ) -> Result<(), SdcErrorKind> {
        derate_factor(factor)?;
        let library = self.netlist.library;
        let cell = qualified
            .strip_prefix(library.name.as_str())
            .and_then(|suffix| suffix.strip_prefix('/'))
            .and_then(|name| library.cell(name))
            .ok_or_else(|| SdcErrorKind::UnknownLibCell {
                name: qualified.to_owned(),
            })?;
        let cells = self
            .derate
            .lib_cells
            .entry(library.name.clone())
            .or_default();
        cells
            .entry(cell.name.clone())
            .or_default()
            .set(bound, clock, data, delay, check, factor);
        Ok(())
    }

    /// Sets the factor on the wire delay of the nets `nets`, on the paths
    /// `clock` and `data` name, or on both.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidDerate`] for a factor that is not
    /// finite or not positive, and [`SdcErrorKind::UnknownNet`] for a net the
    /// netlist does not hold. Nothing is set on an error.
    pub fn set_net_derate(
        &mut self,
        nets: &[NetId],
        bound: Option<Bound>,
        clock: bool,
        data: bool,
        factor: f64,
    ) -> Result<(), SdcErrorKind> {
        derate_factor(factor)?;
        self.check_objects(&PathObjects::Nets(nets.to_vec()))?;
        for &net in nets {
            let object = self.derate.nets.entry(net).or_default();
            object.set(bound, clock, data, true, false, factor);
        }
        Ok(())
    }

    /// Applies `set_input_delay` to `port`. Pass an optional [`Bound`] for
    /// both data edges on the rising clock edge, or [`DelayOptions`] for a
    /// qualified command.
    ///
    /// A delay that names a clock defined on `port` itself, generated or not,
    /// changes nothing when the port has a delay against another reference,
    /// with or without `-add_delay`. On a port with no such delay it is
    /// kept, and [`crate::sta`] launches nothing from it.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownClock`] when `delay.clock` names a clock
    /// that is not defined, [`SdcErrorKind::NotANumber`] for a delay that is
    /// not finite, and [`SdcErrorKind::NotAnInput`] when `port` is not an
    /// input port of the netlist.
    pub fn set_input_delay(
        &mut self,
        port: NetId,
        options: impl Into<DelayOptions>,
        delay: Delay,
    ) -> Result<(), SdcErrorKind> {
        finite(delay.value)?;
        self.check_clock(delay.clock.as_deref())?;
        let ignored = self.port(port).is_some_and(|constraints| {
            self.displaces_nothing(port, delay.clock.as_deref(), &constraints.input_delay)
        });
        let constraints =
            self.port_mut(port, is_input, |port| SdcErrorKind::NotAnInput { port })?;
        if !ignored {
            update_delay(&mut constraints.input_delay, delay, options.into());
        }
        Ok(())
    }

    /// Applies `set_output_delay` to `port`. Pass an optional [`Bound`] for
    /// both data edges on the rising clock edge, or [`DelayOptions`] for a
    /// qualified command.
    ///
    /// As with [`Constraints::set_input_delay`], a delay that names a clock
    /// defined on `port` itself changes nothing when the port has a delay
    /// against another reference.
    ///
    /// # Errors
    ///
    /// Returns what [`Constraints::set_input_delay`] returns, with
    /// [`SdcErrorKind::NotAnOutput`] for a port that is not an output port.
    pub fn set_output_delay(
        &mut self,
        port: NetId,
        options: impl Into<DelayOptions>,
        delay: Delay,
    ) -> Result<(), SdcErrorKind> {
        finite(delay.value)?;
        self.check_clock(delay.clock.as_deref())?;
        let ignored = self.port(port).is_some_and(|constraints| {
            self.displaces_nothing(port, delay.clock.as_deref(), &constraints.output_delay)
        });
        let constraints =
            self.port_mut(port, is_output, |port| SdcErrorKind::NotAnOutput { port })?;
        if !ignored {
            update_delay(&mut constraints.output_delay, delay, options.into());
        }
        Ok(())
    }

    /// Sets the input transition of the port of net bit `port` to `slew`
    /// picoseconds, on the bounds that `bound` names and the edges that `edge`
    /// names, or on all of them.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::NotANumber`] for a transition that is not
    /// finite, and [`SdcErrorKind::NotAnInput`] when `port` is not an input
    /// port of the netlist.
    pub fn set_input_transition(
        &mut self,
        port: NetId,
        bound: Option<Bound>,
        edge: Option<Edge>,
        slew: f64,
    ) -> Result<(), SdcErrorKind> {
        let slew = finite(slew)?;
        let constraints =
            self.port_mut(port, is_input, |port| SdcErrorKind::NotAnInput { port })?;
        let transition = &mut constraints.input_transition;
        if edge != Some(Edge::Fall) {
            transition.rise.set(bound, slew);
        }
        if edge != Some(Edge::Rise) {
            transition.fall.set(bound, slew);
        }
        Ok(())
    }

    /// Sets the driving cell of the port of net bit `port`: `lib_cell`, through
    /// its output pin `pin` or, where that is `None`, the one output pin of
    /// the cell, along the arc from its input pin `from_pin` or, where that is
    /// `None`, the first input pin of the cell that has a delay arc to the
    /// output pin, with `input_transition` at that pin. The cell drives the
    /// edges `edge` names and the analyses `bound` names, or all of them
    /// ([`DrivingCells::set`]).
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::NotAnInput`] when `port` is not an input port
    /// of the netlist, [`SdcErrorKind::UnknownLibCell`] when the library has
    /// no cell of that name, [`SdcErrorKind::UnknownLibPin`] for a pin the
    /// cell does not have, [`SdcErrorKind::DrivingPinNeeded`] where `pin` is
    /// `None` and the cell has other than one output pin,
    /// [`SdcErrorKind::NoDrivingArc`] when the cell has no delay arc from
    /// `from_pin` to `pin`, or none at all where `from_pin` is `None`, and
    /// [`SdcErrorKind::NotANumber`] for an input transition that is not
    /// finite.
    #[allow(clippy::too_many_arguments)]
    pub fn set_driving_cell(
        &mut self,
        port: NetId,
        bound: Option<Bound>,
        edge: Option<Edge>,
        lib_cell: &str,
        pin: Option<&str>,
        from_pin: Option<&str>,
        input_transition: RiseFall<f64>,
    ) -> Result<(), SdcErrorKind> {
        let (pin, from_pin, _) = driving_arc(self.netlist.library, lib_cell, pin, from_pin)?;
        let constraints =
            self.port_mut(port, is_input, |port| SdcErrorKind::NotAnInput { port })?;
        let input_transition = RiseFall {
            rise: finite(input_transition.rise)?,
            fall: finite(input_transition.fall)?,
        };
        constraints.driving_cell.set(
            bound,
            edge,
            DrivingCell {
                lib_cell: lib_cell.to_owned(),
                pin: pin.name.clone(),
                from_pin,
                input_transition,
            },
        );
        Ok(())
    }

    /// Sets the `kind` load of net bit `net` to `cap` femtofarads, leaving a
    /// load of the other kind as it was. A wire load replaces any wire load
    /// set on the same wire, under any alias. Pin loads belong to each bit.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownNet`] when the netlist has no such net
    /// bit, and [`SdcErrorKind::NotANumber`] for a capacitance that is not
    /// finite.
    pub fn set_load(&mut self, net: NetId, kind: LoadKind, cap: f64) -> Result<(), SdcErrorKind> {
        let cap = finite(cap)?;
        let head = self
            .netlist
            .wire_head(net)
            .ok_or_else(|| SdcErrorKind::UnknownNet {
                name: format!("net bit #{}", net.0),
            })?;
        match kind {
            LoadKind::Wire => self.net_loads[head.0].wire = Some(cap),
            LoadKind::Pin => self.net_loads[net.0].pin = Some(cap),
        }
        Ok(())
    }

    /// Adds a `set_false_path` exception: the paths it names are not timed.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::MissingPathSelector`] for a path with no
    /// selectors, [`SdcErrorKind::UnknownClock`] for a clock that is not
    /// defined, [`SdcErrorKind::UnknownNet`], [`SdcErrorKind::UnknownCell`]
    /// or [`SdcErrorKind::UnknownPin`] for an object the netlist does not
    /// have.
    pub fn set_false_path(&mut self, exception: FalsePath) -> Result<(), SdcErrorKind> {
        self.check_path(&exception.path)?;
        self.exceptions.push(Exception::FalsePath(exception));
        Ok(())
    }

    /// Fixes a port bit or an instance pin to a logic value, as
    /// `set_case_analysis` does, replacing an earlier value of the same one.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownPort`] or [`SdcErrorKind::UnknownPin`]
    /// for an object the netlist does not have.
    pub fn set_case_analysis(
        &mut self,
        terminal: Terminal,
        value: bool,
    ) -> Result<(), SdcErrorKind> {
        match terminal {
            Terminal::Port(net) => self.check_objects(&PathObjects::Ports(vec![net]))?,
            pin => self.check_objects(&PathObjects::Pins(vec![pin]))?,
        }
        match self.case_values.iter_mut().find(|(at, _)| *at == terminal) {
            Some(entry) => entry.1 = value,
            None => self.case_values.push((terminal, value)),
        }
        Ok(())
    }

    /// States the least width of the pulses of `level`, or of both levels,
    /// in ps, on `scope`.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidPulseWidth`] unless `value` is finite
    /// and not negative, [`SdcErrorKind::UnknownClock`],
    /// [`SdcErrorKind::UnknownCell`] or [`SdcErrorKind::UnknownPin`] for an
    /// object that does not exist.
    pub fn set_min_pulse_width(
        &mut self,
        scope: PulseScope,
        level: Option<ActiveLevel>,
        value: f64,
    ) -> Result<(), SdcErrorKind> {
        if !value.is_finite() || value < 0.0 {
            return Err(SdcErrorKind::InvalidPulseWidth {
                text: value.to_string(),
            });
        }
        match &scope {
            PulseScope::Global => {}
            PulseScope::Clock(name) => self.check_clock(Some(name))?,
            PulseScope::Instance(instance) => {
                self.check_objects(&PathObjects::Cells(vec![*instance]))?
            }
            PulseScope::Pin(Terminal::Port(net)) => {
                return Err(SdcErrorKind::UnknownPin {
                    name: format!("net bit #{}", net.0),
                })
            }
            PulseScope::Pin(pin) => self.check_objects(&PathObjects::Pins(vec![*pin]))?,
        }
        self.min_pulse_widths.set(scope, level, value);
        Ok(())
    }

    /// Adds what a `set_disable_timing` command selects.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::UnknownCell`], [`SdcErrorKind::UnknownPin`] or
    /// [`SdcErrorKind::UnknownPort`] for an object the netlist does not have,
    /// and [`SdcErrorKind::NoTimingArc`] when the cell has no delay arc and
    /// no timing check from the one pin to the other.
    pub fn set_disable_timing(&mut self, disable: DisabledTiming) -> Result<(), SdcErrorKind> {
        match &disable {
            DisabledTiming::Instance(instance) => {
                self.check_objects(&PathObjects::Cells(vec![*instance]))?
            }
            DisabledTiming::Arc { instance, from, to } => {
                self.check_objects(&PathObjects::Cells(vec![*instance]))?;
                let instance = &self.netlist.instances[*instance];
                for pin in [from, to] {
                    if instance.cell.pin(pin).is_none() {
                        return Err(SdcErrorKind::UnknownPin {
                            name: format!("{}/{pin}", instance.name),
                        });
                    }
                }
                let timed = instance.cell.pin(to).is_some_and(|pin| {
                    pin.timing.iter().any(|arc| {
                        arc.related_pin.as_ref() == Some(from)
                            && Role::of(arc.timing_type, true).is_some()
                    })
                });
                if !timed {
                    return Err(SdcErrorKind::NoTimingArc {
                        instance: instance.name.to_owned(),
                        from: from.clone(),
                        to: to.clone(),
                    });
                }
            }
            DisabledTiming::Terminal(Terminal::Port(net)) => {
                self.check_objects(&PathObjects::Ports(vec![*net]))?
            }
            DisabledTiming::Terminal(pin) => self.check_objects(&PathObjects::Pins(vec![*pin]))?,
        }
        if !self.disabled.contains(&disable) {
            self.disabled.push(disable);
        }
        Ok(())
    }

    /// Adds a `set_multicycle_path` exception.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::InvalidMultiplier`] for a multiplier of zero,
    /// and what [`Constraints::set_false_path`] returns for a path.
    pub fn set_multicycle_path(&mut self, exception: MulticyclePath) -> Result<(), SdcErrorKind> {
        if exception.multiplier == 0 {
            return Err(SdcErrorKind::InvalidMultiplier {
                text: "0".to_owned(),
            });
        }
        self.check_path(&exception.path)?;
        self.exceptions.push(Exception::MulticyclePath(exception));
        Ok(())
    }

    /// Adds a `set_max_delay` exception: the late bound on the delay of the
    /// paths it names.
    ///
    /// # Errors
    ///
    /// Returns [`SdcErrorKind::NotANumber`] for a bound that is not finite,
    /// and what [`Constraints::set_false_path`] returns for a path.
    pub fn set_max_delay(&mut self, bound: PathDelayBound) -> Result<(), SdcErrorKind> {
        self.path_delay(bound, Exception::MaxDelay)
    }

    /// Adds a `set_min_delay` exception: the early bound on the delay of the
    /// paths it names.
    ///
    /// # Errors
    ///
    /// Returns what [`Constraints::set_max_delay`] returns.
    pub fn set_min_delay(&mut self, bound: PathDelayBound) -> Result<(), SdcErrorKind> {
        self.path_delay(bound, Exception::MinDelay)
    }

    fn path_delay(
        &mut self,
        bound: PathDelayBound,
        exception: fn(PathDelayBound) -> Exception,
    ) -> Result<(), SdcErrorKind> {
        finite(bound.value)?;
        self.check_path(&bound.path)?;
        self.exceptions.push(exception(bound));
        Ok(())
    }

    /// A path needs at least one selector. Each object it names must exist.
    fn check_path(&self, path: &Path) -> Result<(), SdcErrorKind> {
        if !path.has_selector() {
            return Err(SdcErrorKind::MissingPathSelector);
        }
        if let Some(from) = &path.from {
            self.check_objects(&from.objects)?;
        }
        for stage in &path.through {
            for objects in stage.objects.members() {
                match objects {
                    PathObjects::Pins(pins) => self.check_pins(pins, true)?,
                    objects => self.check_objects(objects)?,
                }
            }
        }
        if let Some(to) = &path.to {
            self.check_objects(&to.objects)?;
        }
        Ok(())
    }

    fn check_objects(&self, objects: &PathObjects) -> Result<(), SdcErrorKind> {
        match objects {
            PathObjects::Nets(nets) | PathObjects::Ports(nets) => {
                nets.iter().try_for_each(|net| {
                    self.netlist.nets.get(net.0).map(|_| ()).ok_or_else(|| {
                        SdcErrorKind::UnknownNet {
                            name: format!("net bit #{}", net.0),
                        }
                    })
                })
            }
            PathObjects::Clocks(clocks) => clocks
                .iter()
                .try_for_each(|clock| self.check_clock(Some(clock))),
            PathObjects::Cells(cells) => cells.iter().try_for_each(|cell| {
                self.netlist
                    .instances
                    .get(*cell)
                    .map(|_| ())
                    .ok_or_else(|| SdcErrorKind::UnknownCell {
                        name: format!("instance #{cell}"),
                    })
            }),
            PathObjects::Pins(pins) => self.check_pins(pins, false),
            PathObjects::Any(members) => members.iter().try_for_each(|member| match member {
                PathObjects::Any(_) | PathObjects::Clocks(_) => Err(SdcErrorKind::MixedList),
                member => self.check_objects(member),
            }),
        }
    }

    fn check_pins(&self, pins: &[Terminal], through: bool) -> Result<(), SdcErrorKind> {
        pins.iter().try_for_each(|pin| match *pin {
            Terminal::Port(net) if through && self.port(net).is_some() => Ok(()),
            Terminal::Port(net) => Err(SdcErrorKind::UnknownPin {
                name: self
                    .netlist
                    .nets
                    .get(net.0)
                    .map_or_else(|| format!("port bit #{}", net.0), |bit| bit.name.clone()),
            }),
            Terminal::Pin { instance, pin } => self
                .netlist
                .instances
                .get(instance)
                .and_then(|cell| cell.pins.get(pin))
                .map(|_| ())
                .ok_or_else(|| SdcErrorKind::UnknownPin {
                    name: format!("pin #{pin} of instance #{instance}"),
                }),
        })
    }

    /// Adds `delay` to the input delay of the port of net bit `port`, on the
    /// bounds that `bound` names or on both, as `set_input_delay -add_delay`
    /// does. A bound that has a delay for the same clock keeps the earlier
    /// arrival as its minimum and the later one as its maximum.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_input_delay`].
    pub fn add_input_delay(
        &mut self,
        port: NetId,
        bound: Option<Bound>,
        delay: Delay,
    ) -> Result<(), SdcErrorKind> {
        self.set_input_delay(
            port,
            DelayOptions {
                bound,
                add: true,
                ..Default::default()
            },
            delay,
        )
    }

    /// [`Constraints::add_input_delay`] for the output delay of a port.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_output_delay`].
    pub fn add_output_delay(
        &mut self,
        port: NetId,
        bound: Option<Bound>,
        delay: Delay,
    ) -> Result<(), SdcErrorKind> {
        self.set_output_delay(
            port,
            DelayOptions {
                bound,
                add: true,
                ..Default::default()
            },
            delay,
        )
    }

    /// Whether a delay against `clock` has to leave `delays`, those of the
    /// port of net bit `port`, as they are: `clock` is defined on the port
    /// itself, and the port has a delay against another reference.
    fn displaces_nothing(
        &self,
        port: NetId,
        clock: Option<&str>,
        delays: &[IoDelay<Option<String>>],
    ) -> bool {
        let own = |name: Option<&str>| {
            name.and_then(|name| self.clock(name)).is_some_and(|clock| {
                clock.sources.contains(&port)
                    || clock
                        .generated
                        .as_ref()
                        .is_some_and(|generated| generated.target == Terminal::Port(port))
            })
        };
        own(clock) && delays.iter().any(|delay| !own(delay.clock.as_deref()))
    }

    pub(super) fn check_clock(&self, clock: Option<&str>) -> Result<(), SdcErrorKind> {
        match clock {
            None => Ok(()),
            Some(name) if self.clock(name).is_some() => Ok(()),
            Some(name) => Err(SdcErrorKind::UnknownClock {
                name: name.to_owned(),
            }),
        }
    }

    /// The constraints of the port of net bit `net`, which has to be a port
    /// whose direction `fits`.
    fn port_mut(
        &mut self,
        net: NetId,
        fits: fn(Direction) -> bool,
        wrong: fn(String) -> SdcErrorKind,
    ) -> Result<&mut PortConstraints, SdcErrorKind> {
        let bit = self.netlist.nets.get(net.0);
        if !bit.and_then(|bit| bit.port).is_some_and(fits) {
            let name = bit.map_or_else(|| format!("net bit #{}", net.0), |bit| bit.name.to_owned());
            return Err(wrong(name));
        }
        self.ports
            .get_mut(net.0)
            .and_then(Option::as_mut)
            .ok_or_else(|| SdcErrorKind::NotAPort {
                name: format!("net bit #{}", net.0),
            })
    }
}

/// Replacement keeps the other slots of the selected reference, but drops
/// every other reference on this port in the same direction.
fn update_delay(delays: &mut Vec<IoDelay<Option<String>>>, delay: Delay, options: DelayOptions) {
    let key = (&delay.clock, options.clock_edge);
    if !options.add {
        delays.retain(|r| (&r.clock, r.clock_edge) == key);
    }
    // Canonical reference order also makes equal-slack choices independent
    // of the order in which write_sdc emits additive commands.
    let index = match delays.binary_search_by(|r| (&r.clock, r.clock_edge).cmp(&key)) {
        Ok(index) => index,
        Err(index) => {
            delays.insert(
                index,
                IoDelay {
                    clock: delay.clock,
                    clock_edge: options.clock_edge,
                    values: RiseFall::default(),
                },
            );
            index
        }
    };
    let reference = &mut delays[index];
    for (edge, values) in [
        (Edge::Rise, &mut reference.values.rise),
        (Edge::Fall, &mut reference.values.fall),
    ] {
        if options.data_edge.is_some_and(|named| named != edge) {
            continue;
        }
        for (bound, slot) in [(Bound::Min, &mut values.min), (Bound::Max, &mut values.max)] {
            if options.bound.is_some_and(|named| named != bound) {
                continue;
            }
            *slot = Some(match (*slot, options.add, bound) {
                (Some(old), true, Bound::Min) => old.min(delay.value),
                (Some(old), true, Bound::Max) => old.max(delay.value),
                _ => delay.value,
            });
        }
    }
}

/// Whether a port of `direction` takes data into the module, as `all_inputs`
/// and the input constraints need.
pub(crate) fn is_input(direction: Direction) -> bool {
    matches!(direction, Direction::Input | Direction::Inout)
}

/// Whether a port of `direction` gives data out of the module, as
/// `all_outputs` and the output constraints need.
pub(crate) fn is_output(direction: Direction) -> bool {
    matches!(direction, Direction::Output | Direction::Inout)
}

/// The arc of the driving cell `set_driving_cell` names: the output pin `pin`
/// of the cell `lib_cell` of `library`, or the one output pin of the cell
/// where `pin` is `None`; the input pin `from_pin`, or where it is `None` the
/// first input pin of the cell, in the order the library states its pins,
/// that has a delay arc to the output pin; and that arc, the first of the
/// ones from the input pin, or the last control group in a tri-state pair.
/// A delay arc is a timing group with a related pin that is no check.
///
/// # Errors
///
/// Returns [`SdcErrorKind::UnknownLibCell`] for a cell the library does not
/// have, [`SdcErrorKind::UnknownLibPin`] for a pin the cell does not have,
/// [`SdcErrorKind::DrivingPinNeeded`] where `pin` is `None` and the cell has
/// other than one output pin, and [`SdcErrorKind::NoDrivingArc`] where no
/// delay arc goes from the input pin to the output pin, or none at all where
/// `from_pin` is `None`.
pub(crate) fn driving_arc<'lib>(
    library: &'lib Library,
    lib_cell: &str,
    pin: Option<&str>,
    from_pin: Option<&str>,
) -> Result<(&'lib Pin, String, &'lib TimingArc), SdcErrorKind> {
    let cell = library
        .cell(lib_cell)
        .ok_or_else(|| SdcErrorKind::UnknownLibCell {
            name: lib_cell.to_owned(),
        })?;
    let pin = match pin {
        Some(name) => cell.pin(name).ok_or_else(|| SdcErrorKind::UnknownLibPin {
            cell: lib_cell.to_owned(),
            pin: name.to_owned(),
        })?,
        None => {
            let mut outputs = cell
                .pins
                .iter()
                .filter(|pin| pin.direction == Direction::Output);
            match (outputs.next(), outputs.next()) {
                (Some(only), None) => only,
                _ => {
                    return Err(SdcErrorKind::DrivingPinNeeded {
                        cell: lib_cell.to_owned(),
                    })
                }
            }
        }
    };
    let delay = |arc: &&'lib TimingArc| {
        arc.related_pin.is_some()
            && Role::of(arc.timing_type, true).is_some_and(|role| !matches!(role, Role::Check(_)))
            && pin.arc_sense(arc).is_some()
    };
    let no_arc = |from_pin: Option<&str>| SdcErrorKind::NoDrivingArc {
        cell: lib_cell.into(),
        pin: pin.name.as_str().into(),
        from_pin: from_pin.map(Into::into),
    };
    let from = |related: &str| {
        let mut arcs = pin
            .timing
            .iter()
            .filter(|arc| delay(arc) && arc.related_pin.as_deref() == Some(related));
        let first = arcs.next()?;
        // The last enable/disable group supplies the external driver's two tables.
        if first
            .timing_type
            .is_some_and(TimingType::is_three_state_control)
        {
            arcs.rfind(|arc| {
                arc.timing_type
                    .is_some_and(TimingType::is_three_state_control)
            })
            .or(Some(first))
        } else {
            Some(first)
        }
    };
    let arc = match from_pin {
        Some(name) => {
            if !cell.pins.iter().any(|input| input.name == name) {
                return Err(SdcErrorKind::UnknownLibPin {
                    cell: lib_cell.to_owned(),
                    pin: name.to_owned(),
                });
            }
            from(name).ok_or_else(|| no_arc(Some(name)))?
        }
        None => cell
            .pins
            .iter()
            .filter(|input| is_input(input.direction))
            .find_map(|input| from(&input.name))
            .ok_or_else(|| no_arc(None))?,
    };
    let from_pin = arc.related_pin.clone().ok_or_else(|| no_arc(None))?;
    Ok((pin, from_pin, arc))
}

/// `value` if it is finite.
fn finite(value: f64) -> Result<f64, SdcErrorKind> {
    value
        .is_finite()
        .then_some(value)
        .ok_or_else(|| SdcErrorKind::NotANumber {
            text: value.to_string(),
        })
}
