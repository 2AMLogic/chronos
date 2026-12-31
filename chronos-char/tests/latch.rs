//! Latches against a stand-in simulator whose setup and hold thresholds,
//! recovery and removal thresholds and assertion delays are known: both
//! enable polarities, an inverting output, and latches with an asynchronous
//! clear, or a clear and a preset, with the engine timing a design with the
//! written library; a latch that never closes, refused with the typed
//! error; broken readings; and refusal of skeletons the implementation does
//! not cover.

mod common;

use chronos::liberty::{
    parse, Cell, ClearPreset, Direction, Expr, InternalPower, Library, PowerTable, Table,
    TimingArc, TimingSense, TimingType, Variable,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::search;
use chronos_char::{
    characterize, characterize_with_report, Assertion, Capture, Check, Corner, Error, Limits,
    Measurement, Outcome, Rest, SetupHold, Simulator, Stimulus, Sweep, Toggle, Toggled,
};
use std::cell::{Cell as Count, RefCell};
use std::collections::{BTreeMap, BTreeSet};

const LIB: &str = r#"
library (latches) {
    time_unit : "1ns"; capacitive_load_unit (1, pf);
    voltage_unit : "1V"; current_unit : "1mA";
    pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
    input_threshold_pct_rise : 90;
    input_threshold_pct_fall : 60;
    output_threshold_pct_rise : 50;
    output_threshold_pct_fall : 50;
    slew_lower_threshold_pct_rise : 20;
    slew_upper_threshold_pct_rise : 80;
    slew_lower_threshold_pct_fall : 85;
    slew_upper_threshold_pct_fall : 15;
    slew_derate_from_library : 0.8;
    cell (LATH) {
        latch (IQ, IQN) {
            enable : "E";
            data_in : "D";
        }
        pin (E) { direction : input; }
        pin (D) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
    }
    cell (LATL) {
        latch (IQ, IQN) {
            enable : "!E";
            data_in : "D";
        }
        pin (D) { direction : input; }
        pin (E) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
        pin (QN) { direction : output; function : "!IQ"; }
    }
    cell (LATR) {
        latch (IQ, IQN) {
            enable : "E";
            data_in : "D";
            clear : "RN'";
        }
        pin (E) { direction : input; }
        pin (D) { direction : input; }
        pin (RN) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
    }
    cell (LATLRP) {
        latch (IQ, IQN) {
            enable : "E'";
            data_in : "D";
            clear : "RN'";
            preset : "P";
            clear_preset_var1 : L;
            clear_preset_var2 : L;
        }
        pin (D) { direction : input; }
        pin (RN) { direction : input; }
        pin (E) { direction : input; }
        pin (P) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
        pin (QN) { direction : output; function : "IQN"; }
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

/// One asynchronous pin of a latch of the skeleton: its name, whether it
/// asserts while high, and the state it holds.
struct Pin {
    name: &'static str,
    active_high: bool,
    state_high: bool,
}

impl Pin {
    /// The edge on which it releases: a rise of an active-low pin and a
    /// fall of an active-high one.
    fn release(&self) -> Transition {
        if self.active_high {
            Fall
        } else {
            Rise
        }
    }
}

/// One latch of the skeleton: the edge its enable opens it on, each output
/// with whether it inverts the state, and its asynchronous pins with the
/// levels of the state variables while all of them assert.
struct Latch {
    cell: &'static str,
    opening: Transition,
    outputs: &'static [(&'static str, bool)],
    pins: &'static [Pin],
    both: Option<(bool, bool)>,
}

const LATCHES: [Latch; 2] = [
    Latch {
        cell: "LATH",
        opening: Rise,
        outputs: &[("Q", false)],
        pins: &[],
        both: None,
    },
    Latch {
        cell: "LATL",
        opening: Fall,
        outputs: &[("Q", false), ("QN", true)],
        pins: &[],
        both: None,
    },
];

// Latches with an asynchronous pin: a clear alone, on a latch that opens
// while E is high, and a clear with a preset whose both-asserted state is
// L, L, so that the inverting output is checked against
// clear_preset_var2 rather than against the inverse of the first value.
const RESET_LATCHES: [Latch; 2] = [
    Latch {
        cell: "LATR",
        opening: Rise,
        outputs: &[("Q", false)],
        pins: &[Pin {
            name: "RN",
            active_high: false,
            state_high: false,
        }],
        both: None,
    },
    Latch {
        cell: "LATLRP",
        opening: Fall,
        outputs: &[("Q", false), ("QN", true)],
        pins: &[
            Pin {
                name: "RN",
                active_high: false,
                state_high: false,
            },
            Pin {
                name: "P",
                active_high: true,
                state_high: true,
            },
        ],
        both: Some((false, false)),
    },
];

fn latch(name: &str) -> &'static Latch {
    LATCHES
        .iter()
        .chain(&RESET_LATCHES)
        .find(|l| l.cell == name)
        .expect("a latch")
}

/// The edge the enable of a cell's latch opens it on, read from the group:
/// a rise for a plain pin, a fall for a negated one.
fn opening(cell: &Cell) -> Transition {
    let [group] = cell.latches.as_slice() else {
        panic!("one latch group in {}", cell.name)
    };
    match group.enable.as_ref().expect("an enable") {
        Expr::Var(_) => Rise,
        Expr::Not(_) => Fall,
        _ => panic!("an enable naming one pin"),
    }
}

/// `LIB` with the one cell `cell`, as the skeleton wrote it.
fn alone(cell: &str) -> String {
    let start = LIB.find(&format!("    cell ({cell}) {{")).unwrap();
    let body = &LIB[start..];
    let end = start + body.find("\n    }").unwrap() + "\n    }".len();
    format!(
        "{}{}\n}}",
        &LIB[..LIB.find("    cell (").unwrap()],
        &LIB[start..end]
    )
}

// The margin each check passes from, by data edge: the hold time of a
// rising data edge is negative, as in the sequential tests.
const THRESHOLDS: [[f64; 2]; 2] = [[20.0, 15.0], [-5.0, 3.0]];

fn threshold(check: Check, edge: Transition) -> f64 {
    THRESHOLDS[usize::from(check == Check::Hold)][usize::from(edge == Fall)]
}

fn passes(check: Check, edge: Transition, margin: f64) -> bool {
    margin >= threshold(check, edge)
}

fn other(edge: Transition) -> Transition {
    match edge {
        Rise => Fall,
        Fall => Rise,
    }
}

// The full-swing ramp of a transition of `slew` ps in the skeleton's
// convention: a derate of 0.8 over a 60 % rise window and a 70 % fall window.
fn ramp(slew: f64, edge: Transition) -> f64 {
    slew * 0.8 * 100.0 / if edge == Rise { 60.0 } else { 70.0 }
}

// The delay and the transition the library holds, by input slew, the edge
// of the data, the load and the edge the enable opens the latch on.
type Values = fn(f64, Transition, f64, Transition) -> (f64, f64);

// The data-to-output arc: independent of the edge.
fn through_values(slew: f64, data_edge: Transition, load: f64, _: Transition) -> (f64, f64) {
    let ramp_ps = ramp(slew, data_edge);
    (30.0 + ramp_ps + load, 10.0 + ramp_ps / 2.0 + load)
}

// The enable-to-output arc: the stand-in reports one settled delay of the
// ramps and the load for a capture, as its delay and as its raw transition.
fn opened_values(slew: f64, data_edge: Transition, load: f64, opening: Transition) -> (f64, f64) {
    let delay = 50.0 + ramp(slew, opening) + ramp(slew, data_edge) + load;
    (delay, delay / 0.8)
}

/// How the stand-in's readings are broken.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The output crosses but ends halfway between the rails.
    Midrail,
    /// The output the enable opens never crosses.
    Stuck,
    /// The final voltage is not a number.
    Nan,
    /// The settled reference of a check ends halfway between the rails.
    Reference,
}

// How long before the closing edge, in ps, a reset pin must release for
// the edge to capture, by release edge: recovery passes at or above this
// margin and removal strictly above its negation. A release less than twice
// this early captures late, at twice the settled delay.
const CAPTURE: [f64; 2] = [10.0, 18.0];

// The reset pin's source delivers this many femtocoulombs per ps of its
// release ramp, and per ps of its assertion ramp.
const RESET_CHARGE: f64 = 3.0;

// The stand-in's power. Its leakage in a resting state, in amperes, grows
// with the enable, the data and the stored bit, and with the level of each
// asynchronous pin; the energy of the opening edge while the output holds
// and of the closing edge, in fJ, with the stored bit; and an opening edge
// that changes the output costs the opening energy of its stored bit and a
// further `CAPTURE` fJ, besides charging a rising output's load. The data
// through the open latch costs `THROUGH` fJ by the edge of the output,
// besides charging a rising output's load.
fn amperes(
    latch: &Latch,
    open: bool,
    enable_high: bool,
    data_high: bool,
    state_high: bool,
    resets: &[(&str, bool)],
) -> f64 {
    let inactive = resets
        .iter()
        .zip(latch.pins)
        .all(|(&(_, high), pin)| high != pin.active_high);
    if enable_high == open && inactive {
        assert_eq!(data_high, state_high, "an open latch stores its data");
    }
    1e-9 * (1.0
        + 2.0 * f64::from(u8::from(enable_high))
        + 3.0 * f64::from(u8::from(data_high))
        + 4.0 * f64::from(u8::from(state_high))
        + resets
            .iter()
            .enumerate()
            .map(|(i, &(pin, high))| {
                assert_eq!(pin, latch.pins[i].name, "the pins in declaration order");
                (8 << i) as f64 * f64::from(u8::from(high))
            })
            .sum::<f64>())
}

/// The stand-in's energy of an edge of the input `pin` that moves neither
/// the bit nor an output, in fJ: by the pin, the edge, every other input and
/// the stored bit, and the ramp and load of the table point. Some are
/// negative. `others` are the levels of the other inputs by name.
fn input_energy(
    pin: &str,
    rises: bool,
    others: &BTreeMap<&str, bool>,
    state_high: bool,
    ramp_ps: f64,
    load_ff: f64,
) -> f64 {
    let code = |name: &str| match name {
        "D" => 1.0,
        "E" => 2.0,
        "RN" => 4.0,
        "P" => 8.0,
        other => panic!("unexpected {other}"),
    };
    let levels: f64 = others
        .iter()
        .map(|(&name, &high)| if high { code(name) } else { 0.0 })
        .sum();
    let bit = if state_high { 16.0 } else { 0.0 };
    let edge = if rises { 32.0 } else { 0.0 };
    100.0 * code(pin) + levels + bit + edge + 0.01 * ramp_ps + 0.001 * load_ff - 250.0
}

const OPENING: [f64; 2] = [5.0, 8.0];
const CLOSING: [f64; 2] = [7.0, 18.0];
const SWITCH: [f64; 2] = [4.0, 5.0];
const THROUGH: [f64; 2] = [6.0, 11.0];
// The rests the stand-in reports after the closing and the opening edge,
// in ps, and before and after a data transition through the open latch.
const REST_PS: [f64; 2] = [400.0, 300.0];
const REST_D: [f64; 2] = [10.0, 500.0];

