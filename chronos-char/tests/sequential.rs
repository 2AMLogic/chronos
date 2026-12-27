//! Flip-flop characterization against a stand-in simulator whose setup and
//! hold thresholds are known, including a negative hold time.

mod common;

use chronos::liberty::{parse, Cell, Library, Table, TimingArc, TimingSense, TimingType, Variable};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::search;
use chronos_char::{
    characterize, characterize_with_report, Capture, Check, Corner, Error, Limits, Measurement,
    Outcome, SetupHold, Simulator, Stimulus, Sweep,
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

struct Fake {
    /// Overrides every threshold when set.
    threshold: Option<f64>,
    calls: Count<usize>,
    /// The time from the measured edge to the horizon, by table point.
    horizons: RefCell<BTreeMap<String, f64>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            threshold: None,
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

    /// The crossings of the two data transitions of a capture of a
    /// flip-flop, which always returns.
    fn transitions(c: &Capture) -> (f64, f64) {
        let (first, second) = c.data_at_ps.expect("the data transitions");
        (first, second.expect("the data returns"))
    }

    /// The trial a capture describes, read back from its waveform: data
    /// that settled before the edge makes a hold trial, constrained by its
    /// return; otherwise a setup trial, constrained by its first transition.
    fn trial(c: &Capture) -> (Check, Transition, f64) {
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

impl Simulator for Fake {
    fn simulate(&self, _: &Cell, _: Corner, _: &[Stimulus]) -> Result<Vec<Measurement>, Error> {
        panic!("a flip-flop has no combinational stimuli")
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
                let returned = endpoints(returned, !active, c.clock_ramp_ps);
                let measured = endpoints(measured, active, c.clock_ramp_ps);
                let (first_at, second_at) = Self::transitions(c);
                let first = endpoints(first_at, !c.data_high, c.data_ramp_ps);
                let second = endpoints(second_at, c.data_high, c.data_ramp_ps);
                assert!(
                    0.0 < init.0 && init.1 < returned.0 && returned.1 < measured.0,
                    "overlapping clock ramps: {c:?}"
                );
                assert!(
                    returned.1 < first.0 && first.1 < second.0,
                    "overlapping initialization or data ramps: {c:?}"
                );
                // Every capture of a table point is judged the same time
                // after the measured edge, past its last data ramp.
                let horizon = c.horizon_ps - c.clock_at_ps[2];
                assert!(c.horizon_ps >= second.1, "horizon inside a ramp: {c:?}");
                let point = format!(
                    "{} {} {} {} {}",
                    cell.name, c.output, c.clock_ramp_ps, c.data_ramp_ps, c.load_ff
                );
                let first_horizon = *self.horizons.borrow_mut().entry(point).or_insert(horizon);
                assert!((horizon - first_horizon).abs() < 1e-9, "{c:?}");
                let (check, edge, margin) = Self::trial(c);
                let limit = self.threshold.unwrap_or_else(|| threshold(check, edge));
                let pass = margin >= limit;
                let settled = settled_delay(c.clock_ramp_ps, c.data_ramp_ps, c.load_ff);
                Ok(Outcome {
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
    // saw, besides the settled captures of the clock-to-output grid.
    let outputs = 1 + 2;
    let settled = outputs * SWEEP.slews_ps.len() * SWEEP.loads_ff.len() * 2;
    assert_eq!(
        report.searches.iter().map(|s| s.runs).sum::<usize>() + settled,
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
    common::pipeline(&lib, "DFF", true);
    common::pipeline(&lib, "DFFN", false);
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
                let (_, _, margin) = Fake::trial(c);
                let measured = c.clock_at_ps[2];
                // A settled capture has both data edges far from the clock.
                let (first, second) = Fake::transitions(c);
                let settled = (measured - first) == (second - measured);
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
