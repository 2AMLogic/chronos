//! Characterize an edge-triggered flip-flop with one clock and one data pin,
//! and up to one asynchronous clear and one preset pin.
//!
//! The capture bench, the delay-table sweep of the active edge and the
//! setup and hold sweep are shared with [`super::latch`]: the timeline of a
//! capture, the run of one capture, the walk of a grid and the search of
//! one table point know a clock, a data pin and an output, and nothing
//! about the cell between. Each cell judges its own points where it calls
//! the sweeps.
//!
//! The clock-to-output tables come from captures with the data settled on
//! both sides of the measured edge. The setup and hold tables come from the
//! search in [`super::search`], one threshold per data edge and pair of
//! slews, judged by the criterion [`SetupHold`](super::SetupHold) states:
//! the output ends at the rail opposite to its start within
//! [`CAPTURE_TOLERANCE`] of the supply, and its clock-to-output delay is
//! at most the settled delay plus the stated fraction of its magnitude.
//! The two searches see the same stimulus except for the
//! margin of the constrained transition, so neither depends on the other.
//!
//! The clear and preset pins are held inactive for all of that. Each one's
//! recovery and removal tables come from the same search, with the data at
//! the value opposite to the reset state, the other pin inactive and the
//! pin asserted from the start until it releases: a margin before the
//! measured edge in a recovery trial and after it in a removal trial. Both
//! are judged by the level alone, since a late capture relaxes towards the
//! settled delay and has no sharp delay bound. A recovery trial passes when
//! the output ends within [`CAPTURE_TOLERANCE`] of the supply at the rail of
//! the data, so the edge still captured, however late. A removal trial
//! passes when it ends that close to the rail of the reset state, so the
//! edge did not capture. Before the searches, a capture with the pin
//! asserted throughout must hold that rail, and one released a settled
//! margin before the edge must capture, or characterization fails.
//!
//! A cell with both pins states what its two state variables are while both
//! assert. Before any table, the bench captures each data level and asserts
//! both pins together. Each output must settle at the level its function
//! gives on the two declared values. A mismatch is [`Error::ResetLevels`].
//!
//! The power comes from decks with the data stable. The leakage of every
//! resting state, by clock, data and asynchronous pin levels and the stored
//! bit, is read after an initializing capture and a long rest. The energy
//! of each clock edge is the supply charge around it, less the leakage of
//! the rest that follows it ([`internal_energy`]). Four decks per grid
//! point measure the cell with every output loaded equally: two holds and
//! two captures. The clock pin's groups hold the energy of each holding
//! edge, and the output groups share the additional capture energy.
//!
//! The data, clear and preset pins have groups of their own for the edges
//! that leave the stored bit and every output where they were. From each
//! resting state one pin moves to its other level and back ([`Toggle`]),
//! and each edge's energy is its supply charge less the leakage of the rest
//! that follows it, with no load deducted.
//!
//! An assertion of a clear or preset pin that switches the outputs has
//! groups on the outputs instead, related to the pin. A deck per pin, slew
//! and load repeats the assertion of the timing tables below with every
//! output loaded and a settled window of at least [`POWER_SETTLED_PS`]. Its
//! energy is the supply charge less the leakage of the asserted rest and the
//! load energy of each output that rises, divided equally between the
//! outputs. Each group states the table of its output's edge alone. The
//! unconditional group is measured with the clock and the other control
//! inactive. Conditional groups use reset pulses at the active clock level
//! and with the other control held. A switching release gets the table of
//! its own output edge. A clock pulsed under reset draws its own input energy.
//!
//! The tables from a pin's assertion to each output are direct measurements
//! on the grid of the clock-to-output tables, the assertion slew in place
//! of the clock's. Each deck captures the data at the value opposite to the
//! reset state and lets the clock return to rest. The output must start at
//! the opposite rail and end at the reset level, or characterization fails
//! with [`Error::NoAssertion`]. The arc is a `clear` where the output falls
//! and a `preset` where it rises, unate by the directions of the assertion
//! and the output edge.

use super::search::{self, Missing, SearchError};
use super::write;
use super::{
    constraint_name, groups, internal_energy, other, partition_pins, ramp_lead, validate_cell,
    Assertion, Capture, Check, Constraint, Error, Job, Leakage, Measurement, Outcome, Power,
    Report, Reset, Rest, SearchReport, Timing, Toggle,
};
use chronos::liberty::{Cell, ClearPreset, Direction, Expr, FlipFlop, Group, Pin, TimingSense};
use chronos::sta::Transition::{self, Fall, Rise};
use std::collections::BTreeMap;

/// The output of a capture must end within this fraction of the supply of
/// the rail it should hold.
pub(super) const CAPTURE_TOLERANCE: f64 = 0.05;

/// Power windows need to include the charge that returns to the supply
/// after the output has already reached its rail. Allow at least 2 ns for
/// the measured edge (and at least half that for initialization), as for
/// the long resting-state measurements. The caller can request more.
const POWER_SETTLED_PS: f64 = 2000.0;

/// The flip-flop a skeleton cell describes.
pub(crate) struct Flop<'a> {
    pub clock: &'a str,
    /// The clock edge that captures.
    pub edge: Transition,
    pub data: &'a str,
    /// The asynchronous clear and preset pins.
    pub resets: Resets<'a>,
    /// Each output pin, with its function and whether it inverts the state.
    pub outputs: Vec<Output<'a>>,
}

/// One output of a sequential cell.
pub(crate) struct Output<'a> {
    pub pin: &'a str,
    /// Whether the function inverts the state.
    pub inverting: bool,
    /// The level the output shows with both a clear and a preset asserted,
    /// from its function on the `clear_preset_var` levels, when the cell
    /// has both.
    pub both_high: Option<bool>,
}

/// The asynchronous clear and preset pins of a sequential cell.
pub(crate) struct Resets<'a> {
    pub clear: Option<ResetPin<'a>>,
    pub preset: Option<ResetPin<'a>>,
    /// The levels of the two state variables with both pins asserted, when
    /// the cell has both: those of `clear_preset_var1` and
    /// `clear_preset_var2`.
    pub both: Option<(bool, bool)>,
}

impl<'a> Resets<'a> {
    /// The pins, the clear before the preset.
    pub fn iter(&'a self) -> impl Iterator<Item = &'a ResetPin<'a>> {
        self.clear.iter().chain(self.preset.iter())
    }

    /// How many pins there are.
    pub fn len(&self) -> usize {
        usize::from(self.clear.is_some()) + usize::from(self.preset.is_some())
    }
}

/// The asynchronous clear or preset pin of a flip-flop or a latch.
pub(crate) struct ResetPin<'a> {
    pub pin: &'a str,
    /// Whether the pin asserts the reset while high.
    pub active_high: bool,
    /// Whether the state is high while the pin asserts: a preset rather
    /// than a clear.
    pub state_high: bool,
}

impl ResetPin<'_> {
    /// The edge of its release, which leaves the asserted level: a rise of
    /// an active-low pin and a fall of an active-high one.
    fn release_edge(&self) -> Transition {
        if self.active_high {
            Fall
        } else {
            Rise
        }
    }

    /// The edge of its assertion, which enters the asserted level: the
    /// other one.
    fn assertion_edge(&self) -> Transition {
        other(self.release_edge())
    }
}

/// The `timing_type` of the clock-to-output arc of a cell whose clock takes
/// its active edge `edge`.
pub(super) fn arc_type(edge: Transition) -> &'static str {
    match edge {
        Rise => "rising_edge",
        Fall => "falling_edge",
    }
}

/// The `timing_type` of a check of a cell clocked on `edge`.
pub(super) fn check_type(check: Check, edge: Transition) -> &'static str {
    match (check, edge) {
        (Check::Setup, Rise) => "setup_rising",
        (Check::Setup, Fall) => "setup_falling",
        (Check::Hold, Rise) => "hold_rising",
        (Check::Hold, Fall) => "hold_falling",
        (Check::Recovery, Rise) => "recovery_rising",
        (Check::Recovery, Fall) => "recovery_falling",
        (Check::Removal, Rise) => "removal_rising",
        (Check::Removal, Fall) => "removal_falling",
    }
}

/// The one pin an attribute names, and whether it is negated.
pub(super) fn named_pin(expr: &Expr) -> Option<(&str, bool)> {
    match expr {
        Expr::Var(pin) => Some((pin.as_str(), false)),
        Expr::Not(inner) => match &**inner {
            Expr::Var(pin) => Some((pin.as_str(), true)),
            _ => None,
        },
        _ => None,
    }
}

/// The pin a `clear` or `preset` attribute names, and whether it is active
/// high. Any expression other than one pin or its negation is refused.
fn control_pin<'a>(
    cell: &Cell,
    attribute: &'static str,
    expr: &'a Expr,
) -> Result<(&'a str, bool), Error> {
    let (pin, inverted) = named_pin(expr).ok_or_else(|| {
        Error::Invalid(format!(
            "expected {attribute} of {} to name one pin",
            cell.name
        ))
    })?;
    Ok((pin, !inverted))
}

