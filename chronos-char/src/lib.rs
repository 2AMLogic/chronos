//! Characterize scalar cells from a Liberty skeleton and SPICE.
//!
//! [`characterize`] discovers the arcs of a combinational cell by
//! evaluating the pin functions. For each output edge and grid point it keeps
//! the largest delay over all sensitizing side inputs, with that same
//! measurement's slew. A tie keeps the first state in ascending binary order,
//! the first input being the low bit. It also measures the leakage of every
//! input state and, from the same runs as the delay, the internal energy of
//! each edge ([`internal_energy`]), and writes both as power groups.
//!
//! A cell with an `ff` group is an edge-triggered flip-flop with one clock
//! and one data input, and up to one asynchronous clear and one preset pin.
//! It receives clock-to-output delay and slew tables over clock slew and
//! output load, and setup and hold tables over clock slew and data slew that
//! [`search`] finds by bisection. The clear and preset pins are held
//! inactive for those tables; each one's recovery and removal tables over
//! clock slew and release slew come from the same search, measured with the
//! other inactive. [`SetupHold`] states when a capture passes. The assertion
//! of a pin, once a capture has settled the state opposite to the reset
//! state and the clock is at rest, gives each output a delay and slew table
//! over assertion slew and load: a `clear` arc where the output falls and a
//! `preset` arc where it rises. A flip-flop's power is the leakage of every
//! resting state, by the levels of the clock, data and asynchronous pins
//! and the stored bit, and the energy of each clock edge with the data
//! stable: a conditional `internal_power` group per stored bit on the
//! clock pin and a share of the additional capture energy on each output.
//!
//! A cell with a `latch` group is a level-sensitive latch with one enable
//! and one data input, and up to one asynchronous clear and one preset pin.
//! Its data-to-output tables are combinational measurements with the latch
//! open. Its enable-to-output tables come from captures on the opening edge
//! of the enable, and its setup and hold tables against the closing edge
//! from the same search, judged by the captured level alone. A clear or
//! preset pin gets the assertion, recovery and removal tables of a
//! flip-flop's, against the closing edge. A latch's power is the leakage of
//! every realizable resting state, by the levels of the enable, data and
//! asynchronous pins and the stored bit, which an open latch takes from its
//! data; the energy of both enable edges with the output unchanged, as a
//! conditional `internal_power` group per stored bit on the enable pin and
//! a share of an opening edge that changes the output on each output; and
//! the energy of the data through the open latch, from the runs of the
//! data-to-output tables, on each output related to the data. Both cell
//! types measure both minimum pulse widths on their clock or enable pin,
//! by bisection over the clock slew grid. They also measure isolated
//! clear and preset edges, allocating their output energy among the pins
//! that switch, and clock/enable edges during reset.
//!
//! A combinational cell with one output may give it a `three_state`
//! condition. Its data arcs are measured with the output enabled, and each
//! input of the condition that switches the output gets a
//! `three_state_enable` and a `three_state_disable` arc against a resistive
//! pull. The disabled states have their leakage measured with the output
//! held at each rail, and the released output its capacitance.
//!
//! Every asynchronous pin of a cell rests at its inactive level in a deck
//! that does not name it.
//!
//! The runner is separate from the timing engine. See the crate README for
//! the SPICE interface, measurement conventions and reproducible comparisons.

mod arcs;
mod batch;
mod flop;
mod latch;
mod ngspice;
mod pulse;
pub mod search;
mod tristate;
mod write;

pub use batch::{CellReport, CellStatus, Skeleton};
pub use ngspice::Ngspice;
pub use pulse::{PulseProbe, PulseTrial, PulseWidthReport};
pub use search::Limits;

use std::collections::BTreeMap;
use std::fmt;

use chronos::liberty::{
    Cell, Direction, Group, Item, LibertyError, Pin, SlewThresholds, TimingSense,
};
use chronos::sta::Transition::{self, Fall, Rise};

/// The process model is supplied by the simulator's input deck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// Supply voltage in volts.
    pub voltage: f64,
    /// Temperature in degrees Celsius.
    pub temperature: f64,
}

/// Both axes must be strictly increasing, with at least two points.
pub struct Sweep<'a> {
    pub corner: Corner,
    /// Input transitions in the library's slew convention, in ps. For a
    /// flip-flop they are the clock slews of every table, the data slews of
    /// the setup and hold tables, the release slews of the recovery and
    /// removal tables and the assertion slews of the tables from its clear
    /// or preset pins. For a latch they are the enable slews of every
    /// table, the data slews of its setup and hold tables and the release
    /// and assertion slews of its clear or preset pins.
    pub slews_ps: &'a [f64],
    /// External capacitive loads in fF.
    pub loads_ff: &'a [f64],
    /// How the setup, hold, recovery and removal margins of a flip-flop are
    /// searched, and those of a latch. Pulse widths use the same settled
    /// time for the widest pulse and the same search resolution.
    pub setup_hold: SetupHold,
}

/// How the setup and hold margins of a flip-flop are searched, and when a
/// capture passes. The recovery and removal margins of its clear or preset
/// pin are searched with the same settings, as are the setup and hold
/// margins of a latch, which are judged by the level alone.
///
/// A trial gives the measured clock edge one constrained data transition at
/// a margin from it: before the edge for setup, after it for hold. The data
/// holds its first level through an earlier initializing edge, so the output
/// starts at that level. In a setup trial the constrained transition comes
/// first and the data returns to its first level after a settled margin.
/// In a hold trial the data first changes a settled margin before the edge
/// and the constrained transition is its return. The data has settled at the
/// initializing edge either way, and in a hold trial at the measured edge as
/// well, so neither search depends on the other's result.
///
/// A capture passes when the output ends within 5 % of the supply at the rail
/// opposite to its start. Its clock-to-output delay may exceed the settled
/// delay by at most `degradation` times the magnitude of that delay. A
/// recovery or removal trial is judged by the level alone, and so is a setup
/// or hold trial of a latch, whose output follows its data while the enable
/// keeps it open.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupHold {
    /// The bracket the search starts from, how far it widens and when it
    /// stops. The limit must be below `settled_ps`.
    pub limits: Limits,
    /// Allowable delay increase as a fraction of the absolute settled delay.
    pub degradation: f64,
    /// Minimum separation in ps between a settled data crossing and the
    /// measured clock crossing. Slow ramps can extend this margin so the
    /// two data transitions stay distinct even at the search limit.
    pub settled_ps: f64,
}

impl SetupHold {
    /// A bracket from 0 to 32 ps that widens to 250 ps and stops within
    /// 0.1 ps, a 5 % delay increase and a 500 ps settled time.
    pub const DEFAULT: Self = Self {
        limits: Limits {
            bracket_ps: [0.0, 32.0],
            limit_ps: 250.0,
            resolution_ps: 0.1,
        },
        degradation: 0.05,
        settled_ps: 500.0,
    };
}

