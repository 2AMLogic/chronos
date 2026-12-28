//! Flip-flops with an asynchronous clear or preset against a stand-in
//! simulator whose recovery and removal thresholds and assertion delays are
//! known: both reset polarities, both attributes and both clock edges. The
//! reset pin is held inactive for the clock-to-output, setup and hold
//! tables. A release just early enough captures late, which still passes
//! recovery: both checks are judged by the level alone, so they read the one
//! boundary of the stand-in from either side. Its assertion switches every
//! output to the reset state after a delay and with a transition of their
//! own, and an output that does not switch is a typed error naming the pin.

mod common;

use chronos::liberty::{
    parse, Cell, Expr, Library, Table, TimingArc, TimingSense, TimingType, Variable,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::search;
use chronos_char::{
    characterize, characterize_with_report, Assertion, Capture, Check, Corner, Error, Limits,
    Measurement, Outcome, Reset, Rest, SetupHold, Simulator, Stimulus, Sweep,
};
use std::cell::{Cell as Count, RefCell};
use std::collections::BTreeMap;

const LIB: &str = r#"
library (flops) {
    time_unit : "1ns"; capacitive_load_unit (1, pf);
    voltage_unit : "1V"; current_unit : "1mA";
    pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
    input_threshold_pct_rise : 90;
    input_threshold_pct_fall : 60;
    output_threshold_pct_rise : 50;
    output_threshold_pct_fall : 50;
    slew_lower_threshold_pct_rise : 20;
    slew_upper_threshold_pct_rise : 80;
    slew_lower_threshold_pct_fall : 15;
    slew_upper_threshold_pct_fall : 85;
    slew_derate_from_library : 0.8;
    cell (DFFRN) {
        ff (IQ, IQN) {
            clocked_on : "CK";
            next_state : "D";
            clear : "RN'";
        }
        pin (CK) { direction : input; }
        pin (D) { direction : input; }
        pin (RN) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
    }
    cell (DFFP) {
        ff (IQ, IQN) {
            clocked_on : "CK";
            next_state : "D";
            preset : "P";
        }
        pin (D) { direction : input; }
        pin (CK) { direction : input; }
        pin (P) { direction : input; }
        pin (QN) { direction : output; function : "IQN"; }
        pin (Q) { direction : output; function : "IQ"; }
    }
    cell (DFFNPN) {
        ff (IQ, IQN) {
            clocked_on : "!CK";
            next_state : "D";
            preset : "P'";
        }
        pin (P) { direction : input; }
        pin (CK) { direction : input; }
        pin (D) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
    }
    cell (DFFR) {
        ff (IQ, IQN) {
            clocked_on : "CK";
            next_state : "D";
            clear : "R";
        }
        pin (R) { direction : input; }
        pin (CK) { direction : input; }
        pin (D) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
    }
}"#;

const SETTINGS: SetupHold = SetupHold {
    limits: Limits {
        bracket_ps: [0.0, 16.0],
        limit_ps: 40.0,
        resolution_ps: 0.5,
    },
    degradation: 0.05,
    settled_ps: 100.0,
};

const SWEEP: Sweep = Sweep {
    corner: Corner {
        voltage: 1.0,
        temperature: 25.0,
    },
    slews_ps: &[10.0, 25.0, 40.0],
    loads_ff: &[1.0, 4.0],
    setup_hold: SETTINGS,
};

// The margin each setup and hold check passes from, by data edge, as in
// the sequential tests.
const DATA_THRESHOLDS: [[f64; 2]; 2] = [[20.0, 15.0], [-5.0, 3.0]];

// How long before the measured edge, in ps, the reset pin must release for
// the edge to capture, by release edge: recovery passes at or above this
// margin and removal strictly above its negation. A release less than twice
// this early captures late, at twice the settled delay.
const CAPTURE: [f64; 2] = [10.0, 18.0];

// The reset pin's source delivers this many femtocoulombs per ps of its
// release ramp, and per ps of its assertion ramp.
const RESET_CHARGE: f64 = 3.0;

// The delay and the transition, in ps and before the library's derate, the
// stand-in reports for an assertion, by the ramp of its slew in ps and the
// load in fF: a delay apart from a capture's, and a transition longer than
// any capture's at any ramp of the grid, so that it is the largest at an
// output under `Max`, and the one there, whatever the clock's slew.
const ASSERTED_DELAY: f64 = 30.0;
const ASSERTED_SLEW: f64 = 200.0;

/// One flip-flop of the skeleton: its reset pin and polarity, the state the
/// reset holds, its clock edge, and whether its first output inverts.
struct Flop {
    cell: &'static str,
    pin: &'static str,
    rising: bool,
    active_high: bool,
    state_high: bool,
    inverting: bool,
    outputs: usize,
}

const FLOPS: [Flop; 4] = [
    Flop {
        cell: "DFFRN",
        pin: "RN",
        rising: true,
        active_high: false,
        state_high: false,
        inverting: false,
        outputs: 1,
    },
    Flop {
        cell: "DFFP",
        pin: "P",
        rising: true,
        active_high: true,
        state_high: true,
        inverting: true,
        outputs: 2,
    },
    Flop {
        cell: "DFFNPN",
        pin: "P",
        rising: false,
        active_high: false,
        state_high: true,
        inverting: false,
        outputs: 1,
    },
    Flop {
        cell: "DFFR",
        pin: "R",
        rising: true,
        active_high: true,
        state_high: false,
        inverting: false,
        outputs: 1,
    },
];

impl Flop {
    /// The edge on which its pin releases: a rise of an active-low pin and
    /// a fall of an active-high one.
    fn release(&self) -> Transition {
        if self.active_high {
            Fall
        } else {
            Rise
        }
    }

    fn get(name: &str) -> &'static Self {
        FLOPS
            .iter()
            .find(|f| f.cell == name)
            .expect("a reset flip-flop")
    }
}

fn index(edge: Transition) -> usize {
    usize::from(edge == Fall)
}

