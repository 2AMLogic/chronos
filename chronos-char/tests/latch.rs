//! Latches against a stand-in simulator whose setup and hold thresholds are
//! known: both enable polarities and an inverting output, with the engine
//! timing a design with the written library; a latch that never closes,
//! refused with the typed error; broken readings; and refusal of skeletons
//! the implementation does not cover.

mod common;

use chronos::liberty::{
    parse, Cell, Expr, Library, Table, TimingArc, TimingSense, TimingType, Variable,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::search;
use chronos_char::{
    characterize, characterize_with_report, Capture, Check, Corner, Error, Limits, Measurement,
    Outcome, SetupHold, Simulator, Stimulus, Sweep,
};
use std::cell::{Cell as Count, RefCell};
use std::collections::BTreeMap;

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

/// One latch of the skeleton: the edge its enable opens it on, and each
/// output with whether it inverts the state.
struct Latch {
    cell: &'static str,
    opening: Transition,
    outputs: &'static [(&'static str, bool)],
}

const LATCHES: [Latch; 2] = [
    Latch {
        cell: "LATH",
        opening: Rise,
        outputs: &[("Q", false)],
    },
    Latch {
        cell: "LATL",
        opening: Fall,
        outputs: &[("Q", false), ("QN", true)],
    },
];

fn latch(name: &str) -> &'static Latch {
    LATCHES.iter().find(|l| l.cell == name).expect("a latch")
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

/// How the stand-in's latches answer a capture against the closing edge of
/// their enable: by the thresholds, or never closing, so that the output
/// follows the data through and after the edge.
#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Model,
    Open,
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
        assert_eq!(c.reset, None);
        let measured = c.clock_at_ps[2];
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
                Behaviour::Model if margin >= limit => captured,
                Behaviour::Model => !captured,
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
}

// The delay the stand-in reports for a capture: of the ramps and the load.
fn settled_delay(clock_ramp_ps: f64, data_ramp_ps: f64, load_ff: f64) -> f64 {
    50.0 + clock_ramp_ps + data_ramp_ps + load_ff
}

impl Simulator for Fake {
    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        assert_eq!(corner, SWEEP.corner);
        let opening = opening(cell);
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
                    .is_some_and(|f| f == &Expr::parse("!IQ").unwrap());
                // The enable rests at the level that opens the latch, and
                // the data's edge follows the output's through the latch.
                let high: &[&str] = if opening == Rise { &["E"] } else { &[] };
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
                // The arc's values follow the stimulus's ramp and load.
                let (delay_ps, transition) = (
                    30.0 + p.ramp_ps + p.load_ff,
                    10.0 + p.ramp_ps / 2.0 + p.load_ff,
                );
                Ok(Measurement {
                    delay_ps,
                    // The library's convention undoes the derate.
                    slew_ps: 0.8 * transition,
                    charge_fc: -p.ramp_ps,
                    supply_fc: 0.0,
                    rest_ps: [0.0; 2],
                })
            })
            .collect()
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
    lib.cell(cell)
        .unwrap()
        .pin("D")
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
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
    // stimulus and a capture at every slew, load and output edge.
    let bench: usize = LATCHES.iter().map(|l| l.outputs.len()).sum::<usize>()
        * SWEEP.slews_ps.len()
        * SWEEP.loads_ff.len()
        * 2
        * 2;
    assert_eq!(
        report.searches.iter().map(|s| s.runs).sum::<usize>() + bench,
        fake.calls.get()
    );
    let points = 2 * 2 * SWEEP.slews_ps.len() * SWEEP.slews_ps.len();
    assert_eq!(report.searches.len(), LATCHES.len() * points);
    for s in &report.searches {
        let [setup, hold] = check_types(latch(&s.cell));
        let kind = match s.check {
            Check::Setup => setup,
            Check::Hold => hold,
            _ => panic!("no reset pin to check"),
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
    // The engine reads the library and times a design with each latch.
    common::latch_stages(&lib, "LATH", "E", "D", &["Q"]);
    common::latch_stages(&lib, "LATL", "E", "D", &["Q", "QN"]);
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