/// One full-swing linear ramp and the voltages at which to measure it.
#[derive(Debug)]
pub struct Stimulus<'a> {
    pub input: &'a str,
    pub output: &'a str,
    /// Side inputs held at the supply voltage. Other side inputs are
    /// grounded.
    pub high: &'a [&'a str],
    /// Drive each pin in `high` from a source of its own instead of tying
    /// it to the supply, so that its current is not in the supply charge.
    pub high_apart: bool,
    pub input_edge: Transition,
    pub output_edge: Transition,
    /// Full rail-to-rail duration, in ps.
    pub ramp_ps: f64,
    pub load_ff: f64,
    /// The resistive pull on the output of a tri-state enable or disable
    /// run, and `None` for an output that carries its load alone.
    pub pull: Option<Pull>,
    /// Further output pins that each carry `load_ff` as well, for a reading
    /// of the whole cell's supply charge with all its outputs loaded.
    pub also_loaded: &'a [&'a str],
    pub input_v: f64,
    pub output_v: f64,
    /// The first and last slew crossings in time order.
    pub slew_from_v: f64,
    pub slew_to_v: f64,
}

/// A resistor from a three-state output to one rail. The output must start
/// within 5 % of the supply of the rail opposite to `output_edge`'s end: of
/// the pull's rail before an enable and of the driven rail before a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pull {
    /// The resistor goes to the supply, and otherwise to ground.
    pub to_supply: bool,
    /// The run releases the output. Only the delay is measured, to the last
    /// crossing of `output_v`, and `slew_ps` is zero. The run must end with
    /// the output past `output_v`.
    pub release: bool,
}

/// A released output has let go when it has moved this fraction of the
/// supply from the rail it drove toward the pull's.
const RELEASE_SWING: f64 = 0.1;

/// An input state of a three-state cell that releases `output`, with the
/// output held at one rail.
#[derive(Debug, Clone, PartialEq)]
pub struct Held<'a> {
    pub output: &'a str,
    /// The inputs tied to the supply. Other inputs are grounded.
    pub high: Vec<&'a str>,
    /// The level the output is held at, or ramps to.
    pub output_high: bool,
}

/// One transient measurement, before applying the library's slew derate.
#[derive(Debug, Clone, Copy)]
pub struct Measurement {
    pub delay_ps: f64,
    pub slew_ps: f64,
    /// Signed integral of the switching source current, in femtocoulombs.
    pub charge_fc: f64,
    /// Charge the cell drew from the supply over the whole run, in
    /// femtocoulombs: positive when the cell consumes. It still holds the
    /// leakage current of the rests in `rest_ps`.
    pub supply_fc: f64,
    /// How long the input rested at its first level before its ramp began,
    /// and how long the run continued after the ramp ended, in ps.
    pub rest_ps: [f64; 2],
}

/// The energy a cell consumes inside on one output edge, in femtojoules, from
/// the supply charge of its run: the charge times the supply, less the
/// leakage `before_a` and `after_a` amperes draw over the two rests of
/// `rest_ps` ps, less the energy the supply delivered to a load of `load_ff`
/// femtofarads when the output rises. A fall returns the load's charge to
/// ground, which costs the supply nothing. The value is positive when the
/// cell consumes and is not cut off at zero: a cell that dissipates nothing
/// on an edge reads the leakage estimate, of either sign.
pub fn internal_energy(
    volts: f64,
    supply_fc: f64,
    rest_ps: [f64; 2],
    before_a: f64,
    after_a: f64,
    rising: bool,
    load_ff: f64,
) -> f64 {
    // Amperes times volts times picoseconds is a thousand femtojoules.
    supply_fc * volts
        - 1000.0 * volts * (before_a * rest_ps[0] + after_a * rest_ps[1])
        - if rising { load_ff * volts * volts } else { 0.0 }
}

/// One clocked capture attempt of a sequential cell: a flip-flop at its
/// clock, or a latch at its enable.
///
/// The clock rests at its inactive level, takes its active edge at
/// `clock_at_ps[0]` and again at `clock_at_ps[2]`, and returns to the
/// inactive level at `clock_at_ps[1]` in between. The data holds
/// `data_high` until its first transition, changes at the first crossing of
/// `data_at_ps` and returns at the second when there is one, or holds it
/// throughout when `data_at_ps` is `None`. An asynchronous clear or preset
/// pin, when `reset` names one, is driven as that says: asserted throughout,
/// or asserted until a release; every asynchronous pin of the cell it does
/// not name rests at its inactive level. Active clock ramps take
/// `clock_ramp_ps`, the return takes `clock_return_ramp_ps`, and data ramps
/// take `data_ramp_ps`. The output is left to settle past `horizon_ps`
/// before its final level is read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capture<'a> {
    pub clock: &'a str,
    pub data: &'a str,
    pub output: &'a str,
    /// The clock edge that captures.
    pub clock_edge: Transition,
    /// The edge the output takes when the capture succeeds.
    pub output_edge: Transition,
    /// The crossings of the initializing active clock edge, of the inactive
    /// edge that follows it, and of the measured active edge.
    pub clock_at_ps: [f64; 3],
    /// The level of the data until its first transition.
    pub data_high: bool,
    /// The threshold crossings of the data transitions, in time order: the
    /// one that leaves `data_high`, and the return to `data_high` when the
    /// data makes one, as a latch's does not after the enable opens it.
    /// `None` when the data holds `data_high` throughout.
    pub data_at_ps: Option<(f64, Option<f64>)>,
    /// A time by which every ramp has ended. The settled reference and all
    /// trials of a table point share it, whatever margin they try, so that
    /// each gives the output the same time after the measured edge.
    pub horizon_ps: f64,
    /// Full rail-to-rail durations, in ps. The data's is unread when the
    /// data holds its level.
    pub clock_ramp_ps: f64,
    pub clock_return_ramp_ps: f64,
    pub data_ramp_ps: f64,
    pub load_ff: f64,
    /// Load every output equally for cell-wide energy measurements. Timing
    /// captures load only the observed output.
    pub load_all_outputs: bool,
    /// The input threshold voltages of a rising and a falling crossing.
    pub rise_v: f64,
    pub fall_v: f64,
    pub output_v: f64,
    /// The first and last slew crossings in time order.
    pub slew_from_v: f64,
    pub slew_to_v: f64,
    /// The asynchronous clear or preset pin of the cell that asserts in the
    /// capture, when one does.
    pub reset: Option<Reset<'a>>,
}

/// How a capture drives the asynchronous clear or preset pin of a cell that
/// asserts in it, which asserts its reset while the pin is high when
/// `active_high` and while it is low otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reset<'a> {
    /// Held asserted throughout.
    Asserted { pin: &'a str, active_high: bool },
    /// Asserted from the start until the threshold crossing `release_at_ps`
    /// of its release to the inactive level, a ramp of `ramp_ps` ps.
    Released {
        pin: &'a str,
        active_high: bool,
        release_at_ps: f64,
        ramp_ps: f64,
    },
}

impl Reset<'_> {
    /// The pin and whether it asserts while high.
    pub fn pin(&self) -> (&str, bool) {
        match *self {
            Self::Asserted { pin, active_high }
            | Self::Released {
                pin, active_high, ..
            } => (pin, active_high),
        }
    }

    /// The crossing of its release and the duration of that ramp, when it
    /// releases.
    pub fn release(&self) -> Option<(f64, f64)> {
        match *self {
            Self::Released {
                release_at_ps,
                ramp_ps,
                ..
            } => Some((release_at_ps, ramp_ps)),
            _ => None,
        }
    }
}

