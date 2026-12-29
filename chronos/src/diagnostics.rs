//! Timing diagnostics: how the slacks of a design are spread, and where the
//! time of its worst paths goes.
//!
//! [`diagnostics`] reads a [`TimingResult`] and the [`Netlist`] it was
//! computed from. It states, separately for setup ([`Analysis::Max`]) and
//! hold ([`Analysis::Min`]), a [`SlackSummary`] and a [`PathBreakdown`] of
//! each of the worst endpoints. Times are in ps and capacitances in fF.
//!
//! # Endpoints
//!
//! An *endpoint* is a pin with a timing check, or an output or bidirectional
//! port. Under one analysis it is *constrained* when the result has a path to
//! it, and *unconstrained* otherwise ([`TimingResult::untimed`]). The two
//! counts add up to the number of endpoints. Unconstrained therefore covers:
//!
//! * an output with no output delay that no path delay bound times;
//! * a checked pin that no timed path reaches, such as the data pin of a
//!   register tied to a constant;
//! * an endpoint whose every path a `set_false_path` removes;
//! * an endpoint with nothing to check under that analysis, such as a pin
//!   with a setup check alone, under hold.
//!
//! An unconstrained endpoint has no slack: it is in no bin, and does not
//! enter the worst or the total negative slack.
//!
//! # Histogram
//!
//! For edges `e0 < e1 < … < ek` there are `k + 2` bins, in this order:
//! `(-inf, e0)`, `[e0, e1)`, …, `[e(k-1), ek)`, `[ek, +inf)`. A slack equal
//! to an edge is in the bin that *starts* at that edge. Comparisons are exact,
//! with no tolerance. The counts add up to the number of constrained
//! endpoints. With an edge at zero, the bins below it hold exactly the
//! failing endpoints.
//!
//! # Breakdown
//!
//! A [`Stage`] is a cell arc and the wire its output drives. The first stage
//! of a path from a port has the wire alone. For every breakdown, within
//! [`SUM_TOLERANCE_PS`]:
//!
//! * `arrival = start_arrival + Σ (cell_delay + wire_delay + clock_latency +
//!   latch_wait)` over the stages;
//! * where [`PathBreakdown::launch_reference`] is stated, `start_arrival` is
//!   the sum of its edge, latency and input delay;
//! * `capture.time = edge + latency + input_delay` of the capture reference,
//!   plus the same sum over the capture stages, or zero without a reference;
//! * `required = capture.time +` the [`Margins`];
//! * `slack = required - arrival` for setup, `arrival - required` for hold.
//!
//! A stage does not state what does not apply to it: a port has no cell, arc
//! or cell delay, and a last pin that drives no further point of the path
//! has no wire delay.

use std::collections::BTreeMap;
use std::fmt;

use crate::netlist::Netlist;
use crate::sta::{
    Adjustment, Analysis, CheckKind as StaCheck, LatchBorrow, Path, PathPoint, PathReference,
    PointSource, TimingResult, Transition,
};

/// The most bin edges [`DiagnosticsOptions::bin_edges_ps`] takes: one fewer
/// than the bins they make.
pub const MAX_BIN_EDGES: usize = 1000;

/// The most paths per analysis [`DiagnosticsOptions::worst_paths`] takes.
pub const MAX_WORST_PATHS: usize = 1000;

/// How closely the parts of a breakdown add up to its totals, in ps.
pub const SUM_TOLERANCE_PS: f64 = 1e-6;

/// What [`diagnostics`] is to state.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticsOptions {
    /// The bin edges of the histograms in ps: at least one and at most
    /// [`MAX_BIN_EDGES`], finite and strictly increasing.
    pub bin_edges_ps: Vec<f64>,
    /// How many of the worst endpoints of each analysis to break down, at
    /// most [`MAX_WORST_PATHS`].
    pub worst_paths: usize,
}

