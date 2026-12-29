//! The JSON timing-guidance schema: what [`crate::pnr_guidance`] states
//! for a design, as a deterministic JSON document for a timing-driven
//! placement and routing flow.
//!
//! Field order is deterministic: every struct serializes its fields in
//! declaration order and every list is a `Vec`, so the same guidance always
//! produces the same JSON text. Times are picoseconds, capacitances
//! femtofarads and the drive resistance ps/fF. A value the analysis does not
//! state is `null`, never zero: an unconstrained net has no slack, and a pin
//! without a limit has none.

use crate::pnr_guidance::{CellDrive, Guidance, Limit, LimitSource, LimitViolation, NetGuidance};
use serde::{Deserialize, Serialize};

/// The timing guidance of one design.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuidanceReport {
    /// Name of the top-level module.
    pub design: String,
    /// The design as a whole.
    pub summary: SummaryReport,
    /// Each net bit, by name, or the most critical ones.
    pub nets: Vec<NetReport>,
    /// Each pin that breaks a drive limit, by pin and limit.
    pub violations: Vec<ViolationReport>,
    /// The cells that can stand in for one another; empty unless asked for.
    pub cell_groups: Vec<CellGroupReport>,
    /// Non-inverting buffer candidates for repeater insertion. Omitted
    /// when the list is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buffer_cells: Vec<CellDriveReport>,
}

/// The timing guidance for a design as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SummaryReport {
    /// The least setup slack over the endpoints in ps, or `null` where no
    /// endpoint has a setup path.
    pub worst_setup_slack_ps: Option<f64>,
    /// The sum of the negative setup slacks over the endpoints in ps, or
    /// `null` where no endpoint has a setup path.
    pub total_negative_setup_slack_ps: Option<f64>,
    /// The least hold slack over the endpoints in ps, or `null` where no
    /// endpoint has a hold path.
    pub worst_hold_slack_ps: Option<f64>,
    /// The sum of the negative hold slacks over the endpoints in ps, or
    /// `null` where no endpoint has a hold path.
    pub total_negative_hold_slack_ps: Option<f64>,
    /// Number of violating (terminal, limit) pairs.
    pub electrical_violation_count: usize,
    /// How many net bits the design has, those left out of `nets` included.
    pub net_count: usize,
    /// Whether `nets` leaves net bits out.
    pub nets_truncated: bool,
    /// `T_ref` in ps, the reference of the criticality, or `null`.
    pub reference_slack_ps: Option<f64>,
}

/// The timing guidance for one net bit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetReport {
    /// The Verilog spelling of the net bit.
    pub net_name: String,
    /// The port or `instance/pin` that drives it, or `null` for an undriven
    /// net.
    pub driver_pin: Option<String>,
    /// How many load terminals it has.
    pub sink_count: u32,
    /// The capacitance its driver sees in fF.
    pub total_load_ff: f64,
    /// The `max_capacitance` of its driver in fF, or `null`.
    pub max_cap_limit_ff: Option<f64>,
    /// The limit less the load in fF, or `null`.
    pub cap_slack_ff: Option<f64>,
    /// Source of the effective capacitance limit.
    pub cap_limit_source: Option<LimitSource>,
    /// Sum of Liberty fanout loads at the instance pins on the wire.
    pub fanout_load: Option<f64>,
    /// Effective driver fanout limit, in fanout loads.
    pub max_fanout_limit: Option<f64>,
    /// Source of the effective fanout limit.
    pub fanout_limit_source: Option<LimitSource>,
    /// Driver fanout limit less the sum of fanout loads.
    pub fanout_slack: Option<f64>,
    /// Effective transition limit on the driver in ps.
    pub driver_slew_limit_ps: Option<f64>,
    /// Source of the driver's transition limit.
    pub driver_slew_limit_source: Option<LimitSource>,
    /// Source of the smallest transition limit among sinks.
    pub slew_limit_source: Option<LimitSource>,
    /// The largest slew at its loads in ps, or `null`.
    pub worst_sink_slew_ps: Option<f64>,
    /// The smallest `max_transition` among its loads in ps, or `null`.
    pub max_slew_limit_ps: Option<f64>,
    /// The least over its loads of the limit less the slew, in ps, or
    /// `null`.
    pub slew_slack_ps: Option<f64>,
    /// The least setup slack over the timed paths through the net in ps, or
    /// `null`.
    pub worst_setup_slack_ps: Option<f64>,
    /// The least hold slack over the timed paths through the net in ps, or
    /// `null`.
    pub worst_hold_slack_ps: Option<f64>,
    /// The criticality of the net, within `[0, 1]`, or `null`.
    pub criticality: Option<f64>,
}

