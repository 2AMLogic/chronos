//! The JSON timing guidance of one design merged over several corners.
//!
//! Each value is reduced on its own: the least setup slack of a net, its
//! least hold slack and its least headroom to each drive limit may come from
//! different corners, so a merged net is no single operating point. Every
//! value therefore names the corner it comes from, and the load, slew and
//! limit beside a headroom are those of that corner. Corners are compared
//! before rounding, and of equal values the corner whose name comes first
//! wins. Where no corner states a value, it and its corner are `null`, and so
//! is what stands beside it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::guidance::{rounded, GuidanceReport, ViolationKind};
use super::report::rounded_keeping_finite;
use crate::pnr_guidance::{criticality, Guidance, LimitSource, LimitViolation, NetGuidance};
use crate::sta::{Analysis, TimingResult};

/// The guidance and the timing of one corner, as [`MergedGuidanceReport::merge`]
/// takes them.
#[derive(Debug)]
pub struct CornerAnalysis<'a> {
    /// The name of the corner.
    pub name: &'a str,
    /// The guidance of the corner, listing every net.
    pub guidance: Guidance,
    /// The analysis the guidance was read from.
    pub timing: &'a TimingResult,
}

/// The timing guidance of one design over several corners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergedGuidanceReport {
    /// Name of the top-level module.
    pub design: String,
    /// The names of the corners, sorted.
    pub corners: Vec<String>,
    /// The design as a whole.
    pub summary: MergedSummaryReport,
    /// Each net bit, by name.
    pub nets: Vec<MergedNetReport>,
    /// Each violation of each corner, by pin, limit and corner.
    pub violations: Vec<CornerViolationReport>,
    /// The full guidance of each corner, sorted by name, when asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<CornerGuidanceReport>,
}

/// The design as a whole over several corners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergedSummaryReport {
    /// The least setup slack over the endpoints and corners in ps.
    pub worst_setup_slack_ps: Option<f64>,
    /// The corner of that slack.
    pub worst_setup_corner: Option<String>,
    /// The sum over the endpoints of the negative ones among each endpoint's
    /// least setup slack over the corners, in ps.
    pub total_negative_setup_slack_ps: Option<f64>,
    /// The least hold slack over the endpoints and corners in ps.
    pub worst_hold_slack_ps: Option<f64>,
    /// The corner of that slack.
    pub worst_hold_corner: Option<String>,
    /// As the setup total, over the hold slacks.
    pub total_negative_hold_slack_ps: Option<f64>,
    /// The number of rows of `violations`: a pin and limit that fails at
    /// several corners counts at each.
    pub electrical_violation_count: usize,
    /// How many net bits the design has.
    pub net_count: usize,
    /// `T_ref` in ps, the reference of the criticality, or `null`.
    pub reference_slack_ps: Option<f64>,
}

/// The guidance for one net bit over several corners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergedNetReport {
    /// The Verilog spelling of the net bit.
    pub net_name: String,
    /// The port or `instance/pin` that drives it, or `null`.
    pub driver_pin: Option<String>,
    /// How many load terminals it has.
    pub sink_count: u32,
    /// The least setup slack through the net over the corners in ps.
    pub worst_setup_slack_ps: Option<f64>,
    /// The corner of that slack.
    pub setup_corner: Option<String>,
    /// The least hold slack through the net over the corners in ps.
    pub worst_hold_slack_ps: Option<f64>,
    /// The corner of that slack.
    pub hold_corner: Option<String>,
    /// The criticality of the merged setup slack.
    pub criticality: Option<f64>,
    /// The least capacitance headroom over the corners in fF.
    pub cap_slack_ff: Option<f64>,
    /// The corner of `cap_slack_ff` and of the three values after this one.
    pub cap_corner: Option<String>,
    /// The load of the driver in fF at `cap_corner`.
    pub total_load_ff: Option<f64>,
    /// The capacitance limit in fF at `cap_corner`.
    pub max_cap_limit_ff: Option<f64>,
    /// The source of that limit.
    pub cap_limit_source: Option<LimitSource>,
    /// The least slew headroom over the corners in ps.
    pub slew_slack_ps: Option<f64>,
    /// The corner of `slew_slack_ps` and of the three values after this one.
    pub slew_corner: Option<String>,
    /// The largest sink slew in ps at `slew_corner`.
    pub worst_sink_slew_ps: Option<f64>,
    /// The smallest sink transition limit in ps at `slew_corner`.
    pub max_slew_limit_ps: Option<f64>,
    /// The source of that limit.
    pub slew_limit_source: Option<LimitSource>,
    /// The least fanout headroom over the corners.
    pub fanout_slack: Option<f64>,
    /// The corner of `fanout_slack` and of the three values after this one.
    pub fanout_corner: Option<String>,
    /// The fanout load at `fanout_corner`.
    pub fanout_load: Option<f64>,
    /// The fanout limit at `fanout_corner`.
    pub max_fanout_limit: Option<f64>,
    /// The source of that limit.
    pub fanout_limit_source: Option<LimitSource>,
}

