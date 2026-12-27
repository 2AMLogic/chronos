//! The golden reports against the numbers derived by hand in each fixture's
//! `README.md`. Every constant below is one of those hand-derived values.

use chronos_harness::fixtures::{self, Fixture, FALSE_RECONVERGE};
use chronos_harness::report::*;

fn golden(fixture: &Fixture) -> TimingReport {
    let text = std::fs::read_to_string(fixture.golden()).unwrap();
    let report = TimingReport::from_json(&text).unwrap();
    report.validate().unwrap();
    assert_eq!(report.design, fixture.top());
    report
}

fn path<'a>(r: &'a TimingReport, endpoint: &str, analysis: Analysis) -> &'a PathReport {
    r.paths
        .iter()
        .find(|p| p.endpoint == endpoint && p.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

fn point<'a>(p: &'a PathReport, pin: &str) -> &'a PathPoint {
    p.points
        .iter()
        .find(|q| q.pin == pin)
        .unwrap_or_else(|| panic!("no point {pin}"))
}

fn capture_point<'a>(p: &'a PathReport, pin: &str) -> &'a PathPoint {
    p.capture_points
        .iter()
        .find(|q| q.pin == pin)
        .unwrap_or_else(|| panic!("no capture point {pin}"))
}

/// A pin's expected edge, arrival, delay, slew, load and fanout.
type Expected = (Transition, f64, f64, f64, f64, u32);

#[track_caller]
fn check(p: &PathReport, pin: &str, expected: Expected) {
    check_point(point(p, pin), expected);
}

#[track_caller]
fn check_capture(p: &PathReport, pin: &str, expected: Expected) {
    check_point(capture_point(p, pin), expected);
}

#[track_caller]
fn check_point(q: &PathPoint, expected: Expected) {
    let pin = q.pin.as_str();
    let (transition, arrival, delay, slew, cap, fanout) = expected;
    assert_eq!(q.transition, transition, "{pin} transition");
    assert_eq!(q.arrival_ps, arrival, "{pin} arrival");
    assert_eq!(q.delay_ps, delay, "{pin} delay");
    assert_eq!(q.slew_ps, Some(slew), "{pin} slew");
    assert_eq!(q.cap_ff, Some(cap), "{pin} cap");
    assert_eq!(q.fanout, Some(fanout), "{pin} fanout");
}

#[track_caller]
fn endpoint(p: &PathReport, startpoint: &str, slack: f64, arrival: f64, required: f64) {
    assert_eq!(p.startpoint, startpoint);
    assert_eq!(p.slack_ps, slack);
    assert_eq!(p.arrival_ps, arrival);
    assert_eq!(p.required_ps, required);
}

#[test]
fn inv_chain_golden_matches_the_hand_derivation() {
    let g = golden(&fixtures::ALL[0]);
    let clk = &g.clocks[0];
    assert_eq!(
        (
            clk.name.as_str(),
            clk.period_ps,
            clk.waveform_ps.clone(),
            clk.sources.clone()
        ),
        ("vclk", 100.0, vec![0.0, 50.0], vec![])
    );
    assert_eq!(
        (g.worst_negative_slack_ps, g.total_negative_slack_ps),
        (-117.432, -117.432)
    );

    let max = path(&g, "out1", Analysis::Max);
    endpoint(max, "in1", -117.432, 167.432, 50.0);
    check(max, "in1", (Transition::Rise, 50.0, 0.0, 20.0, 2.0, 1));
    check(max, "u1/ZN", (Transition::Fall, 74.6, 24.6, 17.0, 6.0, 1));
    check(max, "u2/ZN", (Transition::Rise, 106.2, 31.6, 16.4, 6.0, 1));
    check(
        max,
        "u3/ZN",
        (Transition::Fall, 129.72, 23.52, 16.28, 6.0, 1),
    );
    check(
        max,
        "u4/ZN",
        (Transition::Rise, 167.432, 37.712, 20.256, 14.0, 1),
    );
    assert_eq!(max.adjustments.len(), 1);

    let min = path(&g, "out1", Analysis::Min);
    endpoint(min, "in1", 196.144, 166.144, -30.0);
    check(min, "u1/ZN", (Transition::Rise, 82.8, 32.8, 17.0, 6.0, 1));
    check(min, "u2/ZN", (Transition::Fall, 106.5, 23.7, 16.4, 6.0, 1));
    check(
        min,
        "u3/ZN",
        (Transition::Rise, 137.86, 31.36, 16.28, 6.0, 1),
    );
    check(
        min,
        "u4/ZN",
        (Transition::Fall, 166.144, 28.284, 20.256, 14.0, 1),
    );
}