/// A pin that breaks a drive limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViolationReport {
    /// Port name or `instance/pin`.
    pub pin: String,
    /// The electrical rule that the terminal violates.
    pub kind: ViolationKind,
    /// Origin of the limit, absent in older reports.
    pub source: Option<LimitSource>,
    /// The limit in fF, ps or fanout loads.
    pub limit: f64,
    /// The measured value in the same units as the limit.
    pub value: f64,
    /// The limit less the value; negative.
    pub slack: f64,
}

/// Cells that can stand in for one another, from the weakest to the
/// strongest drive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellGroupReport {
    /// The cells of the group.
    pub cells: Vec<CellDriveReport>,
}

/// A sizing or buffer cell and its drive resistance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellDriveReport {
    /// The name of the cell.
    pub name: String,
    /// Its drive resistance in ps/fF, or `null` where no delay table of the
    /// cell is indexed by the load.
    pub drive_ps_per_ff: Option<f64>,
    /// The `cell_footprint` attribute of the cell, or `null`.
    pub footprint: Option<String>,
}

impl GuidanceReport {
    /// The report of the guidance `guidance` states for `design`.
    pub fn from_guidance(design: impl Into<String>, guidance: &Guidance) -> Self {
        Self {
            design: design.into(),
            summary: SummaryReport {
                worst_setup_slack_ps: guidance.summary.worst_setup_slack_ps,
                total_negative_setup_slack_ps: guidance.summary.total_negative_setup_slack_ps,
                worst_hold_slack_ps: guidance.summary.worst_hold_slack_ps,
                total_negative_hold_slack_ps: guidance.summary.total_negative_hold_slack_ps,
                electrical_violation_count: guidance.summary.electrical_violation_count,
                net_count: guidance.summary.net_count,
                nets_truncated: guidance.summary.nets_truncated,
                reference_slack_ps: guidance.summary.reference_slack_ps,
            },
            nets: guidance.nets.iter().map(net).collect(),
            violations: guidance.violations.iter().map(violation).collect(),
            cell_groups: guidance
                .cell_groups
                .iter()
                .map(|group| CellGroupReport {
                    cells: group.cells.iter().map(cell_drive).collect(),
                })
                .collect(),
            buffer_cells: guidance.buffer_cells.iter().map(cell_drive).collect(),
        }
    }

    /// Rounds every time, capacitance and drive resistance to the nearest
    /// 0.0001, as a timing report prints them, in place.
    pub fn round(&mut self) {
        self.round_values(|_, _| {});
    }

    /// Rounds the report and rejects any number that JSON would write as
    /// `null`, including a finite input that overflows during rounding.
    pub fn round_checked(&mut self) -> Result<(), String> {
        let mut invalid_field = None;
        self.round_values(|field, value| {
            if !value.is_finite() {
                invalid_field.get_or_insert(field);
            }
        });
        match invalid_field {
            Some(field) => Err(format!(
                "field {field:?} is not a finite number after rounding"
            )),
            None => Ok(()),
        }
    }