/// Read the asynchronous pins of a sequential cell from the `clear` and
/// `preset` attributes of its `ff` or `latch` group, each of which names
/// one pin, and the state both assert from `clear_preset_var1` and
/// `clear_preset_var2`. A `N`, `T` or `X` value states no level for an
/// output to be checked at, and is refused; a value the group omits is the
/// inverse of the other, as the second state variable is the inverse of the
/// first everywhere else.
pub(super) fn resets<'a>(
    cell: &'a Cell,
    clear: Option<&'a Expr>,
    preset: Option<&'a Expr>,
    var1: Option<ClearPreset>,
    var2: Option<ClearPreset>,
) -> Result<Resets<'a>, Error> {
    fn pin<'a>(
        cell: &Cell,
        attribute: &'static str,
        expr: Option<&'a Expr>,
        state_high: bool,
    ) -> Result<Option<ResetPin<'a>>, Error> {
        expr.map(|expr| {
            let (pin, active_high) = control_pin(cell, attribute, expr)?;
            Ok(ResetPin {
                pin,
                active_high,
                state_high,
            })
        })
        .transpose()
    }
    let clear = pin(cell, "clear", clear, false)?;
    let preset = pin(cell, "preset", preset, true)?;
    let both = match (&clear, &preset) {
        (Some(clear), Some(preset)) => {
            if clear.pin == preset.pin {
                return Err(Error::Invalid(format!(
                    "expected clear and preset of {} to name two pins",
                    cell.name
                )));
            }
            let level = |attribute: &'static str, value: ClearPreset| -> Result<bool, Error> {
                match value {
                    ClearPreset::Low => Ok(false),
                    ClearPreset::High => Ok(true),
                    value => Err(Error::Invalid(format!(
                        "unsupported {attribute} : {} in {cell}: only L and H state a level for \
                         the outputs to be checked at",
                        match value {
                            ClearPreset::NoChange => "N",
                            ClearPreset::Toggle => "T",
                            _ => "X",
                        },
                        cell = cell.name
                    ))),
                }
            };
            let (first, second) = match (var1, var2) {
                (Some(var1), Some(var2)) => (
                    level("clear_preset_var1", var1)?,
                    level("clear_preset_var2", var2)?,
                ),
                (Some(var1), None) => {
                    let high = level("clear_preset_var1", var1)?;
                    (high, !high)
                }
                (None, Some(var2)) => {
                    let high = level("clear_preset_var2", var2)?;
                    (!high, high)
                }
                (None, None) => {
                    return Err(Error::Invalid(format!(
                        "expected clear_preset_var1 or clear_preset_var2 in {}",
                        cell.name
                    )));
                }
            };
            Some((first, second))
        }
        _ => None,
    };
    Ok(Resets {
        clear,
        preset,
        both,
    })
}

/// The asynchronous pins of a cell with an `ff` or a `latch` group, each
/// with whether it is active high, for a simulator holding them inactive:
/// the clear, then the preset. A simulator grounds an input it knows
/// nothing about, which asserts an active-low control, so every declared
/// control must name its own input pin of the cell.
pub(super) fn control_pins(cell: &Cell) -> Result<Vec<(&str, bool)>, Error> {
    let groups = cell.ff.iter().map(|ff| (&ff.clear, &ff.preset)).chain(
        cell.latches
            .iter()
            .map(|latch| (&latch.clear, &latch.preset)),
    );
    let mut pins: Vec<(&str, bool)> = Vec::new();
    for (clear, preset) in groups {
        for (attribute, expr) in [("clear", clear), ("preset", preset)] {
            let Some(expr) = expr else { continue };
            let (name, active_high) = control_pin(cell, attribute, expr)?;
            if !cell
                .pin(name)
                .is_some_and(|p| p.direction == Direction::Input)
            {
                return Err(Error::Invalid(format!(
                    "expected {attribute} of {} to name an input pin, not {name}",
                    cell.name
                )));
            }
            if pins.iter().any(|&(pin, _)| pin == name) {
                return Err(Error::Invalid(format!(
                    "expected clear and preset of {} to name two pins",
                    cell.name
                )));
            }
            pins.push((name, active_high));
        }
    }
    Ok(pins)
}

/// Read the flip-flop of a cell with an `ff` group: its clock and data pins,
/// its clear and preset pins, and the outputs that show its state.
pub(crate) fn plan<'a>(cell: &'a Cell, group: &Group, ff: &'a FlipFlop) -> Result<Flop<'a>, Error> {
    validate_cell(cell, group, Some("ff"))?;
    if ff.clocked_on_also.is_some() {
        return Err(Error::Invalid(format!(
            "unsupported clocked_on_also in {}",
            cell.name
        )));
    }
    let resets = resets(
        cell,
        ff.clear.as_ref(),
        ff.preset.as_ref(),
        ff.clear_preset_var1,
        ff.clear_preset_var2,
    )?;
    let (clock, inverted) = named_pin(&ff.clocked_on).ok_or_else(|| {
        Error::Invalid(format!(
            "expected clocked_on of {} to name one clock pin",
            cell.name
        ))
    })?;
    let edge = if inverted { Fall } else { Rise };
    let Expr::Var(data) = &ff.next_state else {
        return Err(Error::Invalid(format!(
            "expected next_state of {} to name one data pin",
            cell.name
        )));
    };
    let data = data.as_str();
    let (inputs, outputs) = partition_pins(cell)?;
    if inputs.len() != 2 + resets.len()
        || !inputs.contains(&clock)
        || !inputs.contains(&data)
        || clock == data
        || resets
            .iter()
            .any(|reset| !inputs.contains(&reset.pin) || reset.pin == clock || reset.pin == data)
        || outputs.is_empty()
        || cell.pins.iter().any(|pin| !pin.timing.is_empty())
    {
        return Err(Error::Invalid(format!(
            "expected a table-free skeleton of a flip-flop with one clock and one data input{} for {}",
            match resets.len() {
                0 => "",
                1 => " and its clear or preset pin",
                _ => " and its clear and preset pins",
            },
            cell.name
        )));
    }
    let outputs = state_outputs(
        cell,
        "ff",
        &ff.variable1,
        &ff.variable2,
        resets.both,
        outputs,
    )?;
    Ok(Flop {
        clock,
        edge,
        data,
        resets,
        outputs,
    })
}

/// Each output pin of a sequential cell: whether its function inverts the
/// state, and the level it shows with both a clear and a preset asserted.
/// The function must be one of the two state variables of the cell's `ff`
/// or `latch` group `group`, negated or not. `both` states the levels of
/// the two variables while both pins assert, which need not be complements:
/// `both_high` is the function on them, so an output naming `variable2`
/// follows `clear_preset_var2`.
pub(super) fn state_outputs<'a>(
    cell: &'a Cell,
    group: &str,
    variable1: &str,
    variable2: &str,
    both: Option<(bool, bool)>,
    outputs: impl IntoIterator<Item = &'a Pin>,
) -> Result<Vec<Output<'a>>, Error> {
    outputs
        .into_iter()
        .map(|pin| {
            let function = pin
                .function
                .as_ref()
                .filter(|f| f.all_variables(&|name: &str| name == variable1 || name == variable2))
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "expected the {group} state or its inverse for {}/{}",
                        cell.name, pin.name
                    ))
                })?;
            let when_low = function.eval(&|name| Some(name == variable2));
            let when_high = function.eval(&|name| Some(name == variable1));
            if when_low == when_high {
                return Err(Error::Invalid(format!(
                    "expected the {group} state or its inverse for {}/{}",
                    cell.name, pin.name
                )));
            }
            let both_high = both.map(|(first, second)| {
                function.eval(&|name| Some(if name == variable1 { first } else { second }))
            });
            Ok(Output {
                pin: pin.name.as_str(),
                inverting: when_low,
                both_high,
            })
        })
        .collect()
}

/// The output edge of a capture whose data starts at `data_high`, seen on an
/// output that inverts the state when `inverting`.
pub(super) fn captured(data_high: bool, inverting: bool) -> Transition {
    if !data_high != inverting {
        Rise
    } else {
        Fall
    }
}

/// What stays the same across the captures of one table point: the pins, the
/// clock and the ramps.
pub(super) struct Bench<'a> {
    pub clock: &'a str,
    pub data: &'a str,
    pub output: &'a str,
    pub clock_edge: Transition,
    pub clock_ramp_ps: f64,
    pub clock_return_ramp_ps: f64,
    pub data_ramp_ps: f64,
    pub load_ff: f64,
    /// The asynchronous pin that asserts in the capture, with the full
    /// duration of its release ramp, which only a capture that releases the
    /// pin reads. `None` holds every asynchronous pin inactive.
    pub reset: Option<(&'a ResetPin<'a>, f64)>,
}

/// What a capture tries at its measured clock edge.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Trial {
    /// The data settled on both sides of the edge and the asynchronous
    /// pins inactive.
    Settled,
    /// The data holds its level from the start, equal to the stored bit, and
    /// the asynchronous pins inactive: the output holds through the edge.
    Hold,
    /// The data changed to the other level one settled margin before the
    /// edge and holds it: the output follows it through the edge, as a
    /// latch's does once its enable opens it.
    Step,
    /// A step for power characterization, with all cell outputs loaded.
    PowerStep,
    /// The asynchronous pin released a settled margin before the edge: the
    /// reference of recovery.
    Released,
    /// The asynchronous pin asserted throughout: the reference of removal.
    Asserted,
    /// A trial of one check at a margin from the edge. The constrained
    /// transition of the data, or the release of the reset pin, comes before
    /// the edge for setup and recovery and after it for hold and removal.
    Search(Check, f64),
}

