//! The JSON timing report schema.
//!
//! One [`TimingReport`] is what the engine emits for a design, what the
//! golden expectation next to each fixture holds, and what the OpenSTA
//! adapter parses out of the oracle's text report, so that any two of them
//! can be compared with `chronos_harness::compare`.
//!
//! Field order is deterministic: every struct serializes its fields in
//! declaration order and every list is a `Vec`, never a map, so the same
//! report always produces the same JSON text. Times are picoseconds and
//! capacitances femtofarads, whatever units the source used.
//!
//! The checks of clock gates add two fields, each absent from a design without
//! them. A [`PathReport`] against the enable of a clock gate has `check`,
//! `"gating_setup"` (under `max`) or `"gating_hold"` (under `min`); no other
//! path has the field. The term of an inferred check is labelled
//! `clock gating setup time` or `clock gating hold time`, that of a
//! library-defined integrated gate `library setup time` or
//! `library hold time`. A [`TimingReport`] lists in `unchecked_clock_gates`
//! each gate with a clocking output whose active level could not be
//! determined, as its `enable` and `clock` pins. The rows of a multi-corner
//! report use `gating_setup` and `gating_hold` in their `check` field. When
//! a path delay bound replaces an inferred check, the individual path omits
//! `check` and the merged row keeps the kind of the check it replaced.

use crate::sta;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Decimal places of the times in a report of the oracle, and of a report
/// that does not state its own.
pub const DEFAULT_TIME_DIGITS: u32 = 4;

fn default_time_digits() -> u32 {
    DEFAULT_TIME_DIGITS
}

fn has_default_time_digits(digits: &u32) -> bool {
    *digits == DEFAULT_TIME_DIGITS
}

/// Signal edge at a pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transition {
    /// Logic 0 to 1.
    Rise,
    /// Logic 1 to 0.
    Fall,
}

impl Transition {
    /// The character OpenSTA prints in front of a rising or falling pin:
    /// `^` for rise, `v` for fall.
    pub fn from_report_marker(marker: &str) -> Option<Self> {
        match marker {
            "^" => Some(Self::Rise),
            "v" => Some(Self::Fall),
            _ => None,
        }
    }
}

impl fmt::Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rise => "rise",
            Self::Fall => "fall",
        })
    }
}

/// The delay flavour a path is timed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Analysis {
    /// Earliest arrivals: the hold (min-delay) analysis.
    Min,
    /// Latest arrivals: the setup (max-delay) analysis.
    Max,
}

impl Analysis {
    /// Slack sign convention: a path passes when its slack is not negative.
    pub fn slack(&self, arrival_ps: f64, required_ps: f64) -> f64 {
        match self {
            Self::Min => arrival_ps - required_ps,
            Self::Max => required_ps - arrival_ps,
        }
    }
}

impl fmt::Display for Analysis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Min => "min",
            Self::Max => "max",
        })
    }
}

/// A clock of the design.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clock {
    /// Name given by `create_clock`.
    pub name: String,
    /// Period in ps.
    pub period_ps: f64,
    /// Edge times of the first period in ps: a rising edge followed by a
    /// falling edge for a clock with a 50 % duty cycle.
    pub waveform_ps: Vec<f64>,
    /// Input ports the clock is defined on. Empty for a virtual clock.
    pub sources: Vec<String>,
}

/// One pin along a reported path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathPoint {
    /// Hierarchical pin name as written in the netlist, for example `u1/ZN`
    /// or `in1`.
    pub pin: String,
    /// Edge of the signal at the pin.
    pub transition: Transition,
    /// Arrival time at the pin in ps.
    pub arrival_ps: f64,
    /// Total signed increment in ps at this pin, including any ideal clock
    /// latency applied here. Zero at the start of the trace.
    pub delay_ps: f64,
    /// Portion of `delay_ps` due to ideal clock network latency. At a
    /// receiving pin, subtract this from the total to obtain the wire delay.
    /// Absent when the producer did not report this breakdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_latency_ps: Option<f64>,
    /// Factor `set_timing_derate` scaled the delay of this stage by, when a
    /// factor other than 1 did; `delay_ps` is the scaled increment. Absent
    /// when no derate scaled the stage and in the reports of the oracle,
    /// whose rows state the scaled increment alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derate: Option<f64>,
    /// Slew at the pin in ps.
    pub slew_ps: Option<f64>,
    /// Total capacitance in fF of the net the pin drives, if it drives one.
    pub cap_ff: Option<f64>,
    /// Number of load pins on the net the pin drives, if it drives one.
    pub fanout: Option<u32>,
}

