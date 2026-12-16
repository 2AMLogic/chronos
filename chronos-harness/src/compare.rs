//! Tolerance-based comparison of two [`TimingReport`]s.
//!
//! [`compare`] matches the clocks, endpoints and paths of the two reports by
//! name and compares every number of a matched pair against the tolerance.
//! Anything unmatched, and every number beyond the tolerance, comes back as a
//! [`Difference`] naming the field, for example
//! `path out1 max point u1/ZN arrival_ps`.

use crate::report::{Endpoint, PathPoint, PathReport, TimingReport};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;

/// How far two numbers may be apart and still count as equal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
    /// Largest accepted difference of a time in ps.
    pub ps: f64,
    /// Largest accepted difference of a capacitance in fF.
    pub ff: f64,
}

/// Which of the two compared reports a finding belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The report passed as `left`.
    Left,
    /// The report passed as `right`.
    Right,
}

/// One way in which two reports differ.
#[derive(Debug, Clone, PartialEq)]
pub enum Difference {
    /// A number outside the tolerance, or a non-finite measurement.
    Number {
        field: String,
        left: f64,
        right: f64,
    },
    /// A name or label that differs.
    Name {
        field: String,
        left: String,
        right: String,
    },
    /// Something present in one report only: a clock, an endpoint, a path, a
    /// path point, or an optional quantity of a point.
    Only { side: Side, item: String },
}

/// Every way in which two reports differ; empty when they match.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Differences(Vec<Difference>);

impl Differences {
    /// True when the two reports match within the tolerance.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The individual differences.
    pub fn iter(&self) -> impl Iterator<Item = &Difference> {
        self.0.iter()
    }
}

impl fmt::Display for Differences {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for d in &self.0 {
            match d {
                Difference::Number { field, left, right } => {
                    writeln!(f, "{field}: {left} vs {right}")?
                }
                Difference::Name { field, left, right } => {
                    writeln!(f, "{field}: {left:?} vs {right:?}")?
                }
                Difference::Only { side, item } => {
                    let side = match side {
                        Side::Left => "left",
                        Side::Right => "right",
                    };
                    writeln!(f, "{item}: only on the {side}")?
                }
            }
        }
        Ok(())
    }
}