impl Bench<'_> {
    pub(super) fn capture(
        &self,
        job: &Job<'_>,
        output_edge: Transition,
        data_high: bool,
        trial: Trial,
    ) -> Result<Capture<'_>, Error> {
        let t = job.thresholds;
        let volts = |percent: f64| percent * job.sweep.corner.voltage / 100.0;
        let (slew_from, slew_to) = t.slew_window(output_edge);

        // A threshold can lie anywhere on a ramp. Leave room for the entire
        // trailing ramp and the next leading ramp between crossings. Only
        // the constrained crossing moves between the reference and a trial.
        let settings = &job.sweep.setup_hold;
        let release_ramp_ps = self.reset.map_or(0.0, |(_, ramp_ps)| ramp_ps);
        let power = matches!(trial, Trial::Hold | Trial::PowerStep);
        let clearance = 2.0
            * self
                .clock_ramp_ps
                .max(self.clock_return_ramp_ps)
                .max(self.data_ramp_ps)
                .max(release_ramp_ps);
        let settled_ps = if power {
            settings.settled_ps.max(POWER_SETTLED_PS)
        } else {
            settings.settled_ps
        };
        let settled = settled_ps.max(settings.limits.limit_ps + clearance);
        let spacing = (settled_ps / 2.0).max(clearance);
        let init = 10.0 + self.clock_ramp_ps;
        let returned = init + spacing;
        let measured = returned + spacing + settled;
        let (before, after) = match trial {
            Trial::Search(Check::Setup, margin) => (margin, settled),
            Trial::Search(Check::Hold, margin) => (settled, margin),
            _ => (settled, settled),
        };
        // The asynchronous pin releases at the settled margin in the
        // reference of recovery, as the data moves at it in the reference
        // of setup.
        let release_at_ps = match trial {
            Trial::Released => Some(measured - settled),
            Trial::Search(Check::Recovery, margin) => Some(measured - margin),
            Trial::Search(Check::Removal, margin) => Some(measured + margin),
            _ => None,
        };
        if !(measured + settled + clearance).is_finite() {
            return Err(Error::Invalid(
                "capture timeline exceeds finite time".into(),
            ));
        }
        let reset = self.reset.and_then(|(reset, _)| {
            let ResetPin {
                pin, active_high, ..
            } = reset;
            match release_at_ps {
                Some(release_at_ps) => Some(Reset::Released {
                    pin,
                    active_high: *active_high,
                    release_at_ps,
                    ramp_ps: release_ramp_ps,
                }),
                None if trial == Trial::Asserted => Some(Reset::Asserted {
                    pin,
                    active_high: *active_high,
                }),
                None => None,
            }
        });
        Ok(Capture {
            clock: self.clock,
            data: self.data,
            output: self.output,
            clock_edge: self.clock_edge,
            output_edge,
            clock_at_ps: [init, returned, measured],
            data_high,
            // The data sits still wherever the reset pin has a part.
            data_at_ps: if release_at_ps.is_some() || matches!(trial, Trial::Asserted | Trial::Hold)
            {
                None
            } else {
                let returning =
                    (!matches!(trial, Trial::Step | Trial::PowerStep)).then_some(measured + after);
                Some((measured - before, returning))
            },
            // No trial or reference moves a data edge or a release past the
            // settled margin, so all of them are judged at the same time.
            horizon_ps: measured
                + settled
                + if power {
                    clearance / 2.0
                } else {
                    self.data_ramp_ps
                },
            clock_ramp_ps: self.clock_ramp_ps,
            clock_return_ramp_ps: self.clock_return_ramp_ps,
            data_ramp_ps: self.data_ramp_ps,
            load_ff: self.load_ff,
            load_all_outputs: power,
            rise_v: volts(t.input_rise),
            fall_v: volts(t.input_fall),
            output_v: volts(if output_edge == Rise {
                t.output_rise
            } else {
                t.output_fall
            }),
            slew_from_v: volts(slew_from),
            slew_to_v: volts(slew_to),
            reset,
        })
    }
}

/// Run one capture and return its outcome.
pub(super) fn run(job: &Job<'_>, capture: &Capture<'_>) -> Result<Outcome, Error> {
    one(
        job.cell,
        capture,
        &job.simulator
            .capture(job.cell, job.sweep.corner, std::slice::from_ref(capture))?,
    )
}

/// Run one assertion of the reset pin and return its outcome.
fn assert(job: &Job<'_>, assertion: &Assertion<'_>) -> Result<Outcome, Error> {
    one(
        job.cell,
        assertion,
        &job.simulator
            .assert(job.cell, job.sweep.corner, std::slice::from_ref(assertion))?,
    )
}

/// The one outcome a simulator returned for a capture or an assertion of
/// `cell`. A missing crossing is a failed transition, but a number that is
/// not finite is a broken measurement and says nothing about the circuit.
fn one(cell: &Cell, deck: impl std::fmt::Debug, outcomes: &[Outcome]) -> Result<Outcome, Error> {
    match outcomes {
        [outcome]
            if !outcome.final_v.is_finite() || outcome.delay_ps.is_some_and(|d| !d.is_finite()) =>
        {
            Err(Error::Measurement(format!(
                "{} {deck:?}: invalid {outcome:?}",
                cell.name
            )))
        }
        [outcome] => Ok(*outcome),
        _ => Err(Error::Measurement(format!(
            "{} {deck:?}: expected one outcome, got {}",
            cell.name,
            outcomes.len()
        ))),
    }
}

/// Whether a capture took: the output ended at the rail its edge goes to.
pub(super) fn captured_ok(outcome: &Outcome, output_edge: Transition, voltage: f64) -> bool {
    at_rail(outcome.final_v, output_edge, voltage)
}

/// Whether a reading is within tolerance of the rail the edge reaches.
pub(super) fn at_rail(reading: f64, edge: Transition, supply: f64) -> bool {
    let rail = if edge == Rise { supply } else { 0.0 };
    (reading - rail).abs() <= CAPTURE_TOLERANCE * supply
}

/// Whether the output stayed where it was, at the rail the capture's edge
/// leaves: the reset state in a removal trial, whose edge did not capture,
/// or the first data level in the settled reference of a latch that stayed
/// open.
pub(super) fn kept(outcome: &Outcome, output_edge: Transition, voltage: f64) -> bool {
    captured_ok(outcome, other(output_edge), voltage)
}

/// Whether a trial passes the criterion against the settled delay.
fn passes(
    outcome: &Outcome,
    output_edge: Transition,
    settled_delay_ps: f64,
    degradation: f64,
    voltage: f64,
) -> bool {
    captured_ok(outcome, output_edge, voltage)
        && outcome
            .delay_ps
            .is_some_and(|delay| delay <= settled_delay_ps + degradation * settled_delay_ps.abs())
}

/// The searches of one constraint table point: what stays the same across
/// its captures, and the slews and edges its report names.
pub(super) struct Point<'a> {
    pub bench: Bench<'a>,
    /// The pin whose table holds the point.
    pub pin: &'a str,
    /// The data or release edge whose table holds the point.
    pub edge: Transition,
    pub clock_slew_ps: f64,
    pub data_slew_ps: f64,
    /// The level the data holds or starts at.
    pub data_high: bool,
    /// The edge the output takes when the measured edge captures.
    pub output_edge: Transition,
}

impl Point<'_> {
    /// Run one capture of the point.
    pub(super) fn capture(&self, job: &Job<'_>, trial: Trial) -> Result<Outcome, Error> {
        run(
            job,
            &self
                .bench
                .capture(job, self.output_edge, self.data_high, trial)?,
        )
    }

    /// Bisect the margins of `check`, each judged by `verdict`, and record
    /// the margin found and the runs it took with the reference.
    pub(super) fn search(
        &self,
        job: &Job<'_>,
        check: Check,
        verdict: impl Fn(&Outcome) -> bool,
        report: &mut Report,
    ) -> Result<f64, Error> {
        let cell = job.cell;
        let Self {
            pin,
            edge,
            clock_slew_ps,
            data_slew_ps,
            ..
        } = *self;
        let trial = |margin| Ok(verdict(&self.capture(job, Trial::Search(check, margin))?));
        let no_bracket = |missing| Error::NoBracket {
            cell: cell.name.clone(),
            pin: pin.to_string(),
            check,
            edge,
            clock_slew_ps,
            data_slew_ps,
            missing,
            limit_ps: job.sweep.setup_hold.limits.limit_ps,
        };
        let found = search::find(&job.sweep.setup_hold.limits, trial).map_err(|e| match e {
            SearchError::InvalidLimits => Error::Invalid("constraint search".into()),
            SearchError::Trial(e) => e,
            SearchError::NoPass { .. } => no_bracket(Missing::Pass),
            SearchError::NoFail { .. } => no_bracket(Missing::Fail),
            e @ (SearchError::NotMonotone { .. } | SearchError::Unresolvable { .. }) => {
                Error::Measurement(format!(
                    "{}/{pin} {check} {}: {e}",
                    cell.name,
                    constraint_name(edge)
                ))
            }
        })?;
        report.searches.push(SearchReport {
            cell: cell.name.clone(),
            pin: pin.to_string(),
            check,
            edge,
            clock_slew_ps,
            data_slew_ps,
            margin_ps: found.passing_ps,
            runs: found.trials + 1,
        });
        Ok(found.passing_ps)
    }
}

/// What stays the same across the delay tables of a sequential cell: its
/// clock or enable pin and the edge that captures or opens, and its data
/// pin.
pub(super) struct Pins<'a> {
    pub clock: &'a str,
    pub data: &'a str,
    pub clock_edge: Transition,
}

/// What the data does around the active edge of a delay-table capture.
#[derive(Clone, Copy)]
pub(super) enum Data {
    /// The data settled on both sides of the edge, which a flip-flop
    /// captures: the charge of the clock and of the data is read.
    Settled,
    /// The data changed to the other level one settled margin before the
    /// edge and holds it, as a latch lets it through once its enable opens:
    /// only the charge of the enable is read, since the data's is measured
    /// on the data-to-output sweep.
    Stepped,
}

impl Data {
    /// The trial of one capture.
    fn trial(self) -> Trial {
        match self {
            Self::Settled => Trial::Settled,
            Self::Stepped => Trial::Step,
        }
    }

    /// Whether the charge of the data is read with the clock's.
    fn reads_data(self) -> bool {
        match self {
            Self::Settled => true,
            Self::Stepped => false,
        }
    }