fn other(edge: Transition) -> Transition {
    if edge == Rise {
        Fall
    } else {
        Rise
    }
}

fn data_threshold(check: Check, edge: Transition) -> f64 {
    DATA_THRESHOLDS[usize::from(check == Check::Hold)][index(edge)]
}

fn reset_threshold(check: Check, edge: Transition) -> f64 {
    match check {
        Check::Recovery => CAPTURE[index(edge)],
        Check::Removal => -CAPTURE[index(edge)],
        _ => panic!("not a reset check"),
    }
}

fn data_passes(check: Check, edge: Transition, margin: f64) -> bool {
    margin >= data_threshold(check, edge)
}

fn reset_passes(check: Check, edge: Transition, margin: f64) -> bool {
    match check {
        Check::Recovery => margin >= reset_threshold(check, edge),
        Check::Removal => margin > reset_threshold(check, edge),
        _ => panic!("not a reset check"),
    }
}

// The full-swing ramp of a transition of `slew` ps in the skeleton's
// convention: a derate of 0.8 over a 60 % rise window and a 70 % fall window.
fn ramp(slew: f64, edge: Transition) -> f64 {
    slew * 0.8 * 100.0 / if edge == Rise { 60.0 } else { 70.0 }
}

// The settled delay the stand-in reports for a capture.
fn settled_delay(clock_ramp_ps: f64, data_ramp_ps: f64, load_ff: f64) -> f64 {
    50.0 + clock_ramp_ps + data_ramp_ps + load_ff
}

/// How the stand-in's flip-flops answer a reset: by the thresholds; never
/// capturing, so that the settled release of recovery fails; capturing
/// with the reset asserted, so that the reference of removal fails; or,
/// when the pin asserts, never switching the output, or switching it only
/// part of the way to the reset level.
#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Model,
    NeverCaptures,
    CapturesAsserted,
    NeverAsserts,
    WeakAssertion,
}

struct Fake {
    /// Overrides the capture margin of every release edge when set.
    capture: Option<f64>,
    behaviour: Behaviour,
    fall_width_pct: f64,
    calls: Count<usize>,
    /// The time from the measured edge to the horizon, by table point.
    horizons: RefCell<BTreeMap<String, f64>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            capture: None,
            behaviour: Behaviour::Model,
            fall_width_pct: 70.0,
            calls: Count::new(0),
            horizons: RefCell::default(),
        }
    }

    fn with(capture: f64) -> Self {
        Self {
            capture: Some(capture),
            ..Self::new()
        }
    }

    fn behaving(behaviour: Behaviour) -> Self {
        Self {
            behaviour,
            ..Self::new()
        }
    }

    /// The crossings of the two data transitions of a capture of a
    /// flip-flop, which always returns.
    fn transitions(c: &Capture) -> (f64, f64) {
        let (first, second) = c.data_at_ps.expect("the data transitions");
        (first, second.expect("the data returns"))
    }

    /// The trial a capture with two data transitions describes, read back
    /// from its waveform: data that settled before the edge makes a hold
    /// trial, constrained by its return; otherwise a setup trial,
    /// constrained by its first transition.
    fn data_trial(c: &Capture) -> (Check, Transition, f64) {
        let measured = c.clock_at_ps[2];
        let (first, second) = Self::transitions(c);
        let before = measured - first;
        let after = second - measured;
        if before >= after {
            (Check::Hold, if c.data_high { Rise } else { Fall }, after)
        } else {
            (Check::Setup, if c.data_high { Fall } else { Rise }, before)
        }
    }
}

// The stand-in's clock energies in fJ: the active edge while the output
// holds and the return edge, by stored bit, and a capture beyond the hold.
const HOLD: [f64; 2] = [5.0, 8.0];
const RETURN: [f64; 2] = [7.0, 18.0];
const BEYOND: [f64; 2] = [4.0, 5.0];

/// The output edge of a toggle whose data starts at `data_high`, seen on
/// an output that inverts the state when `inverting`.
fn captured(data_high: bool, inverting: bool) -> Transition {
    if !data_high != inverting {
        Rise
    } else {
        Fall
    }
}

impl Simulator for Fake {
    fn simulate(&self, _: &Cell, _: Corner, _: &[Stimulus]) -> Result<Vec<Measurement>, Error> {
        panic!("a flip-flop has no combinational stimuli")
    }