#[test]
fn reg_to_reg_golden_matches_the_hand_derivation() {
    let g = golden(&fixtures::ALL[2]);
    let clk = &g.clocks[0];
    assert_eq!(
        (clk.name.as_str(), clk.period_ps, clk.sources.clone()),
        ("clk", 100.0, vec!["clk".to_string()])
    );
    assert_eq!(
        (g.worst_negative_slack_ps, g.total_negative_slack_ps),
        (0.0, 0.0)
    );

    let setup = path(&g, "ff2/D", Analysis::Max);
    endpoint(setup, "ff1", 11.6325, 102.79, 114.4225);
    check(setup, "clk", (Transition::Rise, 0.0, 0.0, 20.0, 4.0, 2));
    check(
        setup,
        "ckbuf1/Z",
        (Transition::Rise, 22.7, 22.7, 16.25, 4.5, 1),
    );
    check(
        setup,
        "ff1/Q",
        (Transition::Fall, 51.975, 29.275, 15.25, 4.0, 1),
    );
    check(
        setup,
        "u1/ZN",
        (Transition::Rise, 81.275, 29.3, 15.05, 4.0, 1),
    );
    check(
        setup,
        "ubuf/Z",
        (Transition::Rise, 102.79, 21.515, 15.51, 5.0, 1),
    );
    check_capture(
        setup,
        "ckbuf2/Z",
        (Transition::Rise, 126.3, 26.3, 19.25, 10.5, 1),
    );
    assert_eq!(setup.adjustments[0].label, "library setup time");
    assert_eq!(setup.adjustments[0].delay_ps, -11.8775);

    let hold = path(&g, "ff2/D", Analysis::Min);
    endpoint(hold, "ff1", 68.614, 98.465, 29.851);
    check(
        hold,
        "ff1/Q",
        (Transition::Rise, 54.975, 32.275, 15.25, 4.0, 1),
    );
    check(
        hold,
        "u1/ZN",
        (Transition::Fall, 76.95, 21.975, 15.05, 4.0, 1),
    );
    check(
        hold,
        "ubuf/Z",
        (Transition::Fall, 98.465, 21.515, 15.51, 5.0, 1),
    );
    check_capture(
        hold,
        "ckbuf2/Z",
        (Transition::Rise, 26.3, 26.3, 19.25, 10.5, 1),
    );
    assert_eq!(hold.adjustments[0].label, "library hold time");
    assert_eq!(hold.adjustments[0].delay_ps, 3.551);

    endpoint(path(&g, "ff1/D", Analysis::Min), "din", 22.3, 50.0, 27.7);
    endpoint(path(&g, "ff1/D", Analysis::Max), "din", 59.7, 50.0, 109.7);

    let dout_min = path(&g, "dout", Analysis::Min);
    endpoint(dout_min, "ff2", 81.275, 61.275, -20.0);
    check(
        dout_min,
        "ff2/Q",
        (Transition::Fall, 61.275, 34.975, 19.85, 12.0, 1),
    );
    let dout_max = path(&g, "dout", Analysis::Max);
    endpoint(dout_max, "ff2", 25.725, 64.275, 90.0);
    check(
        dout_max,
        "ff2/Q",
        (Transition::Rise, 64.275, 37.975, 19.85, 12.0, 1),
    );
}