    /// How an output that did not end at the rail of its transition failed.
    fn missed_level(self) -> &'static str {
        match self {
            Self::Settled => "hold the captured level with the data settled",
            Self::Stepped => "reach the level of the data when the enable opened it",
        }
    }

    /// How an output that did not switch failed.
    fn missed_switch(self) -> &'static str {
        match self {
            Self::Settled => "switch with the data settled",
            Self::Stepped => "switch when the enable opened it",
        }
    }
}

/// The delay tables from the active edge of the clock in `pins` to each
/// output, over the clock's slews in rows and the loads in columns, with
/// both transitions of an output at a point: the clock-to-output tables of
/// a flip-flop or the enable-to-output tables of a latch. The data switches
/// with the clock's slew, to the level the output goes to, and sits around
/// the edge as `kind` has it. Every asynchronous pin rests inactive. The output must
/// end at the rail of its transition and have crossed both thresholds
/// there, or characterization fails. The largest charge each pin `kind`
/// reads draws over the grid is its capacitance, accumulated in `caps`.
pub(super) fn delay_tables<'a>(
    job: &Job<'_>,
    pins: Pins<'a>,
    outputs: &[Output<'a>],
    kind: Data,
    caps: &mut BTreeMap<&'a str, f64>,
) -> Result<Vec<Timing<'a>>, Error> {
    let cell = job.cell;
    let sweep = job.sweep;
    let voltage = sweep.corner.voltage;
    let t = job.thresholds;
    let Pins {
        clock,
        data,
        clock_edge,
    } = pins;
    let trial = kind.trial();
    let mut timings = Vec::new();
    for &Output {
        pin: output,
        inverting,
        ..
    } in outputs
    {
        let mut timing = Timing {
            pin: output,
            related: clock,
            sense: TimingSense::NonUnate,
            timing_type: arc_type(clock_edge),
            alone: None,
            values: Vec::new(),
        };
        for &clock_slew in sweep.slews_ps {
            let clock_ramp_ps = t.ramp_ps(clock_slew, clock_edge)?;
            for &load_ff in sweep.loads_ff {
                for output_edge in [Rise, Fall] {
                    let data_high = (output_edge == Fall) != inverting;
                    let bench = Bench {
                        clock,
                        data,
                        output,
                        clock_edge,
                        clock_ramp_ps,
                        clock_return_ramp_ps: clock_ramp_ps,
                        data_ramp_ps: t.ramp_ps(clock_slew, if data_high { Fall } else { Rise })?,
                        load_ff,
                        reset: None,
                    };
                    let capture = bench.capture(job, output_edge, data_high, trial)?;
                    let outcome = run(job, &capture)?;
                    if !captured_ok(&outcome, output_edge, voltage) {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: the output did not {}",
                            cell.name,
                            kind.missed_level()
                        )));
                    }
                    let (Some(delay_ps), Some(slew_ps)) = (outcome.delay_ps, outcome.slew_ps)
                    else {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: the output did not {}",
                            cell.name,
                            kind.missed_switch()
                        )));
                    };
                    let slew_ps = slew_ps / t.slew.derate;
                    if !delay_ps.is_finite() || !slew_ps.is_finite() || slew_ps <= 0.0 {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: delay {delay_ps} ps, slew {slew_ps} ps",
                            cell.name
                        )));
                    }
                    for (pin, charge) in [
                        (clock, Some(outcome.clock_charge_fc)),
                        (data, kind.reads_data().then_some(outcome.data_charge_fc)),
                    ] {
                        let Some(charge) = charge else { continue };
                        let cap = charge.abs() / voltage;
                        if !cap.is_finite() {
                            return Err(Error::Measurement(format!(
                                "{}/{}: input charge {charge} fC",
                                cell.name, pin
                            )));
                        }
                        let max: &mut f64 = caps.entry(pin).or_insert(cap);
                        *max = max.max(cap);
                    }
                    timing.values.push(Measurement {
                        delay_ps,
                        slew_ps,
                        charge_fc: 0.0,
                        supply_fc: 0.0,
                        rest_ps: [0.0; 2],
                    });
                }
            }
        }
        timings.push(timing);
    }
    Ok(timings)
}

/// The setup and hold tables of `data` against the `clock_edge` of `clock`
/// that captures it: each edge of the data a table, over the clock's slews
/// in rows and the data's in columns, searched at the smallest load of the
/// sweep on `output`, the first output of the cell, with the reset pin at
/// `reset`. Each point is searched by `search_point`, which runs its
/// settled reference and judges its trials.
pub(super) fn setup_hold_tables<'a>(
    job: &Job<'_>,
    clock: &'a str,
    data: &'a str,
    clock_edge: Transition,
    output: (&'a str, bool),
    reset: Option<(&'a ResetPin<'a>, f64)>,
    mut search_point: impl FnMut(Check, &Point<'a>) -> Result<f64, Error>,
) -> Result<Vec<Constraint<'a>>, Error> {
    let sweep = job.sweep;
    let t = job.thresholds;
    let (observed, inverting) = output;
    let load_ff = sweep.loads_ff[0];
    let mut constraints = Vec::new();
    for check in [Check::Setup, Check::Hold] {
        let (mut rise, mut fall) = (Vec::new(), Vec::new());
        for edge in [Rise, Fall] {
            let values = if edge == Rise { &mut rise } else { &mut fall };
            // The constrained transition leaves the first data level in a
            // setup trial and returns to it in a hold trial.
            let data_high = match check {
                Check::Setup => edge == Fall,
                Check::Hold => edge == Rise,
                _ => unreachable!("a data check"),
            };
            for &clock_slew in sweep.slews_ps {
                let clock_ramp_ps = t.ramp_ps(clock_slew, clock_edge)?;
                for &data_slew in sweep.slews_ps {
                    let point = Point {
                        bench: Bench {
                            clock,
                            data,
                            output: observed,
                            clock_edge,
                            clock_ramp_ps,
                            clock_return_ramp_ps: clock_ramp_ps,
                            data_ramp_ps: t.ramp_ps(data_slew, edge)?,
                            load_ff,
                            reset,
                        },
                        pin: data,
                        edge,
                        clock_slew_ps: clock_slew,
                        data_slew_ps: data_slew,
                        data_high,
                        output_edge: captured(data_high, inverting),
                    };
                    values.push(search_point(check, &point)?);
                }
            }
        }
        constraints.push(Constraint {
            pin: data,
            related: clock,
            timing_type: check_type(check, clock_edge),
            rise: Some(rise),
            fall: Some(fall),
        });
    }
    Ok(constraints)
}

/// The clocked bench of the assertion decks of a sequential cell: the pin
/// that captures, the edge that captures and the data pin, with the
/// slowest clock of the sweep for the initializing capture.
struct Asserting<'a> {
    clock: &'a str,
    clock_edge: Transition,
    data: &'a str,
    clock_ramp_ps: f64,
    /// The crossings of the initializing active clock edge and of the
    /// inactive edge that follows it.
    clock_at_ps: [f64; 2],
    /// The earliest assertion ramp starts a settled margin after the clock
    /// reaches its inactive rail.
    assert_start: f64,
}

impl<'a> Asserting<'a> {
    fn new(
        job: &Job<'_>,
        clock: &'a str,
        clock_edge: Transition,
        data: &'a str,
    ) -> Result<Self, Error> {
        let sweep = job.sweep;
        let t = job.thresholds;
        let voltage = sweep.corner.voltage;
        let settings = &sweep.setup_hold;
        // The initializing capture uses the slowest clock of the sweep.
        let clock_ramp_ps = t.ramp_ps(sweep.slews_ps[sweep.slews_ps.len() - 1], clock_edge)?;
        let init = 10.0 + clock_ramp_ps;
        let spacing = (settings.settled_ps / 2.0).max(2.0 * clock_ramp_ps);
        let returned = init + spacing;
        let volts = |percent: f64| percent * voltage / 100.0;
        let clock_end = returned
            + (1.0
                - ramp_lead(
                    other(clock_edge),
                    volts(t.input_rise),
                    volts(t.input_fall),
                    voltage,
                ))
                * clock_ramp_ps;
        Ok(Self {
            clock,
            clock_edge,
            data,
            clock_ramp_ps,
            clock_at_ps: [init, returned],
            assert_start: clock_end + settings.settled_ps,
        })
    }

    /// Build the assertion on a loaded output, with an optional second pin
    /// crossing its assertion threshold at the same time.
    #[allow(clippy::too_many_arguments)]
    fn deck<'b>(
        &'b self,
        job: &Job<'_>,
        reset: &'b ResetPin<'b>,
        second: Option<&'b ResetPin<'b>>,
        output: &'b Output<'b>,
        output_edge: Transition,
        data_high: bool,
        slew: f64,
        load_ff: f64,
    ) -> Result<Assertion<'b>, Error> {
        let t = job.thresholds;
        let voltage = job.sweep.corner.voltage;
        let volts = |percent: f64| percent * voltage / 100.0;
        let (rise_v, fall_v) = (volts(t.input_rise), volts(t.input_fall));
        let assertion = reset.assertion_edge();
        let (slew_from, slew_to) = t.slew_window(output_edge);
        let ramp_ps = t.ramp_ps(slew, assertion)?;
        // Both ramps have the same duration. The one with more time before
        // its threshold starts first, and their ends are as far apart as
        // their starts.
        let lead = |pin: &ResetPin<'_>| ramp_lead(pin.assertion_edge(), rise_v, fall_v, voltage);
        let first_lead = lead(reset);
        let second_lead = second.map_or(first_lead, lead);
        let assert_at_ps = self.assert_start + first_lead.max(second_lead) * ramp_ps;
        let horizon_ps = self.assert_start + (first_lead - second_lead).abs() * ramp_ps + ramp_ps;
        if !horizon_ps.is_finite() {
            return Err(Error::Invalid(
                "assertion timeline exceeds finite time".into(),
            ));
        }
        Ok(Assertion {
            clock: self.clock,
            data: self.data,
            output: output.pin,
            clock_edge: self.clock_edge,
            output_edge,
            clock_at_ps: self.clock_at_ps,
            data_high,
            pin: reset.pin,
            active_high: reset.active_high,
            asserted: second.map(|pin| (pin.pin, pin.active_high)),
            assert_at_ps,
            ramp_ps,
            horizon_ps,
            clock_ramp_ps: self.clock_ramp_ps,
            load_ff,
            load_all_outputs: false,
            rise_v,
            fall_v,
            output_v: volts(if output_edge == Rise {
                t.output_rise
            } else {
                t.output_fall
            }),
            slew_from_v: volts(slew_from),
            slew_to_v: volts(slew_to),
        })
    }
}

