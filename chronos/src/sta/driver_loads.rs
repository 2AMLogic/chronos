//! What one driver sees of its net: the numbers behind the load a wire model
//! reads the driver's tables at, for diagnosis ([`driver_loads`]).

use super::{
    allow_missing_table, carries, ceff, generated, AnalysisOptions, Analyzer, EdgeKind, GateTable,
    StaError, TimingConstraints, Transition, EDGES,
};
use crate::graph::{build_with_case, GraphOptions};
use crate::netlist::Netlist;
use crate::spef::{PiModel, Spef};

/// The effective loads of a driver and the source they are solved behind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveLoad {
    /// The load in fF the delay table is read at.
    pub delay_ff: f64,
    /// The load in fF the transition table is read at. It can exceed the
    /// capacitance of the net.
    pub slew_ff: f64,
    /// The driver resistance in kΩ, from the slope of the delay table at
    /// [`delay_ff`](Self::delay_ff).
    pub rd_kohm: f64,
    /// How long the ramp of the source takes in ps; zero for a step.
    pub ramp_ps: f64,
    /// When the fitted source starts in ps, counted from the 50 % crossing
    /// at the input of the arc. The step of
    /// [`WireModel::EffectiveCapacitance`](super::WireModel::EffectiveCapacitance)
    /// is not placed in time, and states zero.
    pub start_ps: f64,
}

impl From<ceff::Fit> for EffectiveLoad {
    fn from(fit: ceff::Fit) -> Self {
        Self {
            delay_ff: fit.loads.delay_ff,
            slew_ff: fit.loads.slew_ff,
            rd_kohm: fit.source.rd_kohm,
            ramp_ps: fit.source.ramp_ps,
            start_ps: fit.source.start_ps,
        }
    }
}

/// Why a driver behind a resistive net is read at its total capacitance
/// under a wire model that solves for an effective one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadFallback {
    /// The driver resistance is not a positive finite number.
    Resistance,
    /// The response of the driver and its net has no finite crossing or
    /// transition, or a tabulated value is unusable.
    Response,
    /// The effect of the load on the ramp is too small to resolve.
    UnresolvedLoad,
    /// The loads did not settle within the rounds of the solver.
    NoConvergence,
    /// The transition table gives a negative or non-finite slew at the
    /// effective load.
    Transition,
}

impl From<ceff::SolveError> for LoadFallback {
    fn from(error: ceff::SolveError) -> Self {
        match error {
            ceff::SolveError::Resistance => Self::Resistance,
            ceff::SolveError::Response => Self::Response,
            ceff::SolveError::UnresolvedLoad => Self::UnresolvedLoad,
            ceff::SolveError::NoConvergence => Self::NoConvergence,
        }
    }
}

/// Which load a driver's tables are read at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DriverLoad {
    /// The total capacitance, with nothing to solve: the net is a lump, or
    /// the wire model reads every driver there.
    Total,
    /// The effective loads of a solve that converged.
    Effective(EffectiveLoad),
    /// The total capacitance, because the solve gave no usable load.
    Fallback(LoadFallback),
}

/// The two neighbouring axis points a table is interpolated between, or
/// extrapolated from when the value read lies outside them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableSegment {
    /// The lower point.
    pub low: f64,
    /// The upper point.
    pub high: f64,
}

/// One timing arc of a driver, read under a wire model.
#[derive(Debug, Clone, PartialEq)]
pub struct DriverTiming {
    /// The capacitance in fF of the net, wires and pins.
    pub total_ff: f64,
    /// The pi model of the net; `None` when the wire model forms none or the
    /// net has no parasitics.
    pub pi: Option<PiModel>,
    /// The load the tables are read at.
    pub load: DriverLoad,
    /// The load segment in fF the delay table is read on, if its tables have
    /// a load axis.
    pub delay_segment: Option<TableSegment>,
    /// The same for the transition table.
    pub slew_segment: Option<TableSegment>,
    /// The delay of the arc in ps.
    pub delay: f64,
    /// The transition at the driver in ps.
    pub slew: f64,
}

/// A cell arc as the analysis times it.
pub(super) struct ArcTiming {
    pub(super) delay: f64,
    pub(super) slew: f64,
    pub(super) load: DriverLoad,
}

/// The load segment `table` is read on at `load`.
fn segment(table: GateTable<'_>, load: f64) -> Option<TableSegment> {
    let axis = table.load_axis()?;
    let (i, _) = crate::nldm::bracket(axis, load);
    Some(TableSegment {
        low: axis[i],
        high: axis[i + 1],
    })
}

/// Reads the cell arcs from the pin `from` to the pin `to`, both spelled
/// `instance/pin`, for the output edge `edge` and a transition of
/// `input_slew` ps at `from`, and states the load behind each reading. The
/// delay and the slew are those [`analyze_with_options`](super::analyze_with_options)
/// gives the arc at that transition, without a timing derate. There is one
/// entry per timing group that gives the edge, and none when no such arc is
/// timed. No arrivals are propagated.
///
/// # Errors
///
/// Returns the errors of [`analyze_with_options`](super::analyze_with_options)
/// that come from the graph, the constraints, the parasitics and the tables
/// of the arc.
#[allow(clippy::too_many_arguments)]
pub fn driver_loads(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: Option<&Spef>,
    options: &AnalysisOptions,
    from: &str,
    to: &str,
    edge: Transition,
    input_slew: f64,
) -> Result<Vec<DriverTiming>, StaError> {
    let graph = build_with_case(
        netlist,
        &GraphOptions {
            clear_preset_arcs: options.clear_preset_arcs,
        },
        &constraints.disabled,
        &constraints.case_values,
    )?;
    let constraints = generated::resolve(netlist, &graph, constraints, spef, options)?;
    let mut analyzer = Analyzer::new(netlist, &graph, &constraints, spef, options)?;
    analyzer.check_numbers()?;
    analyzer.annotate_nets()?;
    let name = |v: crate::graph::VertexId| netlist.report_name(graph.vertices[v.0].terminal);
    let mut timings = Vec::new();
    for arc_edge in &graph.edges {
        let EdgeKind::Arc { arc, .. } = &arc_edge.kind else {
            continue;
        };
        if !EDGES
            .into_iter()
            .any(|input| carries(arc_edge, input, edge))
            || name(arc_edge.to) != to
            || name(arc_edge.from) != from
        {
            continue;
        }
        let v = arc_edge.to;
        let table =
            |transition| allow_missing_table(analyzer.table(v, arc, edge, transition, input_slew));
        // A timing group may state the tables of one output edge alone.
        let (Some(delay), Some(transition)) = (table(false)?, table(true)?) else {
            continue;
        };
        let timing = analyzer.arc_timing(v, arc, delay, transition, edge)?;
        let total_ff = analyzer.load(v, edge);
        let (delay_ff, slew_ff) = match timing.load {
            DriverLoad::Effective(load) => (load.delay_ff, load.slew_ff),
            DriverLoad::Total | DriverLoad::Fallback(_) => (total_ff, total_ff),
        };
        timings.push(DriverTiming {
            total_ff,
            pi: analyzer.driver_pi(v, edge).copied(),
            load: timing.load,
            delay_segment: segment(delay, delay_ff),
            slew_segment: segment(transition, slew_ff),
            delay: timing.delay,
            slew: timing.slew,
        });
    }
    Ok(timings)
}