#[test]
fn async_reset_golden_matches_the_hand_derivation() {
    let g = golden(&fixtures::ALL[3]);
    let clk = &g.clocks[0];
    assert_eq!(
        (clk.name.as_str(), clk.period_ps, clk.sources.clone()),
        ("clk", 100.0, vec!["clk".to_string()])
    );
    assert_eq!(
        g.endpoints
            .iter()
            .map(|e| (e.pin.as_str(), e.analysis, e.slack_ps))
            .collect::<Vec<_>>(),
        [
            ("dout", Analysis::Min, 76.775),
            ("dout", Analysis::Max, 30.225),
            ("ff1/D", Analysis::Min, 22.3),
            ("ff1/D", Analysis::Max, 59.7),
            ("ff1/RN", Analysis::Min, -1.7125),
            ("ff1/RN", Analysis::Max, -2.7125),
            ("ff2/D", Analysis::Min, 24.38),
            ("ff2/D", Analysis::Max, -21.95)
        ]
    );
    assert_eq!(
        (g.worst_negative_slack_ps, g.total_negative_slack_ps),
        (-21.95, -26.375)
    );

    // The rising edge of rn ends the reset: recovered against the clock
    // edge a period later, less 9 + 0.20 * 16 + 0.05 * 16.25 ps.
    let recovery = path(&g, "ff1/RN", Analysis::Max);
    endpoint(recovery, "rn", -2.7125, 112.4, 109.6875);
    check(recovery, "rn", (Transition::Rise, 90.0, 0.0, 20.0, 2.0, 1));
    check(
        recovery,
        "rnbuf/Z",
        (Transition::Rise, 112.4, 22.4, 16.0, 4.0, 1),
    );
    check_capture(
        recovery,
        "ckbuf/Z",
        (Transition::Rise, 122.7, 22.7, 16.25, 4.5, 1),
    );
    assert_eq!(recovery.adjustments.len(), 1);
    assert_eq!(recovery.adjustments[0].label, "library recovery time");
    assert_eq!(recovery.adjustments[0].delay_ps, -13.0125);

    // The falling edge of rn begins the reset: removed against the clock
    // edge itself, plus 4 + 0.10 * 16 + 0.05 * 16.25 ps.
    let removal = path(&g, "ff1/RN", Analysis::Min);
    endpoint(removal, "rn", -1.7125, 27.4, 29.1125);
    check(removal, "rn", (Transition::Fall, 5.0, 0.0, 20.0, 2.0, 1));
    check(
        removal,
        "rnbuf/Z",
        (Transition::Fall, 27.4, 22.4, 16.0, 4.0, 1),
    );
    check_capture(
        removal,
        "ckbuf/Z",
        (Transition::Rise, 22.7, 22.7, 16.25, 4.5, 1),
    );
    assert_eq!(removal.adjustments.len(), 1);
    assert_eq!(removal.adjustments[0].label, "library removal time");
    assert_eq!(removal.adjustments[0].delay_ps, 6.4125);

    endpoint(path(&g, "ff1/D", Analysis::Min), "din", 22.3, 50.0, 27.7);
    endpoint(path(&g, "ff1/D", Analysis::Max), "din", 59.7, 50.0, 109.7);

    // The falling edge of rn begins the reset and clears Q of ff1 through
    // the clear arc, 16 + 0.30 * 16 + 0.6 * 4 = 23.2 ps later with a
    // 10 + 0.20 * 16 + 0.5 * 4 = 15.2 ps transition. It is both the latest
    // and the earliest arrival at ff2/D, whose transition is the worse of
    // the arc's and the 15.25 ps of the clock-to-output arc: a setup time of
    // 6 + 0.20 * 15.25 and a hold time of 2 + 0.10 * 15.2.
    let setup = path(&g, "ff2/D", Analysis::Max);
    endpoint(setup, "rn", -21.95, 135.6, 113.65);
    check(setup, "rn", (Transition::Fall, 90.0, 0.0, 20.0, 2.0, 1));
    check(
        setup,
        "ff1/Q",
        (Transition::Fall, 135.6, 23.2, 15.25, 4.0, 1),
    );
    check_capture(
        setup,
        "ckbuf2/Z",
        (Transition::Rise, 122.7, 22.7, 16.25, 4.5, 1),
    );
    // A pin that drives no net states its arrival, delay and transition
    // alone.
    let at = |pin: &str, (arrival, delay, slew): (f64, f64, f64)| {
        let q = point(setup, pin);
        assert_eq!(q.transition, Transition::Fall, "{pin}");
        assert_eq!(
            (q.arrival_ps, q.delay_ps, q.slew_ps),
            (arrival, delay, Some(slew)),
            "{pin}"
        );
        assert_eq!((q.cap_ff, q.fanout), (None, None), "{pin}");
    };
    at("ff1/RN", (112.4, 0.0, 16.0));
    at("ff2/D", (135.6, 0.0, 15.25));
    assert_eq!(setup.adjustments.len(), 1);
    assert_eq!(setup.adjustments[0].label, "library setup time");
    assert_eq!(setup.adjustments[0].delay_ps, -9.05);
    let hold = path(&g, "ff2/D", Analysis::Min);
    endpoint(hold, "rn", 24.38, 50.6, 26.22);
    check(hold, "rn", (Transition::Fall, 5.0, 0.0, 20.0, 2.0, 1));
    check(hold, "ff1/Q", (Transition::Fall, 50.6, 23.2, 15.2, 4.0, 1));
    check_capture(
        hold,
        "ckbuf2/Z",
        (Transition::Rise, 22.7, 22.7, 16.25, 4.5, 1),
    );
    assert_eq!(hold.adjustments[0].label, "library hold time");
    assert_eq!(hold.adjustments[0].delay_ps, 3.52);

    // dout is launched by ff2, behind a clock buffer of its own that sees
    // the edge at the same 22.7 ps and 16.25 ps as ff1 does.
    let dout_min = path(&g, "dout", Analysis::Min);
    endpoint(dout_min, "ff2", 76.775, 56.775, -20.0);
    check(
        dout_min,
        "ckbuf2/Z",
        (Transition::Rise, 22.7, 22.7, 16.25, 4.5, 1),
    );
    check(
        dout_min,
        "ff2/Q",
        (Transition::Fall, 56.775, 34.075, 19.25, 12.0, 1),
    );
    let dout_max = path(&g, "dout", Analysis::Max);
    endpoint(dout_max, "ff2", 30.225, 59.775, 90.0);
    check(
        dout_max,
        "ff2/Q",
        (Transition::Rise, 59.775, 37.075, 19.25, 12.0, 1),
    );
}