/// One assertion of the asynchronous clear or preset pin of a sequential
/// cell, with the clock at rest: the deck of the delay from the pin to an
/// output.
///
/// The clock takes `clock_edge` at `clock_at_ps[0]` and returns to its
/// starting level at `clock_at_ps[1]`. For a flip-flop the first edge
/// captures the data. For a latch the return opens or closes the latch
/// according to which enable level the assertion exercises. The data holds
/// `data_high` throughout. Once the clock and output have settled, the pin
/// moves from its inactive level over a ramp of `ramp_ps` ps that crosses
/// the input threshold at `assert_at_ps`, then holds the asserted level.
/// The output settles past `horizon_ps` before its final level is read.
/// Every asynchronous pin of the cell other than `pin` and `asserted` rests
/// at its inactive level. The same deck gives the energy of the event: the
/// supply charge from the start of the assertion ramp to the end of the run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Assertion<'a> {
    pub clock: &'a str,
    pub data: &'a str,
    pub output: &'a str,
    /// The first clock or enable edge.
    pub clock_edge: Transition,
    /// The edge the output takes when the pin asserts.
    pub output_edge: Transition,
    /// The crossings of the initializing edge and the return edge.
    pub clock_at_ps: [f64; 2],
    /// The level of the data throughout.
    pub data_high: bool,
    /// The asynchronous clear or preset pin, which asserts its reset while
    /// high when `active_high` and while it is low otherwise.
    pub pin: &'a str,
    pub active_high: bool,
    /// The other asynchronous pin of a cell with both a clear and a preset,
    /// given by name and active polarity. Its ramp has the same rail-to-rail
    /// duration and threshold crossing time as the first pin's ramp.
    /// `None` leaves every other pin inactive.
    pub asserted: Option<(&'a str, bool)>,
    /// The crossing of the assertion, which enters the asserted level, and
    /// the full rail-to-rail duration of its ramp, in ps.
    pub assert_at_ps: f64,
    pub ramp_ps: f64,
    /// A time by which every ramp has ended.
    pub horizon_ps: f64,
    /// The full rail-to-rail duration of each clock ramp, in ps.
    pub clock_ramp_ps: f64,
    pub load_ff: f64,
    /// Load every output equally for cell-wide energy measurements. Timing
    /// assertions load only the observed output.
    pub load_all_outputs: bool,
    /// The input threshold voltages of a rising and a falling crossing.
    pub rise_v: f64,
    pub fall_v: f64,
    pub output_v: f64,
    /// The first and last slew crossings in time order.
    pub slew_from_v: f64,
    pub slew_to_v: f64,
}

/// What one capture or assertion produced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    /// Delay from the measured input crossing to the output threshold, or
    /// `None` when the output transition could not be measured.
    pub delay_ps: Option<f64>,
    /// Time between the output slew thresholds, or `None` when the output
    /// transition could not be measured.
    pub slew_ps: Option<f64>,
    /// The output voltage at the end of the run, in volts. It and any delay
    /// must be finite, or characterization fails.
    pub final_v: f64,
    /// Signed integral of the clock source current around the measured edge,
    /// in femtocoulombs. Zero for an assertion, whose clock only captures
    /// beforehand and then rests.
    pub clock_charge_fc: f64,
    /// Signed integral of the data source current around its first
    /// transition, in femtocoulombs, or zero when the data does not
    /// transition.
    pub data_charge_fc: f64,
    /// Signed integral of the reset source current around its release, or
    /// around its assertion, in femtocoulombs, or zero when the pin does
    /// neither.
    pub reset_charge_fc: f64,
    /// Charge the cell drew from the supply around the inactive edge that
    /// returns the clock and around the measured active edge, in
    /// femtocoulombs: positive when the cell consumes. The first window runs
    /// from the start of the return ramp to the start of the next ramp of
    /// the deck, the second from the start of the measured ramp to the end
    /// of the run. Each still holds the leakage current the cell draws over
    /// the rest that follows its ramp, of `rest_ps` picoseconds. An
    /// assertion has no return window: its second window runs from the
    /// start of the assertion ramp to the end of the run.
    pub supply_fc: [f64; 2],
    /// How long the cell rested after the return ramp, within its window,
    /// and after the measured ramp, or the assertion ramp, until the end of
    /// the run, in ps.
    pub rest_ps: [f64; 2],
}

/// A resting state of a sequential cell: the level its clock and data pins
/// hold and the bit it stores. For a latch, `clock` is its enable,
/// `clock_edge` the edge that opens it, and an open latch stores its data
/// unless an asynchronous pin is asserted, so a state with the enable at
/// the level that opens the latch and the pins inactive must have
/// `data_high` equal to `state_high`.
#[derive(Debug, Clone, PartialEq)]
pub struct Rest<'a> {
    /// The clock pin.
    pub clock: &'a str,
    /// The clock edge that captures.
    pub clock_edge: Transition,
    /// The data pin.
    pub data: &'a str,
    /// The physical level the clock rests at, independent of its active edge.
    pub clock_high: bool,
    /// The level the data pin rests at.
    pub data_high: bool,
    /// The stored bit.
    pub state_high: bool,
    /// The durations in ps of the ramps that bring the cell to the state.
    pub clock_ramp_ps: f64,
    pub data_ramp_ps: f64,
    /// Each asynchronous clear or preset pin of the cell and its physical
    /// level (high if true), held throughout the measurement, in the order
    /// the cell declares its pins; empty when the cell has none.
    pub resets: Vec<(&'a str, bool)>,
}

/// One input of a sequential cell moving away from a resting state and back
/// to measure the internal energy of the two edges.
///
/// The cell is brought to `from` as for a resting measurement. `pin`, the
/// data, asynchronous or clock/enable pin, then takes the other level over a ramp
/// of `ramps_ps[0]` ps, rests, and returns over a ramp of `ramps_ps[1]` ps.
/// Every other input keeps its level. Each edge is followed by a rest of at
/// least `settle_ps`, and every output carries `load_ff`.
#[derive(Debug, Clone, PartialEq)]
pub struct Toggle<'a> {
    pub from: Rest<'a>,
    /// Expected levels after the outward and return edges, in output declaration
    /// order. On a reset pulse, releasing a closed latch or flip-flop can
    /// leave the bit at its reset level. `None` requires every output to hold.
    pub outputs_after: Option<&'a [[bool; 2]]>,
    pub pin: &'a str,
    pub ramps_ps: [f64; 2],
    pub settle_ps: f64,
    pub load_ff: f64,
}

/// What one [`Toggle`] drew from the supply, for its first edge and then its
/// return edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Toggled {
    /// Charge in femtocoulombs, positive when the cell consumes, from the
    /// start of each ramp to the start of the next one, or to the end of the
    /// run. It still holds the leakage current of the rest in `rest_ps`.
    pub supply_fc: [f64; 2],
    /// How long the cell rested after each ramp within its window, in ps.
    pub rest_ps: [f64; 2],
}

/// Simulate independent transitions. Return one measurement per stimulus,
/// in request order, or an error if any measurement cannot be made.
pub trait Simulator {
    /// Check that each Liberty cell can select a distinct model in this backend.
    fn validate_cells(&self, _cells: &[Cell]) -> Result<(), Error> {
        Ok(())
    }

    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error>;