    // The leakage of a resting state grows with its levels and bit.
    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        assert_eq!(corner, SWEEP.corner);
        let flop = Flop::get(&cell.name);
        Ok(states
            .iter()
            .map(|r| {
                let reset = r.reset.expect("the reset pin is driven");
                assert_eq!(reset.0, flop.pin);
                if reset.1 == flop.active_high {
                    assert_eq!(r.state_high, flop.state_high);
                }
                assert_eq!((r.clock, r.data), ("CK", "D"));
                assert_eq!(r.clock_edge == Rise, flop.rising);
                1e-9 * (1.0
                    + 2.0 * u8::from(r.clock_high) as f64
                    + 3.0 * u8::from(r.data_high) as f64
                    + 4.0 * u8::from(r.state_high) as f64
                    + 8.0 * u8::from(reset.1) as f64)
            })
            .collect())
    }

    fn capture(
        &self,
        cell: &Cell,
        corner: Corner,
        captures: &[Capture],
    ) -> Result<Vec<Outcome>, Error> {
        assert_eq!(corner, SWEEP.corner);
        let flop = Flop::get(&cell.name);
        let outcomes = captures
            .iter()
            .map(|c| {
                self.calls.set(self.calls.get() + 1);
                assert_eq!((c.clock, c.data), ("CK", "D"));
                assert!(flop.inverting || c.output == "Q");
                assert_eq!(c.clock_edge == Rise, flop.rising);
                assert_eq!((c.rise_v, c.fall_v), (0.9, 0.6));
                let reset = c.reset.expect("the reset pin is driven");
                let (pin, active_high) = reset.pin();
                assert_eq!((pin, active_high), (flop.pin, flop.active_high));
                // Reconstruct the PWL endpoints independently from the input
                // threshold voltages.
                let endpoints = |at: f64, rising: bool, width: f64| {
                    assert!(width > 0.0);
                    let lead = if rising {
                        c.rise_v / corner.voltage
                    } else {
                        1.0 - c.fall_v / corner.voltage
                    };
                    let start = at - lead * width;
                    (start, start + width)
                };
                let [init, returned, measured] = c.clock_at_ps;
                let active = c.clock_edge == Rise;
                let init = endpoints(init, active, c.clock_ramp_ps);
                let returned = endpoints(returned, !active, c.clock_return_ramp_ps);
                let measured_ramp = endpoints(measured, active, c.clock_ramp_ps);
                assert!(
                    0.0 < init.0 && init.1 < returned.0 && returned.1 < measured_ramp.0,
                    "overlapping clock ramps: {c:?}"
                );
                let point = format!(
                    "{} {} {} {} {} {}",
                    cell.name,
                    c.output,
                    c.clock_ramp_ps,
                    c.data_ramp_ps,
                    c.load_ff,
                    c.load_all_outputs
                );
                let outcome = match (c.data_at_ps, reset) {
                    // The reset inactive and the data at the stored bit
                    // from the start: the output holds through the edge.
                    // The clock energies follow the stand-in's rule, as in
                    // the sequential tests, through the inactive pin.
                    (None, Reset::Inactive { .. }) => {
                        assert_eq!(c.output_edge, captured(!c.data_high, c.output == "QN"));
                        Outcome {
                            delay_ps: None,
                            slew_ps: None,
                            final_v: if c.output_edge == Rise { 1.0 } else { 0.0 },
                            clock_charge_fc: 2.0 * c.clock_ramp_ps,
                            data_charge_fc: 0.0,
                            reset_charge_fc: 0.0,
                            supply_fc: [HOLD[c.data_high as usize], RETURN[c.data_high as usize]],
                            rest_ps: [0.0; 2],
                        }
                    }
                    // The reset inactive and the data a settled margin
                    // before the edge: the edge captures the other bit.
                    (Some((_, None)), Reset::Inactive { .. }) => {
                        assert_eq!(c.output_edge, captured(c.data_high, c.output == "QN"));
                        Outcome {
                            delay_ps: Some(settled_delay(
                                c.clock_ramp_ps,
                                c.data_ramp_ps,
                                c.load_ff,
                            )),
                            slew_ps: Some(settled_delay(
                                c.clock_ramp_ps,
                                c.data_ramp_ps,
                                c.load_ff,
                            )),
                            final_v: if c.output_edge == Rise { 1.0 } else { 0.0 },
                            clock_charge_fc: 2.0 * c.clock_ramp_ps,
                            data_charge_fc: -c.data_ramp_ps,
                            reset_charge_fc: 0.0,
                            supply_fc: [
                                HOLD[c.data_high as usize],
                                HOLD[c.data_high as usize] + BEYOND[c.data_high as usize],
                            ],
                            rest_ps: [0.0; 2],
                        }
                    }
                    // The reset inactive: the clock-to-output, setup and
                    // hold captures, as for a flip-flop without a reset.
                    (Some((_, Some(_))), Reset::Inactive { .. }) => {
                        let (first_at, second_at) = Self::transitions(c);
                        let first = endpoints(first_at, !c.data_high, c.data_ramp_ps);
                        let second = endpoints(second_at, c.data_high, c.data_ramp_ps);
                        assert!(
                            returned.1 < first.0 && first.1 < second.0,
                            "overlapping initialization or data ramps: {c:?}"
                        );
                        assert!(c.horizon_ps >= second.1, "horizon inside a ramp: {c:?}");
                        let (check, edge, margin) = Self::data_trial(c);
                        let pass = margin >= data_threshold(check, edge);
                        let settled = settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff);
                        Outcome {
                            delay_ps: pass.then_some(settled),
                            slew_ps: pass.then_some(settled),
                            final_v: if (c.output_edge == Rise) == pass {
                                1.0
                            } else {
                                0.0
                            },
                            clock_charge_fc: 2.0 * c.clock_ramp_ps,
                            data_charge_fc: -c.data_ramp_ps,
                            reset_charge_fc: 0.0,
                            supply_fc: [0.0; 2],
                            rest_ps: [0.0; 2],
                        }
                    }
                    // The reset asserted throughout, or until it releases:
                    // the data sits at the value opposite to the reset
                    // state, and the output ends at the reset level unless
                    // the edge captures.
                    (None, reset) => {
                        assert_eq!(c.data_high, !flop.state_high);
                        assert_eq!(
                            c.output_edge == Rise,
                            c.data_high != flop.inverting,
                            "the edge the output takes when the edge captures: {c:?}"
                        );
                        let edge = flop.release();
                        let lead = reset.release().map(|(at, _)| measured - at);
                        if let Some((at, ramp_ps)) = reset.release() {
                            let release = endpoints(at, edge == Rise, ramp_ps);
                            assert!(
                                returned.1 < release.0 && release.1 <= c.horizon_ps,
                                "release ramp out of order: {c:?}"
                            );
                        }
                        let capture = self.capture.unwrap_or(CAPTURE[index(edge)]);
                        let clean = lead.is_some_and(|lead| lead >= 2.0 * capture);
                        let late = lead.is_some_and(|lead| lead >= capture);
                        let settled = settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff);
                        // A late capture arrives at twice the settled delay.
                        // The assertion behaviours capture as the model does.
                        let captured = match self.behaviour {
                            Behaviour::NeverCaptures => None,
                            Behaviour::CapturesAsserted if lead.is_none() => Some(settled),
                            Behaviour::CapturesAsserted
                            | Behaviour::Model
                            | Behaviour::NeverAsserts
                            | Behaviour::WeakAssertion => {
                                if clean {
                                    Some(settled)
                                } else if late {
                                    Some(2.0 * settled)
                                } else {
                                    None
                                }
                            }
                        };
                        Outcome {
                            delay_ps: captured,
                            slew_ps: captured.map(|_| settled),
                            final_v: if (c.output_edge == Rise) == captured.is_some() {
                                1.0
                            } else {
                                0.0
                            },
                            clock_charge_fc: 2.0 * c.clock_ramp_ps,
                            data_charge_fc: 0.0,
                            reset_charge_fc: reset
                                .release()
                                .map_or(0.0, |(_, ramp_ps)| RESET_CHARGE * ramp_ps),
                            supply_fc: [0.0; 2],
                            rest_ps: [0.0; 2],
                        }
                    }
                    (Some(_), _) => panic!("data transitions in a reset trial: {c:?}"),
                };
                // Every capture of a table point is judged the same time
                // after the measured edge.
                let horizon = c.horizon_ps - measured;
                let first_horizon = *self.horizons.borrow_mut().entry(point).or_insert(horizon);
                assert!((horizon - first_horizon).abs() < 1e-9, "{c:?}");
                outcome
            })
            .collect();
        Ok(outcomes)
    }

    fn assert(
        &self,
        cell: &Cell,
        corner: Corner,
        assertions: &[Assertion],
    ) -> Result<Vec<Outcome>, Error> {
        assert_eq!(corner, SWEEP.corner);
        let flop = Flop::get(&cell.name);
        assertions
            .iter()
            .map(|a| {
                self.calls.set(self.calls.get() + 1);
                assert_eq!((a.clock, a.data), ("CK", "D"));
                assert_eq!(a.clock_edge == Rise, flop.rising);
                assert_eq!((a.pin, a.active_high), (flop.pin, flop.active_high));
                assert_eq!((a.rise_v, a.fall_v), (0.9, 0.6));
                // The data sits at the value opposite to the reset state,
                // and the output goes to that state, as its inversion shows
                // it.
                let inverting = a.output == "QN";
                assert!(flop.inverting || a.output == "Q");
                assert_eq!(a.data_high, !flop.state_high, "{a:?}");
                assert_eq!(a.output_edge == Rise, flop.state_high != inverting, "{a:?}");
                // Reconstruct the PWL endpoints independently from the input
                // threshold voltages.
                let endpoints = |at: f64, rising: bool, width: f64| {
                    assert!(width > 0.0);
                    let lead = if rising {
                        a.rise_v / corner.voltage
                    } else {
                        1.0 - a.fall_v / corner.voltage
                    };
                    let start = at - lead * width;
                    (start, start + width)
                };
                // The clock initializes and returns at the slowest slew of
                // the sweep, and rests; the pin then asserts, leaving the
                // inactive level on the edge opposite to its release, with
                // the ramp of its own slew.
                let clock_width_pct = if flop.rising {
                    60.0
                } else {
                    self.fall_width_pct
                };
                assert_eq!(
                    a.clock_ramp_ps,
                    40.0 * 0.8 * 100.0 / clock_width_pct,
                    "{a:?}"
                );
                let [init, returned] = a.clock_at_ps;
                let init = endpoints(init, flop.rising, a.clock_ramp_ps);
                let returned = endpoints(returned, !flop.rising, a.clock_ramp_ps);
                let assertion = other(flop.release());
                let asserted = endpoints(a.assert_at_ps, assertion == Rise, a.ramp_ps);
                assert!(
                    0.0 < init.0
                        && init.1 < returned.0
                        && asserted.0 - returned.1 >= SETTINGS.settled_ps - 1e-9
                        && asserted.1 <= a.horizon_ps + 1e-9,
                    "ramps out of order: {a:?}"
                );
                assert!(SWEEP.loads_ff.contains(&a.load_ff), "{a:?}");
                let (ramp_ps, load_ff) = (a.ramp_ps, a.load_ff);
                let level = |high: bool| if high { 1.0 } else { 0.0 };
                let reset_high = flop.state_high != inverting;
                let charge_fc = RESET_CHARGE * ramp_ps;
                Ok(match self.behaviour {
                    // The output stays where the capture left it.
                    Behaviour::NeverAsserts => Outcome {
                        delay_ps: None,
                        slew_ps: None,
                        final_v: level(!reset_high),
                        clock_charge_fc: 0.0,
                        data_charge_fc: 0.0,
                        reset_charge_fc: charge_fc,
                        supply_fc: [0.0; 2],
                        rest_ps: [0.0; 2],
                    },
                    // The output crosses and stops halfway.
                    Behaviour::WeakAssertion => Outcome {
                        delay_ps: Some(ASSERTED_DELAY + ramp_ps + load_ff),
                        slew_ps: Some(ASSERTED_SLEW + ramp_ps + load_ff),
                        final_v: 0.5,
                        clock_charge_fc: 0.0,
                        data_charge_fc: 0.0,
                        reset_charge_fc: charge_fc,
                        supply_fc: [0.0; 2],
                        rest_ps: [0.0; 2],
                    },
                    _ => Outcome {
                        delay_ps: Some(ASSERTED_DELAY + ramp_ps + load_ff),
                        slew_ps: Some(ASSERTED_SLEW + ramp_ps + load_ff),
                        final_v: level(reset_high),
                        clock_charge_fc: 0.0,
                        data_charge_fc: 0.0,
                        reset_charge_fc: charge_fc,
                        supply_fc: [0.0; 2],
                        rest_ps: [0.0; 2],
                    },
                })
            })
            .collect()
    }
}

