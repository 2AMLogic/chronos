//! The JSON timing-diagnostics schema: what [`chronos::diagnostics`] states
//! for a design, as a deterministic JSON document. The fields are documented
//! in `docs/timing-diagnostics.md`.
//!
//! Field order is the declaration order and every list is a `Vec`, so the
//! same diagnostics always produce the same JSON text. Times are picoseconds
//! and capacitances femtofarads. A field that does not apply is left out.

use chronos::diagnostics as engine;
use serde::{Deserialize, Serialize};

use crate::report::{BorrowReport, PathReference, Transition};

/// The version of the schema. It changes when a field is removed, renamed or
/// takes another meaning.
pub const SCHEMA_VERSION: u32 = 1;

/// The diagnostics of one design at one corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticsReport {
    pub schema_version: u32,
    pub design: String,
    pub bin_edges_ps: Vec<f64>,
    pub setup: AnalysisReport,
    pub hold: AnalysisReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub constrained_endpoints: usize,
    pub unconstrained_endpoints: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_slack_ps: Option<f64>,
    pub total_negative_slack_ps: f64,
    pub failing_endpoints: usize,
    pub histogram: Vec<usize>,
    pub worst_paths: Vec<BreakdownReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BreakdownReport {
    pub endpoint: String,
    pub startpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<String>,
    pub slack_ps: f64,
    pub arrival_ps: f64,
    pub required_ps: f64,
    pub start_arrival_ps: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_reference: Option<PathReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_clock_latency_ps: Option<f64>,
    pub stages: Vec<StageReport>,
    pub capture: CaptureReport,
    pub margins: MarginsReport,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub borrows: Vec<BorrowReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureReport {
    pub time_ps: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<PathReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_latency_ps: Option<f64>,
    pub stages: Vec<StageReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarginsReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_delay_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertainty_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconvergence_credit_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CheckReport {
    pub kind: CheckKind,
    pub delay_ps: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Setup,
    Hold,
    Recovery,
    Removal,
    OutputDelay,
    GatingSetup,
    GatingHold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StageKind {
    Clock,
    Data,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageReport {
    pub kind: StageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_edge: Option<Transition>,
    pub pin: String,
    pub edge: Transition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_delay_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latch_wait_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_delay_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_latency_ps: Option<f64>,
    pub arrival_ps: f64,
    pub slew_ps: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_slew_ps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_ff: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fanout: Option<u32>,
}

impl DiagnosticsReport {
    /// The report of `diagnostics` for the design named `design`.
    pub fn new(design: impl Into<String>, diagnostics: &engine::Diagnostics) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            design: design.into(),
            bin_edges_ps: diagnostics.bin_edges_ps.clone(),
            setup: analysis(&diagnostics.setup),
            hold: analysis(&diagnostics.hold),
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

fn analysis(analysis: &engine::AnalysisDiagnostics) -> AnalysisReport {
    let summary = &analysis.summary;
    AnalysisReport {
        constrained_endpoints: summary.constrained,
        unconstrained_endpoints: summary.unconstrained,
        worst_slack_ps: summary.worst_slack_ps,
        total_negative_slack_ps: summary.total_negative_slack_ps,
        failing_endpoints: summary.failing,
        histogram: summary.histogram.clone(),
        worst_paths: analysis.worst_paths.iter().map(breakdown).collect(),
    }
}

fn breakdown(path: &engine::PathBreakdown) -> BreakdownReport {
    BreakdownReport {
        endpoint: path.endpoint.clone(),
        startpoint: path.startpoint.clone(),
        clock: path.clock.clone(),
        slack_ps: path.slack_ps,
        arrival_ps: path.arrival_ps,
        required_ps: path.required_ps,
        start_arrival_ps: path.start_arrival_ps,
        launch_reference: path.launch_reference.map(Into::into),
        launch_clock_latency_ps: path.launch_clock_latency_ps,
        stages: path.stages.iter().map(stage).collect(),
        capture: CaptureReport {
            time_ps: path.capture.time_ps,
            reference: path.capture.reference.map(Into::into),
            clock_latency_ps: path.capture.clock_latency_ps,
            stages: path.capture.stages.iter().map(stage).collect(),
        },
        margins: MarginsReport {
            path_delay_ps: path.margins.path_delay_ps,
            uncertainty_ps: path.margins.uncertainty_ps,
            reconvergence_credit_ps: path.margins.reconvergence_credit_ps,
            check: path.margins.check.map(|(kind, delay_ps)| CheckReport {
                kind: match kind {
                    engine::CheckKind::Setup => CheckKind::Setup,
                    engine::CheckKind::Hold => CheckKind::Hold,
                    engine::CheckKind::Recovery => CheckKind::Recovery,
                    engine::CheckKind::Removal => CheckKind::Removal,
                    engine::CheckKind::OutputDelay => CheckKind::OutputDelay,
                    engine::CheckKind::GatingSetup => CheckKind::GatingSetup,
                    engine::CheckKind::GatingHold => CheckKind::GatingHold,
                },
                delay_ps,
            }),
        },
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

fn stage(stage: &engine::Stage) -> StageReport {
    let edge = |edge| match edge {
        chronos::sta::Transition::Rise => Transition::Rise,
        chronos::sta::Transition::Fall => Transition::Fall,
    };
    StageReport {
        kind: match stage.kind {
            engine::StageKind::Clock => StageKind::Clock,
            engine::StageKind::Data => StageKind::Data,
        },
        cell: stage.cell.clone(),
        from_pin: stage.arc.as_ref().map(|arc| arc.from_pin.clone()),
        from_edge: stage.arc.as_ref().map(|arc| edge(arc.from_edge)),
        pin: stage.pin.clone(),
        edge: edge(stage.edge),
        cell_delay_ps: stage.cell_delay_ps,
        latch_wait_ps: stage.latch_wait_ps,
        load_pin: stage.load_pin.clone(),
        wire_delay_ps: stage.wire_delay_ps,
        clock_latency_ps: stage.clock_latency_ps,
        arrival_ps: stage.arrival_ps,
        slew_ps: stage.slew_ps,
        load_slew_ps: stage.load_slew_ps,
        load_ff: stage.load_ff,
        fanout: stage.fanout,
    }
}