/// Why [`diagnostics`] refused its options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticsError {
    /// [`DiagnosticsOptions::bin_edges_ps`] is empty.
    NoBinEdges,
    /// More than [`MAX_BIN_EDGES`] edges.
    TooManyBinEdges {
        /// How many were given.
        count: usize,
    },
    /// An edge is NaN or infinite.
    BinEdgeNotFinite {
        /// Its position, from zero.
        index: usize,
    },
    /// An edge is not greater than the one before it.
    BinEdgesNotIncreasing {
        /// Its position, from zero.
        index: usize,
    },
    /// More than [`MAX_WORST_PATHS`] paths were asked for.
    TooManyPaths {
        /// How many.
        count: usize,
    },
}

impl fmt::Display for DiagnosticsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBinEdges => f.write_str("a histogram needs at least one bin edge"),
            Self::TooManyBinEdges { count } => {
                write!(f, "{count} bin edges, more than {MAX_BIN_EDGES}")
            }
            Self::BinEdgeNotFinite { index } => write!(f, "bin edge {index} is not finite"),
            Self::BinEdgesNotIncreasing { index } => {
                write!(f, "bin edge {index} is not greater than the one before it")
            }
            Self::TooManyPaths { count } => {
                write!(f, "{count} worst paths, more than {MAX_WORST_PATHS}")
            }
        }
    }
}

impl std::error::Error for DiagnosticsError {}

/// The diagnostics of one analyzed design.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostics {
    /// The bin edges of both histograms.
    pub bin_edges_ps: Vec<f64>,
    /// Setup, [`Analysis::Max`].
    pub setup: AnalysisDiagnostics,
    /// Hold, [`Analysis::Min`].
    pub hold: AnalysisDiagnostics,
}

/// The diagnostics of one analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisDiagnostics {
    /// The slacks of all endpoints.
    pub summary: SlackSummary,
    /// The worst endpoints, by slack and then by endpoint name.
    pub worst_paths: Vec<PathBreakdown>,
}

/// The slacks of the endpoints under one analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct SlackSummary {
    /// Endpoints with a path.
    pub constrained: usize,
    /// Endpoints without one.
    pub unconstrained: usize,
    /// The least slack, positive or negative; `None` without a path.
    pub worst_slack_ps: Option<f64>,
    /// The sum of the negative slacks; zero where none is negative.
    pub total_negative_slack_ps: f64,
    /// Endpoints with a slack below zero.
    pub failing: usize,
    /// The count of each bin, one more than there are edges.
    pub histogram: Vec<usize>,
}

/// Where the time of one path goes. The [module documentation](self) states
/// how the parts add up.
#[derive(Debug, Clone, PartialEq)]
pub struct PathBreakdown {
    /// The endpoint.
    pub endpoint: String,
    /// The port or launching instance.
    pub startpoint: String,
    /// The capture clock; `None` for a path bounded without one.
    pub clock: Option<String>,
    /// The slack.
    pub slack_ps: f64,
    /// The data arrival time.
    pub arrival_ps: f64,
    /// The required time.
    pub required_ps: f64,
    /// The arrival at the first pin of the path.
    pub start_arrival_ps: f64,
    /// Clock edge, source latency and input delay before the first pin;
    /// `None` where the trace starts inside the design.
    pub launch_reference: Option<PathReference>,
    /// The whole latency of the launch clock, source and network, from its
    /// edge to the launching clock pin (or to the reference of an input
    /// delay). `None` without a launch reference.
    pub launch_clock_latency_ps: Option<f64>,
    /// The stages from the startpoint to the endpoint.
    pub stages: Vec<Stage>,
    /// The capture side.
    pub capture: Capture,
    /// What turns the capture time into the required time.
    pub margins: Margins,
    /// What the path borrows from latches.
    pub borrows: Vec<LatchBorrow>,
}

/// The capture side of a path.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    /// The capture time, before the margins.
    pub time_ps: f64,
    /// Clock edge and source latency (or, for an output, the reference of its
    /// delay); `None` without a capture clock. The edge of a bounded path
    /// does not include its bound, which is in [`Margins::path_delay_ps`].
    pub reference: Option<PathReference>,
    /// The whole latency of the capture clock, source and network. `None`
    /// without a reference.
    pub clock_latency_ps: Option<f64>,
    /// The stages of the capture clock network; empty at an output.
    pub stages: Vec<Stage>,
}