/// Compares two reports. Swapping the reports swaps the sides of each finding
/// and may change their order.
pub fn compare(left: &TimingReport, right: &TimingReport, tolerance: Tolerance) -> Differences {
    let mut out = Vec::new();
    note_name(&mut out, "design".to_string(), &left.design, &right.design);

    for (a, b) in match_by(&left.clocks, &right.clocks, |c| c.name.clone()) {
        match (a, b) {
            (Some(a), Some(b)) => {
                let item = format!("clock {}", a.name);
                note_number(
                    &mut out,
                    format!("{item} period_ps"),
                    a.period_ps,
                    b.period_ps,
                    tolerance.ps,
                );
                for i in 0..a.waveform_ps.len().max(b.waveform_ps.len()) {
                    match (a.waveform_ps.get(i), b.waveform_ps.get(i)) {
                        (Some(x), Some(y)) => note_number(
                            &mut out,
                            format!("{item} waveform_ps[{i}]"),
                            *x,
                            *y,
                            tolerance.ps,
                        ),
                        (Some(_), None) => {
                            out.push(only(Side::Left, format!("{item} waveform_ps[{i}]")))
                        }
                        (None, Some(_)) => {
                            out.push(only(Side::Right, format!("{item} waveform_ps[{i}]")))
                        }
                        (None, None) => {}
                    }
                }
                for i in 0..a.sources.len().max(b.sources.len()) {
                    match (a.sources.get(i), b.sources.get(i)) {
                        (Some(x), Some(y)) => {
                            note_name(&mut out, format!("{item} sources[{i}]"), x, y)
                        }
                        (Some(_), None) => {
                            out.push(only(Side::Left, format!("{item} sources[{i}]")))
                        }
                        (None, Some(_)) => {
                            out.push(only(Side::Right, format!("{item} sources[{i}]")))
                        }
                        (None, None) => {}
                    }
                }
            }
            (Some(a), None) => out.push(only(Side::Left, format!("clock {}", a.name))),
            (None, Some(b)) => out.push(only(Side::Right, format!("clock {}", b.name))),
            (None, None) => {}
        }
    }

    let endpoint_key = |e: &Endpoint| (e.pin.clone(), e.analysis);
    for (a, b) in match_by(&left.endpoints, &right.endpoints, endpoint_key) {
        match (a, b) {
            (Some(a), Some(b)) => {
                let item = format!("endpoint {} {}", a.pin, a.analysis);
                note_number(
                    &mut out,
                    format!("{item} slack_ps"),
                    a.slack_ps,
                    b.slack_ps,
                    tolerance.ps,
                );
                note_number(
                    &mut out,
                    format!("{item} arrival_ps"),
                    a.arrival_ps,
                    b.arrival_ps,
                    tolerance.ps,
                );
                note_number(
                    &mut out,
                    format!("{item} required_ps"),
                    a.required_ps,
                    b.required_ps,
                    tolerance.ps,
                );
            }
            (Some(a), None) => out.push(only(
                Side::Left,
                format!("endpoint {} {}", a.pin, a.analysis),
            )),
            (None, Some(b)) => out.push(only(
                Side::Right,
                format!("endpoint {} {}", b.pin, b.analysis),
            )),
            (None, None) => {}
        }
    }

    note_number(
        &mut out,
        "worst_negative_slack_ps".to_string(),
        left.worst_negative_slack_ps,
        right.worst_negative_slack_ps,
        tolerance.ps,
    );
    note_number(
        &mut out,
        "total_negative_slack_ps".to_string(),
        left.total_negative_slack_ps,
        right.total_negative_slack_ps,
        tolerance.ps,
    );

    let path_key = |p: &PathReport| (p.endpoint.clone(), p.analysis);
    for (a, b) in match_by(&left.paths, &right.paths, path_key) {
        match (a, b) {
            (Some(a), Some(b)) => compare_paths(a, b, tolerance, &mut out),
            (Some(a), None) => out.push(only(
                Side::Left,
                format!("path {} {}", a.endpoint, a.analysis),
            )),
            (None, Some(b)) => out.push(only(
                Side::Right,
                format!("path {} {}", b.endpoint, b.analysis),
            )),
            (None, None) => {}
        }
    }
    Differences(out)
}

fn only(side: Side, item: String) -> Difference {
    Difference::Only { side, item }
}

fn note_name(out: &mut Vec<Difference>, field: String, a: &str, b: &str) {
    if a != b {
        out.push(Difference::Name {
            field,
            left: a.to_string(),
            right: b.to_string(),
        });
    }
}

fn note_number(out: &mut Vec<Difference>, field: String, a: f64, b: f64, limit: f64) {
    if !(a.is_finite() && b.is_finite() && (a - b).abs() <= limit) {
        out.push(Difference::Number {
            field,
            left: a,
            right: b,
        });
    }
}

fn note_optional(
    out: &mut Vec<Difference>,
    field: String,
    a: Option<f64>,
    b: Option<f64>,
    limit: f64,
) {
    match (a, b) {
        (Some(a), Some(b)) => note_number(out, field, a, b, limit),
        (Some(_), None) => out.push(only(Side::Left, field)),
        (None, Some(_)) => out.push(only(Side::Right, field)),
        (None, None) => {}
    }
}

/// Pairs items by key and pairs repeated keys in their original order.
/// Items without a counterpart come back on their own.
fn match_by<'a, T, K: Ord>(
    left: &'a [T],
    right: &'a [T],
    key: impl Fn(&T) -> K,
) -> Vec<(Option<&'a T>, Option<&'a T>)> {
    let mut right_by_key: BTreeMap<K, VecDeque<&'a T>> = BTreeMap::new();
    for item in right {
        right_by_key.entry(key(item)).or_default().push_back(item);
    }
    let mut pairs: Vec<(Option<&'a T>, Option<&'a T>)> = left
        .iter()
        .map(|a| {
            let b = right_by_key.get_mut(&key(a)).and_then(VecDeque::pop_front);
            (Some(a), b)
        })
        .collect();
    pairs.extend(
        right_by_key
            .into_values()
            .flatten()
            .map(|b| (None, Some(b))),
    );
    pairs
}