/// Turn a single-pin assertion deck into the one its energy is read from:
/// every output loaded, at least half the power settling floor between the
/// clock's return and the assertion, and at least the floor after the ramp.
fn power_deck<'a>(job: &Job<'_>, mut deck: Assertion<'a>) -> Result<Assertion<'a>, Error> {
    let settled_ps = job.sweep.setup_hold.settled_ps;
    let before = (POWER_SETTLED_PS / 2.0 - settled_ps).max(0.0);
    deck.load_all_outputs = true;
    deck.assert_at_ps += before;
    // A single pin's horizon is the end of its ramp.
    deck.horizon_ps += before + settled_ps.max(POWER_SETTLED_PS).max(2.0 * deck.ramp_ps);
    if !deck.horizon_ps.is_finite() {
        return Err(Error::Invalid(
            "assertion timeline exceeds finite time".into(),
        ));
    }
    Ok(deck)
}

/// Assert clear and preset together after capturing each data level, at the
/// fastest slew and smallest load of the sweep. Every output must reach its
/// declared level in both cases or the check returns [`Error::ResetLevels`].
pub(super) fn both_asserted<'a>(
    job: &Job<'_>,
    clock: &'a str,
    clock_edge: Transition,
    data: &'a str,
    resets: &'a Resets<'a>,
    outputs: &[Output<'a>],
) -> Result<(), Error> {
    let cell = job.cell;
    let voltage = job.sweep.corner.voltage;
    let (Some(clear), Some(preset)) = (&resets.clear, &resets.preset) else {
        return Ok(());
    };
    let bench = Asserting::new(job, clock, clock_edge, data)?;
    for output in outputs {
        let high = output.both_high.expect("both pins");
        let output_edge = if high { Rise } else { Fall };
        for data_high in [false, true] {
            let assertion = bench.deck(
                job,
                clear,
                Some(preset),
                output,
                output_edge,
                data_high,
                job.sweep.slews_ps[0],
                job.sweep.loads_ff[0],
            )?;
            let outcome = assert(job, &assertion)?;
            if !at_rail(outcome.final_v, output_edge, voltage) {
                return Err(Error::ResetLevels {
                    cell: cell.name.clone(),
                    clear: clear.pin.to_string(),
                    preset: preset.pin.to_string(),
                    output: output.pin.to_string(),
                    edge: output_edge,
                    reading: outcome.final_v,
                });
            }
        }
    }
    Ok(())
}

/// The tables of the assertion of `reset` to each output, over the
/// assertion slews in rows and the loads in columns: the grid of the
/// clock-to-output tables with the assertion in place of the measured edge.
/// Each deck captures the data at the value opposite to the reset state and
/// lets it settle while the clock returns to rest; the pin then asserts
/// with its ramp, and the delay runs from the crossing of the assertion to
/// that of the output edge it drives. The arc is a `clear` where the output
/// falls and a `preset` where it rises, positive unate when the assertion
/// and the output edge have the same direction and negative unate when they
/// differ.
pub(super) fn assertion_tables<'a>(
    job: &Job<'_>,
    clock: &'a str,
    clock_edge: Transition,
    data: &'a str,
    outputs: &[Output<'a>],
    reset: &ResetPin<'a>,
) -> Result<Vec<Timing<'a>>, Error> {
    let cell = job.cell;
    let sweep = job.sweep;
    let t = job.thresholds;
    let voltage = sweep.corner.voltage;
    let bench = Asserting::new(job, clock, clock_edge, data)?;
    // The data sits at the value opposite to the reset state, so that the
    // initializing capture leaves every output opposite to its reset level
    // and the assertion switches it. The output goes to the reset state, as
    // an inverting output shows it inverted.
    let data_high = !reset.state_high;
    let assertion = reset.assertion_edge();
    let mut timings = Vec::new();
    for output in outputs {
        let output_edge = captured(data_high, output.inverting);
        let mut timing = Timing {
            pin: output.pin,
            related: reset.pin,
            sense: if (assertion == Rise) == (output_edge == Rise) {
                TimingSense::PositiveUnate
            } else {
                TimingSense::NegativeUnate
            },
            timing_type: if output_edge == Rise {
                "preset"
            } else {
                "clear"
            },
            alone: Some(output_edge),
            values: Vec::new(),
        };
        for &slew in sweep.slews_ps {
            for &load_ff in sweep.loads_ff {
                // The other asynchronous pin, when the cell has one, rests
                // inactive: the deck does not name it.
                let deck = bench.deck(
                    job,
                    reset,
                    None,
                    output,
                    output_edge,
                    data_high,
                    slew,
                    load_ff,
                )?;
                let outcome = assert(job, &deck)?;
                // The output must end at the reset level and have crossed
                // both its thresholds there, or the pin did not assert it.
                let switched = captured_ok(&outcome, output_edge, voltage);
                let (delay_ps, slew_ps) = match (switched, outcome.delay_ps, outcome.slew_ps) {
                    (true, Some(delay_ps), Some(slew_ps)) => (delay_ps, slew_ps),
                    _ => {
                        return Err(Error::NoAssertion {
                            cell: cell.name.clone(),
                            pin: reset.pin.to_string(),
                            output: output.pin.to_string(),
                            edge: output_edge,
                        });
                    }
                };
                let slew_ps = slew_ps / t.slew.derate;
                if !delay_ps.is_finite() || !slew_ps.is_finite() || slew_ps <= 0.0 {
                    return Err(Error::Measurement(format!(
                        "{}/{} {output_edge} when {} asserts: delay {delay_ps} ps, slew {slew_ps} \
                         ps",
                        cell.name, output.pin, reset.pin
                    )));
                }
                timing.values.push(Measurement {
                    delay_ps,
                    slew_ps,
                    charge_fc: 0.0,
                    supply_fc: 0.0,
                    rest_ps: [0.0; 2],
                });
            }
        }
        timings.push(timing);
    }
    Ok(timings)
}

/// The recovery and removal tables of each asynchronous pin of a sequential
/// cell against the `clock_edge` of `clock`, over the clock slews in rows
/// and the release slews in columns: the table of its release edge alone.
/// The data sits at the value opposite to the reset state, so that a
/// capture shows and a reset holds, and the other asynchronous pin rests
/// inactive. The searches run on `observed` at `load_ff` and report to
/// `report`; the charge of each pin's release in the settled reference of
/// recovery is its capacitance in `caps`.
#[allow(clippy::too_many_arguments)]
pub(super) fn recovery_removal_tables<'a>(
    job: &Job<'_>,
    clock: &'a str,
    data: &'a str,
    clock_edge: Transition,
    resets: &'a Resets<'a>,
    observed: &'a Output<'a>,
    load_ff: f64,
    caps: &mut BTreeMap<&'a str, f64>,
    report: &mut Report,
) -> Result<Vec<Constraint<'a>>, Error> {
    let cell = job.cell;
    let sweep = job.sweep;
    let voltage = sweep.corner.voltage;
    let t = job.thresholds;
    let mut constraints = Vec::new();
    for reset in resets.iter() {
        let edge = reset.release_edge();
        // The output goes from the reset state to the data, as a settled
        // capture whose data starts at the reset state would take it.
        let data_high = !reset.state_high;
        let output_edge = captured(!data_high, observed.inverting);
        for check in [Check::Recovery, Check::Removal] {
            let mut values = Vec::new();
            for &clock_slew in sweep.slews_ps {
                let clock_ramp_ps = t.ramp_ps(clock_slew, clock_edge)?;
                for &release_slew in sweep.slews_ps {
                    let release_ramp_ps = t.ramp_ps(release_slew, edge)?;
                    let point = Point {
                        bench: Bench {
                            clock,
                            data,
                            output: observed.pin,
                            clock_edge,
                            clock_ramp_ps,
                            clock_return_ramp_ps: clock_ramp_ps,
                            data_ramp_ps: release_ramp_ps,
                            load_ff,
                            reset: Some((reset, release_ramp_ps)),
                        },
                        pin: reset.pin,
                        edge,
                        clock_slew_ps: clock_slew,
                        data_slew_ps: release_slew,
                        data_high,
                        output_edge,
                    };
                    let found = match check {
                        Check::Recovery => {
                            // The reference released the reset a settled
                            // margin before the edge and captured. The
                            // charge of that release is the pin's load.
                            let reference = point.capture(job, Trial::Released)?;
                            if !captured_ok(&reference, output_edge, voltage) {
                                return Err(Error::Measurement(format!(
                                    "{cell}/{output} {output_edge}: the capture with the reset \
                                     released did not take",
                                    cell = cell.name,
                                    output = observed.pin
                                )));
                            }
                            let charge = reference.reset_charge_fc;
                            let cap = charge.abs() / voltage;
                            if !cap.is_finite() {
                                return Err(Error::Measurement(format!(
                                    "{}/{}: input charge {charge} fC",
                                    cell.name, reset.pin
                                )));
                            }
                            let max: &mut f64 = caps.entry(reset.pin).or_insert(cap);
                            *max = max.max(cap);
                            point.search(
                                job,
                                check,
                                |outcome| captured_ok(outcome, output_edge, voltage),
                                report,
                            )?
                        }
                        Check::Removal => {
                            // With the reset asserted throughout, the
                            // output holds the reset level through the edge.
                            let reference = point.capture(job, Trial::Asserted)?;
                            if !kept(&reference, output_edge, voltage) {
                                return Err(Error::Measurement(format!(
                                    "{}/{} {output_edge}: the output did not hold the reset \
                                     level with {} asserted",
                                    cell.name, observed.pin, reset.pin
                                )));
                            }
                            point.search(
                                job,
                                check,
                                |outcome| kept(outcome, output_edge, voltage),
                                report,
                            )?
                        }
                        _ => unreachable!("a reset check"),
                    };
                    values.push(found);
                }
            }
            // The table of the release edge alone.
            let (rise, fall) = match edge {
                Rise => (Some(values), None),
                Fall => (None, Some(values)),
            };
            constraints.push(Constraint {
                pin: reset.pin,
                related: clock,
                timing_type: check_type(check, clock_edge),
                rise,
                fall,
            });
        }
    }
    Ok(constraints)
}