fn axes(table: &Option<Table>) -> (Vec<f64>, Vec<f64>) {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    (table.axis1().to_vec(), table.axis2().to_vec())
}

fn variables(table: &Option<Table>) -> (Variable, Variable) {
    let Some(Table::Two {
        variable_1,
        variable_2,
        ..
    }) = table
    else {
        panic!("missing 2D table")
    };
    (*variable_1, *variable_2)
}

fn value(table: &Option<Table>, x: f64, y: f64) -> f64 {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    table.eval(x, y)
}

fn check<'a>(lib: &'a Library, cell: &str, pin: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
}

/// Whether a written reset value is the stand-in's threshold found by the
/// search: the value passes, lies within the resolution above the
/// threshold, and one resolution below it fails.
fn verified(value: f64, check: Check, edge: Transition) -> bool {
    let resolution = SETTINGS.limits.resolution_ps;
    reset_passes(check, edge, value)
        && 0.0 <= value - reset_threshold(check, edge)
        && value - reset_threshold(check, edge) <= resolution
        && !reset_passes(check, edge, value - resolution)
}

fn reset_kinds(flop: &Flop) -> (TimingType, TimingType) {
    if flop.rising {
        (TimingType::RecoveryRising, TimingType::RemovalRising)
    } else {
        (TimingType::RecoveryFalling, TimingType::RemovalFalling)
    }
}

