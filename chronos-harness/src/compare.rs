//! Tolerance-based comparison of two [`TimingReport`]s.
//!
//! [`compare`] matches the clocks, endpoints and paths of the two reports by
//! name and compares every number of a matched pair against the tolerance.
//! Anything unmatched, and every number beyond the tolerance, comes back as a
//! [`Difference`] naming the field, for example
//! `path out1 max point u1/ZN arrival_ps`.

use crate::report::{
    Analysis, Endpoint, LimitReport, LimitRow, PathPoint, PathReport, TimingReport, UncheckedRow,
};
use serde::{Deserialize, Serialize};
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
                compare_ordered(
                    &mut out,
                    &a.waveform_ps,
                    &b.waveform_ps,
                    |i| format!("{item} waveform_ps[{i}]"),
                    |out, i, x, y| {
                        note_number(
                            out,
                            format!("{item} waveform_ps[{i}]"),
                            *x,
                            *y,
                            tolerance.ps,
                        )
                    },
                );
                compare_ordered(
                    &mut out,
                    &a.sources,
                    &b.sources,
                    |i| format!("{item} sources[{i}]"),
                    |out, i, x, y| note_name(out, format!("{item} sources[{i}]"), x, y),
                );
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
    // Older JSON reports, and the oracle's, may state no clock limits.
    if let (Some(a), Some(b)) = (&left.clock_limits, &right.clock_limits) {
        compare_clock_limits(a, b, tolerance, &mut out);
    }
    Differences(out)
}

fn compare_clock_limits(
    left: &LimitReport,
    right: &LimitReport,
    tolerance: Tolerance,
    out: &mut Vec<Difference>,
) {
    note_name(
        out,
        "clock_limits status".to_string(),
        &left.status,
        &right.status,
    );

    let check_key = |c: &LimitRow| (c.pin.clone(), c.kind.clone(), c.clock.clone());
    let check_item = |c: &LimitRow| format!("clock limit {} {} {}", c.pin, c.kind, c.clock);
    for (a, b) in match_by(&left.checks, &right.checks, check_key) {
        match (a, b) {
            (Some(a), Some(b)) => {
                let item = check_item(a);
                for (field, x, y) in [
                    ("required_ps", a.required_ps, b.required_ps),
                    ("actual_ps", a.actual_ps, b.actual_ps),
                    ("slack_ps", a.slack_ps, b.slack_ps),
                ] {
                    note_number(out, format!("{item} {field}"), x, y, tolerance.ps);
                }
            }
            (Some(a), None) => out.push(only(Side::Left, check_item(a))),
            (None, Some(b)) => out.push(only(Side::Right, check_item(b))),
            (None, None) => {}
        }
    }

    let unchecked_key = |u: &UncheckedRow| {
        (
            u.pin.clone(),
            u.kind.clone(),
            u.clock.clone(),
            u.reason.clone(),
        )
    };
    let unchecked_item = |u: &UncheckedRow| {
        let clock = u.clock.as_deref().unwrap_or("-");
        format!(
            "unchecked limit {} {} {clock} ({})",
            u.pin, u.kind, u.reason
        )
    };
    for (a, b) in match_by(&left.unchecked, &right.unchecked, unchecked_key) {
        match (a, b) {
            (Some(a), None) => out.push(only(Side::Left, unchecked_item(a))),
            (None, Some(b)) => out.push(only(Side::Right, unchecked_item(b))),
            _ => {}
        }
    }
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

/// Compares two lists entry by entry, in position order: `pair` sees every
/// index both lists have, then each entry the longer list has beyond that
/// comes back as present on its side only, named by `missing`.
fn compare_ordered<T>(
    out: &mut Vec<Difference>,
    a: &[T],
    b: &[T],
    missing: impl Fn(usize) -> String,
    mut pair: impl FnMut(&mut Vec<Difference>, usize, &T, &T),
) {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        pair(out, i, x, y);
    }
    let (longer, side) = if a.len() < b.len() {
        (b, Side::Right)
    } else {
        (a, Side::Left)
    };
    for i in a.len().min(b.len())..longer.len() {
        out.push(only(side, missing(i)));
    }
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
    // Older JSON reports may only have pin times. Compare the reference
    // breakdown wherever both reports provide it.
    for (side, left, right) in [
        ("launch", a.launch_reference, b.launch_reference),
        ("capture", a.capture_reference, b.capture_reference),
    ] {
        if let (Some(x), Some(y)) = (left, right) {
            for (field, x, y) in [
                ("edge_ps", x.edge_ps, y.edge_ps),
                ("latency_ps", x.latency_ps, y.latency_ps),
                ("input_delay_ps", x.input_delay_ps, y.input_delay_ps),
            ] {
                note_number(out, format!("{item} {side} {field}"), x, y, tolerance.ps);
            }
        }
    }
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
    compare_ordered(
        out,
        &a.adjustments,
        &b.adjustments,
        |i| format!("{item} adjustment {i}"),
        |out, i, x, y| {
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
        },
    );
}

fn compare_points(
    item: &str,
    kind: &str,
    a: &[PathPoint],
    b: &[PathPoint],
    tolerance: Tolerance,
    out: &mut Vec<Difference>,
) {
    compare_ordered(
        out,
        a,
        b,
        |i| format!("{item} {kind} {i}"),
        |out, i, x, y| {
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
                return;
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
            if let (Some(a), Some(b)) = (x.clock_latency_ps, y.clock_latency_ps) {
                note_number(out, field("clock_latency_ps"), a, b, tolerance.ps);
            }
            // The oracle states no derate; where both reports do, the
            // factors are the same number or the stages disagree.
            if let (Some(a), Some(b)) = (x.derate, y.derate) {
                note_number(out, field("derate"), a, b, 0.0);
            }
            note_optional(out, field("slew_ps"), x.slew_ps, y.slew_ps, tolerance.ps);
            match (x.fanout, y.fanout) {
                (Some(x), Some(y)) => {
                    note_number(out, field("fanout"), f64::from(x), f64::from(y), 0.0)
                }
                (Some(_), None) => out.push(only(Side::Left, field("fanout"))),
                (None, Some(_)) => out.push(only(Side::Right, field("fanout"))),
                (None, None) => {}
            }
        },
    );
}