    fn round_values(&mut self, mut check: impl FnMut(&'static str, f64)) {
        let mut round = |field, value: &mut f64| {
            *value = rounded(*value);
            check(field, *value);
        };
        let s = &mut self.summary;
        for (field, value) in [
            ("worst_setup_slack_ps", s.worst_setup_slack_ps.as_mut()),
            (
                "total_negative_setup_slack_ps",
                s.total_negative_setup_slack_ps.as_mut(),
            ),
            ("worst_hold_slack_ps", s.worst_hold_slack_ps.as_mut()),
            (
                "total_negative_hold_slack_ps",
                s.total_negative_hold_slack_ps.as_mut(),
            ),
            ("reference_slack_ps", s.reference_slack_ps.as_mut()),
        ] {
            if let Some(value) = value {
                round(field, value);
            }
        }
        for net in &mut self.nets {
            round("total_load_ff", &mut net.total_load_ff);
            for (field, value) in [
                ("fanout_load", net.fanout_load.as_mut()),
                ("max_fanout_limit", net.max_fanout_limit.as_mut()),
                ("fanout_slack", net.fanout_slack.as_mut()),
                ("driver_slew_limit_ps", net.driver_slew_limit_ps.as_mut()),
                ("max_cap_limit_ff", net.max_cap_limit_ff.as_mut()),
                ("cap_slack_ff", net.cap_slack_ff.as_mut()),
                ("worst_sink_slew_ps", net.worst_sink_slew_ps.as_mut()),
                ("max_slew_limit_ps", net.max_slew_limit_ps.as_mut()),
                ("slew_slack_ps", net.slew_slack_ps.as_mut()),
                ("worst_setup_slack_ps", net.worst_setup_slack_ps.as_mut()),
                ("worst_hold_slack_ps", net.worst_hold_slack_ps.as_mut()),
                ("criticality", net.criticality.as_mut()),
            ] {
                if let Some(value) = value {
                    round(field, value);
                }
            }
        }
        for violation in &mut self.violations {
            round("limit", &mut violation.limit);
            round("value", &mut violation.value);
            round("slack", &mut violation.slack);
        }
        for drive in self
            .cell_groups
            .iter_mut()
            .flat_map(|group| &mut group.cells)
            .chain(&mut self.buffer_cells)
            .filter_map(|cell| cell.drive_ps_per_ff.as_mut())
        {
            round("drive_ps_per_ff", drive);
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

fn cell_drive(cell: &CellDrive) -> CellDriveReport {
    CellDriveReport {
        name: cell.name.clone(),
        drive_ps_per_ff: cell.drive_ps_per_ff,
        footprint: cell.footprint.clone(),
    }
}

fn net(net: &NetGuidance) -> NetReport {
    NetReport {
        net_name: net.net_name.clone(),
        driver_pin: net.driver_pin.clone(),
        sink_count: net.sink_count,
        total_load_ff: net.total_load_ff,
        max_cap_limit_ff: net.max_cap_limit_ff,
        cap_slack_ff: net.cap_slack_ff,
        cap_limit_source: net.cap_limit_source,
        fanout_load: Some(net.fanout_load),
        max_fanout_limit: net.max_fanout_limit,
        fanout_limit_source: net.fanout_limit_source,
        fanout_slack: net.fanout_slack,
        driver_slew_limit_ps: net.driver_slew_limit_ps,
        driver_slew_limit_source: net.driver_slew_limit_source,
        slew_limit_source: net.slew_limit_source,
        worst_sink_slew_ps: net.worst_sink_slew_ps,
        max_slew_limit_ps: net.max_slew_limit_ps,
        slew_slack_ps: net.slew_slack_ps,
        worst_setup_slack_ps: net.worst_setup_slack_ps,
        worst_hold_slack_ps: net.worst_hold_slack_ps,
        criticality: net.criticality,
    }
}

fn violation(violation: &LimitViolation) -> ViolationReport {
    ViolationReport {
        pin: violation.pin.clone(),
        kind: violation.kind.into(),
        source: Some(violation.source),
        limit: violation.limit,
        value: violation.value,
        slack: violation.slack,
    }
}

/// `value` to the nearest 0.0001; a rounded zero is `0.0`, never `-0.0`.
pub fn rounded(value: f64) -> f64 {
    let rounded = (value * 1e4).round() / 1e4;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// An electrical limit, as the JSON names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationKind {
    /// `max_capacitance`: the capacitance a pin may drive, in fF.
    #[serde(alias = "maxcapacitance")]
    MaxCapacitance,
    /// `max_transition`: the largest slew at a pin, in ps.
    #[serde(alias = "maxtransition")]
    MaxTransition,
    /// Maximum sum of fanout loads driven.
    MaxFanout,
}

impl From<Limit> for ViolationKind {
    fn from(limit: Limit) -> Self {
        match limit {
            Limit::MaxCapacitance => Self::MaxCapacitance,
            Limit::MaxTransition => Self::MaxTransition,
            Limit::MaxFanout => Self::MaxFanout,
        }
    }
}