#[test]
fn reset_tables_timing_types_and_run_report() {
    let fake = Fake::new();
    let (text, report) = characterize_with_report(LIB, &SWEEP, &fake).unwrap();
    assert_eq!(text, characterize(LIB, &SWEEP, &Fake::new()).unwrap());
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let resolution = SETTINGS.limits.resolution_ps;
    for flop in &FLOPS {
        let cell = lib.cell(flop.cell).unwrap();
        let ff = cell.ff.as_ref().unwrap();
        assert_eq!(
            (ff.variable1.as_str(), ff.variable2.as_str()),
            ("IQ", "IQN")
        );
        let release = flop.release();
        // The reset pin states its capacitance and, related to the clock,
        // a recovery and a removal check, each with the table of the
        // release edge alone.
        let pin = cell.pin(flop.pin).unwrap();
        assert_eq!(pin.capacitance, Some(RESET_CHARGE * ramp(40.0, release)));
        assert_eq!(pin.timing.len(), 2);
        for (kind, check_kind) in [
            (reset_kinds(flop).0, Check::Recovery),
            (reset_kinds(flop).1, Check::Removal),
        ] {
            let group = check(&lib, flop.cell, flop.pin, kind);
            assert_eq!(group.related_pin.as_deref(), Some("CK"));
            let table = if release == Rise {
                assert!(group.fall_constraint.is_none(), "{kind:?}");
                &group.rise_constraint
            } else {
                assert!(group.rise_constraint.is_none(), "{kind:?}");
                &group.fall_constraint
            };
            assert_eq!(
                variables(table),
                (
                    Variable::RelatedPinTransition,
                    Variable::ConstrainedPinTransition
                )
            );
            assert_eq!(
                axes(table),
                (SWEEP.slews_ps.to_vec(), SWEEP.slews_ps.to_vec())
            );
            for &clock_slew in SWEEP.slews_ps {
                for &release_slew in SWEEP.slews_ps {
                    let written = value(table, clock_slew, release_slew);
                    assert!(
                        verified(written, check_kind, release),
                        "{} {kind:?}: {written}",
                        flop.cell
                    );
                    // Negative controls: the failing side of the final
                    // bracket, and the other check's threshold, fail.
                    assert!(!verified(written - resolution, check_kind, release));
                    let swapped = if check_kind == Check::Recovery {
                        Check::Removal
                    } else {
                        Check::Recovery
                    };
                    assert!(!verified(written, swapped, release));
                }
            }
        }
        // The reset held inactive leaves the clock-to-output and setup and
        // hold tables as those of a flip-flop without one.
        let (setup, hold) = if flop.rising {
            (TimingType::SetupRising, TimingType::HoldRising)
        } else {
            (TimingType::SetupFalling, TimingType::HoldFalling)
        };
        for (kind, check_kind) in [(setup, Check::Setup), (hold, Check::Hold)] {
            let group = check(&lib, flop.cell, "D", kind);
            assert_eq!(group.related_pin.as_deref(), Some("CK"));
            for (table, data_edge) in [
                (&group.rise_constraint, Rise),
                (&group.fall_constraint, Fall),
            ] {
                for &clock_slew in SWEEP.slews_ps {
                    for &data_slew in SWEEP.slews_ps {
                        let written = value(table, clock_slew, data_slew);
                        assert!(
                            data_passes(check_kind, data_edge, written)
                                && written - data_threshold(check_kind, data_edge) <= resolution
                                && !data_passes(check_kind, data_edge, written - resolution),
                            "{} {kind:?}: {written}",
                            flop.cell
                        );
                    }
                }
            }
        }
        let clock_edge = if flop.rising { Rise } else { Fall };
        let mut outputs = Vec::new();
        for pin in cell.pins.iter().filter(|pin| pin.function.is_some()) {
            outputs.push(pin.name.as_str());
            let inverting = pin.name == "QN";
            let arc = &pin.timing[0];
            assert_eq!(pin.timing.len(), 2, "{}", flop.cell);
            assert_eq!(arc.related_pin.as_deref(), Some("CK"));
            assert_eq!(arc.timing_sense, Some(TimingSense::NonUnate));
            assert_eq!(
                arc.timing_type,
                Some(if flop.rising {
                    TimingType::RisingEdge
                } else {
                    TimingType::FallingEdge
                })
            );
            for (table, output_edge) in [(&arc.cell_rise, Rise), (&arc.cell_fall, Fall)] {
                assert_eq!(
                    axes(table),
                    (SWEEP.slews_ps.to_vec(), SWEEP.loads_ff.to_vec())
                );
                for &slew in SWEEP.slews_ps {
                    for &load in SWEEP.loads_ff {
                        let data_edge = if (output_edge == Fall) != inverting {
                            Fall
                        } else {
                            Rise
                        };
                        let expected =
                            settled_delay(ramp(slew, clock_edge), ramp(slew, data_edge), load);
                        assert_eq!(
                            value(table, slew, load),
                            expected,
                            "{}/{}",
                            flop.cell,
                            pin.name
                        );
                    }
                }
            }
        }
        // The assertion of the reset pin gives each output a second arc,
        // from the pin, with the delay and transition of the edge to the
        // reset state alone: a clear where the output falls and a preset
        // where it rises, unate by the directions of the assertion and that
        // edge. The assertion is the edge opposite to the release.
        let assertion = other(release);
        for pin in cell.pins.iter().filter(|pin| pin.function.is_some()) {
            let inverting = pin.name == "QN";
            let output_edge = if flop.state_high != inverting {
                Rise
            } else {
                Fall
            };
            let arc = &pin.timing[1];
            assert_eq!(arc.related_pin.as_deref(), Some(flop.pin), "{}", flop.cell);
            assert_eq!(
                arc.timing_type,
                Some(if output_edge == Rise {
                    TimingType::Preset
                } else {
                    TimingType::Clear
                }),
                "{}",
                flop.cell
            );
            assert_eq!(
                arc.timing_sense,
                Some(if (assertion == Rise) == (output_edge == Rise) {
                    TimingSense::PositiveUnate
                } else {
                    TimingSense::NegativeUnate
                }),
                "{}",
                flop.cell
            );
            let (delay, transition, no_delay, no_transition) = if output_edge == Rise {
                (
                    &arc.cell_rise,
                    &arc.rise_transition,
                    &arc.cell_fall,
                    &arc.fall_transition,
                )
            } else {
                (
                    &arc.cell_fall,
                    &arc.fall_transition,
                    &arc.cell_rise,
                    &arc.rise_transition,
                )
            };
            assert!(
                no_delay.is_none() && no_transition.is_none(),
                "{}/{}",
                flop.cell,
                pin.name
            );
            for table in [delay, transition] {
                assert_eq!(
                    (variables(table), axes(table)),
                    (
                        (
                            Variable::InputNetTransition,
                            Variable::TotalOutputNetCapacitance
                        ),
                        (SWEEP.slews_ps.to_vec(), SWEEP.loads_ff.to_vec())
                    ),
                    "{}/{}",
                    flop.cell,
                    pin.name
                );
            }
            for &slew in SWEEP.slews_ps {
                for &load in SWEEP.loads_ff {
                    let ramp_ps = ramp(slew, assertion);
                    assert_eq!(
                        value(delay, slew, load),
                        ASSERTED_DELAY + ramp_ps + load,
                        "{}/{}",
                        flop.cell,
                        pin.name
                    );
                    assert_eq!(
                        value(transition, slew, load),
                        (ASSERTED_SLEW + ramp_ps + load) / 0.8,
                        "{}/{}",
                        flop.cell,
                        pin.name
                    );
                }
            }
        }
        assert_eq!(
            cell.pin("CK").unwrap().capacitance,
            Some(2.0 * ramp(40.0, clock_edge))
        );
        assert_eq!(cell.pin("D").unwrap().capacitance, Some(ramp(40.0, Rise)));
        // The engine reads the library, reports both checks on the pin and
        // times a path from the pin through each of its assertion arcs, at
        // the slowest and the fastest slew of the grid.
        common::reset_checks(&lib, flop.cell, flop.pin, flop.rising, release);
        for slew in [SWEEP.slews_ps[0], SWEEP.slews_ps[SWEEP.slews_ps.len() - 1]] {
            common::assertion_paths(&lib, flop.cell, flop.pin, &outputs, assertion, [slew, slew]);
        }
    }
    // The runs reported per table point add up to the captures the stand-in
    // saw, besides the settled captures of the clock-to-output grid, the
    // assertions of the reset pin's and, per grid point, the two holds and
    // the two toggles of each output.
    let grid = SWEEP.slews_ps.len() * SWEEP.loads_ff.len();
    let settled: usize = FLOPS.iter().map(|f| f.outputs).sum::<usize>() * grid * 2;
    let asserted: usize = FLOPS.iter().map(|f| f.outputs).sum::<usize>() * grid;
    let power = FLOPS.len() * 4 * grid;
    assert_eq!(
        report.searches.iter().map(|s| s.runs).sum::<usize>() + settled + asserted + power,
        fake.calls.get()
    );
    // Per cell: setup and hold over two data edges, recovery and removal
    // over the one release edge, at every pair of slews.
    let points = SWEEP.slews_ps.len() * SWEEP.slews_ps.len();
    assert_eq!(report.searches.len(), FLOPS.len() * 6 * points);
    // The entries follow the file: cells, pins, timing groups and table
    // points, including where the reset pin comes before the data pin.
    let mut written = Vec::new();
    for flop in &FLOPS {
        for pin in &lib.cell(flop.cell).unwrap().pins {
            for arc in &pin.timing {
                let check = match arc.timing_type {
                    Some(TimingType::SetupRising | TimingType::SetupFalling) => Check::Setup,
                    Some(TimingType::HoldRising | TimingType::HoldFalling) => Check::Hold,
                    Some(TimingType::RecoveryRising | TimingType::RecoveryFalling) => {
                        Check::Recovery
                    }
                    Some(TimingType::RemovalRising | TimingType::RemovalFalling) => Check::Removal,
                    _ => continue,
                };
                for (table, edge) in [(&arc.rise_constraint, Rise), (&arc.fall_constraint, Fall)] {
                    if table.is_none() {
                        continue;
                    }
                    for &clock_slew in SWEEP.slews_ps {
                        for &data_slew in SWEEP.slews_ps {
                            written.push((
                                flop.cell,
                                pin.name.as_str(),
                                check,
                                edge,
                                clock_slew,
                                data_slew,
                            ));
                        }
                    }
                }
            }
        }
    }
    let reported: Vec<_> = report
        .searches
        .iter()
        .map(|s| {
            (
                s.cell.as_str(),
                s.pin.as_str(),
                s.check,
                s.edge,
                s.clock_slew_ps,
                s.data_slew_ps,
            )
        })
        .collect();
    assert_eq!(reported, written);
    for s in &report.searches {
        let flop = Flop::get(&s.cell);
        let rising = flop.rising;
        let kind = match (s.check, rising) {
            (Check::Setup, true) => TimingType::SetupRising,
            (Check::Setup, false) => TimingType::SetupFalling,
            (Check::Hold, true) => TimingType::HoldRising,
            (Check::Hold, false) => TimingType::HoldFalling,
            (Check::Recovery, true) => TimingType::RecoveryRising,
            (Check::Recovery, false) => TimingType::RecoveryFalling,
            (Check::Removal, true) => TimingType::RemovalRising,
            (Check::Removal, false) => TimingType::RemovalFalling,
        };
        // A reset check sits on the reset pin, with its release edge alone.
        match s.check {
            Check::Recovery | Check::Removal => {
                assert_eq!(s.pin, flop.pin, "{s:?}");
                assert_eq!(s.edge, flop.release(), "{s:?}");
            }
            Check::Setup | Check::Hold => assert_eq!(s.pin, "D"),
        }
        let group = check(&lib, &s.cell, &s.pin, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!(s.runs >= 3, "{s:?}");
    }
}

#[test]
fn reset_search_on_the_stand_in_thresholds() {
    for flop in &FLOPS {
        for check_kind in [Check::Recovery, Check::Removal] {
            let found = search::find(&SETTINGS.limits, |m| {
                Ok::<_, ()>(reset_passes(check_kind, flop.release(), m))
            })
            .unwrap();
            assert!(reset_passes(check_kind, flop.release(), found.passing_ps));
            assert!(!reset_passes(check_kind, flop.release(), found.failing_ps));
            assert!(
                found.passing_ps - reset_threshold(check_kind, flop.release())
                    <= SETTINGS.limits.resolution_ps
            );
        }
    }
}

#[test]
fn reset_no_bracket_is_a_typed_error_naming_the_pin() {
    // A capture margin beyond the search limit: no margin passes up to it,
    // though the settled release of the reference captures.
    let err = characterize(LIB, &SWEEP, &Fake::with(60.0)).unwrap_err();
    assert!(matches!(
        &err,
        Error::NoBracket { cell, pin, check, edge, clock_slew_ps, data_slew_ps, missing: search::Missing::Pass, limit_ps }
            if cell == "DFFRN" && pin == "RN" && *check == Check::Recovery && *edge == Rise
                && *clock_slew_ps == 10.0 && *data_slew_ps == 10.0 && *limit_ps == 40.0
    ));
    assert!(
        err.to_string().contains(
            "no passing margin for the recovery rise_constraint of DFFRN/RN at clock slew 10 ps and release slew 10 ps within 40 ps"
        ),
        "{err}"
    );
}

#[test]
fn reset_references_that_do_not_hold_are_measurement_errors() {
    // A flip-flop that never captures fails the settled release of recovery.
    let err = characterize(LIB, &SWEEP, &Fake::behaving(Behaviour::NeverCaptures)).unwrap_err();
    assert!(
        matches!(&err, Error::Measurement(ref s)
            if s == "DFFRN/Q rise: the capture with the reset released did not take"),
        "{err}"
    );
    // One that captures with the reset asserted fails the reference of removal.
    let err = characterize(LIB, &SWEEP, &Fake::behaving(Behaviour::CapturesAsserted)).unwrap_err();
    assert!(
        matches!(&err, Error::Measurement(ref s)
            if s == "DFFRN/Q rise: the output did not hold the reset level with RN asserted"),
        "{err}"
    );
}

#[test]
fn the_assertion_ramp_starts_after_the_clock_settles_with_unequal_slew_windows() {
    let skeleton = LIB
        .replace(
            "slew_lower_threshold_pct_fall : 15",
            "slew_lower_threshold_pct_fall : 49.5",
        )
        .replace(
            "slew_upper_threshold_pct_fall : 85",
            "slew_upper_threshold_pct_fall : 50.5",
        );
    let simulator = Fake {
        fall_width_pct: 1.0,
        ..Fake::new()
    };
    characterize(&skeleton, &SWEEP, &simulator).unwrap();
}

#[test]
fn an_output_that_does_not_take_the_reset_level_is_a_typed_error() {
    // The first cell and output of the skeleton, on the assertion at the
    // first slew and load of the grid: the output never crosses when the
    // pin asserts, or crosses and stops short of the reset level. Either
    // way the error names the cell, the pin, the output and its edge, after
    // the clock-to-output tables took their course.
    let expected = |err: &Error| {
        matches!(
            err,
            Error::NoAssertion { cell, pin, output, edge: Fall }
                if cell == "DFFRN" && pin == "RN" && output == "Q"
        )
    };
    let err = characterize(LIB, &SWEEP, &Fake::behaving(Behaviour::NeverAsserts)).unwrap_err();
    assert!(expected(&err), "{err}");
    assert_eq!(
        err.to_string(),
        "DFFRN/Q fall: could not measure the output transition when RN asserted"
    );
    let err = characterize(LIB, &SWEEP, &Fake::behaving(Behaviour::WeakAssertion)).unwrap_err();
    assert!(expected(&err), "{err}");
    // A preset whose first output inverts fails on that output, QN, which
    // the assertion of P should drive low: a clear arc of a preset pin.
    let header = LIB.find("    cell (DFFRN) {").unwrap();
    let first = LIB.find("    cell (DFFP) {").unwrap();
    let after = LIB.find("    cell (DFFNPN) {").unwrap();
    let preset = format!("{}{}}}", &LIB[..header], &LIB[first..after]);
    assert!(preset.contains("cell (DFFP)") && !preset.contains("cell (DFFRN)"));
    let err = characterize(&preset, &SWEEP, &Fake::behaving(Behaviour::NeverAsserts)).unwrap_err();
    assert!(
        matches!(&err, Error::NoAssertion { cell, pin, output, edge: Fall }
            if cell == "DFFP" && pin == "P" && output == "QN"),
        "{err}"
    );
    assert_eq!(
        err.to_string(),
        "DFFP/QN fall: could not measure the output transition when P asserted"
    );
}

#[test]
fn unsupported_resets_are_refused_before_capture() {
    // Each edit breaks the first cell of the skeleton, DFFRN, so nothing
    // reaches the simulator.
    let edits = [
        // Both a clear and a preset.
        |lib: &str| {
            lib.replacen(
                "clear : \"RN'\";",
                "clear : \"RN'\";\n            clear_preset_var1 : L;\n            preset : \"D\";",
                1,
            )
        },
        // A clear that names more than one pin, or none.
        |lib: &str| lib.replacen("clear : \"RN'\";", "clear : \"RN' & D\";", 1),
        |lib: &str| lib.replacen("clear : \"RN'\";", "clear : \"0\";", 1),
        // One that names the clock or the data pin.
        |lib: &str| lib.replacen("clear : \"RN'\";", "clear : \"CK'\";", 1),
        |lib: &str| lib.replacen("clear : \"RN'\";", "clear : \"D'\";", 1),
        // A declared reset pin that no attribute drives.
        |lib: &str| lib.replacen("clear : \"RN'\";\n", "", 1),
        // A second clock with a reset.
        |lib: &str| {
            lib.replacen(
                "next_state : \"D\";\n            clear : \"RN'\";",
                "next_state : \"D\";\n            clocked_on_also : \"CK\";\n            clear : \"RN'\";",
                1,
            )
        },
    ];
    let messages = [
        "expected at most one of clear and preset in DFFRN",
        "expected clear of DFFRN to name one pin",
        "expected clear of DFFRN to name one pin",
        "expected a table-free skeleton of a flip-flop with one clock and one data input and its clear or preset pin for DFFRN",
        "expected a table-free skeleton of a flip-flop with one clock and one data input and its clear or preset pin for DFFRN",
        "expected a table-free skeleton of a flip-flop with one clock and one data input for DFFRN",
        "unsupported clocked_on_also in DFFRN",
    ];
    for (i, (edit, message)) in edits.into_iter().zip(messages).enumerate() {
        let edited = edit(LIB);
        assert_ne!(edited, LIB, "edit {i} changed nothing");
        let fake = Fake::new();
        let err = characterize(&edited, &SWEEP, &fake).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "edit {i}: {err:?}");
        assert!(err.to_string().contains(message), "edit {i}: {err}");
        assert_eq!(fake.calls.get(), 0, "edit {i}");
    }
    // A preset is read by the same rules, on a later cell.
    let edited = LIB.replacen("preset : \"P\";", "preset : \"P | CK\";", 1);
    assert_ne!(edited, LIB);
    let err = characterize(&edited, &SWEEP, &Fake::new()).unwrap_err();
    assert!(
        err.to_string()
            .contains("expected preset of DFFP to name one pin"),
        "{err}"
    );
    // A pin the cell does not declare is the Liberty reader's error.
    let edited = LIB.replacen("clear : \"RN'\";", "clear : \"X'\";", 1);
    let fake = Fake::new();
    assert!(matches!(
        characterize(&edited, &SWEEP, &fake),
        Err(Error::Liberty(_))
    ));
    assert_eq!(fake.calls.get(), 0);
}