/// An endpoint of a report: a checked pin under one analysis.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EndpointKey {
    /// The pin: an output port, or the data or the reset pin of a
    /// flip-flop.
    pub pin: String,
    /// The analysis.
    pub analysis: Analysis,
}

impl EndpointKey {
    fn of(endpoint: &Endpoint) -> Self {
        Self {
            pin: endpoint.pin.clone(),
            analysis: endpoint.analysis,
        }
    }
}

/// The least slack of one endpoint in each of two reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlackDifference {
    /// The endpoint.
    pub endpoint: EndpointKey,
    /// The slack of the left report in ps.
    pub left_ps: f64,
    /// The slack of the right report in ps.
    pub right_ps: f64,
    /// `left_ps` less `right_ps`.
    pub diff_ps: f64,
}

/// How far the least slacks of the matched endpoints of one analysis are
/// apart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisStatistics {
    /// The analysis.
    pub analysis: Analysis,
    /// How many endpoints the two reports share under it.
    pub matched: usize,
    /// The largest absolute slack difference of a matched endpoint, in ps.
    pub max_abs_diff_ps: f64,
    /// The median absolute slack difference of a matched endpoint, in ps:
    /// the mean of the two middle ones when the count is even. Zero when
    /// nothing is matched.
    pub median_abs_diff_ps: f64,
    /// The matched endpoints whose absolute slack difference is above the
    /// threshold, the largest first.
    pub beyond_threshold: Vec<SlackDifference>,
}

/// The least slack of every endpoint of two reports, matched by pin and
/// analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlackStatistics {
    /// The smallest absolute slack difference in ps that is reported under
    /// [`AnalysisStatistics::beyond_threshold`].
    pub threshold_ps: f64,
    /// Endpoints present in both reports, over both analyses.
    pub matched: usize,
    /// Endpoints present in the left report only, sorted by pin and
    /// analysis.
    pub only_left: Vec<EndpointKey>,
    /// Endpoints present in the right report only, sorted by pin and
    /// analysis.
    pub only_right: Vec<EndpointKey>,
    /// The statistics of the early analysis, then of the late one.
    pub analyses: Vec<AnalysisStatistics>,
}

/// Matches the endpoints of two reports by pin and analysis and states,
/// per analysis, how far their least slacks are apart. A difference whose
/// absolute value is above `threshold_ps` is listed; the maximum and the
/// median are over every matched endpoint of the analysis, listed or not.
///
/// Unlike [`compare`], which states every field of a report that differs,
/// this reduces a design to the one number each of its endpoints is
/// checked by, which is what a comparison of two engines on a block of
/// many hundred endpoints states.
pub fn slack_statistics(
    left: &TimingReport,
    right: &TimingReport,
    threshold_ps: f64,
) -> SlackStatistics {
    let keys = |report: &TimingReport| -> BTreeMap<EndpointKey, f64> {
        report
            .endpoints
            .iter()
            .map(|e| (EndpointKey::of(e), e.slack_ps))
            .collect()
    };
    let (left, right) = (keys(left), keys(right));
    let only = |side: &BTreeMap<EndpointKey, f64>, other: &BTreeMap<EndpointKey, f64>| {
        side.keys()
            .filter(|key| !other.contains_key(*key))
            .cloned()
            .collect()
    };
    let matched = left
        .iter()
        .filter_map(|(key, slack)| right.get(key).map(|other| (key, *slack, *other)))
        .collect::<Vec<_>>();
    let analyses = [Analysis::Min, Analysis::Max]
        .into_iter()
        .map(|analysis| {
            let mut differences = matched
                .iter()
                .filter(|(key, _, _)| key.analysis == analysis)
                .map(|(key, left_ps, right_ps)| SlackDifference {
                    endpoint: (*key).clone(),
                    left_ps: *left_ps,
                    right_ps: *right_ps,
                    diff_ps: left_ps - right_ps,
                })
                .collect::<Vec<_>>();
            differences.sort_by(|a, b| {
                b.diff_ps
                    .abs()
                    .total_cmp(&a.diff_ps.abs())
                    .then_with(|| a.endpoint.cmp(&b.endpoint))
            });
            let mut absolute = differences
                .iter()
                .map(|d| d.diff_ps.abs())
                .collect::<Vec<_>>();
            absolute.sort_by(f64::total_cmp);
            let max_abs_diff_ps = absolute.last().copied().unwrap_or(0.0);
            let median_abs_diff_ps = match absolute.len() {
                0 => 0.0,
                n if n % 2 == 1 => absolute[n / 2],
                n => (absolute[n / 2 - 1] + absolute[n / 2]) / 2.0,
            };
            differences.retain(|d| d.diff_ps.abs() > threshold_ps);
            AnalysisStatistics {
                analysis,
                matched: absolute.len(),
                max_abs_diff_ps,
                median_abs_diff_ps,
                beyond_threshold: differences,
            }
        })
        .collect();
    SlackStatistics {
        threshold_ps,
        matched: matched.len(),
        only_left: only(&left, &right),
        only_right: only(&right, &left),
        analyses,
    }
}