/// A term in the required time, starting with the path delay if bounded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Adjustment {
    /// What the term is, in the wording of the report: `library setup time`,
    /// `output external delay`, ...
    pub label: String,
    /// The term in ps, with its sign.
    pub delay_ps: f64,
    /// Factor `set_timing_derate -cell_check` scaled a library check value
    /// by, when a factor other than 1 did; `delay_ps` is the scaled value.
    /// Absent on every other term and in the reports of the oracle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derate: Option<f64>,
}

/// The terms leading up to the first pin of a trace or an output capture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PathReference {
    /// Waveform edge on the reported cycle, including the bound on a bounded capture trace.
    pub edge_ps: f64,
    /// Clock latency before the first reported pin, or at an output capture.
    pub latency_ps: f64,
    /// External input delay before the first pin.
    pub input_delay_ps: f64,
}

impl From<sta::PathReference> for PathReference {
    fn from(reference: sta::PathReference) -> Self {
        Self {
            edge_ps: reference.edge,
            latency_ps: reference.latency,
            input_delay_ps: reference.input_delay,
        }
    }
}

/// What a path borrows from a latch it goes through or ends at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BorrowReport {
    /// Data pin of the latch, `instance/pin`.
    pub pin: String,
    /// Time in ps the data came after the opening edge of the latch, and
    /// took from the logic behind it.
    pub borrowed_ps: f64,
    /// The most in ps the latch can lend after setup time and setup uncertainty.
    pub limit_ps: f64,
}

/// The worst path to one endpoint under one analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathReport {
    /// Analysis the path was timed with.
    pub analysis: Analysis,
    /// `gating_setup` or `gating_hold` for the check of a clock gate's
    /// enable. Absent for every other path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckKind>,
    /// Where the path starts: an input port, or the instance name of the
    /// launching flip-flop.
    pub startpoint: String,
    /// Pin of the endpoint: an output port, or the data or the reset pin of
    /// a flip-flop.
    pub endpoint: String,
    /// Capture clock name, or an empty string for a path without a capture clock.
    pub clock: String,
    /// Slack in ps; negative when the check fails.
    pub slack_ps: f64,
    /// Data arrival time in ps.
    pub arrival_ps: f64,
    /// Data required time in ps.
    pub required_ps: f64,
    /// Terms at the start of the data trace, when available in the report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_reference: Option<PathReference>,
    /// Terms at the start of the capture trace or at an output reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_reference: Option<PathReference>,
    /// Pins from the startpoint to the endpoint. For a path launched by a
    /// flip-flop, the clock network pins leading to its clock pin come first.
    pub points: Vec<PathPoint>,
    /// Pins of the capture clock network, when the endpoint is a flip-flop
    /// or the clock tree is expanded.
    pub capture_points: Vec<PathPoint>,
    /// Terms between the capture clock edge and the required time.
    pub adjustments: Vec<Adjustment>,
    /// What the path borrows from each latch, in the order a signal travels
    /// them; the latch it ends at last. Absent for a path through no latch,
    /// so the reports of designs without latches are unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub borrows: Vec<BorrowReport>,
}

impl PathReport {
    /// Slack recomputed from arrival and required time.
    pub fn slack_from_times(&self) -> f64 {
        self.analysis.slack(self.arrival_ps, self.required_ps)
    }
}