    /// Find the current each input state draws from the supply at its
    /// operating point, in amperes, one per state in request order. The
    /// inputs each state names are tied to the supply and the others to
    /// ground; the outputs carry no load.
    fn leakage(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _states: &[&[&str]],
    ) -> Result<Vec<f64>, Error> {
        Err(Error::Simulation(
            "power tables need a simulator that measures leakage".into(),
        ))
    }

    /// The current each state with a released output draws from the supply
    /// at its operating point, in amperes, one per state in request order,
    /// the output tied to the rail the state names.
    fn held_leakage(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _states: &[Held<'_>],
    ) -> Result<Vec<f64>, Error> {
        Err(Error::Simulation(
            "three-state cells need a simulator that holds a released output".into(),
        ))
    }

    /// Ramp a released output to the rail each state names, from the other,
    /// over `ramp_ps` ps, and return the charge its source delivers in
    /// femtocoulombs, of either sign, one per state in request order. A
    /// steady current the source conducts is not part of the charge.
    fn held_charge(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _ramp_ps: f64,
        _states: &[Held<'_>],
    ) -> Result<Vec<f64>, Error> {
        Err(Error::Simulation(
            "three-state cells need a simulator that drives a released output".into(),
        ))
    }

    /// Bring a sequential cell to each resting state in `states` and find
    /// the current it then draws from the supply at rest, in amperes, one
    /// per state in request order. The outputs carry no load. Verify that
    /// they show the state each one requests throughout the current
    /// measurement and return a measurement error if the cell did not hold
    /// it: the stored bit, or the state its asynchronous pins hold it in.
    /// For a latch the clock of a state is its enable and its edge the one
    /// that opens the latch; a state with the enable at that level must
    /// have the bit equal to the data unless a pin is asserted, and with a
    /// pin asserted the bit must be the state the pin forces, whatever the
    /// data.
    ///
    /// The default returns [`Error::RestingUnsupported`]. A flip-flop then
    /// fails, and a latch is written with its timing tables alone. Any other
    /// error fails either cell.
    fn resting(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _states: &[Rest<'_>],
    ) -> Result<Vec<f64>, Error> {
        Err(Error::RestingUnsupported)
    }

    /// Simulate isolated input edges of a sequential cell, one outcome per
    /// toggle in request order. Verify every output against the initial state
    /// and the requested levels after each edge. An output that should hold
    /// must stay on its side of half supply throughout that edge.
    fn toggle(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _toggles: &[Toggle<'_>],
    ) -> Result<Vec<Toggled>, Error> {
        Err(Error::Simulation(
            "power tables need a simulator that toggles the input pins".into(),
        ))
    }

    /// Simulate clocked captures of a sequential cell. Return one outcome
    /// per capture, in request order. A capture whose output never crosses
    /// is an outcome without a delay, not an error.
    fn capture(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _captures: &[Capture],
    ) -> Result<Vec<Outcome>, Error> {
        Err(Error::Simulation(
            "sequential cells need a simulator that captures them".into(),
        ))
    }

    /// Drive the clock and data waveforms of a pulse-width trial with all
    /// asynchronous pins inactive. Return the voltage requested by its
    /// [`PulseProbe`] and the settled voltage after the horizon, in that order.
    fn pulse(&self, _cell: &Cell, _corner: Corner, _trial: &PulseTrial) -> Result<[f64; 2], Error> {
        Err(Error::Simulation(
            "sequential cells need clock pulse measurements".into(),
        ))
    }

    /// Simulate assertions of the asynchronous clear or preset pin of a
    /// sequential cell. Return one outcome per assertion, in request order,
    /// each delay measured from the crossing of the assertion to that of
    /// the output edge. Measure all three output crossings on the same
    /// transition into the reset state, searching from the start of the
    /// assertion ramp. If the output has not settled at the opposite rail
    /// at that point or the transition cannot be measured, return an
    /// outcome without a delay. Also return in `supply_fc[1]` the supply
    /// charge from the start of the assertion ramp to the end of the run,
    /// and in `rest_ps[1]` the time from the end of the ramp to the end of
    /// the run, from which the energy of the event is read.
    fn assert(
        &self,
        _cell: &Cell,
        _corner: Corner,
        _assertions: &[Assertion],
    ) -> Result<Vec<Outcome>, Error> {
        Err(Error::Simulation(
            "asynchronous pins need a simulator that asserts them".into(),
        ))
    }
}

/// A failed measurement refuses the entire cell.
#[derive(Debug)]
pub enum Error {
    Liberty(Box<LibertyError>),
    Invalid(String),
    UnusedInput {
        cell: String,
        pin: String,
    },
    AmbiguousSubcircuit(String),
    Simulation(String),
    /// Starting ngspice or exchanging a deck and its output failed.
    SimulatorIo(std::io::Error),
    /// The simulator does not measure the leakage of sequential resting states.
    RestingUnsupported,
    Measurement(String),
    /// A setup, hold, recovery or removal search found no margin with one
    /// verdict up to its limit, so the table point has no value.
    NoBracket {
        cell: String,
        /// The pin whose table holds the point: the data pin, or the clear
        /// or preset pin of a recovery or removal check.
        pin: String,
        check: Check,
        /// The data edge whose table holds the point: the release edge of
        /// the clear or preset pin for a recovery or removal check.
        edge: Transition,
        clock_slew_ps: f64,
        /// The data or release slew of the point.
        data_slew_ps: f64,
        /// The verdict no margin had.
        missing: search::Missing,
        limit_ps: f64,
    },
    /// A pulse has no failing width at the waveform floor or no passing
    /// width at the upper limit.
    NoPulseBracket {
        cell: String,
        pin: String,
        /// The edge that begins the pulse (rise for high, fall for low).
        edge: Transition,
        clock_slew_ps: f64,
        missing: search::Missing,
        floor_ps: f64,
        limit_ps: f64,
    },
    /// The settled reference of a latch's setup or hold search ended at the
    /// level the data returned to after the enable closed: the latch stays
    /// transparent and holds nothing, so no margin can be found.
    Transparent {
        cell: String,
        /// The output that followed the data.
        pin: String,
    },
    /// The output transition from a flip-flop's clear or preset pin could
    /// not be measured between the expected initial and final levels.
    NoAssertion {
        cell: String,
        /// The clear or preset pin.
        pin: String,
        /// The output that did not switch.
        output: String,
        /// The edge the output was to take.
        edge: Transition,
    },
    /// With both the clear and the preset of a cell asserted, an output did
    /// not end at the level its function gives on the `clear_preset_var1`
    /// and `clear_preset_var2` attributes.
    ResetLevels {
        cell: String,
        /// The clear and the preset pin.
        clear: String,
        preset: String,
        /// The output that did not take its level.
        output: String,
        /// The level the output was to take.
        edge: Transition,
        /// The voltage it ended at.
        reading: f64,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Liberty(e) => e.fmt(f),
            Self::Invalid(s) => write!(f, "invalid characterization input: {s}"),
            Self::UnusedInput { cell, pin } => {
                write!(f, "no output of {cell} depends on input {pin}")
            }
            Self::AmbiguousSubcircuit(name) => {
                write!(
                    f,
                    "ambiguous ngspice subcircuit {name:?} (names are case-insensitive)"
                )
            }
            Self::SimulatorIo(e) => write!(f, "ngspice: {e}"),
            Self::Simulation(s) => write!(f, "simulation failed: {s}"),
            Self::RestingUnsupported => write!(
                f,
                "simulation failed: power tables need a simulator that measures the leakage of a resting state"
            ),
            Self::Measurement(s) => write!(f, "measurement failed: {s}"),
            Self::NoBracket {
                cell,
                pin,
                check,
                edge,
                clock_slew_ps,
                data_slew_ps,
                missing,
                limit_ps,
            } => write!(
                f,
                "no {missing} margin for the {check} {} of {cell}/{pin} at clock slew \
                 {clock_slew_ps} ps and {} slew {data_slew_ps} ps within {limit_ps} ps",
                constraint_name(*edge),
                check.slew()
            ),
            Self::NoPulseBracket {
                cell,
                pin,
                edge,
                clock_slew_ps,
                missing,
                floor_ps,
                limit_ps,
            } => write!(
                f,
                "{cell}/{pin}: no {missing} {} pulse width at clock slew {clock_slew_ps} ps \
                 (waveform floor {floor_ps} ps, search limit {limit_ps} ps)",
                if *edge == Rise { "high" } else { "low" }
            ),
            Self::Transparent { cell, pin } => write!(
                f,
                "{cell} stays transparent after its enable closes: {pin} followed the data"
            ),
            Self::NoAssertion {
                cell,
                pin,
                output,
                edge,
            } => write!(
                f,
                "{cell}/{output} {edge}: could not measure the output transition when {pin} asserted"
            ),
            Self::ResetLevels {
                cell,
                clear,
                preset,
                output,
                edge,
                reading,
            } => write!(
                f,
                "{cell}/{output}: ends at {reading} V with {clear} and {preset} asserted, where its \
                 clear_preset_var levels make it {edge}"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<LibertyError> for Error {
    fn from(e: LibertyError) -> Self {
        Self::Liberty(Box::new(e))
    }
}

/// A constraint table of a sequential cell: setup or hold on the data pin
/// of a flip-flop or a latch, or recovery or removal on the asynchronous
/// clear or preset pin of either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Setup,
    Hold,
    Recovery,
    Removal,
}

impl Check {
    /// The slew of the constrained pin along the second axis of its tables,
    /// as an error names it.
    fn slew(self) -> &'static str {
        match self {
            Self::Setup | Self::Hold => "data",
            Self::Recovery | Self::Removal => "release",
        }
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Setup => "setup",
            Self::Hold => "hold",
            Self::Recovery => "recovery",
            Self::Removal => "removal",
        })
    }
}

/// The other edge.
pub(crate) fn other(edge: Transition) -> Transition {
    match edge {
        Rise => Fall,
        Fall => Rise,
    }
}

/// Fraction of a rail-to-rail ramp before it crosses the input threshold.
fn ramp_lead(edge: Transition, rise_v: f64, fall_v: f64, supply_v: f64) -> f64 {
    match edge {
        Rise => rise_v / supply_v,
        Fall => 1.0 - fall_v / supply_v,
    }
}

fn constraint_name(edge: Transition) -> &'static str {
    match edge {
        Rise => "rise_constraint",
        Fall => "fall_constraint",
    }
}

/// One constraint table point that was searched: setup, hold, recovery or
/// removal.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchReport {
    pub cell: String,
    /// The pin whose table holds the point: the data pin, or the clear or
    /// preset pin.
    pub pin: String,
    pub check: Check,
    /// The data edge whose table holds the point: the release edge of the
    /// clear or preset pin for a recovery or removal check.
    pub edge: Transition,
    pub clock_slew_ps: f64,
    /// The data or release slew of the point.
    pub data_slew_ps: f64,
    /// The margin written to the table, in ps.
    pub margin_ps: f64,
    /// Simulator runs: one settled reference and the trials of the search.
    pub runs: usize,
}

/// What characterizing the sequential cells took.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// One entry per setup, hold, recovery and removal table point, in the
    /// order the file writes them.
    pub searches: Vec<SearchReport>,
    /// One entry per high or low pulse width and clock slew.
    pub pulse_widths: Vec<PulseWidthReport>,
}

