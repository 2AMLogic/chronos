//! Flip-flop characterization against a stand-in simulator whose setup and
//! hold thresholds are known, including a negative hold time, and whose
//! clock energies and leakage follow a rule the test states.

mod common;

use chronos::liberty::{
    parse, Cell, Direction, Expr, InternalPower, Library, PowerTable, Table, TimingArc,
    TimingSense, TimingType, Variable,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::search;
use chronos_char::{
    characterize, characterize_with_report, Capture, Check, Corner, Error, Limits, Measurement,
    Outcome, Rest, SetupHold, Simulator, Stimulus, Sweep, Toggle, Toggled,
};
use std::cell::{Cell as Count, RefCell};
use std::collections::{BTreeMap, BTreeSet};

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
    cell (DFF) {
        ff (IQ, IQN) {
            clocked_on : "CK";
            next_state : "D";
        }
        pin (CK) { direction : input; }
        pin (D) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
    }
    cell (DFFN) {
        ff (IQ, IQN) {
            clocked_on : "CK'";
            next_state : "D";
        }
        pin (D) { direction : input; }
        pin (CK) { direction : input; }
        pin (Q) { direction : output; function : "IQ"; }
        pin (QN) { direction : output; function : "!IQ"; }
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
    // Exercise different second-axis widths for timing and constraint tables.
    slews_ps: &[10.0, 25.0, 40.0],
    loads_ff: &[1.0, 4.0],
    setup_hold: SETTINGS,
};

// The margin each check passes from, by data edge: the hold time of a
// rising data edge is negative.
const THRESHOLDS: [[f64; 2]; 2] = [[20.0, 15.0], [-5.0, 3.0]];

fn threshold(check: Check, edge: Transition) -> f64 {
    THRESHOLDS[usize::from(check == Check::Hold)][usize::from(edge == Fall)]
}

fn passes(check: Check, edge: Transition, margin: f64) -> bool {
    margin >= threshold(check, edge)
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

// The stand-in's power. Its leakage in a resting state, in amperes, grows
// with the clock, the data and the stored bit; the energy of the active
// clock edge while the output holds and of the return edge, in fJ, with
// the stored bit; and a capture costs the hold energy of its stored bit
// and a further `capture` fJ, besides charging a rising output's load.
fn amperes(clock_high: bool, data_high: bool, state_high: bool) -> f64 {
    1e-9 * (1.0
        + 2.0 * f64::from(u8::from(clock_high))
        + 3.0 * f64::from(u8::from(data_high))
        + 4.0 * f64::from(u8::from(state_high)))
}
const HOLD: [f64; 2] = [5.0, 8.0];
const RETURN: [f64; 2] = [7.0, 18.0];
const CAPTURE: [f64; 2] = [4.0, 5.0];
// The energy of a data edge, in fJ, by the levels before it, its ramp and
// the load on the outputs, so that a table read at the wrong condition,
// edge or grid point shows.
fn data_energy(clock: bool, data: bool, state: bool, ramp_ps: f64, load_ff: f64) -> f64 {
    1.0 + f64::from(u8::from(clock))
        + 2.0 * f64::from(u8::from(data))
        + 4.0 * f64::from(u8::from(state))
        + ramp_ps / 1000.0
        + load_ff / 64.0
}
// The rests the stand-in reports after the two clock edges, in ps.
const REST_PS: [f64; 2] = [400.0, 300.0];

/// The output edge of a toggle whose data starts at `data_high`, seen on
/// an output that inverts the state when `inverting`.
fn captured(data_high: bool, inverting: bool) -> Transition {
    if !data_high != inverting {
        Rise
    } else {
        Fall
    }
}

/// Whether an output's function is the inverse of the state.
fn inverting(cell: &Cell, output: &str) -> bool {
    matches!(cell.pin(output).unwrap().function, Some(Expr::Not(_)))
}

/// The deck a capture describes, read back from its waveform: a timing
/// trial, with its check, data edge and margin; a hold, whose data sits at
/// the stored bit from the start; or a toggle, whose data steps to the
/// other bit one settled margin before the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Deck {
    Trial(Check, Transition, f64),
    Hold,
    Step,
}

struct Fake {
    /// Overrides every threshold when set.
    threshold: Option<f64>,
    pulse_verdict: Option<bool>,
    pulse_runs: Count<usize>,
    calls: Count<usize>,
    /// The time from the measured edge to the horizon, by table point.
    horizons: RefCell<BTreeMap<String, f64>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            threshold: None,
            pulse_verdict: None,
            pulse_runs: Count::new(0),
            calls: Count::new(0),
            horizons: RefCell::default(),
        }
    }

    fn with(threshold: f64) -> Self {
        Self {
            threshold: Some(threshold),
            ..Self::new()
        }
    }

    /// The crossings of the two data transitions of a timing trial, which
    /// always returns.
    fn transitions(c: &Capture) -> (f64, f64) {
        match c.data_at_ps {
            Some((first, Some(second))) => (first, second),
            _ => panic!("a timing trial transitions its data twice: {c:?}"),
        }
    }

    fn deck(c: &Capture) -> Deck {
        let measured = c.clock_at_ps[2];
        match c.data_at_ps {
            // A timing trial: data that settled before the edge makes a
            // hold trial, constrained by its return; otherwise a setup
            // trial, constrained by its first transition.
            Some((first, Some(second))) => {
                let before = measured - first;
                let after = second - measured;
                if before >= after {
                    Deck::Trial(Check::Hold, if c.data_high { Rise } else { Fall }, after)
                } else {
                    Deck::Trial(Check::Setup, if c.data_high { Fall } else { Rise }, before)
                }
            }
            Some((first, None)) => {
                assert!(measured - first >= SETTINGS.settled_ps, "{c:?}");
                Deck::Step
            }
            None => Deck::Hold,
        }
    }

    /// The stored bit before the measured edge: the level the data holds
    /// or starts at.
    fn stored(c: &Capture) -> usize {
        usize::from(c.data_high)
    }

    /// The supply charges and rests of a hold or a toggle, from the rule:
    /// the energy of each edge plus the leakage of its rest, and the load
    /// of a rising output.
    fn supply(cell: &Cell, corner: Corner, c: &Capture) -> ([f64; 2], [f64; 2]) {
        let volts = corner.voltage;
        let stored = Self::stored(c);
        let (active, after_high) = match Self::deck(c) {
            Deck::Hold => (HOLD[stored], stored),
            Deck::Step => {
                assert!(c.load_all_outputs);
                let rising = cell
                    .pins
                    .iter()
                    .filter(|p| {
                        p.direction == Direction::Output
                            && captured(c.data_high, inverting(cell, &p.name)) == Rise
                    })
                    .count();
                let load = rising as f64 * c.load_ff * volts * volts;
                (HOLD[stored] + CAPTURE[stored] + load, 1 - stored)
            }
            deck => panic!("a hold or a toggle, not {deck:?}: {c:?}"),
        };
        // After the active edge the clock rests active; after the return
        // edge inactive, with the data still at the stored bit.
        let rest = |clock_high: bool, data_high: bool, state_high: bool, ps: f64| {
            1000.0 * volts * amperes(clock_high, data_high, state_high) * ps
        };
        (
            [
                (RETURN[stored] + rest(c.clock_edge == Fall, stored != 0, stored != 0, REST_PS[0]))
                    / volts,
                (active
                    + rest(
                        c.clock_edge == Rise,
                        after_high != 0,
                        after_high != 0,
                        REST_PS[1],
                    ))
                    / volts,
            ],
            REST_PS,
        )
    }
}