/// The kind of a check at an endpoint, in the order reports list them:
/// setup, hold, recovery, removal, then the external delay of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckKind {
    /// A setup check, under `max`.
    Setup,
    /// A hold check, under `min`.
    Hold,
    /// A recovery check, under `max`.
    Recovery,
    /// A removal check, under `min`.
    Removal,
    /// The external delay of an output port, under `min` and under `max`.
    Output,
    /// The setup check of a clock gate's enable, under `max`.
    #[serde(rename = "gating_setup")]
    GatingSetup,
    /// The hold check of a clock gate's enable, under `min`.
    #[serde(rename = "gating_hold")]
    GatingHold,
}

impl From<sta::CheckKind> for CheckKind {
    fn from(kind: sta::CheckKind) -> Self {
        match kind {
            sta::CheckKind::Setup => Self::Setup,
            sta::CheckKind::Hold => Self::Hold,
            sta::CheckKind::Recovery => Self::Recovery,
            sta::CheckKind::Removal => Self::Removal,
            sta::CheckKind::Output => Self::Output,
            sta::CheckKind::GatingSetup => Self::GatingSetup,
            sta::CheckKind::GatingHold => Self::GatingHold,
        }
    }
}

impl fmt::Display for CheckKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Setup => "setup",
            Self::Hold => "hold",
            Self::Recovery => "recovery",
            Self::Removal => "removal",
            Self::Output => "output",
            Self::GatingSetup => "gating_setup",
            Self::GatingHold => "gating_hold",
        })
    }
}

/// One row of the merged view over the corners: the least slack at one
/// endpoint under one kind of check and one analysis, and the corner that
/// gives it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergedRow {
    /// Pin checked: an output port, or the data or the reset pin of a
    /// flip-flop.
    pub endpoint: String,
    /// The kind of the check.
    pub check: CheckKind,
    /// The analysis the check is timed under.
    pub analysis: Analysis,
    /// The least slack in ps over the corners; negative when the corner
    /// that gives it fails the check.
    pub slack_ps: f64,
    /// Name of the corner that gives the slack.
    pub corner: String,
}

/// The merged timing report of one design over its corners.
///
/// `rows` holds one row per endpoint, kind of check and analysis that a
/// corner times, sorted by endpoint, then by check, then by analysis.
/// `limit` keeps the first `limit` distinct endpoints of that order with
/// every row of each; `truncated` says whether any was left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergedReport {
    /// Name of the top-level module.
    pub design: String,
    /// The names of the corners, sorted.
    pub corners: Vec<String>,
    /// The distinct endpoints of the whole view, the omitted ones included.
    pub endpoint_count: usize,
    /// The rows kept, in the order of the view.
    pub rows: Vec<MergedRow>,
    /// Whether the limit left an endpoint out.
    pub truncated: bool,
    /// The full report of each corner, sorted by name, when asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<CornerReport>,
}

/// The full report of one corner of a [`MergedReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerReport {
    /// Name of the corner.
    pub corner: String,
    /// The report a run at this corner alone writes.
    pub report: TimingReport,
}

impl MergedReport {
    /// The merged view of a multi-corner analysis of `chronos::sta`, keeping
    /// the rows of the first `limit` distinct endpoints in the order of the
    /// view and setting `truncated` exactly when that leaves one out. The
    /// order of the corners does not change the report.
    pub fn from_sta(
        design: impl Into<String>,
        timing: &sta::MultiCornerResult,
        limit: usize,
    ) -> Self {
        // The rows are sorted by endpoint, so each endpoint is one run.
        let mut endpoint_count = 0;
        let mut previous = None;
        let mut rows = Vec::new();
        for row in &timing.merged.rows {
            if previous != Some(&row.endpoint) {
                previous = Some(&row.endpoint);
                endpoint_count += 1;
            }
            if endpoint_count > limit {
                continue;
            }
            rows.push(MergedRow {
                endpoint: row.endpoint.clone(),
                check: row.check.into(),
                analysis: match row.analysis {
                    sta::Analysis::Min => Analysis::Min,
                    sta::Analysis::Max => Analysis::Max,
                },
                slack_ps: row.slack,
                corner: row.corner.clone(),
            });
        }
        let mut corners: Vec<String> = timing
            .corners
            .iter()
            .map(|corner| corner.name.clone())
            .collect();
        corners.sort();
        Self {
            design: design.into(),
            corners,
            endpoint_count,
            rows,
            truncated: endpoint_count > limit,
            reports: Vec::new(),
        }
    }