/// The terms of the required time, each as it is added to the capture time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Margins {
    /// The `set_max_delay` or `set_min_delay` bound.
    pub path_delay_ps: Option<f64>,
    /// Clock uncertainty.
    pub uncertainty_ps: Option<f64>,
    /// Clock reconvergence pessimism given back.
    pub reconvergence_credit_ps: Option<f64>,
    /// The check's own margin, or the output delay.
    pub check: Option<(CheckKind, f64)>,
}

/// Which margin ends a required time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// Library setup time.
    Setup,
    /// Library hold time.
    Hold,
    /// Library recovery time.
    Recovery,
    /// Library removal time.
    Removal,
    /// External output delay.
    OutputDelay,
    /// Setup margin of a clock gate's enable.
    GatingSetup,
    /// Hold margin of a clock gate's enable.
    GatingHold,
}

/// Which clock or data part of the path a stage is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageKind {
    /// A clock network ahead of the launch or the capture pin.
    Clock,
    /// From the launching arc, or the input port, on.
    Data,
}

/// A cell arc and the wire its output drives.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    /// Clock network or data.
    pub kind: StageKind,
    /// The cell of the arc; `None` for a stage without one.
    pub cell: Option<String>,
    /// The arc; `None` for a stage without one.
    pub arc: Option<StageArc>,
    /// The pin that drives: the output of the arc, or the port or pin the
    /// trace starts at.
    pub pin: String,
    /// The edge there.
    pub edge: Transition,
    /// The delay of the cell arc.
    pub cell_delay_ps: Option<f64>,
    /// The time data waited at a latch for its opening edge, apart from the
    /// delay of the arc; `None` where it did not wait.
    pub latch_wait_ps: Option<f64>,
    /// The pin the wire reaches next on this path.
    pub load_pin: Option<String>,
    /// The delay of the wire; zero for a net without parasitics.
    pub wire_delay_ps: Option<f64>,
    /// Ideal clock network latency paid in this stage, part of neither delay.
    pub clock_latency_ps: Option<f64>,
    /// The arrival at the end of the stage.
    pub arrival_ps: f64,
    /// The slew at [`pin`](Self::pin).
    pub slew_ps: f64,
    /// The slew at [`load_pin`](Self::load_pin).
    pub load_slew_ps: Option<f64>,
    /// The capacitance of the net the pin drives.
    pub load_ff: Option<f64>,
    /// The number of loads of that net.
    pub fanout: Option<u32>,
}

/// A delay arc of a cell, from an input edge to the edge of its stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageArc {
    /// The pin the arc starts at.
    pub from_pin: String,
    /// The edge there.
    pub from_edge: Transition,
}