/// Write the tables of one flip-flop and record what its searches took.
pub(crate) fn characterize(
    job: &Job<'_>,
    group: &Group,
    ff: &FlipFlop,
    text: &mut String,
    report: &mut Report,
) -> Result<(), Error> {
    let cell = job.cell;
    let flop = plan(cell, group, ff)?;
    let sweep = job.sweep;
    let settings = &sweep.setup_hold;
    let voltage = sweep.corner.voltage;

    // Both pins asserted together must give the outputs the levels the
    // group states for them.
    both_asserted(
        job,
        flop.clock,
        flop.edge,
        flop.data,
        &flop.resets,
        &flop.outputs,
    )?;

    // Clock-to-output tables. The data settles on both sides of the measured
    // edge and switches with the clock's slew.
    let mut caps = BTreeMap::new();
    let mut timings = delay_tables(
        job,
        Pins {
            clock: flop.clock,
            data: flop.data,
            clock_edge: flop.edge,
        },
        &flop.outputs,
        Data::Settled,
        &mut caps,
    )?;

    // Tables of each pin's assertion to each output, with the clock at rest
    // after the initializing capture.
    for reset in flop.resets.iter() {
        timings.extend(assertion_tables(
            job,
            flop.clock,
            flop.edge,
            flop.data,
            &flop.outputs,
            reset,
        )?);
    }

    // Setup and hold tables, searched on the first output at the smallest
    // load of the sweep.
    let first_search = report.searches.len();
    let (observed, load_ff) = (&flop.outputs[0], sweep.loads_ff[0]);
    let mut constraints = setup_hold_tables(
        job,
        flop.clock,
        flop.data,
        flop.edge,
        (observed.pin, observed.inverting),
        None,
        |check, point| {
            let reference = point.capture(job, Trial::Settled)?;
            let settled_delay_ps = match reference.delay_ps {
                Some(delay) if captured_ok(&reference, point.output_edge, voltage) => delay,
                _ => {
                    return Err(Error::Measurement(format!(
                        "{}/{} {}: the {check} {} capture with the data settled did not take",
                        cell.name,
                        observed.pin,
                        point.output_edge,
                        constraint_name(point.edge)
                    )));
                }
            };
            point.search(
                job,
                check,
                |outcome| {
                    passes(
                        outcome,
                        point.output_edge,
                        settled_delay_ps,
                        settings.degradation,
                        voltage,
                    )
                },
                report,
            )
        },
    )?;

    // Recovery and removal tables of each asynchronous pin, over the clock
    // slews and its release slews.
    constraints.extend(recovery_removal_tables(
        job,
        flop.clock,
        flop.data,
        flop.edge,
        &flop.resets,
        observed,
        load_ff,
        &mut caps,
        report,
    )?);

    // The file writes constraints by pin, in skeleton order, and an
    // asynchronous pin may come before the data pin. The sort is stable, so
    // the groups and table points of a pin keep the order they were
    // searched in.
    report.searches[first_search..].sort_by_key(|s| cell.pins.iter().position(|p| p.name == s.pin));

    let (leakage, powers) = power(job, &flop, ff)?;
    constraints.push(super::pulse::table(
        job,
        Pins {
            clock: flop.clock,
            data: flop.data,
            clock_edge: flop.edge,
        },
        observed,
        None,
        &mut report.pulse_widths,
    )?);
    write::cell(
        text,
        cell,
        group,
        groups(&group.items, "ff").next(),
        sweep,
        write::Tables {
            caps,
            timings,
            constraints,
            leakage: Some(leakage),
            powers,
        },
    );
    Ok(())
}

/// The energy of the clock or enable edges at one grid point, by stored bit.
struct Edges {
    /// The active or opening edge with the output unchanged.
    active: [f64; 2],
    /// The return or closing edge with the output unchanged.
    ret: [f64; 2],
    /// Each output's share of the additional energy of an active or opening
    /// edge that changes the output.
    capture: [f64; 2],
}

/// A pin in a `when` condition, or its inversion.
pub(super) fn term(pin: &str, high: bool) -> String {
    if high {
        pin.to_owned()
    } else {
        format!("!{pin}")
    }
}

/// The resting states of a sequential cell, in the order they are measured.
pub(super) struct Resting<'r, 'a> {
    /// The asynchronous pins in the order the cell declares them, as the
    /// conditions name the inputs.
    pub pins: Vec<&'r ResetPin<'a>>,
    /// The level of each of those pins with none asserted.
    pub inactive: Vec<(&'a str, bool)>,
    pub states: Vec<Rest<'a>>,
}

/// The level of each of `pins` with those named in `asserting` asserted:
/// one pin alone, forcing its reset state, or both, forcing the state the
/// group states.
fn reset_levels<'a>(pins: &[&ResetPin<'a>], asserting: &[&str]) -> Vec<(&'a str, bool)> {
    pins.iter()
        .map(|reset| {
            (
                reset.pin,
                if asserting.contains(&reset.pin) {
                    reset.active_high
                } else {
                    !reset.active_high
                },
            )
        })
        .collect()
}

/// Every realizable resting state of a sequential cell, by the physical
/// level of its clock or enable, the level of its data and its stored bit:
/// the data and the bit are free, and each asynchronous pin asserted alone
/// forces the bit to its reset state and both to the level the group states
/// for the first. A `transparent` cell, a latch, is open while its clock
/// pin rests at the level `at.clock_edge` leads to, and then its bit is the
/// data unless an asserted pin holds it against the data.
pub(super) fn resting_states<'r, 'a>(
    cell: &Cell,
    at: &Pins<'a>,
    resets: &'r Resets<'a>,
    (clock_ramp_ps, data_ramp_ps): (f64, f64),
    transparent: bool,
) -> Resting<'r, 'a> {
    let mut pins: Vec<&ResetPin<'a>> = resets.clear.iter().chain(resets.preset.iter()).collect();
    pins.sort_by_key(|reset| {
        cell.pins
            .iter()
            .position(|pin| pin.name == reset.pin)
            .expect("a declared pin")
    });
    let inactive = reset_levels(&pins, &[]);
    let mut states = Vec::new();
    for clock_high in [false, true] {
        let is_open = transparent && clock_high == (at.clock_edge == Rise);
        for data_high in [false, true] {
            for state_high in [false, true] {
                let mut rest = Rest {
                    clock: at.clock,
                    clock_edge: at.clock_edge,
                    data: at.data,
                    clock_high,
                    data_high,
                    state_high,
                    clock_ramp_ps,
                    data_ramp_ps,
                    resets: inactive.clone(),
                };
                if !is_open || data_high == state_high {
                    states.push(rest.clone());
                }
                for reset in pins.iter().filter(|reset| reset.state_high == state_high) {
                    rest.resets = reset_levels(&pins, &[reset.pin]);
                    states.push(rest.clone());
                }
                if resets.both.is_some_and(|(first, _)| first == state_high) {
                    let names: Vec<&str> = pins.iter().map(|reset| reset.pin).collect();
                    rest.resets = reset_levels(&pins, &names);
                    states.push(rest);
                }
            }
        }
    }
    Resting {
        pins,
        inactive,
        states,
    }
}