    /// Rounds the slacks of the rows as [`TimingReport::round`] rounds those
    /// of a corner, in place. The corner of a row is the one chosen before.
    pub fn round(&mut self) {
        for row in &mut self.rows {
            row.slack_ps = rounded_keeping_finite(row.slack_ps);
        }
    }

    /// Serializes to pretty JSON with a deterministic field order.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Reads a report from JSON.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

/// The result of one check: the worst path to a pin under one analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    /// Pin checked: an output port, or the data or the reset pin of a
    /// flip-flop.
    pub pin: String,
    /// Analysis the check belongs to.
    pub analysis: Analysis,
    /// Slack in ps; negative when the check fails.
    pub slack_ps: f64,
    /// Data arrival time in ps.
    pub arrival_ps: f64,
    /// Data required time in ps.
    pub required_ps: f64,
}

/// One minimum pulse width or minimum period check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitRow {
    /// The pin, as `instance/pin`.
    pub pin: String,
    /// The clock.
    pub clock: String,
    /// `high_pulse`, `low_pulse` or `period`.
    pub kind: String,
    /// The least width or period the pin takes, in ps.
    pub required_ps: f64,
    /// The width of the pulse or the period of the clock at the pin, in ps.
    pub actual_ps: f64,
    /// `actual_ps - required_ps`; negative when the check fails.
    pub slack_ps: f64,
}

/// A pulse width or period limit that was not checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncheckedRow {
    /// The pin, as `instance/pin`.
    pub pin: String,
    /// The clock it could not be checked against, where one reaches the pin.
    pub clock: Option<String>,
    /// `high_pulse`, `low_pulse` or `period`.
    pub kind: String,
    /// Why, in words.
    pub reason: String,
}

/// The pulse width and period checks of a design.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitReport {
    /// `no_limits` when no pin of the design states one, else `violated`,
    /// `unchecked` (nothing fails, but not everything was checked) or `met`.
    pub status: String,
    /// The limits checked.
    pub checks: Vec<LimitRow>,
    /// The limits not checked.
    pub unchecked: Vec<UncheckedRow>,
}

impl From<&sta::ClockLimits> for LimitReport {
    fn from(limits: &sta::ClockLimits) -> Self {
        let kind = |kind| {
            match kind {
                sta::LimitKind::HighPulse => "high_pulse",
                sta::LimitKind::LowPulse => "low_pulse",
                sta::LimitKind::Period => "period",
            }
            .to_owned()
        };
        Self {
            status: match limits.status() {
                sta::LimitStatus::NoLimits => "no_limits",
                sta::LimitStatus::Violated => "violated",
                sta::LimitStatus::Unchecked => "unchecked",
                sta::LimitStatus::Met => "met",
            }
            .to_owned(),
            checks: limits
                .checks
                .iter()
                .map(|check| LimitRow {
                    pin: check.pin.clone(),
                    clock: check.clock.clone(),
                    kind: kind(check.kind),
                    required_ps: check.required,
                    actual_ps: check.actual,
                    slack_ps: check.slack,
                })
                .collect(),
            unchecked: limits
                .unchecked
                .iter()
                .map(|limit| UncheckedRow {
                    pin: limit.pin.clone(),
                    clock: limit.clock.clone(),
                    kind: kind(limit.kind),
                    reason: limit.reason.to_string(),
                })
                .collect(),
        }
    }
}