/// A violation at one corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerViolationReport {
    /// Name of the corner.
    pub corner: String,
    /// Port name or `instance/pin`.
    pub pin: String,
    /// The electrical rule that the terminal violates.
    pub kind: ViolationKind,
    /// Origin of the limit.
    pub source: LimitSource,
    /// The limit in fF, ps or fanout loads.
    pub limit: f64,
    /// The measured value in the same units as the limit.
    pub value: f64,
    /// The limit less the value; negative.
    pub slack: f64,
}

/// The full guidance of one corner of a [`MergedGuidanceReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerGuidanceReport {
    /// Name of the corner.
    pub corner: String,
    /// The guidance a run at this corner alone writes.
    pub report: GuidanceReport,
}

/// The least of the values stated, with what states it. Of equal values the
/// first is kept, so the items come in the order of the corner names.
fn least<T>(items: impl IntoIterator<Item = (Option<f64>, T)>) -> Option<(f64, T)> {
    items
        .into_iter()
        .filter_map(|(value, item)| Some((value?, item)))
        .reduce(|kept, next| if next.0 < kept.0 { next } else { kept })
}

/// The worst slack of one analysis and the total of the negative ones.
#[derive(Default)]
struct Endpoints<'a> {
    worst: Option<(f64, &'a str)>,
    total_negative: Option<f64>,
}

/// The endpoints of `analysis`, each at its least slack over the `corners`,
/// which come in the order of their names.
fn endpoints<'a>(corners: &[CornerAnalysis<'a>], analysis: Analysis) -> Endpoints<'a> {
    let mut slacks: BTreeMap<&str, f64> = BTreeMap::new();
    let mut paths = Vec::new();
    for corner in corners {
        for path in &corner.timing.paths {
            if path.analysis != analysis {
                continue;
            }
            paths.push((Some(path.slack), corner.name));
            let slack = slacks.entry(path.endpoint.as_str()).or_insert(path.slack);
            *slack = slack.min(path.slack);
        }
    }
    Endpoints {
        worst: least(paths),
        total_negative: (!slacks.is_empty()).then(|| {
            slacks
                .values()
                .filter(|&&slack| slack < 0.0)
                .fold(0.0, |total, &slack| total + slack)
        }),
    }
}

