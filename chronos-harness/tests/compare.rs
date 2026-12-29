//! The comparator: tolerance, missing items, and per-pin comparison.

mod common;

use chronos_harness::compare::{
    compare, slack_statistics, Difference, EndpointKey, Side, Tolerance,
};
use chronos_harness::report::*;

const TOL: Tolerance = Tolerance {
    ps: 0.001,
    ff: 0.001,
};

fn without(r: &TimingReport, f: impl FnOnce(&mut TimingReport)) -> TimingReport {
    let mut r = r.clone();
    f(&mut r);
    r
}

fn mirrored(d: Difference) -> Difference {
    match d {
        Difference::Number { field, left, right } => Difference::Number {
            field,
            left: right,
            right: left,
        },
        Difference::Name { field, left, right } => Difference::Name {
            field,
            left: right,
            right: left,
        },
        Difference::Only { side, item } => Difference::Only {
            side: match side {
                Side::Left => Side::Right,
                Side::Right => Side::Left,
            },
            item,
        },
    }
}

fn assert_findings_both_ways(a: &TimingReport, b: &TimingReport, expected: &[Difference]) {
    assert_eq!(
        compare(a, b, TOL).iter().cloned().collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        compare(b, a, TOL).iter().cloned().collect::<Vec<_>>(),
        expected
            .iter()
            .map(|d| mirrored(d.clone()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn identical_reports_have_no_differences() {
    let a = common::sample();
    assert!(compare(&a, &a, TOL).is_empty());
}

#[test]
fn numbers_within_tolerance_match_and_beyond_do_not() {
    let a = common::sample();
    let b = without(&a, |r| {
        r.paths[1].points[1].arrival_ps += 0.0009;
        r.paths[1].points[1].cap_ff = Some(6.0009);
    });
    assert!(compare(&a, &b, TOL).is_empty());

    let b = without(&a, |r| {
        r.paths[1].points[1].arrival_ps += 0.002;
        r.paths[1].points[1].cap_ff = Some(6.1);
    });
    let fields: Vec<(String, f64, f64)> = compare(&a, &b, TOL)
        .iter()
        .map(|d| match d {
            Difference::Number { field, left, right } => (field.clone(), *left, *right),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].0, "path out1 max point u1/ZN cap_ff");
    assert_eq!((fields[0].1, fields[0].2), (6.0, 6.1));
    assert_eq!(fields[1].0, "path out1 max point u1/ZN arrival_ps");
    assert!((fields[1].2 - 74.602).abs() < 1e-9);
}

#[test]
fn clock_latency_is_compared_when_both_points_report_it() {
    let mut a = common::sample();
    let old = a.clone();
    a.paths[1].points[1].clock_latency_ps = Some(4.0);
    assert!(compare(&a, &old, TOL).is_empty());
    let b = without(&a, |r| r.paths[1].points[1].clock_latency_ps = Some(2.0));
    assert_findings_both_ways(
        &a,
        &b,
        &[Difference::Number {
            field: "path out1 max point u1/ZN clock_latency_ps".into(),
            left: 4.0,
            right: 2.0,
        }],
    );
}

#[test]
fn a_derate_is_compared_exactly_when_both_points_report_it() {
    let mut a = common::sample();
    a.paths[1].points[1].derate = Some(1.1);
    let old = a.clone();
    a.paths[1].points[1].arrival_ps += 0.0009;
    assert!(compare(&a, &old, TOL).is_empty());
    // A stage scaled by 1.1 is not one scaled by 1.1000001, within no
    // tolerance: the increment is where the tolerance goes.
    let b = without(&a, |r| r.paths[1].points[1].derate = Some(1.1000001));
    assert_findings_both_ways(
        &a,
        &b,
        &[Difference::Number {
            field: "path out1 max point u1/ZN derate".into(),
            left: 1.1,
            right: 1.1000001,
        }],
    );
    // A report that states no factor, as the oracle's, is not compared on it.
    let b = without(&a, |r| r.paths[1].points[1].derate = None);
    assert!(compare(&a, &b, TOL).is_empty());
    assert!(compare(&b, &a, TOL).is_empty());
}

#[test]
fn non_finite_measurements_are_differences() {
    let a = common::sample();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let b = without(&a, |r| {
            r.paths[1].points[1].slew_ps = Some(value);
            r.paths[1].points[1].cap_ff = Some(value);
        });
        for (left, right) in [(&a, &b), (&b, &a), (&b, &b)] {
            let differences = compare(left, right, TOL);
            let fields: Vec<_> = differences
                .iter()
                .map(|d| match d {
                    Difference::Number { field, .. } => field.as_str(),
                    other => panic!("unexpected {other:?}"),
                })
                .collect();
            assert_eq!(
                fields,
                [
                    "path out1 max point u1/ZN cap_ff",
                    "path out1 max point u1/ZN slew_ps",
                ]
            );
        }
    }
}

#[test]
fn extra_entries_with_the_same_key_are_reported_on_either_side() {
    let a = common::sample();
    let b = without(&a, |r| {
        let mut clock = r.clocks[0].clone();
        clock.period_ps *= 2.0;
        r.clocks.push(clock);
        r.endpoints.push(r.endpoints[0].clone());
        r.paths.push(r.paths[0].clone());
    });
    for (left, right, side) in [(&a, &b, Side::Right), (&b, &a, Side::Left)] {
        let expected =
            ["clock vclk", "endpoint out1 min", "path out1 min"].map(|item| Difference::Only {
                side,
                item: item.into(),
            });
        assert_eq!(
            compare(left, right, TOL)
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            expected,
        );
    }
}

#[test]
fn clocks_endpoints_and_paths_absent_on_one_side_are_reported() {
    let a = common::sample();
    let b = without(&a, |r| {
        r.clocks.clear();
        r.endpoints.remove(0);
        r.paths.remove(0);
    });
    let items: Vec<String> = compare(&a, &b, TOL)
        .iter()
        .map(|d| match d {
            Difference::Only { side, item } => format!("{side:?} {item}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        items,
        [
            "Left clock vclk".to_string(),
            "Left endpoint out1 min".to_string(),
            "Left path out1 min".to_string()
        ]
    );

    let diffs = compare(&b, &a, TOL);
    let mut sides = diffs.iter().map(|d| match d {
        Difference::Only { side, .. } => *side,
        _ => panic!("expected an Only difference"),
    });
    assert_eq!(sides.next(), Some(Side::Right));
    assert_eq!(sides.filter(|s| *s == Side::Right).count(), 2);
}

#[test]
fn clocks_are_matched_by_name_and_compared_by_number() {
    let a = common::sample();
    let b = without(&a, |r| {
        r.clocks[0].period_ps = 100.5;
        r.clocks[0].waveform_ps[1] = 60.0;
        r.clocks[0].sources = vec!["clk".to_string()];
    });
    assert_eq!(
        compare(&a, &b, TOL).iter().cloned().collect::<Vec<_>>(),
        [
            Difference::Number {
                field: "clock vclk period_ps".to_string(),
                left: 100.0,
                right: 100.5
            },
            Difference::Number {
                field: "clock vclk waveform_ps[1]".to_string(),
                left: 50.0,
                right: 60.0
            },
            Difference::Only {
                side: Side::Right,
                item: "clock vclk sources[0]".to_string()
            },
        ]
    );
}

#[test]
fn slack_totals_are_compared() {
    let a = common::sample();
    let b = without(&a, |r| r.total_negative_slack_ps -= 1.0);
    assert_eq!(compare(&a, &b, TOL).iter().count(), 1);
}

#[test]
fn a_path_through_other_pins_is_reported_by_pin_name() {
    let a = common::sample();
    let b = without(&a, |r| r.paths[1].points[2].pin = "u9/A".to_string());
    assert_eq!(
        compare(&a, &b, TOL).iter().cloned().collect::<Vec<_>>(),
        [Difference::Name {
            field: "path out1 max point 2 pin".to_string(),
            left: "u2/A".to_string(),
            right: "u9/A".to_string()
        }]
    );
}

#[test]
fn a_quantity_present_on_one_side_only_is_reported() {
    let a = common::sample();
    let b = without(&a, |r| r.paths[1].points[1].fanout = None);
    assert_eq!(
        compare(&a, &b, Tolerance { ps: 0.0, ff: 0.0 })
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        [Difference::Only {
            side: Side::Left,
            item: "path out1 max point u1/ZN fanout".to_string()
        }]
    );
}

#[test]
fn surplus_clock_entries_follow_the_paired_findings_on_their_side() {
    let a = without(&common::sample(), |r| {
        r.clocks[0].sources = vec!["clk".to_string()];
    });
    let b = without(&a, |r| {
        r.clocks[0].waveform_ps[1] = 60.0;
        r.clocks[0].waveform_ps.push(100.0);
        r.clocks[0].sources[0] = "clk2".to_string();
        r.clocks[0].sources.push("clk3".to_string());
    });
    assert_findings_both_ways(
        &a,
        &b,
        &[
            Difference::Number {
                field: "clock vclk waveform_ps[1]".to_string(),
                left: 50.0,
                right: 60.0,
            },
            Difference::Only {
                side: Side::Right,
                item: "clock vclk waveform_ps[2]".to_string(),
            },
            Difference::Name {
                field: "clock vclk sources[0]".to_string(),
                left: "clk".to_string(),
                right: "clk2".to_string(),
            },
            Difference::Only {
                side: Side::Right,
                item: "clock vclk sources[1]".to_string(),
            },
        ],
    );
}

#[test]
fn surplus_path_points_follow_the_paired_findings_on_their_side() {
    let a = common::sample();
    let b = without(&a, |r| {
        let extra = r.paths[1].points[1].clone();
        r.paths[1].points[1].arrival_ps = 80.0;
        r.paths[1].points.push(extra);
    });
    assert_findings_both_ways(
        &a,
        &b,
        &[
            Difference::Number {
                field: "path out1 max point u1/ZN arrival_ps".to_string(),
                left: 74.6,
                right: 80.0,
            },
            Difference::Only {
                side: Side::Right,
                item: "path out1 max point 3".to_string(),
            },
        ],
    );
}

#[test]
fn surplus_capture_points_are_reported_on_their_side() {
    let a = without(&common::sample(), |r| {
        let first = r.paths[1].points[0].clone();
        let last = r.paths[1].points[2].clone();
        r.paths[1].capture_points = vec![first, last];
    });
    let b = without(&a, |r| r.paths[1].capture_points.truncate(1));
    assert_findings_both_ways(
        &a,
        &b,
        &[Difference::Only {
            side: Side::Left,
            item: "path out1 max capture point 1".to_string(),
        }],
    );
}

#[test]
fn surplus_adjustments_follow_the_paired_findings_on_their_side() {
    let a = common::sample();
    let b = without(&a, |r| {
        r.paths[1].adjustments[0].label = "clock uncertainty".to_string();
        r.paths[1].adjustments[0].delay_ps = -40.0;
        r.paths[1].adjustments.push(Adjustment {
            label: "clock network delay".to_string(),
            delay_ps: 5.0,
            derate: None,
        });
    });
    assert_findings_both_ways(
        &a,
        &b,
        &[
            Difference::Name {
                field: "path out1 max adjustment 0 label".to_string(),
                left: "output external delay".to_string(),
                right: "clock uncertainty".to_string(),
            },
            Difference::Number {
                field: "path out1 max adjustment 0 delay_ps".to_string(),
                left: -50.0,
                right: -40.0,
            },
            Difference::Only {
                side: Side::Right,
                item: "path out1 max adjustment 1".to_string(),
            },
        ],
    );
}

fn endpoint(pin: &str, analysis: Analysis, slack_ps: f64) -> Endpoint {
    Endpoint {
        pin: pin.to_string(),
        analysis,
        slack_ps,
        arrival_ps: 0.0,
        required_ps: slack_ps,
    }
}

#[test]
fn slack_statistics_match_endpoints_by_pin_and_analysis() {
    let a = common::sample();
    let statistics = slack_statistics(&a, &a, 0.01);
    assert_eq!(statistics.matched, 2);
    assert!(statistics.only_left.is_empty() && statistics.only_right.is_empty());
    assert_eq!(statistics.analyses.len(), 2);
    for analysis in &statistics.analyses {
        assert_eq!(analysis.matched, 1);
        assert_eq!(analysis.max_abs_diff_ps, 0.0);
        assert_eq!(analysis.median_abs_diff_ps, 0.0);
        assert!(analysis.beyond_threshold.is_empty());
    }

    // A pin checked under both analyses is matched under each alone.
    let mut b = a.clone();
    b.endpoints = vec![
        endpoint("out1", Analysis::Max, -17.0),
        endpoint("out1", Analysis::Min, 197.0),
        endpoint("ff2/D", Analysis::Max, -3.0),
        endpoint("ff2/D", Analysis::Min, 5.0),
    ];
    let statistics = slack_statistics(&a, &b, 0.01);
    assert_eq!(statistics.matched, 2);
    assert_eq!(statistics.only_left, Vec::<EndpointKey>::new());
    assert_eq!(
        statistics.only_right,
        [
            EndpointKey {
                pin: "ff2/D".to_string(),
                analysis: Analysis::Min
            },
            EndpointKey {
                pin: "ff2/D".to_string(),
                analysis: Analysis::Max
            },
        ]
    );
}

#[test]
fn slack_statistics_state_the_maximum_and_median_difference_per_analysis() {
    let a = common::sample();
    let mut b = a.clone();
    b.endpoints = vec![
        endpoint("out1", Analysis::Max, -17.0 - 0.005),
        endpoint("out1", Analysis::Min, 197.0 + 0.02),
        endpoint("ff2/D", Analysis::Min, 1.0),
        endpoint("ff3/D", Analysis::Min, 1.0 - 0.03),
    ];
    let statistics = slack_statistics(&a, &b, 0.01);
    assert_eq!(statistics.threshold_ps, 0.01);
    assert_eq!(statistics.matched, 2);
    let min = &statistics.analyses[0];
    assert_eq!(min.analysis, Analysis::Min);
    assert_eq!(min.matched, 1);
    assert!((min.max_abs_diff_ps - 0.02).abs() < 1e-12);
    assert!((min.median_abs_diff_ps - 0.02).abs() < 1e-12);
    assert_eq!(min.beyond_threshold.len(), 1);
    let difference = &min.beyond_threshold[0];
    assert_eq!(difference.endpoint.pin, "out1");
    assert_eq!(difference.endpoint.analysis, Analysis::Min);
    assert!((difference.left_ps - 197.0).abs() < 1e-12);
    assert!((difference.right_ps - 197.02).abs() < 1e-9);
    assert!((difference.diff_ps + 0.02).abs() < 1e-9);
    let max = &statistics.analyses[1];
    assert_eq!(max.analysis, Analysis::Max);
    assert_eq!(max.matched, 1);
    assert!((max.max_abs_diff_ps - 0.005).abs() < 1e-12);
    assert!(max.beyond_threshold.is_empty());
    // The endpoints only the right report has are listed on that side.
    assert_eq!(statistics.only_right.len(), 2);
}

#[test]
fn the_median_is_the_mean_of_the_two_middle_values_of_an_even_count() {
    let mut a = common::sample();
    a.endpoints = vec![
        endpoint("a", Analysis::Max, 10.0),
        endpoint("b", Analysis::Max, 20.0),
        endpoint("c", Analysis::Max, 30.0),
        endpoint("d", Analysis::Max, 40.0),
    ];
    let mut b = a.clone();
    for (at, slack) in b.endpoints.iter_mut().enumerate() {
        slack.slack_ps += [1.0, 3.0, 5.0, 7.0][at];
    }
    let statistics = slack_statistics(&a, &b, 100.0);
    let max = &statistics.analyses[1];
    assert_eq!(max.matched, 4);
    assert_eq!(max.max_abs_diff_ps, 7.0);
    assert_eq!(max.median_abs_diff_ps, 4.0);
    assert!(max.beyond_threshold.is_empty());
    let min = &statistics.analyses[0];
    assert_eq!(min.matched, 0);
    assert_eq!(min.max_abs_diff_ps, 0.0);
    assert_eq!(min.median_abs_diff_ps, 0.0);
}

#[test]
fn the_differences_beyond_the_threshold_are_the_largest_first() {
    let mut a = common::sample();
    a.endpoints = vec![
        endpoint("a", Analysis::Max, 10.0),
        endpoint("b", Analysis::Max, 10.0),
        endpoint("c", Analysis::Max, 10.0),
    ];
    let mut b = a.clone();
    b.endpoints[0].slack_ps = 10.5;
    b.endpoints[1].slack_ps = 8.0;
    b.endpoints[2].slack_ps = 10.25;
    let statistics = slack_statistics(&a, &b, 0.3);
    let max = &statistics.analyses[1];
    let pins: Vec<&str> = max
        .beyond_threshold
        .iter()
        .map(|d| d.endpoint.pin.as_str())
        .collect();
    assert_eq!(pins, ["b", "a"]);
    assert!((max.beyond_threshold[0].diff_ps - 2.0).abs() < 1e-12);
    assert!((max.beyond_threshold[1].diff_ps + 0.5).abs() < 1e-12);
    assert_eq!(statistics.only_left, Vec::<EndpointKey>::new());
}