/// The timing report of one design at one corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingReport {
    /// Name of the top-level module.
    pub design: String,
    /// Clocks, sorted by name.
    pub clocks: Vec<Clock>,
    /// One entry per checked pin and analysis, sorted by pin then analysis.
    pub endpoints: Vec<Endpoint>,
    /// Worst slack over all endpoints, or zero when none is negative.
    pub worst_negative_slack_ps: f64,
    /// Sum of the negative slacks over all endpoints, or zero when none is
    /// negative.
    pub total_negative_slack_ps: f64,
    /// The worst path of every endpoint, in the order of `endpoints`.
    pub paths: Vec<PathReport>,
    /// Decimal places in the reported times. Older reports use the oracle's
    /// default of four. Used only to validate independently rounded slack.
    #[serde(
        default = "default_time_digits",
        skip_serializing_if = "has_default_time_digits"
    )]
    pub time_digits: u32,
    /// The pulse width and period checks. `None` for a report that does not
    /// state them, such as one parsed from the oracle's path report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_limits: Option<LimitReport>,
    /// Gates with at least one clocking output whose active level could
    /// not be determined. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked_clock_gates: Vec<UncheckedGate>,
}

/// A clock gate with an unresolved active level on a clocking output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncheckedGate {
    /// The enable pin, `instance/pin`.
    pub enable: String,
    /// The pin of the gate the clock arrives at, `instance/pin`.
    pub clock: String,
}

impl TimingReport {
    /// Keeps the least-slack path to each (pin, analysis) across path groups.
    /// The oracle reports the setup and the recovery check of one pin in two
    /// groups, `clk` and `asynchronous`, where `chronos::sta` keeps the worst
    /// of them. The endpoints and the two slack totals are derived from the
    /// paths kept.
    pub fn from_paths(
        design: impl Into<String>,
        clocks: Vec<Clock>,
        paths: Vec<PathReport>,
    ) -> Self {
        let mut clocks = clocks;
        clocks.sort_by(|a, b| a.name.cmp(&b.name));
        let mut paths = paths;
        paths.sort_by(|a, b| {
            a.endpoint
                .cmp(&b.endpoint)
                .then(a.analysis.cmp(&b.analysis))
                .then_with(|| a.slack_ps.total_cmp(&b.slack_ps))
                .then_with(|| a.clock.cmp(&b.clock))
        });
        paths.dedup_by(|a, b| a.endpoint == b.endpoint && a.analysis == b.analysis);
        let endpoints = paths
            .iter()
            .map(|p| Endpoint {
                pin: p.endpoint.clone(),
                analysis: p.analysis,
                slack_ps: p.slack_ps,
                arrival_ps: p.arrival_ps,
                required_ps: p.required_ps,
            })
            .collect::<Vec<_>>();
        let (worst_negative_slack_ps, total_negative_slack_ps) = slack_totals(&endpoints);
        Self {
            design: design.into(),
            clocks,
            endpoints,
            worst_negative_slack_ps,
            total_negative_slack_ps,
            paths,
            time_digits: DEFAULT_TIME_DIGITS,
            clock_limits: None,
            unchecked_clock_gates: Vec::new(),
        }
    }

    /// Builds the report of an analysis of `chronos::sta`: the clocks from
    /// its constraints, and every path of its result, with the adjustments
    /// that turned each capture time into its required time. The endpoints
    /// and the slack totals are derived by [`TimingReport::from_paths`].
    pub fn from_sta(
        design: impl Into<String>,
        constraints: &sta::TimingConstraints,
        result: &sta::TimingResult,
    ) -> Self {
        let clocks = constraints
            .clocks
            .iter()
            .map(|(name, clock)| Clock {
                name: name.clone(),
                period_ps: clock.period,
                waveform_ps: clock.waveform.clone(),
                sources: clock.sources.clone(),
            })
            .collect();
        let paths = result.paths.iter().map(sta_path).collect();
        let mut report = Self::from_paths(design, clocks, paths);
        report.clock_limits = Some(LimitReport::from(&result.clock_limits));
        report.unchecked_clock_gates = result
            .unchecked_gates
            .iter()
            .map(|gate| UncheckedGate {
                enable: gate.enable.clone(),
                clock: gate.clock.clone(),
            })
            .collect();
        report
    }