fn net(corners: &[CornerAnalysis<'_>], index: usize, exponent: f64) -> MergedNetReport {
    let at = |value: fn(&NetGuidance) -> Option<f64>| {
        least(corners.iter().map(|corner| {
            let net = &corner.guidance.nets[index];
            (value(net), (corner.name, net))
        }))
    };
    // Every corner lists the nets of one netlist by name.
    let first = &corners[0].guidance.nets[index];
    debug_assert!(corners
        .iter()
        .all(|corner| corner.guidance.nets[index].net_name == first.net_name));
    let setup = at(|net| net.worst_setup_slack_ps);
    let hold = at(|net| net.worst_hold_slack_ps);
    let cap = at(|net| net.cap_slack_ff);
    let slew = at(|net| net.slew_slack_ps);
    let fanout = at(|net| net.fanout_slack);
    let name = |winner: Option<(f64, (&str, &NetGuidance))>| {
        winner.map(|(_, (corner, _))| corner.to_owned())
    };
    let cap_net = cap.map(|(_, (_, net))| net);
    let slew_net = slew.map(|(_, (_, net))| net);
    let fanout_net = fanout.map(|(_, (_, net))| net);
    MergedNetReport {
        net_name: first.net_name.clone(),
        driver_pin: first.driver_pin.clone(),
        sink_count: first.sink_count,
        worst_setup_slack_ps: setup.map(|winner| winner.0),
        setup_corner: name(setup),
        worst_hold_slack_ps: hold.map(|winner| winner.0),
        hold_corner: name(hold),
        criticality: setup
            .zip(corners[0].guidance.summary.reference_slack_ps)
            .map(|((slack, _), reference)| criticality(slack, reference, exponent)),
        cap_slack_ff: cap.map(|winner| winner.0),
        cap_corner: name(cap),
        total_load_ff: cap_net.map(|net| net.total_load_ff),
        max_cap_limit_ff: cap_net.and_then(|net| net.max_cap_limit_ff),
        cap_limit_source: cap_net.and_then(|net| net.cap_limit_source),
        slew_slack_ps: slew.map(|winner| winner.0),
        slew_corner: name(slew),
        worst_sink_slew_ps: slew_net.and_then(|net| net.worst_sink_slew_ps),
        max_slew_limit_ps: slew_net.and_then(|net| net.max_slew_limit_ps),
        slew_limit_source: slew_net.and_then(|net| net.slew_limit_source),
        fanout_slack: fanout.map(|winner| winner.0),
        fanout_corner: name(fanout),
        fanout_load: fanout_net.map(|net| net.fanout_load),
        max_fanout_limit: fanout_net.and_then(|net| net.max_fanout_limit),
        fanout_limit_source: fanout_net.and_then(|net| net.fanout_limit_source),
    }
}

impl MergedGuidanceReport {
    /// Merges the guidance of `corners`, analyses of one netlist under one
    /// set of constraints, which it leaves in the order of their names. The
    /// order they come in does not change the result. `exponent` is that of the criticality, as each corner's
    /// guidance was made with.
    pub fn merge(
        design: impl Into<String>,
        corners: &mut [CornerAnalysis<'_>],
        exponent: f64,
    ) -> Self {
        corners.sort_by_key(|corner| corner.name);
        let corners = &*corners;
        let first = corners.first().map(|corner| &corner.guidance);
        let net_count = first.map_or(0, |guidance| guidance.nets.len());
        let mut violations: Vec<(&str, &LimitViolation)> = corners
            .iter()
            .flat_map(|corner| {
                let rows = corner.guidance.violations.iter();
                rows.map(|violation| (corner.name, violation))
            })
            .collect();
        // Stable, and already by corner.
        violations.sort_by(|(_, a), (_, b)| a.pin.cmp(&b.pin).then(a.kind.cmp(&b.kind)));
        let violations: Vec<CornerViolationReport> = violations
            .into_iter()
            .map(|(corner, violation)| CornerViolationReport {
                corner: corner.to_owned(),
                pin: violation.pin.clone(),
                kind: violation.kind.into(),
                source: violation.source,
                limit: violation.limit,
                value: violation.value,
                slack: violation.slack,
            })
            .collect();
        let setup = endpoints(corners, Analysis::Max);
        let hold = endpoints(corners, Analysis::Min);
        let owned = |worst: Option<(f64, &str)>| worst.map(|(_, corner)| corner.to_owned());
        Self {
            design: design.into(),
            corners: corners.iter().map(|c| c.name.to_owned()).collect(),
            summary: MergedSummaryReport {
                worst_setup_slack_ps: setup.worst.map(|worst| worst.0),
                worst_setup_corner: owned(setup.worst),
                total_negative_setup_slack_ps: setup.total_negative,
                worst_hold_slack_ps: hold.worst.map(|worst| worst.0),
                worst_hold_corner: owned(hold.worst),
                total_negative_hold_slack_ps: hold.total_negative,
                electrical_violation_count: violations.len(),
                net_count,
                reference_slack_ps: first.and_then(|g| g.summary.reference_slack_ps),
            },
            nets: (0..net_count)
                .map(|index| net(corners, index, exponent))
                .collect(),
            violations,
            reports: Vec::new(),
        }
    }

    /// Refuses a merged value JSON has no number for, which would be written
    /// as `null` beside the name of a corner.
    ///
    /// # Errors
    ///
    /// Names the net or the summary that holds such a value.
    pub fn check_finite(&mut self) -> Result<(), String> {
        let mut bad = None;
        self.each_value(|place, value| {
            if !value.is_finite() && bad.is_none() {
                bad = Some(format!("a value of {place} is not a finite number"));
            }
        });
        bad.map_or(Ok(()), Err)
    }

    /// Rounds every value to four decimals as a single-corner report does,
    /// except that one too large to scale is kept. The corners are those
    /// chosen before.
    pub fn round(&mut self) {
        self.each_value(|_, value| {
            *value = if (*value * 1e4).is_finite() {
                rounded(*value)
            } else {
                rounded_keeping_finite(*value)
            };
        });
    }

    fn each_value(&mut self, mut visit: impl FnMut(&str, &mut f64)) {
        let s = &mut self.summary;
        for value in [
            &mut s.worst_setup_slack_ps,
            &mut s.total_negative_setup_slack_ps,
            &mut s.worst_hold_slack_ps,
            &mut s.total_negative_hold_slack_ps,
            &mut s.reference_slack_ps,
        ]
        .into_iter()
        .flatten()
        {
            visit("the summary", value);
        }
        for net in &mut self.nets {
            let place = format!("net {:?}", net.net_name);
            for value in [
                &mut net.worst_setup_slack_ps,
                &mut net.worst_hold_slack_ps,
                &mut net.criticality,
                &mut net.cap_slack_ff,
                &mut net.total_load_ff,
                &mut net.max_cap_limit_ff,
                &mut net.slew_slack_ps,
                &mut net.worst_sink_slew_ps,
                &mut net.max_slew_limit_ps,
                &mut net.fanout_slack,
                &mut net.fanout_load,
                &mut net.max_fanout_limit,
            ]
            .into_iter()
            .flatten()
            {
                visit(&place, value);
            }
        }
        for violation in &mut self.violations {
            let place = format!("the violation at {:?}", violation.pin);
            visit(&place, &mut violation.limit);
            visit(&place, &mut violation.value);
            visit(&place, &mut violation.slack);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pnr_guidance::Summary;
    use crate::sta::ClockLimits;

    fn timing() -> TimingResult {
        TimingResult {
            case_conflicts: Vec::new(),
            paths: Vec::new(),
            untimed: Vec::new(),
            unchecked_gates: Vec::new(),
            annotations: Default::default(),
            unmatched: Vec::new(),
            slacks: Vec::new(),
            slews: Vec::new(),
            loads: Vec::new(),
            clock_limits: ClockLimits {
                checks: Vec::new(),
                unchecked: Vec::new(),
            },
        }
    }

    fn guidance(setup: f64) -> Guidance {
        Guidance {
            summary: Summary {
                worst_setup_slack_ps: None,
                total_negative_setup_slack_ps: None,
                worst_hold_slack_ps: None,
                total_negative_hold_slack_ps: None,
                electrical_violation_count: 0,
                net_count: 1,
                nets_truncated: false,
                reference_slack_ps: Some(10.0),
            },
            nets: vec![NetGuidance {
                net_name: "n".to_owned(),
                driver_pin: None,
                sink_count: 0,
                total_load_ff: 0.0,
                max_cap_limit_ff: None,
                cap_limit_source: None,
                cap_slack_ff: None,
                fanout_load: 0.0,
                max_fanout_limit: None,
                fanout_limit_source: None,
                fanout_slack: None,
                driver_slew_limit_ps: None,
                driver_slew_limit_source: None,
                worst_sink_slew_ps: None,
                max_slew_limit_ps: None,
                slew_limit_source: None,
                slew_slack_ps: None,
                worst_setup_slack_ps: Some(setup),
                worst_hold_slack_ps: None,
                criticality: None,
            }],
            violations: Vec::new(),
            cell_groups: Vec::new(),
            buffer_cells: Vec::new(),
        }
    }

    #[test]
    fn winners_are_chosen_before_rounding() {
        let timing = timing();
        for (first, second, winner) in [(1.000_000_01, 1.0, "b"), (1.0, 1.0, "a"), (0.0, -0.0, "a")]
        {
            let corner = |name, setup| CornerAnalysis {
                name,
                guidance: guidance(setup),
                timing: &timing,
            };
            let mut corners = [corner("b", second), corner("a", first)];
            let mut merged = MergedGuidanceReport::merge("d", &mut corners, 1.0);
            merged.round();
            assert_eq!(merged.nets[0].setup_corner.as_deref(), Some(winner));
        }
    }
}