// Liberty Reference Manual R-2020.09, ch. 2, library group. The engine
// already reads the slew thresholds. Delay thresholds are in the AST only.
struct Thresholds {
    slew: SlewThresholds,
    input_rise: f64,
    input_fall: f64,
    output_rise: f64,
    output_fall: f64,
}

impl Thresholds {
    fn read(group: &Group, slew: SlewThresholds) -> Result<Self, Error> {
        let read = |name: &str| {
            let mut value = None;
            for item in &group.items {
                match item {
                    Item::Attr(a) if a.name == name && value.is_none() => {
                        value = a
                            .value
                            .unquoted()
                            .parse::<f64>()
                            .ok()
                            .filter(|v| *v > 0.0 && *v < 100.0);
                        if value.is_none() {
                            return Err(Error::Invalid(name.into()));
                        }
                    }
                    Item::Attr(a) if a.name == name => return Err(Error::Invalid(name.into())),
                    Item::ComplexAttr(a) if a.name == name => {
                        return Err(Error::Invalid(name.into()))
                    }
                    _ => {}
                }
            }
            Ok(value.unwrap_or(50.0))
        };
        Ok(Self {
            slew,
            input_rise: read("input_threshold_pct_rise")?,
            input_fall: read("input_threshold_pct_fall")?,
            output_rise: read("output_threshold_pct_rise")?,
            output_fall: read("output_threshold_pct_fall")?,
        })
    }

    fn slew_window(&self, edge: Transition) -> (f64, f64) {
        let s = self.slew;
        match edge {
            Rise => (
                s.lower_rise.min(s.upper_rise),
                s.lower_rise.max(s.upper_rise),
            ),
            Fall => (
                s.lower_fall.max(s.upper_fall),
                s.lower_fall.min(s.upper_fall),
            ),
        }
    }

    /// The full rail-to-rail duration, in ps, of a ramp whose transition
    /// between the slew thresholds of `edge` is `slew` ps.
    fn ramp_ps(&self, slew: f64, edge: Transition) -> Result<f64, Error> {
        let (start, end) = self.slew_window(edge);
        let ramp = slew * self.slew.derate * 100.0 / (end - start).abs();
        if ramp.is_finite() && ramp > 0.0 {
            Ok(ramp)
        } else {
            Err(Error::Invalid("input ramp duration".into()))
        }
    }
}

struct Timing<'a> {
    /// The pin the group sits on and its related pin.
    pin: &'a str,
    related: &'a str,
    sense: TimingSense,
    /// The `timing_type` the group states.
    timing_type: &'static str,
    /// The one output edge the arc states, when it states one alone: the
    /// edge a flip-flop's clear or preset pin drives its output to. The
    /// group then states no table of the other edge.
    alone: Option<Transition>,
    // Pairs of output rise and fall in row-major order, or, when `alone`
    // is set, that edge's measurement alone per point.
    values: Vec<Measurement>,
}