#[test]
fn comb_mux_adder_golden_matches_the_hand_derivation() {
    let g = golden(&fixtures::ALL[1]);
    assert_eq!(
        (g.worst_negative_slack_ps, g.total_negative_slack_ps),
        (-106.2, -196.25)
    );

    let sum_max = path(&g, "sum", Analysis::Max);
    endpoint(sum_max, "sel", -106.2, 146.2, 40.0);
    check(sum_max, "sel", (Transition::Rise, 40.0, 0.0, 20.0, 2.5, 1));
    check(
        sum_max,
        "umux/Z",
        (Transition::Fall, 68.2, 28.2, 15.0, 2.0, 1),
    );
    check(
        sum_max,
        "ubuf/Z",
        (Transition::Fall, 89.1, 20.9, 15.0, 4.0, 2),
    );
    check(
        sum_max,
        "un1/ZN",
        (Transition::Rise, 110.4, 21.3, 18.0, 8.0, 4),
    );
    check(
        sum_max,
        "uq/ZN",
        (Transition::Fall, 124.9, 14.5, 15.0, 2.0, 1),
    );
    check(
        sum_max,
        "usum/ZN",
        (Transition::Rise, 146.2, 21.3, 17.0, 8.0, 1),
    );

    let cout_max = path(&g, "cout", Analysis::Max);
    endpoint(cout_max, "sel", -90.05, 130.05, 40.0);
    check(
        cout_max,
        "umux/Z",
        (Transition::Rise, 71.4, 31.4, 15.0, 2.0, 1),
    );
    check(
        cout_max,
        "un1/ZN",
        (Transition::Fall, 109.05, 16.75, 18.0, 8.0, 4),
    );
    check(
        cout_max,
        "uc/ZN",
        (Transition::Rise, 130.05, 21.0, 16.6, 6.0, 1),
    );

    let sum_min = path(&g, "sum", Analysis::Min);
    endpoint(sum_min, "ci", 65.8, 45.8, -20.0);
    check(
        sum_min,
        "uq/ZN",
        (Transition::Rise, 29.2, 19.2, 14.4, 2.0, 1),
    );
    check(
        sum_min,
        "usum/ZN",
        (Transition::Fall, 45.8, 16.6, 16.8, 8.0, 1),
    );

    let cout_min = path(&g, "cout", Analysis::Min);
    endpoint(cout_min, "ci", 68.7, 48.7, -20.0);
    check(
        cout_min,
        "un1/ZN",
        (Transition::Fall, 28.0, 18.0, 17.0, 8.0, 4),
    );
    check(
        cout_min,
        "uc/ZN",
        (Transition::Rise, 48.7, 20.7, 16.4, 6.0, 1),
    );
}

