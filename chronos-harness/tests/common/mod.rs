//! Shared sample reports and oracle scaffolding for the integration tests.

// Each test binary compiles this module on its own and uses part of it.
#![allow(dead_code)]

use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{OpenSta, OracleError};
use chronos_harness::report::*;

/// How far a number may be from the oracle's and still agree with it: the
/// last of the four decimals the oracle prints, in ps and in fF.
pub const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// How far a computed number may be from the expected one and still equal
/// it: room for floating-point rounding only, unlike [`TOLERANCE`].
const EXACT: f64 = 1e-9;

/// Checks a number against the expected one, within [`EXACT`].
#[track_caller]
pub fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < EXACT,
        "{actual} is not {expected}"
    );
}

/// [`near`], with a failure message that says `what` the number is.
#[track_caller]
pub fn near_labelled(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < EXACT,
        "{what}: expected {expected}, got {actual}"
    );
}

/// Checks a report of `chronos::sta` against a report of the oracle: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`].
#[track_caller]
pub fn assert_agrees(native: &TimingReport, oracle: &TimingReport, context: &str) {
    native
        .validate()
        .unwrap_or_else(|e| panic!("{context}: chronos::sta: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("{context}: the oracle: {e}"));
    let differences = compare(native, oracle, TOLERANCE);
    assert!(
        differences.is_empty(),
        "{context}: chronos::sta against the oracle, in that order: {differences}"
    );
}

/// The installed OpenSTA, or `None` when there is none, saying on stderr
/// which of the two it is.
pub fn live_oracle() -> Result<Option<OpenSta>, OracleError> {
    let sta = OpenSta::discover()?;
    match &sta {
        Some(sta) => eprintln!("running oracle {}", sta.path().display()),
        None => eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        ),
    }
    Ok(sta)
}

pub fn clock(name: &str, period_ps: f64, waveform_ps: &[f64]) -> Clock {
    Clock {
        name: name.to_string(),
        period_ps,
        waveform_ps: waveform_ps.to_vec(),
        sources: Vec::new(),
    }
}

pub fn point(
    pin: &str,
    transition: Transition,
    arrival_ps: f64,
    delay_ps: f64,
    slew_ps: f64,
    cap_ff: f64,
    fanout: u32,
) -> PathPoint {
    PathPoint {
        pin: pin.to_string(),
        transition,
        arrival_ps,
        delay_ps,
        clock_latency_ps: None,
        derate: None,
        slew_ps: Some(slew_ps),
        cap_ff: Some(cap_ff),
        fanout: Some(fanout),
    }
}

/// A two-endpoint report modelled on the shape of a real one.
pub fn sample() -> TimingReport {
    let max = PathReport {
        analysis: Analysis::Max,
        check: None,
        startpoint: "in1".to_string(),
        endpoint: "out1".to_string(),
        clock: "vclk".to_string(),
        slack_ps: -17.0,
        arrival_ps: 167.0,
        required_ps: 150.0,
        launch_reference: None,
        capture_reference: None,
        points: vec![
            point("in1", Transition::Rise, 50.0, 0.0, 20.0, 2.0, 1),
            point("u1/ZN", Transition::Fall, 74.6, 24.6, 17.0, 6.0, 1),
            point("u2/A", Transition::Fall, 74.6, 0.0, 17.0, 0.0, 0),
        ],
        capture_points: Vec::new(),
        adjustments: vec![Adjustment {
            label: "output external delay".to_string(),
            delay_ps: -50.0,
            derate: None,
        }],
        borrows: Vec::new(),
    };
    let min = PathReport {
        analysis: Analysis::Min,
        check: None,
        slack_ps: 197.0,
        required_ps: -30.0,
        adjustments: vec![Adjustment {
            label: "output external delay".to_string(),
            delay_ps: -30.0,
            derate: None,
        }],
        ..max.clone()
    };
    TimingReport::from_paths(
        "sample",
        vec![clock("vclk", 100.0, &[0.0, 50.0])],
        vec![max, min],
    )
}