    /// Rounds every time and capacitance of the analysis to the four decimals
    /// a report of the oracle carries, in place. The clock definitions are
    /// left as the constraints state them.
    pub fn round(&mut self) {
        self.time_digits = DEFAULT_TIME_DIGITS;
        for endpoint in &mut self.endpoints {
            endpoint.slack_ps = rounded(endpoint.slack_ps);
            endpoint.arrival_ps = rounded(endpoint.arrival_ps);
            endpoint.required_ps = rounded(endpoint.required_ps);
        }
        // The validator and readers sum the displayed slacks.
        let (worst, total) = slack_totals(&self.endpoints);
        self.worst_negative_slack_ps = worst;
        self.total_negative_slack_ps = rounded(total);
        for path in &mut self.paths {
            path.slack_ps = rounded(path.slack_ps);
            path.arrival_ps = rounded(path.arrival_ps);
            path.required_ps = rounded(path.required_ps);
            for reference in path
                .launch_reference
                .iter_mut()
                .chain(&mut path.capture_reference)
            {
                reference.edge_ps = rounded(reference.edge_ps);
                reference.latency_ps = rounded(reference.latency_ps);
                reference.input_delay_ps = rounded(reference.input_delay_ps);
            }
            for point in path.points.iter_mut().chain(&mut path.capture_points) {
                point.arrival_ps = rounded(point.arrival_ps);
                point.delay_ps = rounded(point.delay_ps);
                point.clock_latency_ps = point.clock_latency_ps.map(rounded);
                point.slew_ps = point.slew_ps.map(rounded);
                point.cap_ff = point.cap_ff.map(rounded);
            }
            for borrow in &mut path.borrows {
                borrow.borrowed_ps = rounded(borrow.borrowed_ps);
                borrow.limit_ps = rounded(borrow.limit_ps);
            }
            for adjustment in &mut path.adjustments {
                adjustment.delay_ps = rounded(adjustment.delay_ps);
            }
        }
        for row in self.clock_limits.iter_mut().flat_map(|l| &mut l.checks) {
            row.required_ps = rounded(row.required_ps);
            row.actual_ps = rounded(row.actual_ps);
            row.slack_ps = rounded(row.slack_ps);
        }
    }

    /// Checks that every number of the report can be written as one: JSON
    /// has none for an infinity or a NaN, and writes `null`, which
    /// [`TimingReport::from_json`] does not read back.
    pub fn check_finite(&self) -> Result<(), String> {
        let finite = |values: &[f64]| values.iter().all(|value| value.is_finite());
        let fail = |what: String| Err(format!("{what} holds a value that is not a finite number"));
        for row in self.clock_limits.iter().flat_map(|limits| &limits.checks) {
            if !finite(&[row.required_ps, row.actual_ps, row.slack_ps]) {
                return fail(format!(
                    "the {} limit at {:?} on clock {:?}",
                    row.kind, row.pin, row.clock
                ));
            }
        }
        for clock in &self.clocks {
            if !finite(&[clock.period_ps]) || !finite(&clock.waveform_ps) {
                return fail(format!("clock {:?}", clock.name));
            }
        }
        for endpoint in &self.endpoints {
            if !finite(&[endpoint.slack_ps, endpoint.arrival_ps, endpoint.required_ps]) {
                return fail(format!("the endpoint {:?}", endpoint.pin));
            }
        }
        if !finite(&[self.worst_negative_slack_ps, self.total_negative_slack_ps]) {
            return fail("a slack total".to_owned());
        }
        for path in &self.paths {
            let mut values = vec![path.slack_ps, path.arrival_ps, path.required_ps];
            for reference in path.launch_reference.iter().chain(&path.capture_reference) {
                values.extend([
                    reference.edge_ps,
                    reference.latency_ps,
                    reference.input_delay_ps,
                ]);
            }
            for point in path.points.iter().chain(&path.capture_points) {
                values.extend([point.arrival_ps, point.delay_ps]);
                values.extend(
                    [
                        point.clock_latency_ps,
                        point.derate,
                        point.slew_ps,
                        point.cap_ff,
                    ]
                    .into_iter()
                    .flatten(),
                );
            }
            for borrow in &path.borrows {
                values.extend([borrow.borrowed_ps, borrow.limit_ps]);
            }
            values.extend(
                path.adjustments
                    .iter()
                    .map(|adjustment| adjustment.delay_ps),
            );
            values.extend(
                path.adjustments
                    .iter()
                    .filter_map(|adjustment| adjustment.derate),
            );
            if !finite(&values) {
                return fail(format!("the path to {:?}", path.endpoint));
            }
        }
        Ok(())
    }