/// A pin at the far end of a wire: its arrival and the Elmore delay of the
/// wire that reaches it. Such a pin drives nothing, so it has no load.
#[track_caller]
fn check_wire(q: &PathPoint, arrival: f64, delay: f64, slew: f64) {
    let pin = q.pin.as_str();
    assert_eq!(q.arrival_ps, arrival, "{pin} arrival");
    assert_eq!(q.delay_ps, delay, "{pin} wire delay");
    assert_eq!(q.slew_ps, Some(slew), "{pin} slew");
    assert_eq!((q.cap_ff, q.fanout), (None, None), "{pin} drives nothing");
}

#[test]
fn rc_pipeline_golden_matches_the_hand_derivation() {
    let g = golden(&fixtures::RC_PIPELINE);
    let clk = &g.clocks[0];
    assert_eq!(
        (clk.name.as_str(), clk.period_ps, clk.sources.clone()),
        ("clk", 80.0, vec!["clk".to_string()])
    );
    assert_eq!(
        (g.worst_negative_slack_ps, g.total_negative_slack_ps),
        (-8.135, -11.66)
    );

    let setup = path(&g, "ff2/D", Analysis::Max);
    endpoint(setup, "ff1", -8.135, 110.345, 102.21);
    check(setup, "clk", (Transition::Rise, 0.0, 0.0, 20.0, 2.0, 1));
    check(
        setup,
        "ckbuf/Z",
        (Transition::Rise, 24.5, 24.5, 17.75, 7.5, 2),
    );
    check_wire(point(setup, "ff1/CK"), 30.75, 6.25, 17.75);
    check(
        setup,
        "ff1/Q",
        (Transition::Fall, 63.775, 33.025, 18.3, 9.5, 2),
    );
    check_wire(point(setup, "u1/A"), 71.525, 7.75, 18.3);
    check(
        setup,
        "u1/ZN",
        (Transition::Rise, 102.845, 31.32, 16.16, 5.0, 1),
    );
    check_wire(point(setup, "ff2/D"), 110.345, 7.5, 16.16);
    check_capture(
        setup,
        "ckbuf/Z",
        (Transition::Rise, 104.5, 24.5, 17.75, 7.5, 2),
    );
    check_wire(capture_point(setup, "ff2/CK"), 114.25, 9.75, 17.75);
    assert_eq!(setup.adjustments[0].label, "library setup time");
    assert_eq!(setup.adjustments[0].delay_ps, -12.04);

    let hold = path(&g, "ff2/D", Analysis::Min);
    endpoint(hold, "ff1", 67.649, 105.515, 37.866);
    check(
        hold,
        "ff1/Q",
        (Transition::Rise, 66.775, 36.025, 18.3, 9.5, 2),
    );
    check_wire(point(hold, "u1/A"), 74.525, 7.75, 18.3);
    check(
        hold,
        "u1/ZN",
        (Transition::Fall, 98.015, 23.49, 16.16, 5.0, 1),
    );
    check_wire(point(hold, "ff2/D"), 105.515, 7.5, 16.16);
    check_wire(capture_point(hold, "ff2/CK"), 34.25, 9.75, 17.75);
    assert_eq!(hold.adjustments[0].label, "library hold time");
    assert_eq!(hold.adjustments[0].delay_ps, 3.616);

    endpoint(path(&g, "ff1/D", Analysis::Min), "din", 4.25, 40.0, 35.75);
    let ff1_max = path(&g, "ff1/D", Analysis::Max);
    endpoint(ff1_max, "din", 57.75, 40.0, 97.75);
    check_wire(capture_point(ff1_max, "ff1/CK"), 110.75, 6.25, 17.75);

    let tap_max = path(&g, "tap", Analysis::Max);
    endpoint(tap_max, "ff1", -3.525, 78.525, 75.0);
    check_wire(point(tap_max, "tap"), 78.525, 11.75, 18.3);
    let tap_min = path(&g, "tap", Analysis::Min);
    endpoint(tap_min, "ff1", 77.525, 75.525, -2.0);
    check_wire(point(tap_min, "tap"), 75.525, 11.75, 18.3);

    let dout_max = path(&g, "dout", Analysis::Max);
    endpoint(dout_max, "ff2", 3.225, 71.775, 75.0);
    check_wire(point(dout_max, "ff2/CK"), 34.25, 9.75, 17.75);
    check(
        dout_max,
        "ff2/Q",
        (Transition::Rise, 71.775, 37.525, 19.55, 12.0, 1),
    );
    // `dout` has no SPEF block: its wire load is lumped and its wire is free.
    check_wire(point(dout_max, "dout"), 71.775, 0.0, 19.55);
    let dout_min = path(&g, "dout", Analysis::Min);
    endpoint(dout_min, "ff2", 70.775, 68.775, -2.0);
    check(
        dout_min,
        "ff2/Q",
        (Transition::Fall, 68.775, 34.525, 19.55, 12.0, 1),
    );
}