/// The diagnostics of `result`, which must be an analysis of `netlist`.
///
/// # Errors
///
/// Returns a [`DiagnosticsError`] for bin edges or a path count outside what
/// [`DiagnosticsOptions`] states.
pub fn diagnostics(
    netlist: &Netlist<'_>,
    result: &TimingResult,
    options: &DiagnosticsOptions,
) -> Result<Diagnostics, DiagnosticsError> {
    let edges = &options.bin_edges_ps;
    if edges.is_empty() {
        return Err(DiagnosticsError::NoBinEdges);
    }
    if edges.len() > MAX_BIN_EDGES {
        return Err(DiagnosticsError::TooManyBinEdges { count: edges.len() });
    }
    if let Some(index) = edges.iter().position(|edge| !edge.is_finite()) {
        return Err(DiagnosticsError::BinEdgeNotFinite { index });
    }
    if let Some(index) = edges.windows(2).position(|pair| pair[0] >= pair[1]) {
        return Err(DiagnosticsError::BinEdgesNotIncreasing { index: index + 1 });
    }
    if options.worst_paths > MAX_WORST_PATHS {
        return Err(DiagnosticsError::TooManyPaths {
            count: options.worst_paths,
        });
    }
    let cells: BTreeMap<&str, &str> = netlist
        .instances
        .iter()
        .map(|instance| (instance.name.as_str(), instance.cell.name.as_str()))
        .collect();
    let analysis = |analysis| {
        let mut paths: Vec<&Path> = result
            .paths
            .iter()
            .filter(|path| path.analysis == analysis)
            .collect();
        paths.sort_by(|a, b| {
            // Adding zero makes `-0.0` tie with `0.0`.
            (a.slack + 0.0)
                .total_cmp(&(b.slack + 0.0))
                .then_with(|| a.endpoint.cmp(&b.endpoint))
        });
        let mut histogram = vec![0; edges.len() + 1];
        for path in &paths {
            histogram[edges.partition_point(|&edge| edge <= path.slack)] += 1;
        }
        let negative = || paths.iter().map(|p| p.slack).filter(|&slack| slack < 0.0);
        AnalysisDiagnostics {
            summary: SlackSummary {
                constrained: paths.len(),
                unconstrained: result
                    .untimed
                    .iter()
                    .filter(|endpoint| endpoint.analysis == analysis)
                    .count(),
                worst_slack_ps: paths.first().map(|path| path.slack),
                total_negative_slack_ps: negative().fold(0.0, |sum, slack| sum + slack),
                failing: negative().count(),
                histogram,
            },
            worst_paths: paths
                .iter()
                .take(options.worst_paths)
                .map(|path| breakdown(path, &cells))
                .collect(),
        }
    };
    Ok(Diagnostics {
        bin_edges_ps: edges.clone(),
        setup: analysis(Analysis::Max),
        hold: analysis(Analysis::Min),
    })
}

fn breakdown(path: &Path, cells: &BTreeMap<&str, &str>) -> PathBreakdown {
    let mut margins = Margins::default();
    for &adjustment in &path.adjustments {
        let signed = adjustment.signed();
        let check = |kind| Some((kind, signed));
        match adjustment {
            Adjustment::MaxDelay(_) | Adjustment::MinDelay(_) => {
                margins.path_delay_ps = Some(signed);
            }
            Adjustment::SetupUncertainty(_) | Adjustment::HoldUncertainty(_) => {
                margins.uncertainty_ps = Some(signed);
            }
            Adjustment::SetupReconvergence(_) | Adjustment::HoldReconvergence(_) => {
                margins.reconvergence_credit_ps = Some(signed);
            }
            Adjustment::Setup(_) if path.check == Some(StaCheck::GatingSetup) => {
                margins.check = check(CheckKind::GatingSetup)
            }
            Adjustment::Hold(_) if path.check == Some(StaCheck::GatingHold) => {
                margins.check = check(CheckKind::GatingHold)
            }
            Adjustment::Setup(_) | Adjustment::NonSeqSetup(_) => {
                margins.check = check(CheckKind::Setup)
            }
            Adjustment::Hold(_) | Adjustment::NonSeqHold(_) => {
                margins.check = check(CheckKind::Hold)
            }
            Adjustment::GatingSetup(_) => margins.check = check(CheckKind::GatingSetup),
            Adjustment::GatingHold(_) => margins.check = check(CheckKind::GatingHold),
            Adjustment::Recovery(_) => margins.check = check(CheckKind::Recovery),
            Adjustment::Removal(_) => margins.check = check(CheckKind::Removal),
            Adjustment::OutputDelay(_) => margins.check = check(CheckKind::OutputDelay),
        }
    }

    // The clock network of a register launch is everything ahead of the
    // last arc a clock launches data through.
    let launch_arc = path.points.iter().rposition(|point| {
        point.source
            == PointSource::Arc {
                clock_to_output: true,
            }
    });
    let data_from = launch_arc.map_or(0, |arc| arc - 1);
    // The wire into the launching clock pin ends the last clock stage, and
    // that pin is the input of the first data stage.
    let launch_stages = stages(&path.points[..=data_from], StageKind::Clock, cells);
    let clock_network: f64 = launch_stages.iter().map(Stage::total).sum();
    let launch_reference = path.launch_reference;
    let launch_clock_latency_ps = launch_reference.map(|r| r.latency + clock_network);
    let mut all = launch_stages;
    all.extend(stages(&path.points[data_from..], StageKind::Data, cells));

    let capture_stages = stages(&path.capture_points, StageKind::Clock, cells);
    let mut reference = path.capture_reference;
    // The reference of a bounded path is shifted to start at the bound, which
    // the margins state.
    if let Some(reference) = &mut reference {
        let bound = path.adjustments.iter().find_map(|a| match a {
            Adjustment::MaxDelay(bound) | Adjustment::MinDelay(bound) => Some(*bound),
            _ => None,
        });
        reference.edge -= bound.unwrap_or(0.0);
    }
    let capture_latency =
        reference.map(|r| r.latency + capture_stages.iter().map(Stage::total).sum::<f64>());

    PathBreakdown {
        endpoint: path.endpoint.clone(),
        startpoint: path.startpoint.clone(),
        clock: Some(path.clock.clone()).filter(|clock| !clock.is_empty()),
        slack_ps: path.slack,
        arrival_ps: path.arrival,
        required_ps: path.required,
        start_arrival_ps: path.points.first().map_or(0.0, |point| point.arrival),
        launch_reference,
        launch_clock_latency_ps,
        stages: all,
        capture: Capture {
            time_ps: path.capture,
            reference,
            clock_latency_ps: capture_latency,
            stages: capture_stages,
        },
        margins,
        borrows: path.borrows.clone(),
    }
}