    /// Checks that the report agrees with itself: one path per endpoint, the
    /// slack totals recomputed from the endpoints, and every path slack equal
    /// to what its arrival and required times imply.
    pub fn validate(&self) -> Result<(), String> {
        // Arrival, required time and slack can each be rounded by half a unit
        // in the last printed place. Endpoint copies and totals stay strict.
        let slack_roundoff = 1.5 * 10.0_f64.powf(-f64::from(self.time_digits));
        if self.paths.len() != self.endpoints.len() {
            return Err(format!(
                "{} endpoint(s) but {} path(s)",
                self.endpoints.len(),
                self.paths.len()
            ));
        }
        for (e, p) in self.endpoints.iter().zip(&self.paths) {
            if e.pin != p.endpoint || e.analysis != p.analysis {
                return Err(format!(
                    "endpoint {}/{} does not match path to {}/{}",
                    e.pin, e.analysis, p.endpoint, p.analysis
                ));
            }
            if !close(e.slack_ps, p.slack_ps)
                || !close(e.arrival_ps, p.arrival_ps)
                || !close(e.required_ps, p.required_ps)
            {
                return Err(format!(
                    "endpoint {} {} disagrees with its path",
                    e.pin, e.analysis
                ));
            }
            // At higher print precision the oracle's single-precision timing
            // arithmetic is visible as well (even before decimal rounding).
            let binary_roundoff = f64::from(f32::EPSILON)
                * p.arrival_ps
                    .abs()
                    .max(p.required_ps.abs())
                    .max(p.slack_ps.abs());
            let slack_consistent =
                (p.slack_ps - p.slack_from_times()).abs() <= slack_roundoff + binary_roundoff;
            if !slack_consistent {
                return Err(format!(
                    "path to {} {}: slack {} but arrival {} and required {} give {}",
                    p.endpoint,
                    p.analysis,
                    p.slack_ps,
                    p.arrival_ps,
                    p.required_ps,
                    p.slack_from_times()
                ));
            }
        }
        let (worst, total) = slack_totals(&self.endpoints);
        if !close(worst, self.worst_negative_slack_ps)
            || !close(total, self.total_negative_slack_ps)
        {
            return Err("slack totals disagree with the endpoints".to_string());
        }
        for pair in self.endpoints.windows(2) {
            let ordered = pair[0].pin < pair[1].pin
                || (pair[0].pin == pair[1].pin && pair[0].analysis < pair[1].analysis);
            if !ordered {
                return Err("endpoints are not sorted by pin and analysis".to_string());
            }
        }
        Ok(())
    }