/// Internal energy in fJ by slew and load. On an output, the related pin
/// drives the measured edge. An isolated input that switches no output
/// is its own related pin. Each table follows the ordering of [`Timing::values`].
struct Power<'a> {
    pin: &'a str,
    related: &'a str,
    when: Option<String>,
    rise: Option<Vec<f64>>,
    fall: Option<Vec<f64>>,
}

impl Power<'_> {
    /// Keep the larger energy so far of output edge `edge` at grid point
    /// `i`, in point order.
    fn keep_max(&mut self, edge: Transition, i: usize, energy: f64) {
        let values = match edge {
            Rise => &mut self.rise,
            Fall => &mut self.fall,
        }
        .get_or_insert_with(Vec::new);
        if let Some(best) = values.get_mut(i) {
            *best = best.max(energy);
        } else {
            values.push(energy);
        }
    }
}

/// The leakage of a cell over its input states, in watts: one `leakage_power`
/// group per state, by its `when` condition, and the largest of them.
struct Leakage {
    states: Vec<(String, f64)>,
    largest: f64,
}

/// One `timing` group of a constraint: a setup or hold check with a table
/// per data edge, or a recovery or removal check with the table of the one
/// edge that releases its pin; row-major over the clock slews then the
/// constrained pin's slews. A minimum pulse width is one row indexed by
/// clock slew, the high pulse in `rise` and the low in `fall`.
struct Constraint<'a> {
    /// The constrained pin the group sits on and the clock it relates to.
    pin: &'a str,
    related: &'a str,
    timing_type: &'static str,
    rise: Option<Vec<f64>>,
    fall: Option<Vec<f64>>,
}

fn identifier(name: &str) -> Result<(), Error> {
    if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "expected a simple identifier, got {name:?}"
        )))
    }
}

/// The inputs that are high in the state `mask`.
fn high_inputs<'a>(inputs: &[&'a str], mask: usize) -> Vec<&'a str> {
    inputs
        .iter()
        .enumerate()
        .filter_map(|(i, &pin)| (mask & (1 << i) != 0).then_some(pin))
        .collect()
}