/// The condition of a resting state, in input pin order, then the stored
/// bit. `switching` leaves one pin out, whose own edges the condition is for.
pub(super) fn rest_condition(
    cell: &Cell,
    state: Option<&str>,
    rest: &Rest<'_>,
    switching: Option<&str>,
) -> String {
    cell.pins
        .iter()
        .filter(|pin| pin.direction == Direction::Input && switching != Some(pin.name.as_str()))
        .map(|pin| {
            let high = if pin.name == rest.clock {
                rest.clock_high
            } else if pin.name == rest.data {
                rest.data_high
            } else {
                rest.resets
                    .iter()
                    .find(|(reset, _)| *reset == pin.name)
                    .expect("the other inputs are the asynchronous pins")
                    .1
            };
            term(&pin.name, high)
        })
        .chain(state.map(|name| term(name, rest.state_high)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Run the two power decks of the stored bit `q` at one grid point of slew
/// `slew` on `output`, which inverts the state when `inverting`: the hold,
/// whose data sits at the stored bit from the start while the output keeps
/// its level, and the step, whose data moves to the other bit a settled
/// margin before the measured edge and whose output takes it. `bench` gives
/// the bench of a data ramp. The hold's data does not move, so its ramp is
/// the clock's, of `clock_ramp_ps`; the step's ramps with the slew.
fn hold_and_step<'a>(
    job: &Job<'_>,
    output: &str,
    inverting: bool,
    q: bool,
    bench: impl Fn(f64) -> Bench<'a>,
    (slew, clock_ramp_ps): (f64, f64),
) -> Result<[Outcome; 2], Error> {
    let cell = job.cell;
    let volts = job.sweep.corner.voltage;
    let edge = captured(!q, inverting);
    let hold = run(
        job,
        &bench(clock_ramp_ps).capture(job, edge, q, Trial::Hold)?,
    )?;
    if !captured_ok(&hold, edge, volts) {
        return Err(Error::Measurement(format!(
            "{cell}/{output} {edge}: the output did not hold the stored bit with the data settled",
            cell = cell.name
        )));
    }
    let edge = captured(q, inverting);
    let step = run(
        job,
        &bench(job.thresholds.ramp_ps(slew, if q { Fall } else { Rise })?).capture(
            job,
            edge,
            q,
            Trial::PowerStep,
        )?,
    )?;
    if !captured_ok(&step, edge, volts) {
        return Err(Error::Measurement(format!(
            "{cell}/{output} {edge}: the output did not take the captured level with the data settled",
            cell = cell.name
        )));
    }
    Ok([hold, step])
}

/// The energy of the whole cell, in fJ, on the edge `phase` of a power deck
/// of `pin`: the supply charge less the leakage of `amperes` over the rest
/// that follows the edge and the combined capacitance `rising_load_ff` of
/// all outputs that rise.
fn edge_energy(
    job: &Job<'_>,
    pin: &str,
    outcome: &Outcome,
    phase: usize,
    amperes: f64,
    rising_load_ff: f64,
) -> Result<f64, Error> {
    let cell = job.cell;
    let (supply_fc, rest_ps) = (outcome.supply_fc[phase], outcome.rest_ps[phase]);
    if !supply_fc.is_finite() || !rest_ps.is_finite() || rest_ps < 0.0 {
        return Err(Error::Measurement(format!(
            "{}/{pin}: supply charge {supply_fc} fC over a rest of {rest_ps} ps",
            cell.name
        )));
    }
    let energy = internal_energy(
        job.sweep.corner.voltage,
        supply_fc,
        [0.0, rest_ps],
        0.0,
        amperes,
        rising_load_ff > 0.0,
        rising_load_ff,
    );
    if energy.is_finite() {
        Ok(energy)
    } else {
        let kind = if cell.ff.is_some() {
            "internal"
        } else {
            "enable"
        };
        Err(Error::Measurement(format!(
            "{}/{pin}: {kind} energy {energy} fJ",
            cell.name
        )))
    }
}

/// The current a sequential cell draws at rest, by the physical level of its
/// clock or enable, the level of its data and its stored bit, with the
/// asynchronous pins inactive. An open latch stores its data, so an entry
/// with its enable at the open level and the bit unequal to the data is
/// never read.
pub(super) type Current = [[[f64; 2]; 2]; 2];

/// The power groups related to the clock or enable of a sequential cell.
pub(super) struct ClockPowers<'a> {
    /// The groups on the clock or enable pin, by stored bit.
    pub clock: Vec<Power<'a>>,
    /// One group on each output, in order.
    pub outputs: Vec<Power<'a>>,
}

/// Measure the energy of the clock or enable edges at every grid point, with
/// the active edge of `at` the one that captures or opens, and state the
/// groups related to that pin. `variable` names the stored bit, `inactive`
/// the levels of the asynchronous pins and `current` the leakage.
pub(super) fn clock_powers<'a>(
    job: &Job<'_>,
    variable: &str,
    outputs: &[Output<'a>],
    at: &Pins<'a>,
    inactive: &[(&str, bool)],
    current: &Current,
) -> Result<ClockPowers<'a>, Error> {
    let cell = job.cell;
    let sweep = job.sweep;
    let t = job.thresholds;
    // The index of the clock level the active edge leads to.
    let active = usize::from(at.clock_edge == Rise);
    let observed = &outputs[0];
    let inverting = observed.inverting;
    let mut points = Vec::new();
    for &clock_slew in sweep.slews_ps {
        let clock_ramp_ps = t.ramp_ps(clock_slew, at.clock_edge)?;
        let clock_return_ramp_ps = t.ramp_ps(clock_slew, other(at.clock_edge))?;
        for &load_ff in sweep.loads_ff {
            let bench = |data_ramp_ps: f64| Bench {
                clock: at.clock,
                data: at.data,
                output: observed.pin,
                clock_edge: at.clock_edge,
                clock_ramp_ps,
                clock_return_ramp_ps,
                data_ramp_ps,
                load_ff,
                reset: None,
            };
            let mut point = Edges {
                active: [0.0; 2],
                ret: [0.0; 2],
                capture: [0.0; 2],
            };
            for q in [false, true] {
                let i = usize::from(q);
                let [hold, step] = hold_and_step(
                    job,
                    observed.pin,
                    inverting,
                    q,
                    bench,
                    (clock_slew, clock_ramp_ps),
                )?;
                // The hold rests after both edges with the data at the
                // stored bit.
                point.active[i] = edge_energy(job, at.clock, &hold, 1, current[active][i][i], 0.0)?;
                point.ret[i] =
                    edge_energy(job, at.clock, &hold, 0, current[1 - active][i][i], 0.0)?;
                // Every output switches with the state. The supply integral
                // belongs to the entire cell, even if several pins switch.
                let rising_outputs = outputs
                    .iter()
                    .filter(|output| captured(q, output.inverting) == Rise)
                    .count();
                // The step rests on the new bit, with the data at it.
                let capture = edge_energy(
                    job,
                    at.clock,
                    &step,
                    1,
                    current[active][1 - i][1 - i],
                    load_ff * rising_outputs as f64,
                )?;
                point.capture[i] = (capture - point.active[i]) / outputs.len() as f64;
                if !point.capture[i].is_finite() {
                    return Err(Error::Measurement(format!(
                        "{cell}/{} {}: invalid additional capture energy",
                        observed.pin,
                        captured(q, inverting),
                        cell = cell.name
                    )));
                }
            }
            points.push(point);
        }
    }

    // The clock groups carry the hold baseline once. They are measured with
    // the asynchronous pins inactive, so their conditions require it: an
    // asserted reset selects neither.
    let by = |f: &dyn Fn(&Edges) -> f64| points.iter().map(f).collect::<Vec<f64>>();
    let clock = [false, true]
        .into_iter()
        .map(|q| {
            let i = usize::from(q);
            let (active, ret) = (by(&|e| e.active[i]), by(&|e| e.ret[i]));
            let (rise, fall) = if at.clock_edge == Rise {
                (active, ret)
            } else {
                (ret, active)
            };
            let condition: Vec<String> = inactive
                .iter()
                .map(|(pin, high)| term(pin, *high))
                .chain([term(variable, q)])
                .collect();
            Power {
                pin: at.clock,
                related: at.clock,
                when: Some(condition.join("&")),
                rise: Some(rise),
                fall: Some(fall),
            }
        })
        .collect();
    // Each output gets one group with its share of the cell-wide additional
    // energy on each edge. The edge already tells the stored bit, so a
    // condition on it would have a consumer weigh the bit a second time.
    let outputs = outputs
        .iter()
        .map(|output| {
            // The stored bit from which the output rises.
            let rising = usize::from(captured(false, output.inverting) != Rise);
            Power {
                pin: output.pin,
                related: at.clock,
                when: None,
                rise: Some(by(&|e| e.capture[rising])),
                fall: Some(by(&|e| e.capture[1 - rising])),
            }
        })
        .collect();
    Ok(ClockPowers { clock, outputs })
}

/// Measure the leakage of each realizable state and the energy of the
/// clock edges at every grid point.
fn power<'a>(
    job: &Job<'_>,
    flop: &Flop<'a>,
    ff: &FlipFlop,
) -> Result<(Leakage, Vec<Power<'a>>), Error> {
    let cell = job.cell;
    let sweep = job.sweep;
    let t = job.thresholds;
    let volts = sweep.corner.voltage;
    let (clock_ramp_ps, data_ramp_ps) = (
        t.ramp_ps(sweep.slews_ps[0], flop.edge)?,
        t.ramp_ps(sweep.slews_ps[0], Rise)?,
    );

    let at = Pins {
        clock: flop.clock,
        data: flop.data,
        clock_edge: flop.edge,
    };
    let Resting {
        pins,
        inactive,
        states,
    } = resting_states(
        cell,
        &at,
        &flop.resets,
        (clock_ramp_ps, data_ramp_ps),
        false,
    );
    let amperes = job.resting(&states)?;
    let mut current: Current = [[[0.0; 2]; 2]; 2];
    let mut leakage = Leakage {
        largest: amperes
            .iter()
            .copied()
            .reduce(f64::max)
            .expect("resting states")
            * volts,
        states: Vec::new(),
    };
    for (rest, &a) in states.iter().zip(&amperes) {
        if rest.resets == inactive {
            current[usize::from(rest.clock_high)][usize::from(rest.data_high)]
                [usize::from(rest.state_high)] = a;
        }
        leakage.states.push((
            rest_condition(cell, Some(&ff.variable1), rest, None),
            a * volts,
        ));
    }

    let ClockPowers {
        clock: mut powers,
        outputs,
    } = clock_powers(job, &ff.variable1, &flop.outputs, &at, &inactive, &current)?;
    powers.extend(outputs);
    // The outputs an assertion switches, each with its share of the energy
    // of the whole cell, related to the asserting pin. As the timing arcs,
    // they state no condition: the deck holds the other pin inactive.
    let bench = Asserting::new(job, flop.clock, flop.edge, flop.data)?;
    let observed = &flop.outputs[0];
    let count = flop.outputs.len();
    for reset in &pins {
        let data_high = !reset.state_high;
        // The clock rests inactive and the bit is the reset state.
        let after = states
            .iter()
            .position(|rest| {
                rest.clock_high == (flop.edge == Fall)
                    && rest.data_high == data_high
                    && rest.state_high == reset.state_high
                    && rest.resets == reset_levels(&pins, &[reset.pin])
            })
            .expect("the resting state of each asserted pin");
        let edges: Vec<Transition> = flop
            .outputs
            .iter()
            .map(|output| captured(data_high, output.inverting))
            .collect();
        let rising = edges.iter().filter(|&&edge| edge == Rise).count();
        let mut shares = Vec::new();
        for &slew in sweep.slews_ps {
            for &load_ff in sweep.loads_ff {
                let deck = bench.deck(
                    job, reset, None, observed, edges[0], data_high, slew, load_ff,
                )?;
                let deck = power_deck(job, deck)?;
                let outcome = assert(job, &deck)?;
                if !captured_ok(&outcome, edges[0], volts) {
                    return Err(Error::NoAssertion {
                        cell: cell.name.clone(),
                        pin: reset.pin.to_string(),
                        output: observed.pin.to_string(),
                        edge: edges[0],
                    });
                }
                let event = edge_energy(
                    job,
                    reset.pin,
                    &outcome,
                    1,
                    amperes[after],
                    load_ff * rising as f64,
                )?;
                shares.push(event / count as f64);
            }
        }
        for (output, edge) in flop.outputs.iter().zip(edges) {
            powers.push(Power {
                pin: output.pin,
                related: reset.pin,
                when: None,
                rise: (edge == Rise).then(|| shares.clone()),
                fall: (edge == Fall).then(|| shares.clone()),
            });
        }
    }
    powers.extend(pulse_powers(
        job,
        &ff.variable1,
        &flop.outputs,
        &pins,
        &states,
        &amperes,
    )?);
    Ok((leakage, powers))
}