    /// Serializes to pretty JSON with a deterministic field order.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Reads a report from JSON.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

/// `value` to the nearest 0.0001.
fn rounded(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

/// `value` to the nearest 0.0001. A value too large to scale has no digit
/// there to round, and is kept as it is.
pub(super) fn rounded_keeping_finite(value: f64) -> f64 {
    let scaled = value * 1e4;
    if scaled.is_finite() {
        scaled.round() / 1e4
    } else {
        value
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6
}

/// One path of a `chronos::sta` result as the report states it.
fn sta_path(path: &sta::Path) -> PathReport {
    let analysis = match path.analysis {
        sta::Analysis::Min => Analysis::Min,
        sta::Analysis::Max => Analysis::Max,
    };
    PathReport {
        analysis,
        check: path
            .check
            .filter(|kind| {
                matches!(
                    kind,
                    sta::CheckKind::GatingSetup | sta::CheckKind::GatingHold
                )
            })
            .map(Into::into),
        startpoint: path.startpoint.clone(),
        endpoint: path.endpoint.clone(),
        clock: path.clock.clone(),
        slack_ps: path.slack,
        arrival_ps: path.arrival,
        required_ps: path.required,
        launch_reference: path.launch_reference.map(Into::into),
        capture_reference: path.capture_reference.map(Into::into),
        points: path.points.iter().map(sta_point).collect(),
        capture_points: path.capture_points.iter().map(sta_point).collect(),
        adjustments: path
            .adjustments
            .iter()
            .map(|adjustment| Adjustment {
                label: match adjustment {
                    sta::Adjustment::MaxDelay(_) => "max_delay",
                    sta::Adjustment::MinDelay(_) => "min_delay",
                    sta::Adjustment::OutputDelay(_) => "output external delay",
                    sta::Adjustment::Setup(_) => "library setup time",
                    sta::Adjustment::Hold(_) => "library hold time",
                    sta::Adjustment::NonSeqSetup(_) => "library non-sequential setup time",
                    sta::Adjustment::NonSeqHold(_) => "library non-sequential hold time",
                    sta::Adjustment::Recovery(_) => "library recovery time",
                    sta::Adjustment::Removal(_) => "library removal time",
                    sta::Adjustment::GatingSetup(_) => "clock gating setup time",
                    sta::Adjustment::GatingHold(_) => "clock gating hold time",
                    // The oracle states both uncertainties under one label,
                    // with the sign of the analysis; the credit likewise.
                    sta::Adjustment::SetupUncertainty(_) | sta::Adjustment::HoldUncertainty(_) => {
                        "clock uncertainty"
                    }
                    sta::Adjustment::SetupReconvergence(_)
                    | sta::Adjustment::HoldReconvergence(_) => "clock reconvergence pessimism",
                }
                .to_string(),
                delay_ps: adjustment.signed(),
                derate: path.check_derate.filter(|_| {
                    matches!(
                        adjustment,
                        sta::Adjustment::Setup(_)
                            | sta::Adjustment::Hold(_)
                            | sta::Adjustment::NonSeqSetup(_)
                            | sta::Adjustment::NonSeqHold(_)
                            | sta::Adjustment::Recovery(_)
                            | sta::Adjustment::Removal(_)
                    )
                }),
            })
            .collect(),
        borrows: path
            .borrows
            .iter()
            .map(|borrow| BorrowReport {
                pin: borrow.pin.clone(),
                borrowed_ps: borrow.borrowed,
                limit_ps: borrow.limit,
            })
            .collect(),
    }
}

/// One pin of a `chronos::sta` path as the report states it.
fn sta_point(point: &sta::PathPoint) -> PathPoint {
    let transition = match point.transition {
        sta::Transition::Rise => Transition::Rise,
        sta::Transition::Fall => Transition::Fall,
    };
    PathPoint {
        pin: point.pin.clone(),
        transition,
        arrival_ps: point.arrival,
        delay_ps: point.delay,
        clock_latency_ps: Some(point.clock_latency),
        derate: point.derate,
        slew_ps: Some(point.slew),
        cap_ff: point.cap,
        fanout: point.fanout,
    }
}

/// The worst (capped at zero) and the total negative slack in ps.
pub fn slack_totals(endpoints: &[Endpoint]) -> (f64, f64) {
    let mut worst = 0.0_f64;
    let mut total = 0.0_f64;
    let mut compensation = 0.0;
    for e in endpoints {
        if e.slack_ps < 0.0 {
            worst = worst.min(e.slack_ps);
            // Kahan summation keeps accumulated roundoff from invalidating
            // the printed total on designs with many violating endpoints.
            let adjusted = e.slack_ps - compensation;
            let next = total + adjusted;
            compensation = (next - total) - adjusted;
            total = next;
        }
    }
    (worst, total)
}
