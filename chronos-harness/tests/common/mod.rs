//! Shared sample reports for the integration tests.

// Each test binary compiles this module on its own and uses part of it.
#![allow(dead_code)]

use chronos_harness::report::*;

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