/// The three resting states of a pulse. Releasing a reset can leave a
/// closed latch or a flip-flop storing a different bit from the initial one.
struct Pulse<'a> {
    pin: &'a str,
    first: Transition,
    from: usize,
    to: usize,
    back: usize,
}

/// Power on an input that toggles without changing the bit or any outputs,
/// or on the outputs that switch in response to an isolated reset edge.
pub(super) fn pulse_powers<'a>(
    job: &Job<'_>,
    variable: &str,
    outputs: &[Output<'a>],
    pins: &[&ResetPin<'a>],
    states: &[Rest<'a>],
    amperes: &[f64],
) -> Result<Vec<Power<'a>>, Error> {
    let cell = job.cell;
    let latch = cell.ff.is_none();
    let asserted = |r: &Rest<'_>| {
        pins.iter()
            .zip(&r.resets)
            .filter(|(pin, (_, high))| pin.active_high == *high)
            .count()
    };
    let levels: Vec<Vec<bool>> = states
        .iter()
        .map(|r| {
            let both = asserted(r) == 2;
            outputs
                .iter()
                .map(|output| {
                    if both {
                        output.both_high.expect("both controls asserted")
                    } else {
                        r.state_high != output.inverting
                    }
                })
                .collect()
        })
        .collect();
    let index = |r: &Rest<'_>| states.iter().position(|s| s == r);
    let mut pulses = Vec::new();
    for (from, state) in states.iter().enumerate() {
        let mut holding = |pin, first, other: Rest<'a>| {
            if let Some(to) = index(&other) {
                pulses.push(Pulse {
                    pin,
                    first,
                    from,
                    to,
                    back: from,
                });
            }
        };
        if state.data_high == state.state_high {
            let mut toggled = state.clone();
            toggled.data_high = !state.data_high;
            holding(
                state.data,
                if state.data_high { Fall } else { Rise },
                toggled,
            );
        }
        let active = state.clock_high == (state.clock_edge == Rise);
        let held = asserted(state) > 0;
        if held && !active {
            let mut toggled = state.clone();
            toggled.clock_high = !state.clock_high;
            holding(state.clock, state.clock_edge, toggled);
        }
        for (i, reset) in pins.iter().enumerate() {
            if state.resets[i].1 == reset.active_high {
                continue;
            }
            let mut driven = state.resets.clone();
            driven[i].1 = reset.active_high;
            // An asserted control (or both together) forces a unique rest.
            let to = states
                .iter()
                .position(|s| {
                    s.clock_high == state.clock_high
                        && s.data_high == state.data_high
                        && s.resets == driven
                })
                .expect("a resting state for every asserted combination");
            let keeps_bit = states[to].state_high == state.state_high;
            let keeps_outputs = levels[to] == levels[from];
            if keeps_outputs && !keeps_bit {
                // The bit changes internally, but no external output switches.
                continue;
            }
            if !keeps_outputs && !latch && !active && !held {
                // The original unconditional flip-flop assertion group covers this edge.
                continue;
            }
            let back = if held || (latch && active) || keeps_bit {
                from
            } else {
                let mut released = state.clone();
                released.state_high = states[to].state_high;
                index(&released).expect("the cell retains the reset bit")
            };
            pulses.push(Pulse {
                pin: reset.pin,
                first: reset.assertion_edge(),
                from,
                to,
                back,
            });
        }
    }

    let mut powers = Vec::new();
    for Pulse {
        pin,
        first,
        from,
        to,
        back,
    } in pulses
    {
        let start = &states[from];
        let currents = [amperes[to], amperes[back]];
        if levels[from] == levels[to] && levels[to] == levels[back] {
            let [out, back] = pulse_energies(job, start, pin, first, None, currents, [0; 2])?;
            let (rise, fall) = if first == Rise {
                (out, back)
            } else {
                (back, out)
            };
            powers.push(Power {
                pin,
                related: pin,
                when: Some(rest_condition(cell, Some(variable), start, Some(pin))),
                rise: Some(rise),
                fall: Some(fall),
            });
            continue;
        }
        let after: Vec<_> = levels[to]
            .iter()
            .zip(&levels[back])
            .map(|(&a, &b)| [a, b])
            .collect();
        let transitions = [(&levels[from], &levels[to]), (&levels[to], &levels[back])];
        let rising = transitions.map(|(a, b)| a.iter().zip(b).filter(|(a, b)| !**a && **b).count());
        let switching = transitions.map(|(a, b)| a.iter().zip(b).filter(|(a, b)| a != b).count());
        let energies = pulse_energies(job, start, pin, first, Some(&after), currents, rising)?;
        let when = rest_condition(cell, None, start, Some(pin));
        for (i, output) in outputs.iter().enumerate() {
            let mut power = Power {
                pin: output.pin,
                related: pin,
                when: Some(when.clone()),
                rise: None,
                fall: None,
            };
            for (phase, (a, b)) in transitions.iter().enumerate() {
                if a[i] != b[i] {
                    let table = if b[i] {
                        &mut power.rise
                    } else {
                        &mut power.fall
                    };
                    *table = Some(
                        energies[phase]
                            .iter()
                            .map(|e| e / switching[phase] as f64)
                            .collect(),
                    );
                }
            }
            if power.rise.is_some() || power.fall.is_some() {
                powers.push(power);
            }
        }
    }
    Ok(powers)
}

/// Cell-wide energy of each edge, from the measured supply charge less
/// the leakage of its following rest and the load of every output that rises.
fn pulse_energies(
    job: &Job<'_>,
    from: &Rest<'_>,
    pin: &str,
    first: Transition,
    outputs_after: Option<&[[bool; 2]]>,
    amperes: [f64; 2],
    rising: [usize; 2],
) -> Result<[Vec<f64>; 2], Error> {
    let sweep = job.sweep;
    let mut pulses = Vec::new();
    for &slew in sweep.slews_ps {
        let ramps_ps = [
            job.thresholds.ramp_ps(slew, first)?,
            job.thresholds.ramp_ps(slew, other(first))?,
        ];
        for &load_ff in sweep.loads_ff {
            pulses.push(Toggle {
                from: from.clone(),
                pin,
                outputs_after,
                ramps_ps,
                load_ff,
                settle_ps: sweep.setup_hold.settled_ps.max(POWER_SETTLED_PS),
            });
        }
    }
    let readings = job.simulator.toggle(job.cell, sweep.corner, &pulses)?;
    if readings.len() != pulses.len() {
        return Err(Error::Measurement(format!(
            "{}/{pin}: expected {} toggle outcomes, got {}",
            job.cell.name,
            pulses.len(),
            readings.len()
        )));
    }
    let mut values = [Vec::new(), Vec::new()];
    for (pulse, reading) in pulses.iter().zip(readings) {
        for phase in 0..2 {
            let rest_ps = reading.rest_ps[phase];
            let energy = internal_energy(
                sweep.corner.voltage,
                reading.supply_fc[phase],
                [0.0, rest_ps],
                0.0,
                amperes[phase],
                rising[phase] != 0,
                pulse.load_ff * rising[phase] as f64,
            );
            if !energy.is_finite() || !rest_ps.is_finite() || rest_ps < 0.0 {
                return Err(Error::Measurement(format!(
                    "{}/{pin}: invalid energy from {reading:?}",
                    job.cell.name
                )));
            }
            values[phase].push(energy);
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_degradation_allows_an_increase_from_a_negative_reference() {
        let capture = |delay_ps| Outcome {
            delay_ps: Some(delay_ps),
            slew_ps: None,
            final_v: 1.2,
            clock_charge_fc: 0.0,
            data_charge_fc: 0.0,
            reset_charge_fc: 0.0,
            supply_fc: [0.0; 2],
            rest_ps: [0.0; 2],
        };
        for delay in [-20.1, -20.0, -19.0] {
            assert!(passes(&capture(delay), Rise, -20.0, 0.05, 1.2), "{delay}");
        }
        assert!(!passes(&capture(-18.99), Rise, -20.0, 0.05, 1.2));
    }
}