impl Stage {
    /// What the stage adds to the arrival.
    pub fn total(&self) -> f64 {
        [
            self.cell_delay_ps,
            self.latch_wait_ps,
            self.wire_delay_ps,
            self.clock_latency_ps,
        ]
        .into_iter()
        .flatten()
        .sum()
    }
}

/// The stages of `points`, a stretch of a trace. The first point gives a
/// stage of its own only when a wire leaves it: ahead of an arc it is the
/// input of that arc.
fn stages(points: &[PathPoint], kind: StageKind, cells: &BTreeMap<&str, &str>) -> Vec<Stage> {
    let mut stages = Vec::new();
    for (at, point) in points.iter().enumerate() {
        let wire = points
            .get(at + 1)
            .filter(|next| next.source == PointSource::Wire);
        let previous = at.checked_sub(1).map(|before| &points[before]);
        let arc = match point.source {
            PointSource::Arc { .. } => previous,
            // A wire's receiver is the end of the stage that drives it.
            PointSource::Wire => continue,
            PointSource::Start if wire.is_none() => continue,
            PointSource::Start => None,
        };
        let present = |value: f64| Some(value).filter(|&value| value != 0.0);
        let latency = point.clock_latency + wire.map_or(0.0, |next| next.clock_latency);
        stages.push(Stage {
            kind,
            cell: arc.and_then(|_| {
                let (instance, _) = point.pin.rsplit_once('/')?;
                cells.get(instance).map(|&cell| cell.to_owned())
            }),
            arc: arc.map(|from| StageArc {
                from_pin: from.pin.clone(),
                from_edge: from.transition,
            }),
            pin: point.pin.clone(),
            edge: point.transition,
            cell_delay_ps: arc.map(|_| point.delay - point.clock_latency - point.latch_wait),
            latch_wait_ps: present(point.latch_wait),
            load_pin: wire.map(|next| next.pin.clone()),
            wire_delay_ps: wire.map(|next| next.delay - next.clock_latency),
            clock_latency_ps: present(latency),
            arrival_ps: wire.unwrap_or(point).arrival,
            slew_ps: point.slew,
            load_slew_ps: wire.map(|next| next.slew),
            load_ff: point.cap,
            fanout: point.fanout,
        });
    }
    stages
}