fn compare_paths(a: &PathReport, b: &PathReport, tolerance: Tolerance, out: &mut Vec<Difference>) {
    let item = format!("path {} {}", a.endpoint, a.analysis);
    note_name(
        out,
        format!("{item} startpoint"),
        &a.startpoint,
        &b.startpoint,
    );
    note_name(out, format!("{item} clock"), &a.clock, &b.clock);
    note_number(
        out,
        format!("{item} slack_ps"),
        a.slack_ps,
        b.slack_ps,
        tolerance.ps,
    );
    note_number(
        out,
        format!("{item} arrival_ps"),
        a.arrival_ps,
        b.arrival_ps,
        tolerance.ps,
    );
    note_number(
        out,
        format!("{item} required_ps"),
        a.required_ps,
        b.required_ps,
        tolerance.ps,
    );
    compare_points(&item, "point", &a.points, &b.points, tolerance, out);
    compare_points(
        &item,
        "capture point",
        &a.capture_points,
        &b.capture_points,
        tolerance,
        out,
    );
    for i in 0..a.adjustments.len().max(b.adjustments.len()) {
        match (a.adjustments.get(i), b.adjustments.get(i)) {
            (Some(x), Some(y)) => {
                note_name(
                    out,
                    format!("{item} adjustment {i} label"),
                    &x.label,
                    &y.label,
                );
                note_number(
                    out,
                    format!("{item} adjustment {i} delay_ps"),
                    x.delay_ps,
                    y.delay_ps,
                    tolerance.ps,
                );
            }
            (Some(_), None) => out.push(only(Side::Left, format!("{item} adjustment {i}"))),
            (None, Some(_)) => out.push(only(Side::Right, format!("{item} adjustment {i}"))),
            (None, None) => {}
        }
    }
}

fn compare_points(
    item: &str,
    kind: &str,
    a: &[PathPoint],
    b: &[PathPoint],
    tolerance: Tolerance,
    out: &mut Vec<Difference>,
) {
    for i in 0..a.len().max(b.len()) {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => {
                let same_pin = x.pin == y.pin;
                let field = |what: &str| {
                    if same_pin {
                        format!("{item} {kind} {} {what}", x.pin)
                    } else {
                        format!("{item} {kind} {i} {what}")
                    }
                };
                note_name(out, field("pin"), &x.pin, &y.pin);
                note_name(
                    out,
                    field("transition"),
                    &x.transition.to_string(),
                    &y.transition.to_string(),
                );
                if !same_pin {
                    continue;
                }
                note_optional(out, field("cap_ff"), x.cap_ff, y.cap_ff, tolerance.ff);
                note_number(
                    out,
                    field("arrival_ps"),
                    x.arrival_ps,
                    y.arrival_ps,
                    tolerance.ps,
                );
                note_number(out, field("delay_ps"), x.delay_ps, y.delay_ps, tolerance.ps);
                note_optional(out, field("slew_ps"), x.slew_ps, y.slew_ps, tolerance.ps);
                match (x.fanout, y.fanout) {
                    (Some(x), Some(y)) => {
                        note_number(out, field("fanout"), f64::from(x), f64::from(y), 0.0)
                    }
                    (Some(_), None) => out.push(only(Side::Left, field("fanout"))),
                    (None, Some(_)) => out.push(only(Side::Right, field("fanout"))),
                    (None, None) => {}
                }
            }
            (Some(_), None) => out.push(only(Side::Left, format!("{item} {kind} {i}"))),
            (None, Some(_)) => out.push(only(Side::Right, format!("{item} {kind} {i}"))),
            (None, None) => {}
        }
    }
}