#[test]
fn false_reconverge_golden_matches_the_hand_derivation() {
    let g = golden(&FALSE_RECONVERGE);
    let clk = &g.clocks[0];
    assert_eq!(
        (clk.name.as_str(), clk.period_ps, clk.sources.clone()),
        ("clk", 100.0, vec!["clk".to_string()])
    );
    assert_eq!(
        (g.worst_negative_slack_ps, g.total_negative_slack_ps),
        (-3.02, -3.02)
    );

    // The false path from in2 is the latest arrival at the shared pin n3;
    // the register path behind it is reported at both endpoints.
    let setup = path(&g, "ff2/D", Analysis::Max);
    endpoint(setup, "ff1", 41.57, 68.28, 109.85);
    check(
        setup,
        "ckbuf/Z",
        (Transition::Rise, 21.8, 21.8, 15.5, 3.0, 2),
    );
    check(
        setup,
        "ff1/Q",
        (Transition::Fall, 49.65, 27.85, 14.1, 2.0, 1),
    );
    // The transition at the shared pin is the 15.8 ps of the false branch.
    check(
        setup,
        "un2/ZN",
        (Transition::Rise, 68.28, 18.63, 15.8, 4.0, 2),
    );
    assert_eq!(setup.adjustments[0].label, "library setup time");
    assert_eq!(setup.adjustments[0].delay_ps, -11.95);

    let hold = path(&g, "ff2/D", Analysis::Min);
    endpoint(hold, "ff1", 41.893, 67.175, 25.282);
    check(
        hold,
        "un2/ZN",
        (Transition::Fall, 67.175, 14.525, 14.82, 4.0, 2),
    );
    check_capture(
        hold,
        "ckbuf/Z",
        (Transition::Rise, 21.8, 21.8, 15.5, 3.0, 2),
    );
    assert_eq!(hold.adjustments[0].label, "library hold time");
    assert_eq!(hold.adjustments[0].delay_ps, 3.482);

    let out1_max = path(&g, "out1", Analysis::Max);
    endpoint(out1_max, "ff1", -3.02, 93.02, 90.0);
    // Timed with the 15.8 ps the false path leaves at n3.
    check(
        out1_max,
        "ubuf/Z",
        (Transition::Rise, 93.02, 24.74, 18.16, 10.0, 1),
    );
    let out1_min = path(&g, "out1", Analysis::Min);
    endpoint(out1_min, "ff1", 111.621, 91.621, -20.0);
    check(
        out1_min,
        "ubuf/Z",
        (Transition::Fall, 91.621, 24.446, 17.964, 10.0, 1),
    );

    endpoint(path(&g, "ff1/D", Analysis::Min), "din", 23.2, 50.0, 26.8);
    endpoint(path(&g, "ff1/D", Analysis::Max), "din", 58.8, 50.0, 108.8);
    endpoint(path(&g, "dout", Analysis::Min), "ff2", 74.45, 54.45, -20.0);
    endpoint(path(&g, "dout", Analysis::Max), "ff2", 32.55, 57.45, 90.0);
}