/// Whether an output's function is the inverse of the state.
fn inverting(cell: &Cell, output: &str) -> bool {
    cell.pin(output)
        .expect("an output of the cell")
        .function
        .as_ref()
        .is_some_and(|f| f == &Expr::parse("!IQ").unwrap() || f == &Expr::parse("IQN").unwrap())
}

/// The output edge of a capture whose data starts at `data_high`, seen on
/// an output that inverts the state when `inverting`.
fn captured(data_high: bool, inverting: bool) -> Transition {
    if !data_high != inverting {
        Rise
    } else {
        Fall
    }
}

// The delay and the transition, in ps and before the library's derate, the
// stand-in reports for an assertion.
const ASSERTED_DELAY: f64 = 30.0;
const ASSERTED_SLEW: f64 = 200.0;

fn index(edge: Transition) -> usize {
    usize::from(edge == Fall)
}

fn reset_threshold(check: Check, edge: Transition) -> f64 {
    match check {
        Check::Recovery => CAPTURE[index(edge)],
        Check::Removal => -CAPTURE[index(edge)],
        _ => panic!("not a reset check"),
    }
}

fn reset_passes(check: Check, edge: Transition, margin: f64) -> bool {
    match check {
        Check::Recovery => margin >= reset_threshold(check, edge),
        Check::Removal => margin > reset_threshold(check, edge),
        _ => panic!("not a reset check"),
    }
}

/// How the stand-in's latches answer a capture against the closing edge of
/// their enable: by the thresholds, or never closing, so that the output
/// follows the data through and after the edge. A faulty QN can also
/// retain the captured level while both pins assert.
#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Model,
    Open,
    HoldsQn,
}

struct Fake {
    behaviour: Behaviour,
    fault: Fault,
    /// Overrides every threshold when set.
    threshold: Option<f64>,
    calls: Count<usize>,
    /// The time from the measured edge to the horizon, by table point.
    horizons: RefCell<BTreeMap<String, f64>>,
}

impl Fake {
    fn new(behaviour: Behaviour) -> Self {
        Self {
            behaviour,
            fault: Fault::None,
            threshold: None,
            calls: Count::new(0),
            horizons: RefCell::default(),
        }
    }

    fn with(threshold: f64) -> Self {
        Self {
            threshold: Some(threshold),
            ..Self::new(Behaviour::Model)
        }
    }

    fn with_fault(fault: Fault) -> Self {
        Self {
            fault,
            ..Self::new(Behaviour::Model)
        }
    }

    /// The trial a capture against the closing edge describes, read back
    /// from its waveform: data that moved a settled margin before the edge
    /// makes a hold trial, constrained by its return; otherwise a setup
    /// trial, constrained by its first transition.
    fn trial(c: &Capture) -> (Check, Transition, f64) {
        let measured = c.clock_at_ps[2];
        let (first, second) = c.data_at_ps.expect("the data moves");
        let second = second.expect("the data returns");
        let before = measured - first;
        let after = second - measured;
        if before >= after {
            (Check::Hold, if c.data_high { Rise } else { Fall }, after)
        } else {
            (Check::Setup, if c.data_high { Fall } else { Rise }, before)
        }
    }

    fn outcome(&self, cell: &Cell, c: &Capture, corner: Corner) -> Outcome {
        let opening = opening(cell);
        assert_eq!((c.clock, c.data), ("E", "D"));
        let inverting = c.output == "QN";
        if c.load_all_outputs {
            return self.power(cell, c, corner);
        }
        let measured = c.clock_at_ps[2];
        // A reset trial names its pin; the latch rests open at the first
        // closing edge and from the return on, the data sits at the level
        // opposite to the reset state, and the output ends at the reset
        // level unless the pin released early enough for the closing edge
        // to capture the data.
        if let Some(reset) = c.reset {
            let (name, active_high) = reset.pin();
            let pin = latch(&cell.name)
                .pins
                .iter()
                .find(|pin| pin.name == name)
                .unwrap_or_else(|| panic!("{} has no pin {name}", cell.name));
            assert_eq!(pin.active_high, active_high, "{c:?}");
            assert!(c.data_at_ps.is_none(), "data moves in a reset trial: {c:?}");
            assert_eq!(c.data_high, !pin.state_high, "{c:?}");
            // The output goes from the reset state to the data when the
            // edge captures.
            assert_eq!(c.output_edge == Rise, !pin.state_high != inverting, "{c:?}");
            let lead = reset.release().map(|(at, _)| measured - at);
            let capture = CAPTURE[index(pin.release())];
            let late = lead.is_some_and(|lead| lead >= capture);
            let captured = if lead.is_none() {
                None
            } else if late {
                Some(settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff))
            } else {
                None
            };
            return Outcome {
                delay_ps: captured,
                slew_ps: captured
                    .map(|_| settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff)),
                final_v: if (c.output_edge == Rise) == captured.is_some() {
                    corner.voltage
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
            };
        }
        // Reconstruct the PWL endpoints independently from the input
        // threshold voltages, including the return ramp.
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
        let [init, returned, _] = c.clock_at_ps;
        let active = c.clock_edge == Rise;
        let init = endpoints(init, active, c.clock_ramp_ps);
        let returned = endpoints(returned, !active, c.clock_return_ramp_ps);
        assert!(
            0.0 < init.0 && init.1 < returned.0,
            "overlapping clock ramps: {c:?}"
        );
        let (first_at, second_at) = c.data_at_ps.expect("the data moves");
        let first = endpoints(first_at, !c.data_high, c.data_ramp_ps);
        let settled = settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff);
        // Whether the output ends high, its delay from the measured edge
        // when it crossed towards the level the capture should end at, and
        // whether the capture is the settled reference of a check.
        let (ends_high, delay_ps, reference) = if c.clock_edge == opening {
            // Enable-to-output: the data changed one settled margin before
            // the enable opens the latch, and holds its level.
            assert_eq!(second_at, None, "{c:?}");
            // One settled margin: the distance from the horizon back to
            // the edge less the data's ramp.
            assert!(
                ((c.horizon_ps - measured - c.data_ramp_ps) - (measured - first_at)).abs() < 1e-9,
                "{c:?}"
            );
            assert!(returned.1 < first.0, "the closing overlaps the data: {c:?}");
            assert!(c.horizon_ps > first.1, "{c:?}");
            let delay = (self.fault != Fault::Stuck).then_some(settled);
            (c.output_edge == Rise, delay, false)
        } else {
            // Against the closing edge: the data moves at a margin from it
            // and returns at another, or moved a settled margin before it.
            let second_at = second_at.expect("the data returns");
            let second = endpoints(second_at, c.data_high, c.data_ramp_ps);
            assert!(
                returned.1 < first.0 && first.1 < second.0,
                "overlapping ramps: {c:?}"
            );
            assert!(c.horizon_ps >= second.1, "horizon inside a ramp: {c:?}");
            let (check, edge, margin) = Self::trial(c);
            let limit = self.threshold.unwrap_or_else(|| threshold(check, edge));
            // While the enable keeps the latch open, the output follows the
            // data: it crossed towards the second level once the data had
            // moved before the closing edge, and it ends at the level the
            // data returns to when the latch never closes.
            let crossed = first_at < measured || self.behaviour == Behaviour::Open;
            let captured = c.output_edge == Rise;
            // The reference moved the data the same settled margin before
            // the edge as it returns it after.
            let reference = measured - first_at == second_at - measured;
            let ends_high = match self.behaviour {
                Behaviour::Open => c.data_high,
                Behaviour::Model | Behaviour::HoldsQn if margin >= limit => captured,
                Behaviour::Model | Behaviour::HoldsQn => !captured,
            };
            (
                ends_high,
                crossed.then_some(first_at + settled - measured),
                reference,
            )
        };
        // Every capture of a table point is judged the same time after the
        // measured edge, past its last ramp.
        let horizon = c.horizon_ps - measured;
        let point = format!(
            "{} {} {} {} {} {}",
            cell.name, c.output, c.clock_edge, c.clock_ramp_ps, c.data_ramp_ps, c.load_ff
        );
        let first_horizon = *self.horizons.borrow_mut().entry(point).or_insert(horizon);
        assert!((horizon - first_horizon).abs() < 1e-9, "{c:?}");
        let final_v = match self.fault {
            Fault::Midrail => corner.voltage / 2.0,
            Fault::Reference if reference => corner.voltage / 2.0,
            Fault::Nan => f64::NAN,
            _ if ends_high => corner.voltage,
            _ => 0.0,
        };
        Outcome {
            delay_ps,
            slew_ps: delay_ps.map(|_| settled),
            final_v,
            clock_charge_fc: 2.0 * c.clock_ramp_ps,
            data_charge_fc: -c.data_ramp_ps,
            reset_charge_fc: 0.0,
            supply_fc: [0.0; 2],
            rest_ps: [0.0; 2],
        }
    }

    /// A power deck: the hold, whose data sits at the stored bit from the
    /// start while the enable opens and closes the latch on it, or the
    /// step, whose data moves to the other bit a settled margin before the
    /// measured opening edge. Every output is loaded and no asynchronous
    /// pin has a part. The supply charges follow the stand-in's rule.
    fn power(&self, cell: &Cell, c: &Capture, corner: Corner) -> Outcome {
        let latch = latch(&cell.name);
        let inverted = inverting(cell, c.output);
        assert!(latch.outputs.iter().any(|o| o.0 == c.output));
        assert_eq!(c.reset, None, "{c:?}");
        assert!(c.load_ff > 0.0, "every output is loaded");
        let volts = corner.voltage;
        let inactive = inactive(latch);
        let open = opens_high(cell);
        assert_eq!(c.clock_edge == Rise, open, "{c:?}");
        let [init, returned, measured] = c.clock_at_ps;
        // The enable opens at the initializing edge, closes at the return
        // and opens again at the measured edge, at the table's slew with
        // each edge in its own threshold window; the hold's data never
        // moves, the step's moves a settled margin before the opening.
        let endpoints = |at: f64, rising: bool, width: f64| {
            let lead = if rising {
                c.rise_v / volts
            } else {
                1.0 - c.fall_v / volts
            };
            (at - lead * width, at + (1.0 - lead) * width)
        };
        let init = endpoints(init, open, c.clock_ramp_ps);
        let returned = endpoints(returned, !open, c.clock_return_ramp_ps);
        let measured_ramp = endpoints(measured, open, c.clock_ramp_ps);
        assert!(
            init.1 < returned.0 && returned.1 < measured_ramp.0,
            "overlapping enable ramps: {c:?}"
        );
        let (opening_edge, closing_edge) = if open { (Rise, Fall) } else { (Fall, Rise) };
        assert!(
            (c.clock_return_ramp_ps / ramp(1.0, closing_edge)
                - c.clock_ramp_ps / ramp(1.0, opening_edge))
            .abs()
                < 1e-9,
            "each edge at the table's slew: {c:?}"
        );
        let settled = f64::max(2000.0, SETTINGS.settled_ps);
        let q = match c.data_at_ps {
            // The hold: the data at the stored bit from the start, and the
            // output keeps its level.
            None => {
                assert_eq!(c.output_edge, captured(!c.data_high, inverted), "{c:?}");
                let clearance = c
                    .clock_ramp_ps
                    .max(c.clock_return_ramp_ps)
                    .max(c.data_ramp_ps);
                assert_eq!(
                    c.horizon_ps,
                    measured + settled.max(SETTINGS.limits.limit_ps + 2.0 * clearance) + clearance,
                    "{c:?}"
                );
                let q = usize::from(c.data_high);
                let rest = |enable_high: bool, ps: f64| {
                    1000.0
                        * volts
                        * amperes(
                            latch,
                            open,
                            enable_high,
                            c.data_high,
                            c.data_high,
                            &inactive,
                        )
                        * ps
                };
                return Outcome {
                    delay_ps: None,
                    slew_ps: None,
                    final_v: if c.output_edge == Rise { volts } else { 0.0 },
                    clock_charge_fc: 2.0 * c.clock_ramp_ps,
                    data_charge_fc: 0.0,
                    reset_charge_fc: 0.0,
                    supply_fc: [
                        (CLOSING[q] + rest(!open, REST_PS[0])) / volts,
                        (OPENING[q] + rest(open, REST_PS[1])) / volts,
                    ],
                    rest_ps: REST_PS,
                };
            }
            // The step: the data moves to the other bit a settled margin
            // before the measured opening edge and holds it; the output
            // takes that bit.
            Some((first_at, None)) => {
                let step = endpoints(first_at, !c.data_high, c.data_ramp_ps);
                assert!(returned.1 < step.0 && step.1 < measured_ramp.0, "{c:?}");
                assert_eq!(measured - first_at, settled, "{c:?}");
                let clearance = c
                    .clock_ramp_ps
                    .max(c.clock_return_ramp_ps)
                    .max(c.data_ramp_ps);
                assert_eq!(c.horizon_ps, measured + settled + clearance, "{c:?}");
                c.data_high
            }
            deck => panic!("a power deck's data holds or steps, not {deck:?}: {c:?}"),
        };
        let i = usize::from(q);
        assert_eq!(c.output_edge, captured(q, inverted), "{c:?}");
        let rising = cell
            .pins
            .iter()
            .filter(|p| p.direction == Direction::Output)
            .filter(|p| captured(q, inverting(cell, &p.name)) == Rise)
            .count();
        Outcome {
            delay_ps: Some(settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff)),
            slew_ps: Some(settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff)),
            final_v: if c.output_edge == Rise { volts } else { 0.0 },
            clock_charge_fc: 2.0 * c.clock_ramp_ps,
            data_charge_fc: -c.data_ramp_ps,
            reset_charge_fc: 0.0,
            supply_fc: [
                (CLOSING[i]
                    + 1000.0 * volts * amperes(latch, open, !open, q, q, &inactive) * REST_PS[0])
                    / volts,
                (OPENING[i]
                    + SWITCH[i]
                    + rising as f64 * c.load_ff * volts * volts
                    + 1000.0 * volts * amperes(latch, open, open, !q, !q, &inactive) * REST_PS[1])
                    / volts,
            ],
            rest_ps: REST_PS,
        }
    }
}