impl Simulator for Fake {
    fn pulse(
        &self,
        cell: &Cell,
        corner: Corner,
        p: &chronos_char::PulseTrial,
    ) -> Result<[f64; 2], Error> {
        self.pulse_runs.set(self.pulse_runs.get() + 1);
        if let Some(passes) = self.pulse_verdict {
            // DFF/Q is the first observed output.
            let old = p.data_pwl[0].1;
            return Ok([old, if passes { corner.voltage - old } else { old }]);
        }
        Ok(common::pulse::model(cell, corner.voltage, p, (0.9, 0.6)))
    }

    fn simulate(&self, _: &Cell, _: Corner, _: &[Stimulus]) -> Result<Vec<Measurement>, Error> {
        panic!("a flip-flop has no combinational stimuli")
    }

    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        assert_eq!(corner, SWEEP.corner);
        assert!(["DFF", "DFFN"].contains(&cell.name.as_str()));
        // Every level of the clock and data with either stored bit, each
        // once, with the smallest slew's ramps.
        let seen: BTreeSet<_> = states
            .iter()
            .map(|r| (r.clock_high, r.data_high, r.state_high))
            .collect();
        assert_eq!(seen.len(), 8);
        assert_eq!(states.len(), 8);
        Ok(states
            .iter()
            .map(|r| {
                assert_eq!((r.clock, r.data), ("CK", "D"));
                assert_eq!(r.clock_edge == Rise, cell.name == "DFF");
                assert!(r.resets.is_empty());
                assert!(r.clock_ramp_ps > 0.0 && r.data_ramp_ps > 0.0, "{r:?}");
                amperes(r.clock_high, r.data_high, r.state_high)
            })
            .collect())
    }

    fn toggle(
        &self,
        _: &Cell,
        corner: Corner,
        toggles: &[Toggle<'_>],
    ) -> Result<Vec<Toggled>, Error> {
        let volts = corner.voltage;
        Ok(toggles
            .iter()
            .map(|t| {
                let r = &t.from;
                assert_eq!(t.pin, "D");
                // The data starts at the stored bit and moves away first.
                assert_eq!(r.data_high, r.state_high);
                assert!(t.settle_ps >= 2000.0, "{t:?}");
                let supply = |i: usize, data: bool| {
                    let energy =
                        data_energy(r.clock_high, data, r.state_high, t.ramps_ps[i], t.load_ff);
                    // The data moves to the other level and back.
                    let after = !data;
                    let leak = amperes(r.clock_high, after, r.state_high);
                    (energy + 1000.0 * volts * leak * REST_PS[i]) / volts
                };
                Toggled {
                    supply_fc: [supply(0, r.data_high), supply(1, !r.data_high)],
                    rest_ps: REST_PS,
                }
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
        assert!(["DFF", "DFFN"].contains(&cell.name.as_str()));
        captures
            .iter()
            .map(|c| {
                self.calls.set(self.calls.get() + 1);
                assert_eq!((c.clock, c.data), ("CK", "D"));
                assert!(["Q", "QN"].contains(&c.output));
                assert_eq!(c.clock_edge == Rise, cell.name == "DFF");
                assert_eq!((c.rise_v, c.fall_v), (0.9, 0.6));
                assert_eq!(c.reset, None);
                // Reconstruct the PWL endpoints independently from the input
                // threshold voltages, including the return ramps.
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
                let return_edge = if active { Fall } else { Rise };
                if c.load_all_outputs {
                    assert!(
                        (c.clock_return_ramp_ps / ramp(1.0, return_edge)
                            - c.clock_ramp_ps / ramp(1.0, c.clock_edge))
                        .abs()
                            < 1e-9
                    );
                } else {
                    assert_eq!(c.clock_return_ramp_ps, c.clock_ramp_ps);
                }
                let measured = endpoints(measured, active, c.clock_ramp_ps);
                assert!(
                    0.0 < init.0 && init.1 < returned.0 && returned.1 < measured.0,
                    "overlapping clock ramps: {c:?}"
                );
                // The data ramps of the deck, in order: a trial has the
                // transition of its constrained edge and its return, a
                // toggle one step a settled margin before the edge, and a
                // hold none.
                let data_end = match c.data_at_ps {
                    Some((first_at, second_at)) => {
                        let first = endpoints(first_at, !c.data_high, c.data_ramp_ps);
                        assert!(
                            returned.1 < first.0,
                            "overlapping initialization or data ramps: {c:?}"
                        );
                        match second_at {
                            Some(second_at) => {
                                let second = endpoints(second_at, c.data_high, c.data_ramp_ps);
                                assert!(first.1 < second.0, "{c:?}");
                                second.1
                            }
                            None => {
                                assert!(first.1 < measured.0, "{c:?}");
                                first.1
                            }
                        }
                    }
                    None => 0.0,
                };
                // Every capture of a table point is judged the same time
                // after the measured edge, past its last data ramp.
                let horizon = c.horizon_ps - c.clock_at_ps[2];
                assert!(c.horizon_ps >= data_end, "horizon inside a ramp: {c:?}");
                let point = format!(
                    "{} {} {} {} {} {}",
                    cell.name,
                    c.output,
                    c.clock_ramp_ps,
                    c.data_ramp_ps,
                    c.load_ff,
                    c.load_all_outputs
                );
                let first_horizon = *self.horizons.borrow_mut().entry(point).or_insert(horizon);
                assert!((horizon - first_horizon).abs() < 1e-9, "{c:?}");
                let deck = Self::deck(c);
                assert_eq!(c.load_all_outputs, !matches!(deck, Deck::Trial(..)));
                // A hold keeps its level, a toggle captures the other bit
                // and a trial passes from its threshold on.
                let inverting = inverting(cell, c.output);
                let pass = match deck {
                    Deck::Hold => {
                        // The output holds the level of the stored bit.
                        assert_eq!(c.output_edge, captured(!c.data_high, inverting));
                        true
                    }
                    Deck::Step => {
                        assert_eq!(c.output_edge, captured(c.data_high, inverting));
                        true
                    }
                    Deck::Trial(check, edge, margin) => {
                        margin >= self.threshold.unwrap_or_else(|| threshold(check, edge))
                    }
                };
                let settled = settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff);
                let switching = !matches!(deck, Deck::Hold);
                let (supply_fc, rest_ps) = match deck {
                    Deck::Trial(..) => ([0.0; 2], [0.0; 2]),
                    Deck::Hold | Deck::Step => Self::supply(cell, corner, c),
                };
                Ok(Outcome {
                    delay_ps: (switching && pass).then_some(settled),
                    slew_ps: (switching && pass).then_some(settled),
                    final_v: if (c.output_edge == Rise) == pass {
                        1.0
                    } else {
                        0.0
                    },
                    clock_charge_fc: 2.0 * c.clock_ramp_ps,
                    data_charge_fc: if c.data_at_ps.is_some() {
                        -c.data_ramp_ps
                    } else {
                        0.0
                    },
                    reset_charge_fc: 0.0,
                    supply_fc,
                    rest_ps,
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

fn check<'a>(lib: &'a Library, cell: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin("D")
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
}

fn arc<'a>(lib: &'a Library, cell: &str, pin: &str) -> &'a TimingArc {
    &lib.cell(cell).unwrap().pin(pin).unwrap().timing[0]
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

#[test]
fn tables_timing_types_and_run_report() {
    let fake = Fake::new();
    let (text, report) = characterize_with_report(LIB, &SWEEP, &fake).unwrap();
    assert_eq!(text, characterize(LIB, &SWEEP, &Fake::new()).unwrap());
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for (cell, edge, kind, setup, hold, outputs) in [
        (
            "DFF",
            Rise,
            TimingType::RisingEdge,
            TimingType::SetupRising,
            TimingType::HoldRising,
            &[("Q", false)][..],
        ),
        (
            "DFFN",
            Fall,
            TimingType::FallingEdge,
            TimingType::SetupFalling,
            TimingType::HoldFalling,
            &[("Q", false), ("QN", true)][..],
        ),
    ] {
        assert_eq!(lib.cell(cell).unwrap().ff.as_ref().unwrap().variable1, "IQ");
        // Each clock-to-output arc states the active clock edge and holds
        // the stand-in's settled delay over clock slew and load.
        for (pin, inverting) in outputs {
            let output = arc(&lib, cell, pin);
            assert_eq!(output.related_pin.as_deref(), Some("CK"));
            assert_eq!(output.timing_type, Some(kind));
            assert_eq!(output.timing_sense, Some(TimingSense::NonUnate));
            for (table, output_edge, is_slew) in [
                (&output.cell_rise, Rise, false),
                (&output.cell_fall, Fall, false),
                (&output.rise_transition, Rise, true),
                (&output.fall_transition, Fall, true),
            ] {
                assert_eq!(
                    axes(table),
                    (SWEEP.slews_ps.to_vec(), SWEEP.loads_ff.to_vec())
                );
                for &slew in SWEEP.slews_ps {
                    for &load in SWEEP.loads_ff {
                        let data_edge = if (output_edge == Fall) != *inverting {
                            Fall
                        } else {
                            Rise
                        };
                        let settled = settled_delay(ramp(slew, edge), ramp(slew, data_edge), load);
                        let expected = if is_slew { settled / 0.8 } else { settled };
                        assert_eq!(value(table, slew, load), expected, "{cell}/{pin}");
                    }
                }
            }
        }
        // Every constraint value is on the passing side of its threshold,
        // over the clock slews in rows and the data slews in columns.
        for (kind, check_kind) in [(setup, Check::Setup), (hold, Check::Hold)] {
            let group = check(&lib, cell, kind);
            assert_eq!(group.related_pin.as_deref(), Some("CK"));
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
                for &clock_slew in SWEEP.slews_ps {
                    for &data_slew in SWEEP.slews_ps {
                        let written = value(table, clock_slew, data_slew);
                        assert!(
                            verified(written, check_kind, data_edge),
                            "{cell} {kind:?}: {written}"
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
    }
    // Pin capacitances are the largest charges over the grid.
    let dff = lib.cell("DFF").unwrap();
    assert_eq!(
        dff.pin("CK").unwrap().capacitance,
        Some(2.0 * ramp(40.0, Rise))
    );
    assert_eq!(dff.pin("D").unwrap().capacitance, Some(ramp(40.0, Rise)));
    // The runs reported per table point add up to the captures the stand-in
    // saw, besides the settled captures of the clock-to-output grid and,
    // per grid point, the two holds and the two cell-wide toggles.
    let points = SWEEP.slews_ps.len() * SWEEP.loads_ff.len();
    let settled = 3 * points * 2;
    let power = 2 * points * 4;
    assert_eq!(
        report.searches.iter().map(|s| s.runs).sum::<usize>() + settled + power,
        fake.calls.get()
    );
    let points = 2 * 2 * SWEEP.slews_ps.len() * SWEEP.slews_ps.len();
    assert_eq!(report.searches.len(), 2 * points);
    for s in &report.searches {
        let rising = s.cell == "DFF";
        let kind = match (s.check, rising) {
            (Check::Setup, true) => TimingType::SetupRising,
            (Check::Setup, false) => TimingType::SetupFalling,
            (Check::Hold, true) => TimingType::HoldRising,
            (Check::Hold, false) => TimingType::HoldFalling,
            (Check::Recovery | Check::Removal, _) => panic!("no reset pin to check"),
        };
        let group = check(&lib, &s.cell, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.pin, "D");
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!(s.runs >= 3);
    }
    assert_eq!(report.pulse_widths.len(), 2 * 2 * SWEEP.slews_ps.len());
    assert_eq!(
        report.pulse_widths.iter().map(|p| p.runs).sum::<usize>(),
        fake.pulse_runs.get()
    );
    for point in report.pulse_widths {
        let active = (point.edge == Rise) == (point.cell == "DFF");
        // Rising CK crosses at 90%, falling at 60%. At the stricter of
        // the two thresholds the dwell is the reported width minus the
        // travel time between thresholds on the returning ramp.
        let floor = 0.3
            * ramp(
                point.clock_slew_ps,
                if point.edge == Rise { Fall } else { Rise },
            );
        let expected = floor + if active { 8.0 } else { 4.0 };
        assert!(
            (point.width_ps - expected).abs() <= SETTINGS.limits.resolution_ps,
            "{point:?} {expected}"
        );
        assert!(point.width_ps + 1e-10 >= expected);
        let group = &lib.cell(&point.cell).unwrap().pin("CK").unwrap().timing[0];
        let table = if point.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        let Some(Table::One {
            table,
            variable_1: Variable::RelatedPinTransition,
        }) = table
        else {
            panic!("expected a single clock-slew axis")
        };
        assert_eq!(table.axis(), SWEEP.slews_ps);
        assert_eq!(table.eval(point.clock_slew_ps), point.width_ps);
    }
    common::pipeline(&lib, "DFF", true);
    common::pipeline(&lib, "DFFN", false);
}

#[test]
fn a_pulse_that_passes_at_the_floor_or_fails_at_the_limit_has_no_width() {
    for (pass, missing) in [
        (true, search::Missing::Fail),
        (false, search::Missing::Pass),
    ] {
        let fake = Fake {
            pulse_verdict: Some(pass),
            ..Fake::new()
        };
        let err = characterize(LIB, &SWEEP, &fake).unwrap_err();
        assert!(
            matches!(&err, Error::NoPulseBracket { cell, pin, edge: Rise, clock_slew_ps, missing: m, floor_ps, limit_ps }
            if cell == "DFF" && pin == "CK" && *clock_slew_ps == SWEEP.slews_ps[0]
                && *m == missing && *floor_ps > 0.0 && *limit_ps > *floor_ps),
            "{err}"
        );
        assert!(err.to_string().contains("high pulse width"));
    }
}

#[test]
fn no_bracket_is_a_typed_error_naming_the_point() {
    // A setup time beyond the limit: no margin passes up to it.
    let err = characterize(LIB, &SWEEP, &Fake::with(100.0)).unwrap_err();
    assert!(matches!(
        &err,
        Error::NoBracket { cell, pin, check, edge, clock_slew_ps, data_slew_ps, missing: search::Missing::Pass, limit_ps }
            if cell == "DFF" && pin == "D" && *check == Check::Setup && *edge == Rise
                && *clock_slew_ps == 10.0 && *data_slew_ps == 10.0 && *limit_ps == 40.0
    ));
    assert!(
        err.to_string().contains(
            "no passing margin for the setup rise_constraint of DFF/D at clock slew 10 ps and data slew 10 ps within 40 ps"
        ),
        "{err}"
    );
    // A hold time below the negative limit: every margin down to it passes.
    let err = characterize(LIB, &SWEEP, &Fake::with(-1000.0)).unwrap_err();
    assert!(matches!(
        &err,
        Error::NoBracket {
            missing: search::Missing::Fail,
            check: Check::Setup,
            ..
        }
    ));
}

#[test]
fn search_on_the_stand_in_thresholds() {
    for (check_kind, edge) in [
        (Check::Setup, Rise),
        (Check::Setup, Fall),
        (Check::Hold, Rise),
        (Check::Hold, Fall),
    ] {
        let found = search::find(&SETTINGS.limits, |m| {
            Ok::<_, ()>(passes(check_kind, edge, m))
        })
        .unwrap();
        assert!(passes(check_kind, edge, found.passing_ps));
        assert!(!passes(check_kind, edge, found.failing_ps));
        assert!(found.passing_ps - threshold(check_kind, edge) <= SETTINGS.limits.resolution_ps);
    }
}

#[test]
fn slow_clock_and_data_ramps_are_ordered_at_both_search_limits() {
    let sweep = Sweep {
        slews_ps: &[208.0, 216.0],
        setup_hold: SetupHold {
            limits: Limits {
                bracket_ps: [-95.0, 95.0],
                limit_ps: 95.0,
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        ..SWEEP
    };
    let (_, report) = characterize_with_report(LIB, &sweep, &Fake::new()).unwrap();
    for point in report.searches {
        assert!(verified(point.margin_ps, point.check, point.edge));
    }
}

#[test]
fn constant_outputs_are_rejected_before_capture() {
    for function in ["IQ | IQN", "IQ & IQN", "1", "0"] {
        let skeleton = LIB.replacen(
            r#"function : "IQ""#,
            &format!(r#"function : "{function}""#),
            1,
        );
        let fake = Fake::new();
        let result = characterize(&skeleton, &SWEEP, &fake);
        assert!(
            matches!(result, Err(Error::Invalid(ref s)) if s.contains("DFF/Q")),
            "{function}"
        );
        assert_eq!(fake.calls.get(), 0, "{function}");
    }
}

#[test]
fn invalid_settings_and_skeletons_are_refused() {
    for settings in [
        SetupHold {
            limits: Limits {
                bracket_ps: [16.0, 0.0],
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        SetupHold {
            limits: Limits {
                bracket_ps: [-41.0, 16.0],
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        SetupHold {
            limits: Limits {
                bracket_ps: [0.0, 41.0],
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        SetupHold {
            limits: Limits {
                limit_ps: 0.0,
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        SetupHold {
            limits: Limits {
                limit_ps: 100.0,
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        SetupHold {
            limits: Limits {
                resolution_ps: 0.0,
                ..SETTINGS.limits
            },
            ..SETTINGS
        },
        SetupHold {
            degradation: -0.1,
            ..SETTINGS
        },
        SetupHold {
            settled_ps: f64::NAN,
            ..SETTINGS
        },
    ] {
        let sweep = Sweep {
            setup_hold: settings,
            ..SWEEP
        };
        let fake = Fake::new();
        assert!(
            matches!(characterize(LIB, &sweep, &fake), Err(Error::Invalid(_))),
            "{settings:?}"
        );
        assert_eq!(fake.calls.get(), 0, "{settings:?}");
    }
    for invalid in [
        LIB.replace("clocked_on : \"CK\";", "clocked_on : \"CK & D\";"),
        // A latch needs an enable and a data pin each naming one pin.
        format!(
            "{}\n{}",
            LIB.replace("cell (DFF) {", "cell (LATCH) {")
                .replace("ff (IQ, IQN) {", "latch (IQ, IQN) {")
                .replace("clocked_on :", "enable :")
                .replace("next_state : \"D\";", "data_in : \"D & CK\";"),
            ""
        ),
    ] {
        let err = characterize(&invalid, &SWEEP, &Fake::new());
        assert!(matches!(err, Err(Error::Invalid(_))), "{err:?}");
    }
    let edits = [
        |lib: &str| {
            lib.replacen(
                "next_state : \"D\";",
                "next_state : \"D\";\n            power_down_function : \"!VDD + VSS\";",
                1,
            )
        },
        |lib: &str| {
            lib.replace(
                "clocked_on : \"CK'\";",
                "clocked_on : \"CK'\";\n            clocked_on_also : \"CK\";",
            )
        },
        |lib: &str| lib.replacen("next_state : \"D\";", "next_state : \"D | CK\";", 1),
        |lib: &str| {
            lib.replacen(
                "next_state : \"D\";",
                "next_state : \"D\";\n            clear : \"CK'\";",
                1,
            )
        },
        |lib: &str| {
            lib.replacen(
                "pin (CK) { direction : input; }",
                "pin (E) { direction : input; }\n        pin (CK) { direction : input; }",
                1,
            )
        },
        |lib: &str| lib.replacen("clocked_on : \"CK\";", "clocked_on : \"D\";", 1),
        |lib: &str| lib.replace("function : \"!IQ\";", "function : \"CK\";"),
        |lib: &str| {
            lib.replacen("function : \"IQ\"; }", "function : \"IQ\"; timing () { related_pin : \"CK\"; timing_type : rising_edge; } }", 1)
        },
        |lib: &str| {
            lib.replacen(
                "pin (Q) { direction : output; function : \"IQ\"; }",
                "pin (Q) { direction : output; }",
                1,
            )
        },
    ];
    for (i, edit) in edits.into_iter().enumerate() {
        let edited = edit(LIB);
        assert_ne!(edited, LIB, "edit {i} changed nothing");
        let err = characterize(&edited, &SWEEP, &Fake::new());
        assert!(matches!(err, Err(Error::Invalid(_))), "edit {i}: {err:?}");
    }
}

/// Captures correctly everywhere and settles in 20 ps from 16 ps of margin
/// on. Below it, or in every capture, reports the given bad reading.
struct Broken {
    delay_ps: f64,
    final_v: Option<f64>,
    reference_too: bool,
}

impl Simulator for Broken {
    fn simulate(&self, _: &Cell, _: Corner, _: &[Stimulus]) -> Result<Vec<Measurement>, Error> {
        panic!("a flip-flop has no combinational stimuli")
    }

    fn capture(
        &self,
        _: &Cell,
        corner: Corner,
        captures: &[Capture],
    ) -> Result<Vec<Outcome>, Error> {
        Ok(captures
            .iter()
            .map(|c| {
                let measured = c.clock_at_ps[2];
                // A settled capture has both data edges far from the clock,
                // as a hold or a toggle has its data settled around it.
                let settled = match Fake::deck(c) {
                    Deck::Trial(..) => {
                        let (first, second) = Fake::transitions(c);
                        (measured - first) == (second - measured)
                    }
                    Deck::Hold | Deck::Step => true,
                };
                let margin = match Fake::deck(c) {
                    Deck::Trial(_, _, margin) => margin,
                    _ => 0.0,
                };
                let bad = if settled {
                    self.reference_too
                } else {
                    margin < 16.0
                };
                let rail = if c.output_edge == Rise {
                    corner.voltage
                } else {
                    0.0
                };
                Outcome {
                    delay_ps: Some(if bad { self.delay_ps } else { 20.0 }),
                    slew_ps: Some(20.0),
                    final_v: self.final_v.filter(|_| bad).unwrap_or(rail),
                    clock_charge_fc: 1.0,
                    data_charge_fc: 1.0,
                    reset_charge_fc: 0.0,
                    supply_fc: [0.0; 2],
                    rest_ps: [0.0; 2],
                }
            })
            .collect())
    }
}

#[test]
fn non_finite_readings_are_measurement_errors() {
    for reference_too in [false, true] {
        for (delay_ps, final_v) in [
            (f64::NAN, None),
            (f64::INFINITY, None),
            (f64::NEG_INFINITY, None),
            (20.0, Some(f64::NAN)),
        ] {
            let broken = Broken {
                delay_ps,
                final_v,
                reference_too,
            };
            let err = characterize(LIB, &SWEEP, &broken).unwrap_err();
            assert!(matches!(err, Error::Measurement(_)), "{err}");
        }
    }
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

/// The `internal_power` groups of `pin` with their conditions.
fn groups<'a>(
    lib: &'a Library,
    cell: &str,
    pin: &str,
) -> Vec<(Option<&'a str>, &'a InternalPower)> {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .internal_power
        .iter()
        .map(|g| (g.when.as_deref(), g))
        .collect()
}

#[test]
fn leakage_groups_select_one_measured_value_per_resting_state() {
    let text = characterize(LIB, &SWEEP, &Fake::new()).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for cell in ["DFF", "DFFN"] {
        let cell = lib.cell(cell).unwrap();
        assert_eq!(cell.leakage_power.len(), 8);
        // Every level of CK, D and IQ with exactly one group, whose value
        // is the stand-in's current times the supply.
        let mut largest = 0.0_f64;
        for ck in [false, true] {
            for d in [false, true] {
                for iq in [false, true] {
                    let mut selected = Vec::new();
                    for group in &cell.leakage_power {
                        let when = group.when.as_deref().expect("a condition");
                        let condition = Expr::parse(when).unwrap();
                        let holds = condition.eval(&|name: &str| {
                            Some(match name {
                                "CK" => ck,
                                "D" => d,
                                "IQ" => iq,
                                other => panic!("unexpected variable {other} in {when}"),
                            })
                        });
                        if holds {
                            selected.push((when, group.value));
                        }
                    }
                    let expected = amperes(ck, d, iq) * SWEEP.corner.voltage;
                    assert_eq!(
                        selected,
                        vec![(condition_text(cell, ck, d, iq).as_str(), expected)],
                        "{cell:?} at CK={ck} D={d} IQ={iq}"
                    );
                    largest = largest.max(expected);
                }
            }
        }
        assert_eq!(cell.cell_leakage_power, Some(largest));
        assert!(cell
            .leakage_power
            .iter()
            .all(|g| g.related_pg_pin.is_none()));
    }
}

/// The `when` of a resting state: each input of the cell in pin order at
/// its level, then the stored bit.
fn condition_text(cell: &Cell, ck: bool, d: bool, iq: bool) -> String {
    let term = |pin: &str, high: bool| {
        if high {
            pin.to_owned()
        } else {
            format!("!{pin}")
        }
    };
    cell.pins
        .iter()
        .filter(|pin| pin.direction == Direction::Input)
        .map(|pin| {
            let high = match pin.name.as_str() {
                "CK" => ck,
                "D" => d,
                other => panic!("unexpected input {other}"),
            };
            term(&pin.name, high)
        })
        .chain([term("IQ", iq)])
        .collect::<Vec<_>>()
        .join("&")
}

#[test]
fn clock_and_output_power_groups_follow_the_energies_and_split_each_edge_once() {
    let text = characterize(LIB, &SWEEP, &Fake::new()).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for (cell, rising) in [("DFF", true), ("DFFN", false)] {
        let outputs = if rising { &["Q"][..] } else { &["Q", "QN"][..] };
        let clock = groups(&lib, cell, "CK");
        // Only the two complementary conditions may contribute to a
        // holding edge; an unconditional group would be additive.
        assert_eq!(
            clock.iter().map(|(when, _)| *when).collect::<Vec<_>>(),
            vec![Some("!IQ"), Some("IQ")]
        );
        for (q, group) in clock.iter().enumerate() {
            let (rise, fall) = if rising {
                (HOLD[q], RETURN[q])
            } else {
                (RETURN[q], HOLD[q])
            };
            assert_eq!(group.1.related_pin.as_deref(), Some("CK"));
            assert_eq!(power_table(&group.1.rise_power), vec![rise; 6], "{cell}");
            assert_eq!(power_table(&group.1.fall_power), vec![fall; 6], "{cell}");
        }
        for &pin in outputs {
            let inverting = pin == "QN";
            // One unconditional group: the edge itself tells the stored
            // bit, which a `when` would have a consumer weigh again.
            let output = groups(&lib, cell, pin);
            assert_eq!(
                output.iter().map(|(when, _)| *when).collect::<Vec<_>>(),
                vec![None]
            );
            let group = output[0].1;
            assert_eq!(group.related_pin.as_deref(), Some("CK"));
            let share = |q: usize| vec![CAPTURE[q] / outputs.len() as f64; 6];
            let rising = usize::from(inverting);
            assert_eq!(
                power_table(&group.rise_power),
                share(rising),
                "{cell}/{pin}"
            );
            assert_eq!(
                power_table(&group.fall_power),
                share(1 - rising),
                "{cell}/{pin}"
            );
        }
        // Each clock edge is accounted once: the active edge through the
        // clock pin's group, a capture through the output's, the return
        // edge through the clock pin's group of the bit the cycle leaves.
        let select = |pin: &str, when: Option<&str>| {
            groups(&lib, cell, pin)
                .into_iter()
                .find(|(w, _)| *w == when)
                .unwrap()
                .1
        };
        let table = |group: &InternalPower, rise: bool| {
            let values = power_table(if rise {
                &group.rise_power
            } else {
                &group.fall_power
            });
            assert!(
                values.windows(2).all(|w| w[0] == w[1]),
                "no load dependence"
            );
            values[0]
        };
        for q in 0..2 {
            let stored = if q == 0 { "!IQ" } else { "IQ" };
            let after = if q == 0 { "IQ" } else { "!IQ" };
            let active = table(select("CK", Some(stored)), rising);
            assert_eq!(active, HOLD[q], "{cell}: the active edge holding");
            let ret = table(select("CK", Some(stored)), !rising);
            assert_eq!(ret, RETURN[q], "{cell}: the return edge at the stored bit");
            let capture: f64 = outputs
                .iter()
                .map(|output| table(select(output, None), (q == 0) != (*output == "QN")))
                .sum();
            assert_eq!(capture, CAPTURE[q]);
            assert_eq!(
                active + ret,
                HOLD[q] + RETURN[q],
                "{cell}: a cycle holding the stored bit {q}"
            );
            assert_eq!(
                active + capture + table(select("CK", Some(after)), !rising),
                HOLD[q] + CAPTURE[q] + RETURN[1 - q],
                "{cell}: a cycle capturing onto the stored bit {q}"
            );
        }
    }
}

#[test]
fn data_power_groups_select_one_measured_value_per_holding_edge() {
    let text = characterize(LIB, &SWEEP, &Fake::new()).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for cell in ["DFF", "DFFN"] {
        let data = groups(&lib, cell, "D");
        assert_eq!(data.len(), 4, "{cell}");
        for ck in [false, true] {
            for iq in [false, true] {
                let selected: Vec<_> = data
                    .iter()
                    .filter(|(when, _)| {
                        Expr::parse(when.unwrap())
                            .unwrap()
                            .eval(&|name: &str| match name {
                                "CK" => Some(ck),
                                "IQ" => Some(iq),
                                other => panic!("unexpected variable {other}"),
                            })
                    })
                    .collect();
                assert_eq!(selected.len(), 1, "{cell} CK={ck} IQ={iq}");
                let group = selected[0].1;
                assert_eq!(group.related_pin.as_deref(), Some("D"));
                for edge in [Rise, Fall] {
                    let table = if edge == Rise {
                        &group.rise_power
                    } else {
                        &group.fall_power
                    };
                    let expected: Vec<_> = SWEEP
                        .slews_ps
                        .iter()
                        .flat_map(|&slew| {
                            SWEEP.loads_ff.iter().map(move |&load| {
                                data_energy(ck, edge == Fall, iq, ramp(slew, edge), load)
                            })
                        })
                        .collect();
                    for (found, expected) in power_table(table).iter().zip(&expected) {
                        assert!(
                            (found - expected).abs() < 1e-9,
                            "{cell} CK={ck} IQ={iq} {edge}: {found} vs {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_capture_subtracts_every_rising_load_before_dividing_its_energy() {
    // DFF with two copies of the same output. Both loads rise from IQ=0.
    let skeleton = LIB.replacen(
        "pin (Q) { direction : output; function : \"IQ\"; }",
        "pin (Q) { direction : output; function : \"IQ\"; } pin (QN) { direction : output; function : \"IQ\"; }",
        1,
    );
    let text = characterize(&skeleton, &SWEEP, &Fake::new()).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for output in ["Q", "QN"] {
        let groups = groups(&lib, "DFF", output);
        for (q, (_, group)) in groups.iter().enumerate() {
            let table = if q == 0 {
                &group.rise_power
            } else {
                &group.fall_power
            };
            assert_eq!(power_table(table), vec![CAPTURE[q] / 2.0; 6]);
        }
    }
}

#[test]
fn power_without_a_resting_leakage_or_with_broken_readings_is_an_error() {
    // Wrong counts, non-finite currents, a non-finite supply charge, a
    // negative rest and an output that moves when it should hold are
    // measurement errors. Case 2 breaks nothing: its timing trials are the
    // stand-in's and its power decks read plainly.
    struct Broken(u8);
    impl Simulator for Broken {
        fn simulate(&self, _: &Cell, _: Corner, _: &[Stimulus]) -> Result<Vec<Measurement>, Error> {
            panic!("a flip-flop has no combinational stimuli")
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
            if captures
                .iter()
                .all(|c| matches!(c.data_at_ps, Some((_, Some(_)))))
            {
                return Fake::new().capture(cell, corner, captures);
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
    }
    for broken in [0, 1, 3, 4, 5] {
        let err = characterize(LIB, &SWEEP, &Broken(broken)).unwrap_err();
        assert!(
            matches!(err, Error::Measurement(_)),
            "broken {broken}: {err:?}"
        );
    }

    // A simulator that captures but measures no resting state cannot write
    // the power tables.
    struct Without;
    impl Simulator for Without {
        fn simulate(&self, _: &Cell, _: Corner, _: &[Stimulus]) -> Result<Vec<Measurement>, Error> {
            panic!("a flip-flop has no combinational stimuli")
        }
        fn capture(
            &self,
            cell: &Cell,
            corner: Corner,
            captures: &[Capture],
        ) -> Result<Vec<Outcome>, Error> {
            Broken(2).capture(cell, corner, captures)
        }
    }
    let err = characterize(LIB, &SWEEP, &Without).unwrap_err();
    assert!(matches!(err, Error::RestingUnsupported), "{err}");
}
