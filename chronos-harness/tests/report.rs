//! The JSON schema: round trip, deterministic field order, self-consistency.

mod common;

use chronos_harness::fixtures;
use chronos_harness::report::*;

#[test]
fn json_round_trips_through_the_schema() {
    let report = common::sample();
    let text = report.to_json().unwrap();
    let back = TimingReport::from_json(&text).unwrap();
    assert_eq!(back, report);
    assert_eq!(back.to_json().unwrap(), text);
}

#[test]
fn fields_serialize_in_declaration_order() {
    let report = common::sample();
    assert_eq!(
        serde_json::to_string(&report.clocks[0]).unwrap(),
        r#"{"name":"vclk","period_ps":100.0,"waveform_ps":[0.0,50.0],"sources":[]}"#
    );
    assert_eq!(
        serde_json::to_string(&report.endpoints[0]).unwrap(),
        r#"{"pin":"out1","analysis":"min","slack_ps":197.0,"arrival_ps":167.0,"required_ps":-30.0}"#
    );
    assert_eq!(
        serde_json::to_string(&report.paths[0].points[1]).unwrap(),
        r#"{"pin":"u1/ZN","transition":"fall","arrival_ps":74.6,"delay_ps":24.6,"slew_ps":17.0,"cap_ff":6.0,"fanout":1}"#
    );
    let text = report.to_json().unwrap();
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("  \""))
        .map(|line| line.split('"').next().unwrap_or_default())
        .collect();
    assert_eq!(
        keys,
        [
            "design",
            "clocks",
            "endpoints",
            "worst_negative_slack_ps",
            "total_negative_slack_ps",
            "paths"
        ]
    );
}

#[test]
fn endpoints_are_sorted_and_slack_totals_derived() {
    let report = common::sample();
    assert_eq!(
        report
            .endpoints
            .iter()
            .map(|e| (e.pin.as_str(), e.analysis))
            .collect::<Vec<_>>(),
        [("out1", Analysis::Min), ("out1", Analysis::Max)]
    );
    assert_eq!(report.worst_negative_slack_ps, -17.0);
    assert_eq!(report.total_negative_slack_ps, -17.0);
    report.validate().unwrap();
}

#[test]
fn rounding_a_high_precision_report_updates_its_time_digits() {
    let sample = common::sample();
    let mut path = sample
        .paths
        .into_iter()
        .find(|p| p.analysis == Analysis::Max)
        .unwrap();
    path.arrival_ps = 1.0000401;
    path.required_ps = 1.0000599;
    path.slack_ps = 0.0000198;
    let mut report = TimingReport::from_paths(sample.design, sample.clocks, vec![path]);
    report.time_digits = 7;
    report.validate().unwrap();

    report.round();
    assert_eq!(report.time_digits, 4);
    report.validate().unwrap();
}

#[test]
fn validate_rejects_a_report_that_disagrees_with_itself() {
    let mut report = common::sample();
    report.worst_negative_slack_ps = -99.0;
    assert!(report.validate().is_err());

    let mut report = common::sample();
    report.paths[0].slack_ps = 5.0;
    assert!(report.validate().is_err());

    let mut report = common::sample();
    report.paths.pop();
    assert!(report.validate().is_err());
}

#[test]
fn optional_pin_quantities_default_when_absent() {
    let point: PathPoint = serde_json::from_str(
        r#"{"pin":"u2/A","transition":"fall","arrival_ps":74.6,"delay_ps":0.0,"slew_ps":17.0}"#,
    )
    .unwrap();
    assert_eq!(point.cap_ff, None);
    assert_eq!(point.clock_latency_ps, None);
    assert_eq!(point.fanout, None);
}

#[test]
fn every_golden_report_parses_and_validates() {
    for fixture in fixtures::ALL {
        let text = std::fs::read_to_string(fixture.golden())
            .unwrap_or_else(|e| panic!("read {}: {e}", fixture.golden().display()));
        let report = TimingReport::from_json(&text)
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.golden().display()));
        assert_eq!(report.design, fixture.top());
        report
            .validate()
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
    }
}