// The delay the stand-in reports for a capture: of the ramps and the load.
fn settled_delay(clock_ramp_ps: f64, data_ramp_ps: f64, load_ff: f64) -> f64 {
    50.0 + clock_ramp_ps + data_ramp_ps + load_ff
}

/// The levels of every asynchronous pin of a latch at rest: inactive.
fn inactive(latch: &Latch) -> Vec<(&'static str, bool)> {
    latch
        .pins
        .iter()
        .map(|pin| (pin.name, !pin.active_high))
        .collect()
}

/// Whether the level that opens the latch is the high one.
fn opens_high(cell: &Cell) -> bool {
    opening(cell) == Rise
}

impl Simulator for Fake {
    fn pulse(
        &self,
        cell: &Cell,
        corner: Corner,
        p: &chronos_char::PulseTrial,
    ) -> Result<[f64; 2], Error> {
        Ok(common::pulse::model(cell, corner.voltage, p, (0.9, 0.6)))
    }

    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        assert_eq!(corner, SWEEP.corner);
        let opening = opening(cell);
        let model = latch(&cell.name);
        let levels = inactive(model);
        points
            .iter()
            .map(|p| {
                self.calls.set(self.calls.get() + 1);
                assert_eq!(p.input, "D");
                let inverting = cell
                    .pin(p.output)
                    .expect("an output of the cell")
                    .function
                    .as_ref()
                    .is_some_and(|f| {
                        f == &Expr::parse("!IQ").unwrap() || f == &Expr::parse("IQN").unwrap()
                    });
                // The enable rests at the level that opens the latch, each
                // reset pin at its inactive level, and the data's edge
                // follows the output's through the latch.
                let high: Vec<&str> = (opening == Rise)
                    .then_some("E")
                    .into_iter()
                    .chain(
                        latch(&cell.name)
                            .pins
                            .iter()
                            .filter(|pin| !pin.active_high)
                            .map(|pin| pin.name),
                    )
                    .collect();
                assert_eq!(p.high, high, "{p:?}");
                assert_eq!(
                    (p.input_edge == Rise) != (p.output_edge == Rise),
                    inverting,
                    "{p:?}"
                );
                assert_eq!(p.input_v, if p.input_edge == Rise { 0.9 } else { 0.6 });
                assert_eq!(p.output_v, 0.5);
                assert_eq!(
                    (p.slew_from_v, p.slew_to_v),
                    if p.output_edge == Rise {
                        (0.2, 0.8)
                    } else {
                        (0.85, 0.15)
                    }
                );
                // The arc's values follow the stimulus's ramp and load. The
                // supply charge covers the data's transition through the
                // open latch and the leakage of the two rests: the data
                // rests low before a rise and high before a fall.
                let (delay_ps, transition) = (
                    30.0 + p.ramp_ps + p.load_ff,
                    10.0 + p.ramp_ps / 2.0 + p.load_ff,
                );
                let (before, after) = if p.input_edge == Rise {
                    (false, true)
                } else {
                    (true, false)
                };
                let rising = p.output_edge == Rise;
                // A run that loads further outputs loads all of them, and
                // the supply charges every loaded output that rises.
                let data_rises = p.input_edge == Rise;
                // The pins held high stay out of the supply charge.
                assert!(p.high_apart);
                let inverts = |name: &str| {
                    model
                        .outputs
                        .iter()
                        .find(|o| o.0 == name)
                        .expect("an output of the latch")
                        .1
                };
                if !p.also_loaded.is_empty() {
                    let others: Vec<&str> = model.outputs[1..].iter().map(|o| o.0).collect();
                    assert_eq!(p.output, model.outputs[0].0);
                    assert_eq!(p.also_loaded, others);
                }
                let rising_loads = std::iter::once(&p.output)
                    .chain(p.also_loaded)
                    .filter(|name| data_rises != inverts(name))
                    .count() as f64;
                Ok(Measurement {
                    delay_ps,
                    // The library's convention undoes the derate.
                    slew_ps: 0.8 * transition,
                    charge_fc: -p.ramp_ps,
                    supply_fc: (THROUGH[usize::from(rising)]
                        + rising_loads * p.load_ff * corner.voltage * corner.voltage
                        + 1000.0
                            * corner.voltage
                            * (amperes(
                                model,
                                opening == Rise,
                                opening == Rise,
                                before,
                                before,
                                &levels,
                            ) * REST_D[0]
                                + amperes(
                                    model,
                                    opening == Rise,
                                    opening == Rise,
                                    after,
                                    after,
                                    &levels,
                                ) * REST_D[1]))
                        / corner.voltage,
                    rest_ps: REST_D,
                })
            })
            .collect()
    }

    // The resting states of a latch: the enable at either level, and with
    // the latch closed the data and the bit free, with the latch open the
    // bit at the data; each asynchronous pin alone with the bit at its reset
    // state, and both at the first variable's both-asserted level, only
    // where an open latch's data agrees with the bit.
    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        assert_eq!(corner, SWEEP.corner);
        let latch = latch(&cell.name);
        let open = opens_high(cell);
        let inactive = inactive(latch);
        type Resting = (bool, bool, bool, Vec<(&'static str, bool)>);
        let expected: Vec<Resting> = {
            let mut all = Vec::new();
            for enable_high in [false, true] {
                for data_high in [false, true] {
                    for state_high in [false, true] {
                        if enable_high != open || data_high == state_high {
                            all.push((enable_high, data_high, state_high, inactive.clone()));
                        }
                        for pin in latch.pins.iter().filter(|p| p.state_high == state_high) {
                            let levels: Vec<(&str, bool)> = latch
                                .pins
                                .iter()
                                .map(|p| {
                                    (
                                        p.name,
                                        if p.name == pin.name {
                                            p.active_high
                                        } else {
                                            !p.active_high
                                        },
                                    )
                                })
                                .collect();
                            all.push((enable_high, data_high, state_high, levels));
                        }
                        if latch.both.is_some_and(|(first, _)| first == state_high) {
                            all.push((
                                enable_high,
                                data_high,
                                state_high,
                                latch.pins.iter().map(|p| (p.name, p.active_high)).collect(),
                            ));
                        }
                    }
                }
            }
            all
        };
        let seen: BTreeSet<_> = states
            .iter()
            .map(|r| (r.clock_high, r.data_high, r.state_high, r.resets.clone()))
            .collect();
        assert_eq!(seen.len(), states.len(), "one deck per resting state");
        assert_eq!(states.len(), expected.len(), "{}: {states:?}", latch.cell);
        for r in states {
            assert!(
                expected.contains(&(r.clock_high, r.data_high, r.state_high, r.resets.clone())),
                "{}: {r:?}",
                latch.cell
            );
            assert_eq!((r.clock, r.data), ("E", "D"));
            assert_eq!(r.clock_edge == Rise, open);
            assert!(r.clock_ramp_ps > 0.0 && r.data_ramp_ps > 0.0, "{r:?}");
        }
        Ok(states
            .iter()
            .map(|r| {
                amperes(
                    latch,
                    open,
                    r.clock_high,
                    r.data_high,
                    r.state_high,
                    &r.resets,
                )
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
        captures
            .iter()
            .map(|c| {
                self.calls.set(self.calls.get() + 1);
                assert_eq!((c.rise_v, c.fall_v), (0.9, 0.6));
                Ok(self.outcome(cell, c, corner))
            })
            .collect()
    }

    // The data against a closed latch or an asserted pin, an asynchronous
    // pin, or the enable while a pin is asserted, away and back.
    fn toggle(
        &self,
        cell: &Cell,
        corner: Corner,
        toggles: &[Toggle<'_>],
    ) -> Result<Vec<Toggled>, Error> {
        let latch = latch(&cell.name);
        let open = opens_high(cell);
        let volts = corner.voltage;
        Ok(toggles
            .iter()
            .map(|t| {
                if t.outputs_after.is_some() {
                    return Toggled {
                        supply_fc: [11.0, 23.0],
                        rest_ps: [0.0; 2],
                    };
                }
                let r = &t.from;
                assert!(t.settle_ps >= 2000.0, "{t:?}");
                let mut levels: BTreeMap<&str, bool> = r.resets.iter().copied().collect();
                levels.insert("E", r.clock_high);
                levels.insert("D", r.data_high);
                let mut supply_fc = [0.0; 2];
                for (i, supply) in supply_fc.iter_mut().enumerate() {
                    let rises = !levels[t.pin];
                    let mut others = levels.clone();
                    others.remove(t.pin);
                    let energy = input_energy(
                        t.pin,
                        rises,
                        &others,
                        r.state_high,
                        t.ramps_ps[i],
                        t.load_ff,
                    );
                    *levels.get_mut(t.pin).unwrap() = rises;
                    let resets: Vec<(&str, bool)> = latch
                        .pins
                        .iter()
                        .map(|p| (p.name, levels[p.name]))
                        .collect();
                    let leak =
                        amperes(latch, open, levels["E"], levels["D"], r.state_high, &resets);
                    *supply = (energy + 1000.0 * volts * leak * REST_PS[i]) / volts;
                }
                Toggled {
                    supply_fc,
                    rest_ps: REST_PS,
                }
            })
            .collect())
    }

    // A single pin asserts on the closed latch. With both pins asserted
    // the declared levels hold for either enable and data level.
    fn assert(
        &self,
        cell: &Cell,
        corner: Corner,
        assertions: &[Assertion],
    ) -> Result<Vec<Outcome>, Error> {
        assert_eq!(corner, SWEEP.corner);
        assertions
            .iter()
            .map(|a| {
                self.calls.set(self.calls.get() + 1);
                assert_eq!((a.clock, a.data), ("E", "D"));
                assert_eq!((a.rise_v, a.fall_v), (0.9, 0.6));
                let inverting = a.output == "QN";
                let level = |high: bool| if high { corner.voltage } else { 0.0 };
                if let Some((other, active_high)) = a.asserted {
                    let [clear, preset] = latch(&cell.name).pins else {
                        panic!("both pins on {}", cell.name)
                    };
                    assert_eq!(
                        (a.pin, a.active_high),
                        (clear.name, clear.active_high),
                        "{a:?}"
                    );
                    assert_eq!(
                        (other, active_high),
                        (preset.name, preset.active_high),
                        "{a:?}"
                    );
                    let group = &cell.latches[0];
                    let var2 = match group.clear_preset_var2 {
                        Some(ClearPreset::High) => true,
                        Some(ClearPreset::Low) => false,
                        None => group.clear_preset_var1 != Some(ClearPreset::High),
                        _ => unreachable!(),
                    };
                    let var1 = match group.clear_preset_var1 {
                        Some(ClearPreset::High) => true,
                        Some(ClearPreset::Low) => false,
                        None => !var2,
                        _ => unreachable!(),
                    };
                    let correct = if inverting { var2 } else { var1 };
                    assert_eq!(a.output_edge == Rise, correct, "{a:?}");
                    let expected = if self.behaviour == Behaviour::HoldsQn && inverting {
                        !a.data_high
                    } else {
                        correct
                    };
                    return Ok(Outcome {
                        delay_ps: None,
                        slew_ps: None,
                        final_v: level(expected),
                        clock_charge_fc: 0.0,
                        data_charge_fc: 0.0,
                        reset_charge_fc: RESET_CHARGE * a.ramp_ps,
                        supply_fc: [0.0; 2],
                        rest_ps: [0.0; 2],
                    });
                }
                assert_eq!(a.clock_edge, latch(&cell.name).opening, "{a:?}");
                let pin = latch(&cell.name)
                    .pins
                    .iter()
                    .find(|pin| pin.name == a.pin)
                    .unwrap_or_else(|| panic!("{} has no pin {}", cell.name, a.pin));
                assert_eq!(a.active_high, pin.active_high, "{a:?}");
                assert_eq!(a.data_high, !pin.state_high, "{a:?}");
                assert_eq!(a.output_edge == Rise, pin.state_high != inverting, "{a:?}");
                Ok(Outcome {
                    delay_ps: Some(ASSERTED_DELAY + a.ramp_ps + a.load_ff),
                    slew_ps: Some(ASSERTED_SLEW + a.ramp_ps + a.load_ff),
                    final_v: level(pin.state_high != inverting),
                    clock_charge_fc: 0.0,
                    data_charge_fc: 0.0,
                    reset_charge_fc: RESET_CHARGE * a.ramp_ps,
                    supply_fc: [0.0; 2],
                    rest_ps: [0.0; 2],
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

fn arc<'a>(lib: &'a Library, cell: &str, pin: &str, related: &str) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.related_pin.as_deref() == Some(related))
        .unwrap()
}

fn check<'a>(lib: &'a Library, cell: &str, kind: TimingType) -> &'a TimingArc {
    check_on(lib, cell, "D", kind)
}

fn check_on<'a>(lib: &'a Library, cell: &str, pin: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
}

/// The recovery and removal types of a latch's reset pin, against the edge
/// its enable closes it on.
fn reset_kind(closing: Transition) -> (TimingType, TimingType) {
    match closing {
        Rise => (TimingType::RecoveryRising, TimingType::RemovalRising),
        Fall => (TimingType::RecoveryFalling, TimingType::RemovalFalling),
    }
}

/// Whether a written reset value is the stand-in's threshold found by the
/// search: the value passes, lies within the resolution above the
/// threshold, and one resolution below it fails.
fn reset_verified(value: f64, check: Check, edge: Transition) -> bool {
    let resolution = SETTINGS.limits.resolution_ps;
    reset_passes(check, edge, value)
        && 0.0 <= value - reset_threshold(check, edge)
        && value - reset_threshold(check, edge) <= resolution
        && !reset_passes(check, edge, value - resolution)
}

/// Whether a written constraint value is the stand-in's threshold found by
/// the search: the value passes, lies within the resolution above the
/// threshold, and one resolution below it fails.
fn verified(value: f64, check: Check, edge: Transition) -> bool {
    let resolution = SETTINGS.limits.resolution_ps;
    passes(check, edge, value)
        && 0.0 <= value - threshold(check, edge)
        && value - threshold(check, edge) <= resolution
        && !passes(check, edge, value - resolution)
}

/// The setup and hold types of a latch, against the edge its enable closes
/// it on: the one opposite its opening edge.
fn check_types(latch: &Latch) -> [TimingType; 2] {
    match latch.opening {
        Rise => [TimingType::SetupFalling, TimingType::HoldFalling],
        Fall => [TimingType::SetupRising, TimingType::HoldRising],
    }
}

#[test]
fn tables_timing_types_and_run_report() {
    let fake = Fake::new(Behaviour::Model);
    let (text, report) = characterize_with_report(LIB, &SWEEP, &fake).unwrap();
    assert_eq!(
        text,
        characterize(LIB, &SWEEP, &Fake::new(Behaviour::Model)).unwrap()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for latch in &LATCHES {
        let cell = lib.cell(latch.cell).unwrap();
        assert!(cell.ff.is_none());
        let [group] = cell.latches.as_slice() else {
            panic!("one latch group in {}", latch.cell)
        };
        assert_eq!(
            (group.variable1.as_str(), group.variable2.as_str()),
            ("IQ", "IQN")
        );
        assert_eq!(
            group.enable,
            Some(Expr::parse(if latch.opening == Rise { "E" } else { "!E" }).unwrap())
        );
        assert_eq!(group.data_in, Some(Expr::parse("D").unwrap()));
        assert!(group.enable_also.is_none() && group.clear.is_none() && group.preset.is_none());
        // Each output has a data-to-output arc that is combinational and
        // unate by its inversion, and an enable-to-output arc on the
        // opening edge of the enable, non_unate. Both hold the stand-in's
        // values over input slew and load.
        for &(pin, inverting) in latch.outputs {
            let data = arc(&lib, latch.cell, pin, "D");
            assert_eq!(data.timing_type, Some(TimingType::Combinational));
            assert_eq!(
                data.timing_sense,
                Some(if inverting {
                    TimingSense::NegativeUnate
                } else {
                    TimingSense::PositiveUnate
                })
            );
            let enable = arc(&lib, latch.cell, pin, "E");
            assert_eq!(
                enable.timing_type,
                Some(if latch.opening == Rise {
                    TimingType::RisingEdge
                } else {
                    TimingType::FallingEdge
                })
            );
            assert_eq!(enable.timing_sense, Some(TimingSense::NonUnate));
            assert_eq!(
                lib.cell(latch.cell).unwrap().pin(pin).unwrap().timing.len(),
                2
            );
            for (arc, values) in [
                (data, through_values as Values),
                (enable, opened_values as Values),
            ] {
                for (table, output_edge, is_slew) in [
                    (&arc.cell_rise, Rise, false),
                    (&arc.cell_fall, Fall, false),
                    (&arc.rise_transition, Rise, true),
                    (&arc.fall_transition, Fall, true),
                ] {
                    assert_eq!(
                        axes(table),
                        (SWEEP.slews_ps.to_vec(), SWEEP.loads_ff.to_vec()),
                        "{}/{}",
                        latch.cell,
                        pin
                    );
                    for &slew in SWEEP.slews_ps {
                        for &load in SWEEP.loads_ff {
                            // The data's edge follows the output's through
                            // the latch, and is opposite to the edge the
                            // output takes when the enable opens it.
                            let data_edge = if inverting {
                                other(output_edge)
                            } else {
                                output_edge
                            };
                            let (delay, transition) = values(slew, data_edge, load, latch.opening);
                            let expected = if is_slew { transition } else { delay };
                            assert_eq!(
                                value(table, slew, load),
                                expected,
                                "{}/{} <- {} {output_edge:?} {is_slew}",
                                latch.cell,
                                pin,
                                arc.related_pin.as_deref().unwrap()
                            );
                        }
                    }
                }
            }
        }
        // Every constraint value is on the passing side of its threshold,
        // over the enable slews in rows and the data slews in columns.
        for (kind, check_kind) in check_types(latch)
            .into_iter()
            .zip([Check::Setup, Check::Hold])
        {
            let group = check(&lib, latch.cell, kind);
            assert_eq!(group.related_pin.as_deref(), Some("E"));
            for (table, data_edge) in [
                (&group.rise_constraint, Rise),
                (&group.fall_constraint, Fall),
            ] {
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
                for &enable_slew in SWEEP.slews_ps {
                    for &data_slew in SWEEP.slews_ps {
                        let written = value(table, enable_slew, data_slew);
                        assert!(
                            verified(written, check_kind, data_edge),
                            "{} {kind:?}: {written}",
                            latch.cell
                        );
                        // Negative controls: the failing side of the final
                        // bracket, and the other check's threshold, fail.
                        assert!(!verified(
                            written - SETTINGS.limits.resolution_ps,
                            check_kind,
                            data_edge
                        ));
                        let swapped = if check_kind == Check::Setup {
                            Check::Hold
                        } else {
                            Check::Setup
                        };
                        assert!(!verified(written, swapped, data_edge));
                    }
                }
            }
        }
        // The data's capacitance is its largest charge over the
        // data-to-output grid, the enable's over the enable-to-output grid.
        assert_eq!(cell.pin("D").unwrap().capacitance, Some(ramp(40.0, Rise)));
        assert_eq!(
            cell.pin("E").unwrap().capacitance,
            Some(2.0 * ramp(40.0, latch.opening))
        );
    }
    // The runs reported per table point add up to the captures and the
    // stimuli the stand-in saw besides the searches: per output, a
    // stimulus and a capture at every slew, load and output edge; per reset
    // pin, an assertion per output and grid point; and per cell with both
    // pins, a deck per output, data level and enable level for the joint check.
    // A latch with several outputs repeats one data-to-output grid with all
    // of them loaded.
    let every: Vec<&Latch> = LATCHES.iter().chain(&RESET_LATCHES).collect();
    let grid = SWEEP.slews_ps.len() * SWEEP.loads_ff.len();
    // ...and per cell, a hold and a step for each stored bit at every
    // grid point, for the power of the enable edges.
    let bench: usize = every.iter().map(|l| l.outputs.len()).sum::<usize>() * grid * 2 * 2
        + every.len() * grid * 4
        + every.iter().filter(|l| l.outputs.len() > 1).count() * grid * 2
        + every
            .iter()
            .map(|l| l.outputs.len() * l.pins.len())
            .sum::<usize>()
            * grid
        + every
            .iter()
            .map(|l| usize::from(l.both.is_some()) * l.outputs.len() * 2 * 2)
            .sum::<usize>();
    assert_eq!(
        report.searches.iter().map(|s| s.runs).sum::<usize>() + bench,
        fake.calls.get()
    );
    let points = 2 * 2 * SWEEP.slews_ps.len() * SWEEP.slews_ps.len();
    assert_eq!(
        report.searches.len(),
        every.iter().map(|l| 2 + l.pins.len()).sum::<usize>() * points / 2
    );
    for s in &report.searches {
        let closing = other(latch(&s.cell).opening);
        let kind = match s.check {
            Check::Setup => check_types(latch(&s.cell))[0],
            Check::Hold => check_types(latch(&s.cell))[1],
            Check::Recovery => reset_kind(closing).0,
            Check::Removal => reset_kind(closing).1,
        };
        let group = check_on(&lib, &s.cell, &s.pin, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        match s.check {
            Check::Recovery | Check::Removal => {
                let pin = latch(&s.cell)
                    .pins
                    .iter()
                    .find(|pin| pin.name == s.pin)
                    .expect("a reset pin");
                assert_eq!(s.edge, pin.release(), "{s:?}");
            }
            Check::Setup | Check::Hold => assert_eq!(s.pin, "D"),
        }
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!(s.runs >= 3);
    }
    // The engine reads the library and times a design with each latch.
    common::latch_stages(&lib, "LATH", "E", "D", &["Q"]);
    common::latch_stages(&lib, "LATL", "E", "D", &["Q", "QN"]);
}

#[test]
fn latches_with_clear_and_preset_get_the_tables_of_a_flip_flop() {
    let (text, report) =
        characterize_with_report(LIB, &SWEEP, &Fake::new(Behaviour::Model)).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let resolution = SETTINGS.limits.resolution_ps;
    for latch in &RESET_LATCHES {
        let cell = lib.cell(latch.cell).unwrap();
        assert_eq!(cell.leakage_power.len(), resting_states(latch));
        let closing = other(latch.opening);
        let mut outputs = Vec::new();
        for &(output, inverting) in latch.outputs {
            outputs.push(output);
            let pin = cell.pin(output).unwrap();
            assert_eq!(pin.timing.len(), 2 + latch.pins.len());
            assert_eq!(pin.timing[0].timing_type, Some(TimingType::Combinational));
            assert_eq!(
                pin.timing[1].timing_type,
                Some(if latch.opening == Rise {
                    TimingType::RisingEdge
                } else {
                    TimingType::FallingEdge
                })
            );
            // Each pin's assertion gives the output an arc from it, with
            // the delay and transition of the edge to the reset state
            // alone, over the assertion slews and the loads.
            for (index, reset) in latch.pins.iter().enumerate() {
                let arc = &pin.timing[2 + index];
                let assertion = other(reset.release());
                let output_edge = if reset.state_high != inverting {
                    Rise
                } else {
                    Fall
                };
                assert_eq!(
                    arc.related_pin.as_deref(),
                    Some(reset.name),
                    "{}",
                    latch.cell
                );
                assert_eq!(
                    arc.timing_type,
                    Some(if output_edge == Rise {
                        TimingType::Preset
                    } else {
                        TimingType::Clear
                    })
                );
                assert_eq!(
                    arc.timing_sense,
                    Some(if assertion == output_edge {
                        TimingSense::PositiveUnate
                    } else {
                        TimingSense::NegativeUnate
                    })
                );
                let (delay, transition) = if output_edge == Rise {
                    (&arc.cell_rise, &arc.rise_transition)
                } else {
                    (&arc.cell_fall, &arc.fall_transition)
                };
                for &slew in SWEEP.slews_ps {
                    for &load in SWEEP.loads_ff {
                        let ramp_ps = ramp(slew, assertion);
                        assert_eq!(value(delay, slew, load), ASSERTED_DELAY + ramp_ps + load);
                        assert_eq!(
                            value(transition, slew, load),
                            (ASSERTED_SLEW + ramp_ps + load) / 0.8
                        );
                    }
                }
            }
        }
        // Each pin states its capacitance and, related to the enable, a
        // recovery and a removal check against the closing edge, each with
        // the table of its release edge alone, and its data keeps its setup
        // and hold checks.
        for pin in latch.pins {
            let release = pin.release();
            let stated = cell.pin(pin.name).unwrap();
            assert_eq!(stated.capacitance, Some(RESET_CHARGE * ramp(40.0, release)));
            assert_eq!(stated.timing.len(), 2);
            for (kind, check_kind) in [
                (reset_kind(closing).0, Check::Recovery),
                (reset_kind(closing).1, Check::Removal),
            ] {
                let group = check_on(&lib, latch.cell, pin.name, kind);
                assert_eq!(group.related_pin.as_deref(), Some("E"));
                let table = if release == Rise {
                    assert!(group.fall_constraint.is_none());
                    &group.rise_constraint
                } else {
                    assert!(group.rise_constraint.is_none());
                    &group.fall_constraint
                };
                for &slew in SWEEP.slews_ps {
                    for &release_slew in SWEEP.slews_ps {
                        let written = value(table, slew, release_slew);
                        assert!(reset_verified(written, check_kind, release), "{written}");
                        assert!(!reset_verified(written - resolution, check_kind, release));
                    }
                }
            }
            for kind in check_types(latch) {
                assert!(check_on(&lib, latch.cell, "D", kind)
                    .rise_constraint
                    .is_some());
            }
        }
        // The engine reads the library, reports both checks on each pin and
        // times a path from the pin through each of its assertion arcs;
        // the latch is not transparent to it, so its data-to-output arc is
        // a rival for the transition at the output.
        for pin in latch.pins {
            common::reset_checks(
                &lib,
                latch.cell,
                "E",
                "D",
                outputs[0],
                pin.name,
                closing == Rise,
                pin.release(),
            );
            for &slew in SWEEP.slews_ps {
                common::assertion_paths(
                    &lib,
                    latch.cell,
                    "E",
                    "D",
                    pin.name,
                    &outputs,
                    other(pin.release()),
                    [slew, slew],
                    &[("D", 10.0)],
                );
            }
        }
    }
    assert_eq!(
        report.searches.len(),
        (LATCHES.len() * 2
            + RESET_LATCHES
                .iter()
                .map(|l| 2 + l.pins.len())
                .sum::<usize>())
            * 2
            * SWEEP.slews_ps.len()
            * SWEEP.slews_ps.len()
    );
}

/// The realizable resting states of a latch: closed, the data and the bit
/// free with the pins inactive, each pin alone at its reset state and both
/// at the first variable's level; open, the bit at the data with the pins
/// inactive, and a pin asserted only where the data agrees with the state
/// it forces.
fn resting_states(latch: &Latch) -> usize {
    // Closed: the data and the bit free, a pin alone at its reset state for
    // either data, both at the first variable's level for either data.
    let closed = 4 + 2 * latch.pins.len() + 2 * usize::from(latch.both.is_some());
    // Open: the bit at the data with the pins inactive, and asserted pins
    // hold their state at either data level.
    let open = 2 + 2 * latch.pins.len() + 2 * usize::from(latch.both.is_some());
    closed + open
}

/// The values of a 2D power table over the sweep's slews and loads, in
/// row-major order, and the axes it states.
fn power_table(table: &Option<PowerTable>) -> Vec<f64> {
    let Some(PowerTable::Table(Table::Two { table, .. })) = table else {
        panic!("missing 2D power table")
    };
    assert_eq!(table.axis1(), SWEEP.slews_ps);
    assert_eq!(table.axis2(), SWEEP.loads_ff);
    table.values().to_vec()
}

/// Every value of a power table, constant over the grid and equal to
/// `expected` within a rounding residual: the leakage of a rest leaves a
/// few ulps in a subtracted energy.
fn constant_table(table: &Option<PowerTable>, expected: f64, what: String) {
    for found in power_table(table) {
        assert!(
            (found - expected).abs() <= 1e-12 * expected.abs(),
            "{what}: {found} vs {expected} fJ"
        );
    }
}

/// The `internal_power` groups of `pin` related to `related`, with their
/// conditions.
fn groups<'a>(
    lib: &'a Library,
    cell: &str,
    pin: &str,
    related: &str,
) -> Vec<(Option<&'a str>, &'a InternalPower)> {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .internal_power
        .iter()
        .filter(|g| g.related_pin.as_deref() == Some(related))
        .map(|g| (g.when.as_deref(), g))
        .collect()
}

/// The term of `pin` in a `when` condition: the pin when high, its
/// inversion otherwise.
fn term(pin: &str, high: bool) -> String {
    if high {
        pin.to_owned()
    } else {
        format!("!{pin}")
    }
}

#[test]
fn leakage_groups_select_one_measured_value_per_resting_state() {
    let text = characterize(LIB, &SWEEP, &Fake::new(Behaviour::Model)).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for latch in LATCHES.iter().chain(&RESET_LATCHES) {
        let cell = lib.cell(latch.cell).unwrap();
        assert_eq!(
            cell.leakage_power.len(),
            resting_states(latch),
            "{}",
            latch.cell
        );
        let mut largest = 0.0_f64;
        for e in [false, true] {
            for d in [false, true] {
                for levels in 0..1 << latch.pins.len() {
                    for iq in [false, true] {
                        // The level of each pin in this state: bit i is pin i high.
                        let level = |i: usize| levels & (1 << i) != 0;
                        let asserted = |i: usize| level(i) == latch.pins[i].active_high;
                        // Closed, a pin asserted forces the bit to its reset
                        // state and both to the both-asserted level; open,
                        // the bit is the data unless a pin holds it.
                        let forced = (0..latch.pins.len())
                            .filter(|&i| asserted(i))
                            .map(|i| latch.pins[i].state_high)
                            .reduce(|a, b| a == b && latch.both.unwrap().0 == a);
                        let open = e == (latch.opening == Rise);
                        let unrealizable = match forced {
                            Some(state) => iq != state,
                            None => open && d != iq,
                        };
                        let selected: Vec<_> = cell
                            .leakage_power
                            .iter()
                            .filter(|group| {
                                Expr::parse(group.when.as_deref().unwrap()).unwrap().eval(
                                    &|name: &str| {
                                        Some(match name {
                                            "E" => e,
                                            "D" => d,
                                            "IQ" => iq,
                                            other => {
                                                let i = latch
                                                    .pins
                                                    .iter()
                                                    .position(|pin| pin.name == other)
                                                    .unwrap_or_else(|| {
                                                        panic!(
                                                            "unexpected {other} in {}",
                                                            latch.cell
                                                        )
                                                    });
                                                level(i)
                                            }
                                        })
                                    },
                                )
                            })
                            .collect();
                        if unrealizable {
                            assert!(
                                selected.is_empty(),
                                "unrealizable {} E={e} D={d} levels={levels} IQ={iq}: {:?}",
                                latch.cell,
                                selected.iter().map(|g| &g.when).collect::<Vec<_>>()
                            );
                        } else {
                            assert_eq!(
                                selected.len(),
                                1,
                                "{} E={e} D={d} levels={levels} IQ={iq}: {:?}",
                                latch.cell,
                                cell.leakage_power
                                    .iter()
                                    .map(|g| &g.when)
                                    .collect::<Vec<_>>()
                            );
                            let resets: Vec<(&str, bool)> = latch
                                .pins
                                .iter()
                                .enumerate()
                                .map(|(i, pin)| (pin.name, level(i)))
                                .collect();
                            let expected = amperes(latch, latch.opening == Rise, e, d, iq, &resets)
                                * SWEEP.corner.voltage;
                            assert!(
                                (selected[0].value - expected).abs() < 1e-12 * expected,
                                "{} E={e} D={d} levels={levels} IQ={iq}: {} vs {expected}",
                                latch.cell,
                                selected[0].value
                            );
                            // The condition names each input in pin order,
                            // then the bit.
                            let condition: Vec<String> = lib
                                .cell(latch.cell)
                                .unwrap()
                                .pins
                                .iter()
                                .filter(|p| p.direction == Direction::Input)
                                .map(|p| {
                                    let high = match p.name.as_str() {
                                        "E" => e,
                                        "D" => d,
                                        other => level(
                                            latch
                                                .pins
                                                .iter()
                                                .position(|pin| pin.name == other)
                                                .unwrap(),
                                        ),
                                    };
                                    term(&p.name, high)
                                })
                                .chain([term("IQ", iq)])
                                .collect();
                            assert_eq!(
                                selected[0].when.as_deref(),
                                Some(condition.join("&").as_str())
                            );
                            largest = largest.max(expected);
                        }
                    }
                }
            }
        }
        assert!((cell.cell_leakage_power.unwrap() - largest).abs() < 1e-12 * largest);
    }
}

/// Whether a condition has a term on the data pin.
fn names_data(when: &str) -> bool {
    when.split('&')
        .any(|term| term.trim_start_matches('!') == "D")
}

// Every input edge from every realizable state, against a model of the
// latch of its own: an edge that moves neither the bit nor an output selects
// exactly one group of its pin, holding the stand-in's energy of that edge
// over slew and load; any other edge selects none. The enable's groups for
// the pins inactive are the stored-bit ones and are left out here.
#[test]
fn input_power_groups_select_one_value_for_each_passive_edge_and_no_other() {
    let text = characterize(LIB, &SWEEP, &Fake::new(Behaviour::Model)).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for latch in LATCHES.iter().chain(&RESET_LATCHES) {
        let cell = lib.cell(latch.cell).unwrap();
        let inputs: Vec<&str> = cell
            .pins
            .iter()
            .filter(|p| p.direction == Direction::Input)
            .map(|p| p.name.as_str())
            .collect();
        let asserted = |levels: &BTreeMap<&str, bool>| -> Vec<&Pin> {
            latch
                .pins
                .iter()
                .filter(|pin| levels[pin.name] == pin.active_high)
                .collect()
        };
        // The bit the asserted pins force, if any.
        let forced = |levels: &BTreeMap<&str, bool>| match asserted(levels).as_slice() {
            [] => None,
            [pin] => Some(pin.state_high),
            _ => Some(latch.both.unwrap().0),
        };
        let open = |levels: &BTreeMap<&str, bool>| levels["E"] == (latch.opening == Rise);
        // With both pins asserted the outputs show the levels of the two
        // state variables, else the bit.
        let outputs = |levels: &BTreeMap<&str, bool>, state: bool| -> Vec<bool> {
            latch
                .outputs
                .iter()
                .map(|&(_, inverting)| match latch.both {
                    Some((first, second)) if asserted(levels).len() == 2 => {
                        if inverting {
                            second
                        } else {
                            first
                        }
                    }
                    _ => state != inverting,
                })
                .collect()
        };
        let mut reset_tables = common::ResetTables::default();
        let (mut held, mut changed) = (0, 0);
        for &pin in &inputs {
            let mut found = groups(&lib, latch.cell, pin, pin);
            if pin == "E" {
                found.retain(|(when, _)| names_data(when.unwrap()));
            }
            for code in 0..1 << inputs.len() {
                let levels: BTreeMap<&str, bool> = inputs
                    .iter()
                    .enumerate()
                    .map(|(i, &name)| (name, code & (1 << i) != 0))
                    .collect();
                for state in [false, true] {
                    let realizable = match forced(&levels) {
                        Some(bit) => bit == state,
                        None => !open(&levels) || levels["D"] == state,
                    };
                    // The stored-bit groups cover the enable with the pins
                    // inactive.
                    if !realizable || (pin == "E" && asserted(&levels).is_empty()) {
                        continue;
                    }
                    let mut after = levels.clone();
                    *after.get_mut(pin).unwrap() ^= true;
                    let after_state =
                        forced(&after).unwrap_or(if open(&after) { after["D"] } else { state });
                    if let Some(reset) = latch.pins.iter().find(|p| p.name == pin) {
                        reset_tables.edge(
                            cell,
                            pin,
                            &levels,
                            after[pin] == reset.active_high,
                            &outputs(&levels, state),
                            &outputs(&after, after_state),
                        );
                    }
                    let holds = state == after_state
                        && outputs(&levels, state) == outputs(&after, after_state);
                    let selected: Vec<_> = found
                        .iter()
                        .filter(|(when, _)| {
                            Expr::parse(when.unwrap()).unwrap().eval(&|name: &str| {
                                Some(match name {
                                    "IQ" => state,
                                    other => {
                                        assert_ne!(other, pin, "a condition on itself");
                                        levels[other]
                                    }
                                })
                            })
                        })
                        .collect();
                    let what = format!("{} {pin} from {levels:?} IQ={state}", latch.cell);
                    if !holds {
                        assert!(selected.is_empty(), "{what}");
                        changed += 1;
                        continue;
                    }
                    assert_eq!(selected.len(), 1, "{what}");
                    held += 1;
                    let (when, group) = selected[0];
                    // The condition names each other input in pin order,
                    // then the bit.
                    let condition: Vec<String> = inputs
                        .iter()
                        .filter(|&&name| name != pin)
                        .map(|&name| term(name, levels[name]))
                        .chain([term("IQ", state)])
                        .collect();
                    assert_eq!(*when, Some(condition.join("&").as_str()), "{what}");
                    let rises = !levels[pin];
                    let table = if rises {
                        &group.rise_power
                    } else {
                        &group.fall_power
                    };
                    let edge = if rises { Rise } else { Fall };
                    let mut others = levels.clone();
                    others.remove(pin);
                    let expected: Vec<f64> = SWEEP
                        .slews_ps
                        .iter()
                        .flat_map(|&slew| SWEEP.loads_ff.iter().map(move |&load| (slew, load)))
                        .map(|(slew, load)| {
                            input_energy(pin, rises, &others, state, ramp(slew, edge), load)
                        })
                        .collect();
                    for (found, expected) in power_table(table).into_iter().zip(expected) {
                        assert!(
                            (found - expected).abs() < 1e-9,
                            "{what}: {found} vs {expected} fJ"
                        );
                    }
                }
            }
        }
        reset_tables.check(cell, &SWEEP);
        // Without a pin: the data against the closed latch, both ways for
        // each bit. The open latch passes every data edge.
        if latch.pins.is_empty() {
            assert_eq!(held, 4, "{}", latch.cell);
        }
        assert!(held > 0 && changed > 0, "{}: {held} {changed}", latch.cell);
    }
}

#[test]
fn enable_and_output_power_groups_follow_the_energies_and_split_each_edge_once() {
    let text = characterize(LIB, &SWEEP, &Fake::new(Behaviour::Model)).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for latch in LATCHES.iter().chain(&RESET_LATCHES) {
        // The enable pin states both edges for each stored bit, under a
        // condition that also requires every asynchronous pin inactive.
        // Only the two complementary conditions may contribute to a
        // holding edge; an unconditional group would be additive.
        // The groups that also name D belong to asserted pins and are
        // checked edge by edge in their own test.
        let mut enable = groups(&lib, latch.cell, "E", "E");
        enable.retain(|(when, _)| !names_data(when.unwrap()));
        let inactive: Vec<String> = latch
            .pins
            .iter()
            .map(|pin| term(pin.name, !pin.active_high))
            .collect();
        let whens: Vec<_> = enable
            .iter()
            .map(|(when, _)| when.unwrap().to_owned())
            .collect();
        let condition = |stored: &str| {
            inactive
                .iter()
                .chain([&stored.to_owned()])
                .cloned()
                .collect::<Vec<_>>()
                .join("&")
        };
        assert_eq!(whens, [condition("!IQ"), condition("IQ")], "{}", latch.cell);
        for (q, (_, group)) in enable.iter().enumerate() {
            let (rise, fall) = if latch.opening == Rise {
                (OPENING[q], CLOSING[q])
            } else {
                (CLOSING[q], OPENING[q])
            };
            constant_table(
                &group.rise_power,
                rise,
                format!("{} E {q} rise", latch.cell),
            );
            constant_table(
                &group.fall_power,
                fall,
                format!("{} E {q} fall", latch.cell),
            );
        }
        for &(pin, inverting) in latch.outputs {
            // Related to the enable: one unconditional group with the
            // output's share of the opening edge that changes it. The edge
            // itself tells the old bit, which a `when` would have a
            // consumer weigh again.
            let opened = groups(&lib, latch.cell, pin, "E");
            assert_eq!(
                opened.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
                vec![None]
            );
            let group = opened[0].1;
            let rising = usize::from(inverting);
            constant_table(
                &group.rise_power,
                SWITCH[rising] / latch.outputs.len() as f64,
                format!("{}/{pin} rise", latch.cell),
            );
            constant_table(
                &group.fall_power,
                SWITCH[1 - rising] / latch.outputs.len() as f64,
                format!("{}/{pin} fall", latch.cell),
            );
            // Related to the data: one unconditional group with the energy
            // of the data through the open latch, by the edge of the output,
            // the leakage of the rests and the load of a rise deducted.
            let through = groups(&lib, latch.cell, pin, "D");
            assert_eq!(
                through.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
                vec![None]
            );
            let group = through[0].1;
            // The cell's energy of one data edge, which the stand-in keys on
            // the edge of the first output, split over the outputs.
            let first = latch.outputs[0].1;
            let share = |output_rises: bool| {
                let data_rises = output_rises != inverting;
                THROUGH[usize::from(data_rises != first)] / latch.outputs.len() as f64
            };
            constant_table(
                &group.rise_power,
                share(true),
                format!("{}/{pin} data rise", latch.cell),
            );
            constant_table(
                &group.fall_power,
                share(false),
                format!("{}/{pin} data fall", latch.cell),
            );
            for group in &lib
                .cell(latch.cell)
                .unwrap()
                .pin(pin)
                .unwrap()
                .internal_power
            {
                let related = group.related_pin.as_deref().unwrap();
                assert!(
                    related == "D"
                        || related == "E"
                        || latch.pins.iter().any(|p| p.name == related)
                );
            }
        }
        // Each enable edge is accounted once: the opening edge through the
        // enable pin's group, a change through the output groups, the
        // closing edge through the enable group of the bit the cycle leaves.
        let table = |pin: &str, related: &str, when: Option<&str>, rise: bool| {
            let group = groups(&lib, latch.cell, pin, related)
                .into_iter()
                .find(|(w, _)| *w == when)
                .unwrap()
                .1;
            power_table(if rise {
                &group.rise_power
            } else {
                &group.fall_power
            })[0]
        };
        for q in 0..2 {
            let stored = if q == 0 {
                whens[0].as_str()
            } else {
                whens[1].as_str()
            };
            let after = if q == 0 {
                whens[1].as_str()
            } else {
                whens[0].as_str()
            };
            let (open, close) = if latch.opening == Rise {
                (
                    table("E", "E", Some(stored), true),
                    table("E", "E", Some(stored), false),
                )
            } else {
                (
                    table("E", "E", Some(stored), false),
                    table("E", "E", Some(stored), true),
                )
            };
            // The leakage of a rest with asserted pins leaves a rounding
            // residual of a few ulps in the subtracted energies.
            let near = |found: f64, expected: f64, what: String| {
                assert!(
                    (found - expected).abs() <= 1e-12 * expected.abs(),
                    "{what}: {found} vs {expected} fJ"
                );
            };
            near(
                open,
                OPENING[q],
                format!("{}: the opening edge holding", latch.cell),
            );
            near(
                close,
                CLOSING[q],
                format!("{}: the closing edge at the stored bit", latch.cell),
            );
            let change: f64 = latch
                .outputs
                .iter()
                .map(|&(pin, inverting)| {
                    let rises = (q == 0) != inverting;
                    table(pin, "E", None, rises)
                })
                .sum();
            near(
                change,
                SWITCH[q],
                format!("{}: the change of the output", latch.cell),
            );
            let close_after = if latch.opening == Rise {
                table("E", "E", Some(after), false)
            } else {
                table("E", "E", Some(after), true)
            };
            near(
                open + close,
                OPENING[q] + CLOSING[q],
                format!("{}: a cycle holding the stored bit {q}", latch.cell),
            );
            near(
                open + change + close_after,
                OPENING[q] + SWITCH[q] + CLOSING[1 - q],
                format!("{}: a cycle capturing onto the stored bit {q}", latch.cell),
            );
            // The data through the open latch is a cost of its own: the
            // outputs' groups add up to the cell's energy of each data edge
            // once, whatever the stored bit.
            let first = latch.outputs[0].1;
            for data_rises in [false, true] {
                let total: f64 = latch
                    .outputs
                    .iter()
                    .map(|&(pin, inverting)| table(pin, "D", None, data_rises != inverting))
                    .sum();
                near(
                    total,
                    THROUGH[usize::from(data_rises != first)],
                    format!("{}: the data through the open latch", latch.cell),
                );
            }
        }
    }
}

#[test]
fn a_capture_subtracts_every_rising_load_before_dividing_its_energy() {
    // LATL with two copies of the same output. Both loads rise from IQ=0
    // and the stand-in charges both, so the shares are the same as with
    // one rising output: the loads leave before the division.
    let skeleton = alone("LATL").replacen(
        "pin (QN) { direction : output; function : \"!IQ\"; }",
        "pin (QN) { direction : output; function : \"IQ\"; }",
        1,
    );
    assert_ne!(skeleton, alone("LATL"));
    let text = characterize(&skeleton, &SWEEP, &Fake::new(Behaviour::Model)).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for output in ["Q", "QN"] {
        let group = groups(&lib, "LATL", output, "E")[0].1;
        constant_table(&group.rise_power, SWITCH[0] / 2.0, format!("{output} rise"));
        constant_table(&group.fall_power, SWITCH[1] / 2.0, format!("{output} fall"));
    }
    let open = |when: &str, rise: bool| {
        let group = groups(&lib, "LATL", "E", "E")
            .into_iter()
            .find(|(w, _)| *w == Some(when))
            .unwrap()
            .1;
        power_table(if rise {
            &group.rise_power
        } else {
            &group.fall_power
        })[0]
    };
    // LATL opens on a fall: the stored bit's opening edge is the fall, the
    // closing edge the rise of the enable group.
    assert_eq!(open("!IQ", false), OPENING[0]);
    assert_eq!(open("!IQ", true), CLOSING[0]);
}

#[test]
fn power_without_a_resting_leakage_or_with_broken_readings_is_an_error() {
    // Wrong counts, non-finite currents, a non-finite supply charge, a
    // negative rest and an output that moves when it should hold are
    // measurement errors. Case 2 breaks nothing: its timing trials are the
    // stand-in's and its power decks read plainly.
    struct Broken(u8);
    impl Simulator for Broken {
        fn pulse(
            &self,
            cell: &Cell,
            corner: Corner,
            p: &chronos_char::PulseTrial,
        ) -> Result<[f64; 2], Error> {
            Ok(common::pulse::model(cell, corner.voltage, p, (0.9, 0.6)))
        }

        fn simulate(
            &self,
            cell: &Cell,
            corner: Corner,
            points: &[Stimulus],
        ) -> Result<Vec<Measurement>, Error> {
            if self.0 == 6 {
                return Ok(points
                    .iter()
                    .map(|p| Measurement {
                        delay_ps: 30.0 + p.ramp_ps + p.load_ff,
                        slew_ps: 8.0 + p.ramp_ps / 2.0,
                        charge_fc: -p.ramp_ps,
                        supply_fc: f64::NAN,
                        rest_ps: [0.0; 2],
                    })
                    .collect());
            }
            Fake::new(Behaviour::Model).simulate(cell, corner, points)
        }
        fn toggle(
            &self,
            cell: &Cell,
            corner: Corner,
            toggles: &[Toggle<'_>],
        ) -> Result<Vec<Toggled>, Error> {
            Fake::new(Behaviour::Model).toggle(cell, corner, toggles)
        }
        fn resting(&self, _: &Cell, _: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
            Ok(match self.0 {
                0 => vec![1e-12; states.len() - 1],
                1 => vec![f64::NAN; states.len()],
                _ => vec![1e-12; states.len()],
            })
        }
        fn capture(
            &self,
            cell: &Cell,
            corner: Corner,
            captures: &[Capture],
        ) -> Result<Vec<Outcome>, Error> {
            // The timing trials behave; only the power decks are broken.
            if self.0 == 2 || captures.iter().all(|c| !c.load_all_outputs) {
                return Fake::new(Behaviour::Model).capture(cell, corner, captures);
            }
            Ok(captures
                .iter()
                .map(|c| {
                    let holding = c.data_at_ps.is_none();
                    assert!(matches!(c.data_at_ps, None | Some((_, None))));
                    Outcome {
                        delay_ps: (!holding).then_some(20.0),
                        slew_ps: (!holding).then_some(20.0),
                        final_v: if self.0 == 5 && holding {
                            corner.voltage / 2.0
                        } else if c.output_edge == Rise {
                            corner.voltage
                        } else {
                            0.0
                        },
                        clock_charge_fc: 1.0,
                        data_charge_fc: 0.0,
                        reset_charge_fc: 0.0,
                        supply_fc: [if self.0 == 3 { f64::NAN } else { 1.0 }; 2],
                        rest_ps: [if self.0 == 4 { -1.0 } else { 0.0 }, 0.0],
                    }
                })
                .collect())
        }
        fn assert(
            &self,
            cell: &Cell,
            corner: Corner,
            assertions: &[Assertion],
        ) -> Result<Vec<Outcome>, Error> {
            Fake::new(Behaviour::Model).assert(cell, corner, assertions)
        }
    }
    for broken in [0, 1, 3, 4, 5, 6] {
        let err = characterize(&alone("LATH"), &SWEEP, &Broken(broken)).unwrap_err();
        assert!(
            matches!(err, Error::Measurement(_)),
            "broken {broken}: {err:?}"
        );
    }
    characterize(&alone("LATH"), &SWEEP, &Broken(2)).unwrap();

    // An implemented resting measurement can fail with the same diagnostic
    // as the default method. That failure must reach the caller.
    const RESTING_FAILURE: &str =
        "power tables need a simulator that measures the leakage of a resting state";
    struct Failing;
    impl Simulator for Failing {
        fn simulate(
            &self,
            cell: &Cell,
            corner: Corner,
            points: &[Stimulus],
        ) -> Result<Vec<Measurement>, Error> {
            Fake::new(Behaviour::Model).simulate(cell, corner, points)
        }
        fn capture(
            &self,
            cell: &Cell,
            corner: Corner,
            captures: &[Capture],
        ) -> Result<Vec<Outcome>, Error> {
            Fake::new(Behaviour::Model).capture(cell, corner, captures)
        }
        fn resting(&self, _: &Cell, _: Corner, _: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
            Err(Error::Simulation(RESTING_FAILURE.into()))
        }
    }
    let err = characterize(&alone("LATH"), &SWEEP, &Failing).unwrap_err();
    assert!(
        matches!(&err, Error::Simulation(s) if s == RESTING_FAILURE),
        "{err}"
    );
}

#[test]
fn a_simulator_without_resting_states_still_times_a_latch() {
    struct Without;
    impl Simulator for Without {
        fn pulse(
            &self,
            cell: &Cell,
            corner: Corner,
            p: &chronos_char::PulseTrial,
        ) -> Result<[f64; 2], Error> {
            Ok(common::pulse::model(cell, corner.voltage, p, (0.9, 0.6)))
        }

        fn simulate(
            &self,
            cell: &Cell,
            corner: Corner,
            points: &[Stimulus],
        ) -> Result<Vec<Measurement>, Error> {
            Fake::new(Behaviour::Model).simulate(cell, corner, points)
        }
        fn capture(
            &self,
            cell: &Cell,
            corner: Corner,
            captures: &[Capture],
        ) -> Result<Vec<Outcome>, Error> {
            Fake::new(Behaviour::Model).capture(cell, corner, captures)
        }
        fn assert(
            &self,
            cell: &Cell,
            corner: Corner,
            assertions: &[Assertion],
        ) -> Result<Vec<Outcome>, Error> {
            Fake::new(Behaviour::Model).assert(cell, corner, assertions)
        }
    }
    for latch in LATCHES.iter().chain(&RESET_LATCHES) {
        let read = |text: String| Library::from_ast(&parse(&text).unwrap()).unwrap();
        let skeleton = alone(latch.cell);
        let full = read(characterize(&skeleton, &SWEEP, &Fake::new(Behaviour::Model)).unwrap());
        let timed = read(characterize(&skeleton, &SWEEP, &Without).unwrap());
        let (full, timed) = (
            full.cell(latch.cell).unwrap(),
            timed.cell(latch.cell).unwrap(),
        );
        assert!(timed.leakage_power.is_empty() && timed.cell_leakage_power.is_none());
        assert_eq!(timed.pins.len(), full.pins.len());
        for (timed, full) in timed.pins.iter().zip(&full.pins) {
            assert!(timed.internal_power.is_empty(), "{}", timed.name);
            assert_eq!(timed.capacitance, full.capacitance, "{}", timed.name);
            assert_eq!(
                format!("{:?}", timed.timing),
                format!("{:?}", full.timing),
                "{}/{}",
                latch.cell,
                timed.name
            );
        }
    }
}

#[test]
fn simultaneous_assertion_rejects_qn_that_retains_the_captured_value() {
    let low = alone("LATLRP");
    let high = low
        .replace("clear_preset_var1 : L;", "clear_preset_var1 : H;")
        .replace("clear_preset_var2 : L;", "clear_preset_var2 : H;");
    // Q and QN must reach the same rail. QN instead keeps !D, so
    // exactly one of the two initial data levels exposes the fault.
    for (skeleton, edge, wrong_rail) in [(low, Fall, 1.0), (high, Rise, 0.0)] {
        let err = characterize(&skeleton, &SWEEP, &Fake::new(Behaviour::HoldsQn)).unwrap_err();
        assert!(
            matches!(
                &err,
                Error::ResetLevels { cell, clear, preset, output, edge: expected, reading }
                    if cell == "LATLRP" && clear == "RN" && preset == "P" && output == "QN"
                        && *expected == edge && *reading == wrong_rail
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("LATLRP/QN: ends at {wrong_rail} V with RN and P asserted, where its clear_preset_var levels make it {edge}")
        );
    }
}

#[test]
fn a_latch_that_never_closes_is_a_typed_error() {
    for latch in &LATCHES {
        let skeleton = alone(latch.cell);
        assert_eq!(skeleton.matches("    cell (").count(), 1);
        let fake = Fake::new(Behaviour::Open);
        let err = characterize(&skeleton, &SWEEP, &fake).unwrap_err();
        assert!(
            matches!(
                &err,
                Error::Transparent { cell, pin }
                    if cell == latch.cell && pin == latch.outputs[0].0
            ),
            "{err:?}"
        );
        assert!(
            err.to_string().contains(&format!(
                "{} stays transparent after its enable closes",
                latch.cell
            )),
            "{err}"
        );
    }
}

#[test]
fn no_bracket_is_a_typed_error_naming_the_point() {
    // A setup time beyond the limit: no margin passes up to it.
    let err = characterize(&alone("LATH"), &SWEEP, &Fake::with(100.0)).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::NoBracket { cell, pin, check, edge, clock_slew_ps, data_slew_ps, missing: search::Missing::Pass, limit_ps }
                if cell == "LATH" && pin == "D" && *check == Check::Setup && *edge == Rise
                    && *clock_slew_ps == 10.0 && *data_slew_ps == 10.0 && *limit_ps == 40.0
        ),
        "{err}"
    );
    assert!(
        err.to_string().contains(
            "no passing margin for the setup rise_constraint of LATH/D at clock slew 10 ps and data slew 10 ps within 40 ps"
        ),
        "{err}"
    );
    // A hold time below the negative limit: every margin down to it passes.
    let err = characterize(&alone("LATH"), &SWEEP, &Fake::with(-1000.0)).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::NoBracket {
                missing: search::Missing::Fail,
                check: Check::Setup,
                ..
            }
        ),
        "{err}"
    );
}

#[test]
fn broken_readings_are_measurement_errors() {
    for (fault, expected) in [
        (
            Fault::Midrail,
            "LATH/Q rise: the output did not reach the level of the data when the enable opened",
        ),
        (
            Fault::Stuck,
            "LATH/Q rise: the output did not switch when the enable opened it",
        ),
    ] {
        let err = characterize(&alone("LATH"), &SWEEP, &Fake::with_fault(fault)).unwrap_err();
        assert!(matches!(&err, Error::Measurement(_)), "{err:?}");
        assert!(err.to_string().contains(expected), "{err}");
    }
    let err = characterize(&alone("LATH"), &SWEEP, &Fake::with_fault(Fault::Nan)).unwrap_err();
    assert!(matches!(&err, Error::Measurement(_)), "{err:?}");
    assert!(err.to_string().contains("LATH"), "{err}");
    // A settled reference of a check that ends at neither rail: a latch
    // that holds nothing in particular, which is not transparency either.
    let err =
        characterize(&alone("LATH"), &SWEEP, &Fake::with_fault(Fault::Reference)).unwrap_err();
    assert!(matches!(&err, Error::Measurement(_)), "{err:?}");
    assert!(
        err.to_string().contains(
            "LATH/Q rise: the output did not hold the level the closing edge captured with the \
             data settled"
        ),
        "{err}"
    );
}

#[test]
fn skeletons_outside_the_scope_are_refused() {
    let edits = [
        // A clear or a preset naming the enable or the data pin.
        |lib: &str| {
            lib.replacen(
                "enable : \"E\";",
                "enable : \"E\";\n            clear : \"E\";",
                1,
            )
        },
        |lib: &str| {
            lib.replacen(
                "enable : \"E\";",
                "enable : \"E\";\n            preset : \"D\";",
                1,
            )
        },
        // A clear that names more than one pin.
        |lib: &str| {
            lib.replacen(
                "enable : \"E\";",
                "enable : \"E\";\n            clear : \"E | D\";",
                1,
            )
        },
        |lib: &str| {
            lib.replacen(
                "enable : \"E\";",
                "enable : \"E\";\n            enable_also : \"D\";",
                1,
            )
        },
        |lib: &str| {
            lib.replacen(
                "enable : \"E\";",
                "enable : \"E\";\n            power_down_function : \"!VDD + VSS\";",
                1,
            )
        },
        // An SR latch: neither enable nor data_in.
        |lib: &str| lib.replacen("enable : \"E\";\n            data_in : \"D\";", "", 1),
        |lib: &str| lib.replacen("enable : \"E\";", "enable : \"E & D\";", 1),
        |lib: &str| lib.replacen("data_in : \"D\";", "data_in : \"!D\";", 1),
        |lib: &str| lib.replacen("data_in : \"D\";", "data_in : \"E\";", 1),
        |lib: &str| {
            lib.replacen(
                "pin (E) { direction : input; }",
                "pin (E) { direction : input; }\n        pin (X) { direction : input; }",
                1,
            )
        },
        |lib: &str| lib.replacen(r#"function : "IQ";"#, r#"function : "E";"#, 1),
        |lib: &str| {
            lib.replacen(
            "pin (E) { direction : input; }",
            "pin (E) { direction : input; timing () { related_pin : \"D\"; timing_type : combinational; } }",
            1,
        )
        },
        |lib: &str| {
            lib.replacen(
                "pin (E) { direction : input; }",
                "pin (E) { direction : input; three_state : \"D\"; }",
                1,
            )
        },
        |lib: &str| {
            lib.replacen(
                "pin (E) { direction : input; }",
                "pin (E) { direction : inout; }",
                1,
            )
        },
        // An ff group beside the latch, and a second latch.
        |lib: &str| {
            lib.replacen(
            "latch (IQ, IQN) {",
            "ff (IQ, IQN) { clocked_on : \"E\"; next_state : \"D\"; }\n        latch (IQ, IQN) {",
            1,
        )
        },
        |lib: &str| {
            lib.replacen(
                "latch (IQ, IQN) {",
                "latch (IQ, IQN) { enable : \"E\"; data_in : \"D\"; }\n        latch (IQ, IQN) {",
                1,
            )
        },
        |lib: &str| {
            lib.replacen(
                "latch (IQ, IQN) {",
                "statetable (E, IQ) {}\n        latch (IQ, IQN) {",
                1,
            )
        },
    ];
    for (i, edit) in edits.into_iter().enumerate() {
        let edited = edit(&alone("LATH"));
        assert_ne!(edited, alone("LATH"), "edit {i} changed nothing");
        let fake = Fake::new(Behaviour::Model);
        let err = characterize(&edited, &SWEEP, &fake).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "edit {i}: {err:?}");
        assert_eq!(fake.calls.get(), 0, "edit {i}");
    }
    // The enable may name its pin negated in either spelling, which
    // turns the latch into one its enable opens on a falling edge.
    for enable in ["E", "E'", "!E"] {
        let skeleton =
            alone("LATH").replacen("enable : \"E\";", &format!("enable : \"{enable}\";"), 1);
        let (_, report) = characterize_with_report(&skeleton, &SWEEP, &Fake::new(Behaviour::Model))
            .unwrap_or_else(|e| panic!("{enable}: {e}"));
        assert_eq!(report.searches.len(), 2 * 2 * 9);
    }
}

/// The READMEs quote the recorded OpenSTA run, so their figures must be the
/// ones in its transcript.
#[test]
fn the_readmes_quote_the_recorded_latch_power_readings() {
    let readings: BTreeSet<u64> = include_str!("data/opensta/latch_power.txt")
        .lines()
        .filter_map(|line| line.strip_prefix("Sequential"))
        .map(|columns| {
            let internal = columns.split_whitespace().next().unwrap();
            internal.parse::<f64>().unwrap().to_bits()
        })
        .collect();
    // Two runs with a held output, without and with data activity, one with
    // the data pin's tables scaled, and three with a switching output
    // (plain, with data activity, with scaled data tables) all differ.
    assert_eq!(readings.len(), 6);
    for readme in [
        include_str!("../README.md"),
        include_str!("data/opensta/README.md"),
    ] {
        let quoted: BTreeSet<u64> = readme
            .split_whitespace()
            .filter_map(|word| word.parse::<f64>().ok())
            .map(f64::to_bits)
            .collect();
        assert!(readings.is_subset(&quoted));
    }
}