/// The `when` condition of an input state: each input, in pin order, or its
/// inversion, ANDed. Bit i of `mask` says input i is high.
fn condition(inputs: &[&str], mask: usize) -> String {
    inputs
        .iter()
        .enumerate()
        .map(|(i, pin)| {
            if mask & (1 << i) != 0 {
                (*pin).to_owned()
            } else {
                format!("!{pin}")
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Characterize every cell in a table-free Liberty skeleton and return
/// one Liberty file in ps and fF. Use the six unit declarations required
/// by [`chronos::liberty::Library::from_ast`], simple identifiers and up to 12 inputs per cell.
/// All output functions must depend only on scalar inputs.
///
/// A combinational cell also gets its power: a `leakage_power` group per
/// input state, from the supply current of its operating point, and an
/// `internal_power` group per arc on the output, over input slew and load.
/// Each table point holds the largest internal energy over the sensitizing
/// states: the supply charge of the delay run, less the leakage of the two
/// rests and the energy the supply delivered to the load on a rise
/// ([`internal_energy`]). The energy of a transition that leaves every
/// output unchanged is not measured.
///
/// A cell with an `ff` group is a flip-flop with one clock and one data
/// input, each output equal to the state or its inverse, and at most one
/// asynchronous clear and one preset pin, each naming one pin. It gets
/// clock-to-output tables over clock slew and load, with the data switching
/// at the clock's slew, and setup and hold tables over clock slew and data
/// slew, searched as [`Sweep::setup_hold`] says over the first output, which
/// carries the smallest load of the sweep. The clear and preset pins are
/// held inactive for all of these and each gets recovery and removal tables
/// over clock slew and release slew from the same search, with the other
/// pin inactive: the table of its release edge alone. Its input capacitance
/// is the charge of its release in the settled reference of recovery. Its
/// assertion, with the clock at rest after a capture of the state opposite
/// to the reset state, gives each output a delay and slew table over
/// assertion slew and load, the table of the output edge it drives alone: a
/// `clear` arc where the output falls and a `preset` arc where it rises,
/// `positive_unate` when the assertion and the output edge have the same
/// direction and `negative_unate` otherwise. Failure to measure a
/// transition between the expected rails is [`Error::NoAssertion`]. A cell
/// with both pins states what its two state variables are while both assert in `clear_preset_var1` and
/// `clear_preset_var2`: each `L` or `H`, and one alone means the other
/// variable is its inverse. A `N`, `T` or `X` value states no level and is
/// refused. Before any table, the bench captures each data level and asserts
/// both pins together. In each case every output must settle at the level
/// its function gives on those two values. A mismatch is [`Error::ResetLevels`].
///
/// Leakage is measured for every realizable combination of clock, data,
/// clear and preset levels and stored bit: with the pins inactive, with one
/// asserted and the bit at its reset state, and with both asserted and the
/// first state variable at its `clear_preset_var1` level. A `leakage_power`
/// group holds each resting state. Clock energy is measured with data
/// stable around the edges. The clock pin gets one
/// `internal_power` group per stored bit, with each holding edge's energy,
/// under a `when` that also requires every asynchronous pin inactive. With a
/// reset asserted, the clock groups name the data, reset levels and forced
/// bit. Each output gets one unconditional group with its equal share of the capture energy beyond
/// that hold, on each edge. The power decks load all outputs equally at
/// the table load. Every energy follows [`internal_energy`]: supply charge
/// around the edge, less the leakage of the rest that follows it, less
/// C·V² for each rising loaded output.
///
/// A cell with a `latch` group is a level-sensitive latch with one enable
/// and one data input, each output equal to the state or its inverse and
/// at most one asynchronous clear and one preset pin. `enable` names the
/// enable, negated when the latch is open while the pin is low (`E'` or
/// `!E`), and `data_in` the data. The data-to-output tables are
/// combinational measurements over data slew and load with the latch open
/// and the pins inactive. The enable-to-output tables, over enable slew
/// and load, come from captures on the opening edge of the enable with the
/// data changed while the latch was closed, at the enable's slew. The
/// setup and hold tables over enable slew and data slew are searched as
/// [`Sweep::setup_hold`] says against the closing edge, on the first output
/// at the smallest load, and judged by the captured level alone. A clear or
/// preset pin gets its assertion tables and its recovery and removal
/// tables against the closing edge as a flip-flop's do against its clock,
/// and the declared levels under simultaneous clear and preset are checked
/// with the latch open and closed, at each data level.
///
/// Leakage is measured for every realizable resting state by the enable,
/// data and asynchronous pin levels and the stored bit. An open latch
/// stores its data, so with the enable at its open level and the pins
/// inactive there is one state per data level: six states without a reset.
/// A pin asserted alone holds the bit at its reset state and both the first
/// state variable at its `clear_preset_var1` level, as for a flip-flop,
/// whether the latch is open or closed and at either data level. A
/// `leakage_power` group holds each resting state. Enable energy is
/// measured with the data at the stored bit and the pins inactive, as for
/// a flip-flop's clock: the hold decks open and close the latch on the bit
/// and the step decks open it onto the other bit. The enable pin gets one
/// `internal_power` group per stored bit with the energy of each edge,
/// under a `when` that also requires every asynchronous pin inactive, and
/// each output gets one unconditional group with its share of the opening
/// edge beyond the hold. Each output also gets one group related to the
/// data: its equal share of the internal energy of the data through the
/// open latch, the whole cell's with every output loaded. Every energy
/// follows [`internal_energy`]. On either kind of cell, outputs switched by a
/// clear or preset share the edge energy. The conditional tables name the
/// other input levels, including the enable of a latch. An open latch can
/// switch on release as it returns to its data. A simulator without
/// [`Simulator::resting`] gets a latch's timing tables alone.
///
/// Returns an error on unsupported cells, bad axes, unused inputs or any
/// failed simulation or measurement.
pub fn characterize(
    skeleton: &str,
    sweep: &Sweep,
    simulator: &impl Simulator,
) -> Result<String, Error> {
    characterize_with_report(skeleton, sweep, simulator).map(|(text, _)| text)
}

/// [`characterize`], with the number of simulator runs behind each constraint
/// table point, including minimum pulse widths.
pub fn characterize_with_report(
    skeleton: &str,
    sweep: &Sweep,
    simulator: &impl Simulator,
) -> Result<(String, Report), Error> {
    sweep.validate()?;
    // Unlike the batch command, one unreadable cell fails the whole call.
    let ast = chronos::liberty::parse(skeleton).map_err(LibertyError::from)?;
    chronos::liberty::Library::from_ast(&ast)?;
    let skeleton = Skeleton::parse(skeleton)?;
    let cells: Vec<Cell> = skeleton.cells().map(|(cell, _)| cell.clone()).collect();
    simulator.validate_cells(&cells)?;
    let mut text = write::header(&skeleton.library.name, sweep, &skeleton.thresholds);
    let mut report = Report::default();
    for (cell, group) in skeleton.cells() {
        let job = Job {
            cell,
            sweep,
            thresholds: &skeleton.thresholds,
            simulator,
        };
        job.characterize(group, &mut text, &mut report)?;
    }
    text.push_str("}\n");
    Ok((text, report))
}

impl Sweep<'_> {
    /// Check the axes, operating conditions and search settings before simulation.
    pub fn validate(&self) -> Result<(), Error> {
        if !self.corner.voltage.is_finite() || self.corner.voltage <= 0.0 {
            return Err(Error::Invalid("voltage must be positive and finite".into()));
        }
        if !self.corner.temperature.is_finite() {
            return Err(Error::Invalid("temperature must be finite".into()));
        }
        for (name, axis) in [("slews_ps", self.slews_ps), ("loads_ff", self.loads_ff)] {
            if axis.len() < 2
                || axis.iter().any(|x| !x.is_finite() || *x < 0.0)
                || axis.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(Error::Invalid(format!(
                    "{name} needs at least two finite, nonnegative, strictly increasing points"
                )));
            }
        }
        if self.slews_ps[0] == 0.0 {
            return Err(Error::Invalid("slews_ps must be positive".into()));
        }
        let search = &self.setup_hold;
        search
            .limits
            .validate()
            .map_err(|key| Error::Invalid(format!("setup_hold.limits.{key}")))?;
        if !search.settled_ps.is_finite() || search.settled_ps <= search.limits.limit_ps {
            return Err(Error::Invalid(
                "setup_hold.settled_ps must be finite and exceed limit_ps".into(),
            ));
        }
        if !search.degradation.is_finite() || search.degradation < 0.0 {
            return Err(Error::Invalid(
                "setup_hold.degradation must be nonnegative and finite".into(),
            ));
        }
        Ok(())
    }
}

fn groups<'a>(items: &'a [Item<'a>], name: &'static str) -> impl Iterator<Item = &'a Group<'a>> {
    items.iter().filter_map(move |item| match item {
        Item::Group(group) if group.name == name => Some(group),
        _ => None,
    })
}

/// Reject the raw cell constructs that the scalar writer cannot represent.
/// `state` names the state group a sequential planner accepts.
fn validate_cell(cell: &Cell, group: &Group, state: Option<&'static str>) -> Result<(), Error> {
    // Some groups (e.g. statetable and bus) are absent from the typed
    // model. Do not turn those into unconditional scalar timing arcs.
    for item in &group.items {
        if let Item::Group(child) = item {
            if !matches!(child.name, "pin" | "pg_pin") && Some(child.name) != state {
                return Err(Error::Invalid(format!(
                    "unsupported {} group in {}",
                    child.name, cell.name
                )));
            }
        }
    }
    // A sequential cell holds its state whether or not its output is
    // driven, which no planner measures.
    if state.is_some() && cell.pins.iter().any(|pin| pin.tristate) {
        return Err(Error::Invalid(format!(
            "three-state output in {}",
            cell.name
        )));
    }
    identifier(&cell.name)?;
    // The writer emits no `pg_pin` groups, so a function of the supply pins
    // would name pins the library does not declare.
    let mut states = state
        .into_iter()
        .flat_map(|name| groups(&group.items, name));
    if states.any(|g| {
        g.items
            .iter()
            .any(|item| matches!(item, Item::Attr(a) if a.name == "power_down_function"))
    }) {
        return Err(Error::Invalid(format!(
            "unsupported power_down_function in {}",
            cell.name
        )));
    }
    Ok(())
}

/// The input pin names and the output pins of a cell, in declaration order.
fn partition_pins(cell: &Cell) -> Result<(Vec<&str>, Vec<&Pin>), Error> {
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for pin in &cell.pins {
        identifier(&pin.name)?;
        match pin.direction {
            Direction::Input => inputs.push(pin.name.as_str()),
            Direction::Output => outputs.push(pin),
            _ => return Err(Error::Invalid(format!("unsupported pin {}", pin.name))),
        }
    }
    Ok((inputs, outputs))
}

struct Job<'a> {
    cell: &'a Cell,
    sweep: &'a Sweep<'a>,
    thresholds: &'a Thresholds,
    simulator: &'a dyn Simulator,
}

impl Job<'_> {
    fn characterize(
        &self,
        group: &Group,
        text: &mut String,
        report: &mut Report,
    ) -> Result<(), Error> {
        if let Some(ff) = &self.cell.ff {
            flop::characterize(self, group, ff, text, report)
        } else if let [latch] = self.cell.latches.as_slice() {
            latch::characterize(self, group, latch, text, report)
        } else {
            self.characterize_combinational(text, group)
        }
    }

    fn characterize_combinational(&self, text: &mut String, group: &Group) -> Result<(), Error> {
        let cell = self.cell;
        let arcs::Plan {
            inputs,
            arcs,
            three_state,
        } = arcs::plan(cell, group)?;
        let volts = self.sweep.corner.voltage;
        // The leakage of each input state, by its mask: bit i is input i high.
        let current = match &three_state {
            Some(t) => self.three_state_leakage(&inputs, t)?,
            None => self.leakage(&inputs, |_| true)?,
        };
        let mut caps = BTreeMap::new();
        let mut timings = Vec::new();
        let mut powers = Vec::new();
        for (output, arc) in arcs {
            let input = inputs[arc.input];
            let bit = 1 << arc.input;
            let mut timing = Timing {
                pin: output,
                related: input,
                sense: arc.sense,
                timing_type: "combinational",
                alone: None,
                values: Vec::new(),
            };
            let mut power = Power {
                pin: output,
                related: input,
                when: None,
                rise: None,
                fall: None,
            };
            for state in arc.states {
                let high: Vec<_> = inputs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &pin)| (state.high & (1 << i) != 0).then_some(pin))
                    .collect();
                let points = self.grid(input, output, &high, state.positive)?;
                for (i, value) in self
                    .simulated(input, output, &points)?
                    .into_iter()
                    .enumerate()
                {
                    let cap = value.charge_fc.abs() / volts;
                    let max: &mut f64 = caps.entry(input).or_insert(cap);
                    *max = max.max(cap);
                    if let Some(best) = timing.values.get_mut(i) {
                        if value.delay_ps > best.delay_ps {
                            *best = value;
                        }
                    } else {
                        timing.values.push(value);
                    }
                    // The input rests low before a rise and high before a fall.
                    let (low, high) = (state.high, state.high | bit);
                    let (before, after) = if points[i].input_edge == Rise {
                        (low, high)
                    } else {
                        (high, low)
                    };
                    let rising = points[i].output_edge == Rise;
                    let energy = internal_energy(
                        volts,
                        value.supply_fc,
                        value.rest_ps,
                        current[before],
                        current[after],
                        rising,
                        points[i].load_ff,
                    );
                    if !energy.is_finite() {
                        return Err(Error::Measurement(format!(
                            "{} {:?}: internal energy {energy} fJ",
                            cell.name, points[i]
                        )));
                    }
                    // The grid lists the rise and the fall of each point.
                    power.keep_max(points[i].output_edge, i / 2, energy);
                }
            }
            timings.push(timing);
            powers.push(power);
        }
        if let Some(t) = &three_state {
            self.three_state_tables(&inputs, t, &mut caps, &mut timings)?;
        }
        let leakage = Leakage {
            largest: current
                .iter()
                .copied()
                .reduce(f64::max)
                .expect("at least one input")
                * volts,
            states: current
                .iter()
                .enumerate()
                .map(|(mask, amperes)| (condition(&inputs, mask), amperes * volts))
                .collect(),
        };
        write::cell(
            text,
            cell,
            group,
            None,
            self.sweep,
            write::Tables {
                caps,
                timings,
                constraints: Vec::new(),
                leakage: Some(leakage),
                powers,
            },
        );
        Ok(())
    }

    /// The current every input state that `wanted` names by its mask draws
    /// from the supply, in amperes, in ascending mask order: bit i of the
    /// mask says input i is high.
    fn leakage(&self, inputs: &[&str], wanted: impl Fn(usize) -> bool) -> Result<Vec<f64>, Error> {
        let highs: Vec<Vec<&str>> = (0..1 << inputs.len())
            .filter(|&mask| wanted(mask))
            .map(|mask| high_inputs(inputs, mask))
            .collect();
        let states: Vec<&[&str]> = highs.iter().map(Vec::as_slice).collect();
        let amperes = self
            .simulator
            .leakage(self.cell, self.sweep.corner, &states)?;
        if amperes.len() != states.len() {
            return Err(Error::Measurement(format!(
                "{}: expected {} leakage results, got {}",
                self.cell.name,
                states.len(),
                amperes.len()
            )));
        }
        self.finite_leakage(amperes)
    }

    fn finite_leakage(&self, amperes: Vec<f64>) -> Result<Vec<f64>, Error> {
        if let Some(bad) = amperes.iter().find(|a| !a.is_finite()) {
            return Err(Error::Measurement(format!(
                "{}: leakage current {bad} A",
                self.cell.name
            )));
        }
        Ok(amperes)
    }

    /// The current every resting state of a sequential cell draws from the
    /// supply, in amperes, in request order.
    fn resting(&self, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        let amperes = self
            .simulator
            .resting(self.cell, self.sweep.corner, states)?;
        if amperes.len() != states.len() {
            return Err(Error::Measurement(format!(
                "{}: expected {} resting currents, got {}",
                self.cell.name,
                states.len(),
                amperes.len()
            )));
        }
        if let Some(bad) = amperes.iter().find(|a| !a.is_finite()) {
            return Err(Error::Measurement(format!(
                "{}: resting current {bad} A",
                self.cell.name
            )));
        }
        Ok(amperes)
    }

    /// Run one grid of a delay arc and return its measurements, in point
    /// order and with their slews in the library's convention.
    fn simulated(
        &self,
        input: &str,
        output: &str,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        let cell = self.cell;
        let values = self.simulator.simulate(cell, self.sweep.corner, points)?;
        if values.len() != points.len() {
            return Err(Error::Measurement(format!(
                "{}/{input} -> {output}: expected {} results, got {}",
                cell.name,
                points.len(),
                values.len()
            )));
        }
        values
            .into_iter()
            .enumerate()
            .map(|(i, mut value)| {
                value.slew_ps /= self.thresholds.slew.derate;
                // A release has a delay alone.
                let released = points[i].pull.is_some_and(|pull| pull.release);
                if !(value.charge_fc / self.sweep.corner.voltage).is_finite()
                    || !value.delay_ps.is_finite()
                    || !value.slew_ps.is_finite()
                    || (value.slew_ps <= 0.0 && !released)
                    || !value.supply_fc.is_finite()
                    || value
                        .rest_ps
                        .iter()
                        .any(|rest| !rest.is_finite() || *rest < 0.0)
                {
                    return Err(Error::Measurement(format!(
                        "{} {:?}: {value:?}",
                        cell.name, points[i]
                    )));
                }
                Ok(value)
            })
            .collect()
    }

    /// The stimulus grid of a delay arc from `input` to `output` with the
    /// side inputs in `high` tied to supply: every slew, load and output
    /// edge in row-major order, the input rising with the output when
    /// `positive` and falling otherwise.
    fn grid<'a>(
        &self,
        input: &'a str,
        output: &'a str,
        high: &'a [&'a str],
        positive: bool,
    ) -> Result<Vec<Stimulus<'a>>, Error> {
        let t = self.thresholds;
        let volts = |percent: f64| percent * self.sweep.corner.voltage / 100.0;
        let mut points = Vec::new();
        for &slew in self.sweep.slews_ps {
            for &load_ff in self.sweep.loads_ff {
                for output_edge in [Rise, Fall] {
                    let input_edge = if (output_edge == Rise) == positive {
                        Rise
                    } else {
                        Fall
                    };
                    let ramp_ps = t.ramp_ps(slew, input_edge)?;
                    let (from, to) = t.slew_window(output_edge);
                    points.push(Stimulus {
                        input,
                        output,
                        high,
                        high_apart: false,
                        input_edge,
                        output_edge,
                        ramp_ps,
                        load_ff,
                        pull: None,
                        also_loaded: &[],
                        input_v: volts(if input_edge == Rise {
                            t.input_rise
                        } else {
                            t.input_fall
                        }),
                        output_v: volts(if output_edge == Rise {
                            t.output_rise
                        } else {
                            t.output_fall
                        }),
                        slew_from_v: volts(from),
                        slew_to_v: volts(to),
                    });
                }
            }
        }
        Ok(points)
    }
}
