//! The comparator: tolerance, missing items, and per-pin comparison.

mod common;

use chronos_harness::compare::{compare, Difference, Side, Tolerance};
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