#[test]
fn leakage_groups_cover_asserted_and_inactive_clear_and_preset_states() {
    let text = characterize(LIB, &SWEEP, &Fake::new()).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for flop in &FLOPS {
        let cell = lib.cell(flop.cell).unwrap();
        assert_eq!(cell.leakage_power.len(), 12);
        let mut largest = 0.0_f64;
        for ck in [false, true] {
            for d in [false, true] {
                for reset in [false, true] {
                    for iq in [false, true] {
                        let selected: Vec<_> = cell
                            .leakage_power
                            .iter()
                            .filter(|group| {
                                Expr::parse(group.when.as_deref().unwrap()).unwrap().eval(
                                    &|name: &str| {
                                        Some(match name {
                                            "CK" => ck,
                                            "D" => d,
                                            "IQ" => iq,
                                            name if name == flop.pin => reset,
                                            other => panic!("unexpected variable {other}"),
                                        })
                                    },
                                )
                            })
                            .collect();
                        if reset == flop.active_high && iq != flop.state_high {
                            assert!(
                                selected.is_empty(),
                                "unrealizable {flop_cell} CK={ck} D={d} reset={reset} IQ={iq}",
                                flop_cell = flop.cell
                            );
                        } else {
                            assert_eq!(
                                selected.len(),
                                1,
                                "{} CK={ck} D={d} reset={reset} IQ={iq}",
                                flop.cell
                            );
                            let expected = 1e-9
                                * (1.0
                                    + 2.0 * f64::from(u8::from(ck))
                                    + 3.0 * f64::from(u8::from(d))
                                    + 4.0 * f64::from(u8::from(iq))
                                    + 8.0 * f64::from(u8::from(reset)))
                                * SWEEP.corner.voltage;
                            assert!((selected[0].value - expected).abs() < 1e-12 * expected);
                            largest = largest.max(expected);
                        }
                    }
                }
            }
        }
        assert!((cell.cell_leakage_power.unwrap() - largest).abs() < 1e-12 * largest);
    }
}

#[test]
fn clock_power_groups_are_selected_only_with_the_reset_released() {
    let text = characterize(LIB, &SWEEP, &Fake::new()).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for flop in &FLOPS {
        let cell = lib.cell(flop.cell).unwrap();
        let clock = &cell.pins.iter().find(|p| p.name == "CK").unwrap();
        for reset in [false, true] {
            for iq in [false, true] {
                let selected = clock
                    .internal_power
                    .iter()
                    .filter(|group| {
                        Expr::parse(group.when.as_deref().unwrap())
                            .unwrap()
                            .eval(&|name: &str| {
                                Some(match name {
                                    "IQ" => iq,
                                    name if name == flop.pin => reset,
                                    other => panic!("unexpected variable {other}"),
                                })
                            })
                    })
                    .count();
                // The energies were measured with the reset released.
                let expected = usize::from(reset != flop.active_high);
                assert_eq!(selected, expected, "{} {reset} IQ={iq}", flop.cell);
            }
        }
    }
}
