//! Multi-corner timing analysis: [`analyze_corners`], which times one
//! netlist under one set of constraints at each of several corners over one
//! timing topology.
//!
//! A corner is a Liberty library, with optionally the extracted parasitics
//! of another RC extraction and the options of its analysis
//! ([`Corner`]). The timing graph is built and levelized once, from the
//! library of the first corner, and shared with every other corner through
//! [`CornerGraph::rebind`]: the cells of each library must agree
//! with the first on the pins and the arcs that give the graph its shape,
//! and may differ in every table, every capacitance and the order of their
//! declarations. A library that disagrees is a [`CornerError::Topology`]
//! naming the corner and the cell.
//!
//! Each corner is then analyzed exactly as
//! [`analyze_with_options`](super::analyze_with_options) analyzes it, and
//! its [`TimingResult`] is the same. Beside the results the analysis states
//! a merged view ([`MergedView`]): for every endpoint, kind of check and
//! analysis that any corner times, the least slack over the corners and the
//! name of the corner that gives it. A setup, a hold, a recovery and a
//! removal check at one endpoint are kept apart, and an output states its
//! early and its late path apart; the corners are reduced over the timed
//! paths of each, their edges and clocks alike.
//!
//! The derates of the constraints and the analysis options apply within a
//! corner as they do in a standalone run.
//!
//! [`analyze_linked_corners_threaded`] analyzes corners at the same time, on
//! as many threads as it is given. Each thread builds a timing graph of its
//! own from the first corner and rebinds it corner by corner, so the memory
//! of the graph grows with the threads. The result, and the error where there
//! is one, are those of one thread.
//!
//! Nothing here panics on input. What cannot be analyzed is a
//! [`CornerError`].

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroUsize;

use crate::graph::{relink, CornerGraph, GraphError, GraphOptions, RelinkError, TopologyError};
use crate::liberty::Library;
use crate::netlist::{link, LinkError, Module, Netlist};
use crate::spef::Spef;

use super::{
    analyze_with_graph, Analysis, AnalysisOptions, CheckKind, CheckSlack, StaError,
    TimingConstraints, TimingResult,
};

/// One corner of an [`analyze_corners`] call: what differs from the other
/// corners.
#[derive(Debug, Clone, PartialEq)]
pub struct Corner<'lib> {
    /// The name of the corner, unique among the corners of the call. The
    /// merged view names the corner that gives a slack by it.
    pub name: String,
    /// The Liberty library the netlist is linked against at this corner.
    pub library: &'lib Library,
    /// The extracted parasitics of this corner, which the wires of the
    /// net bits it annotates take their load and their delay from. `None`
    /// where every net is a lumped capacitance.
    pub spef: Option<&'lib Spef>,
    /// How this corner is analyzed. The options may differ between corners,
    /// except that [`AnalysisOptions::clear_preset_arcs`] may only where it
    /// leaves the timing graph as it is: where no instantiated cell states a
    /// `clear` or `preset` arc.
    pub options: AnalysisOptions,
}

impl<'lib> Corner<'lib> {
    /// The corner `name`, at the library `library`, with no parasitics and
    /// the default options, except that the slew thresholds are those of
    /// `library`. Set [`options`](Self::options) to override them.
    pub fn new(name: impl Into<String>, library: &'lib Library) -> Self {
        Self {
            name: name.into(),
            library,
            spef: None,
            options: AnalysisOptions {
                slew_thresholds: library.slew_thresholds,
                ..AnalysisOptions::default()
            },
        }
    }
}

/// Analyzes the timing of `module` under `constraints` at each of `corners`,
/// over one timing topology.
///
/// The module is linked against the library of every corner, since a linked
/// netlist borrows the cells of the library it is linked against; the
/// timing graph is made once, from the first corner, and every other corner
/// takes its topology ([`CornerGraph::rebind`]) after its cells
/// have been checked against the first corner's. Each corner is analyzed
/// with its parasitics and its options as
/// [`analyze_with_options`](super::analyze_with_options) would, so a
/// corner's [`TimingResult`] is that of a standalone run. The constraints
/// are those of every corner: a corner changes what the cells and the wires
/// delay, not what the design requires.
///
/// The result states each corner's analysis under its name and, beside
/// them, the [merged view](MergedView).
///
/// # Errors
///
/// Returns a [`CornerError::NoCorners`] for no corner, a
/// [`CornerError::DuplicateCorner`] for two of one name, and a
/// [`CornerError::GraphOptions`] for a corner whose
/// [`AnalysisOptions::clear_preset_arcs`] changes the timing graph.
/// A [`CornerError::Link`] names a corner whose library does not link
/// against the module; a [`CornerError::Graph`] is the first corner's graph
/// refused; a [`CornerError::Topology`] names a corner whose cells do not
/// give the first corner's graph; and a [`CornerError::Analysis`] names the
/// corner whose analysis failed, with its [`StaError`].
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::parse;
/// use chronos::sta::{
///     analyze_corners, Analysis, CheckKind, Clock, ClockPropagation, Corner, CornerResult,
///     InputConstraint, InputReference, OutputConstraint, TimingConstraints,
/// };
///
/// // A flip-flop whose clock-to-output delay and whose setup and hold times
/// // are the constants the corner states.
/// let library_src = |delay: f64, setup: f64, hold: f64| format!(r#"
///   library (demo) {{
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     lu_table_template (t) {{ variable_1 : input_net_transition; index_1 ( "5.0, 50.0" ); }}
///     lu_table_template (d) {{ variable_1 : constrained_pin_transition; index_1 ( "5.0, 50.0" ); }}
///     cell (DFF) {{
///       pin (CK) {{ direction : input; capacitance : 1.0; }}
///       pin (D) {{
///         direction : input; capacitance : 2.0;
///         timing () {{
///           related_pin : "CK"; timing_type : setup_rising;
///           rise_constraint (d) {{ values ( "{setup}, {setup}" ); }}
///           fall_constraint (d) {{ values ( "{setup}, {setup}" ); }}
///         }}
///         timing () {{
///           related_pin : "CK"; timing_type : hold_rising;
///           rise_constraint (d) {{ values ( "{hold}, {hold}" ); }}
///           fall_constraint (d) {{ values ( "{hold}, {hold}" ); }}
///         }}
///       }}
///       pin (Q) {{
///         direction : output;
///         timing () {{
///           related_pin : "CK"; timing_sense : non_unate; timing_type : rising_edge;
///           cell_rise (t) {{ values ( "{delay}, {delay}" ); }}
///           cell_fall (t) {{ values ( "{delay}, {delay}" ); }}
///           rise_transition (t) {{ values ( "10.0, 10.0" ); }}
///           fall_transition (t) {{ values ( "10.0, 10.0" ); }}
///         }}
///       }}
///     }}
///   }}
/// "#);
/// let typical = Library::from_ast(&parse_library(&library_src(20.0, 13.0, 4.0))?)?;
/// let slow = Library::from_ast(&parse_library(&library_src(25.0, 15.0, 5.0))?)?;
/// let src = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  DFF ff1 (.CK(clk), .D(din), .Q(dout));\nendmodule\n";
/// let module = &parse(src)?.modules[0];
///
/// let constraints = TimingConstraints {
///     clocks: [(
///         "clk".to_owned(),
///         Clock {
///             period: 100.0,
///             waveform: vec![0.0, 50.0],
///             propagation: ClockPropagation::Ideal,
///             sources: vec!["clk".to_owned()],
///             ..Default::default()
///         },
///     )].into(),
///     inputs: [
///         ("clk".to_owned(), InputConstraint {
///             transition_rise: 20.0, transition_fall: 20.0,
///             driving_cell: Default::default(),
///             reference: InputReference::Unclocked { min: 0.0, max: 0.0 },
///         }),
///         ("din".to_owned(), InputConstraint {
///             transition_rise: 10.0, transition_fall: 10.0,
///             driving_cell: Default::default(),
///             reference: InputReference::clock("clk", 10.0, 10.0),
///         }),
///     ].into(),
///     outputs: [(
///         "dout".to_owned(),
///         OutputConstraint::new("clk", 1.0, 5.0, 3.0),
///     )].into(),
///     wire_caps: Default::default(),
///     exceptions: Vec::new(),
///     ..Default::default()
/// };
/// let timing = analyze_corners(
///     module,
///     &constraints,
///     &[Corner::new("typical", &typical), Corner::new("slow", &slow)],
/// )?;
///
/// // Each corner's analysis is a standalone one, under its own name.
/// let names: Vec<&str> = timing.corners.iter().map(|corner| corner.name.as_str()).collect();
/// assert_eq!(names, ["typical", "slow"]);
/// // The merged view keeps each check apart and names the corner that
/// // fails it most: the slow one late, the typical one early at the output.
/// let rows: Vec<(&str, CheckKind, Analysis, f64, &str)> = timing
///     .merged
///     .rows
///     .iter()
///     .map(|row| (row.endpoint.as_str(), row.check, row.analysis, row.slack, row.corner.as_str()))
///     .collect();
/// assert_eq!(
///     rows,
///     [
///         ("dout", CheckKind::Output, Analysis::Min, 21.0, "typical"),
///         ("dout", CheckKind::Output, Analysis::Max, 70.0, "slow"),
///         ("ff1/D", CheckKind::Setup, Analysis::Max, 75.0, "slow"),
///         ("ff1/D", CheckKind::Hold, Analysis::Min, 5.0, "slow"),
///     ]
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn analyze_corners<'lib>(
    module: &Module<'_>,
    constraints: &TimingConstraints,
    corners: &[Corner<'lib>],
) -> Result<MultiCornerResult, CornerError> {
    let first = validate(corners)?;
    let netlist = link(module, first.library).map_err(|error| CornerError::Link {
        corner: first.name.clone(),
        error: Box::new(error),
    })?;
    analyze_bound(netlist, constraints, corners, NonZeroUsize::MIN)
}

/// [`analyze_corners`] for a module that is already linked. The instances,
/// connections and nets of `netlist` are bound to the cells of each corner's
/// library; the library it was linked against need not be a corner's.
///
/// # Errors
///
/// Returns the errors of [`analyze_corners`]. A corner whose library lacks a
/// cell is a [`CornerError::Link`]; one whose cell lacks a connected pin, or
/// gives it another direction, is a [`CornerError::Topology`].
pub fn analyze_linked_corners(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    corners: &[Corner<'_>],
) -> Result<MultiCornerResult, CornerError> {
    analyze_linked_corners_threaded(netlist, constraints, corners, NonZeroUsize::MIN)
}

/// [`analyze_linked_corners`] with up to `threads` corners analyzed at the
/// same time. No more threads run than there are corners, and with one the
/// calling thread does the work and none is started. If the OS refuses more
/// threads, the available workers finish the remaining corners.
///
/// # Errors
///
/// Returns the errors of [`analyze_linked_corners`]: where several corners
/// fail, that of the first of them in the order given.
pub fn analyze_linked_corners_threaded(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    corners: &[Corner<'_>],
    threads: NonZeroUsize,
) -> Result<MultiCornerResult, CornerError> {
    let first = validate(corners)?;
    analyze_bound(bind(netlist, first)?, constraints, corners, threads)
}

/// The first of `corners`, once there is one and no two share a name.
fn validate<'a, 'lib>(corners: &'a [Corner<'lib>]) -> Result<&'a Corner<'lib>, CornerError> {
    let first = corners.first().ok_or(CornerError::NoCorners)?;
    for (index, corner) in corners.iter().enumerate() {
        if corners[..index]
            .iter()
            .any(|other| other.name == corner.name)
        {
            return Err(CornerError::DuplicateCorner {
                name: corner.name.clone(),
            });
        }
    }
    Ok(first)
}

fn bind<'lib>(netlist: &Netlist<'_>, corner: &Corner<'lib>) -> Result<Netlist<'lib>, CornerError> {
    let name = || corner.name.clone();
    relink(netlist, corner.library).map_err(|error| match error {
        RelinkError::Link(error) => CornerError::Link {
            corner: name(),
            error,
        },
        RelinkError::Topology(error) => CornerError::Topology {
            corner: name(),
            error,
        },
    })
}

fn graph_options(corner: &Corner<'_>) -> GraphOptions {
    GraphOptions {
        clear_preset_arcs: corner.options.clear_preset_arcs,
    }
}

/// The analysis of the validated `corners`, `netlist` being linked against
/// the library of the first.
fn analyze_bound<'lib>(
    netlist: Netlist<'lib>,
    constraints: &TimingConstraints,
    corners: &[Corner<'lib>],
    threads: NonZeroUsize,
) -> Result<MultiCornerResult, CornerError> {
    let results = crate::corner_workers::try_map(corners.len(), threads, || {
        let mut bound = None;
        let netlist = &netlist;
        move |index| analyze_corner(&mut bound, netlist, constraints, corners, index)
    })?;
    Ok(MultiCornerResult {
        merged: MergedView::over(&results),
        corners: results,
    })
}

/// The analysis of `corners[index]` on the graph in `bound`, which is built
/// from `netlist`, the first corner's, when there is none yet. The corners a
/// graph is given must come in rising order.
fn analyze_corner<'lib>(
    bound: &mut Option<CornerGraph<'lib>>,
    netlist: &Netlist<'lib>,
    constraints: &TimingConstraints,
    corners: &[Corner<'lib>],
    index: usize,
) -> Result<CornerResult, CornerError> {
    let corner = &corners[index];
    let first_graph = || {
        CornerGraph::build_with_case(
            netlist.clone(),
            graph_options(&corners[0]),
            &constraints.disabled,
            &constraints.case_values,
        )
    };
    let bound = match bound {
        Some(bound) => bound,
        None => bound.insert(first_graph()?),
    };
    // A new graph is already that of the first corner.
    if index > 0 {
        let options = graph_options(corner);
        let mut netlist = bind(bound.netlist(), corner)?;
        if let Err(error) = bound.swap_netlist(&mut netlist, options) {
            // The graph holds whichever corner this thread took last, and the
            // diagnostic must not depend on that: it is stated against the
            // first corner, on a graph of its own.
            let reference = first_graph()?;
            let error = reference
                .check_rebind(&netlist, options)
                .err()
                .unwrap_or(error);
            // The option is at fault where the cells agree without the change
            // to it.
            let corner = corner.name.clone();
            let first_options = reference.options();
            if options != first_options && reference.check_rebind(&netlist, first_options).is_ok() {
                return Err(CornerError::GraphOptions { corner });
            }
            return Err(CornerError::Topology { corner, error });
        }
    }
    let mut checks = Vec::new();
    let result = analyze_with_graph(
        bound.netlist(),
        bound.graph(),
        constraints,
        corner.spef,
        &corner.options,
        Some(&mut checks),
    )
    .map_err(|error| CornerError::Analysis {
        corner: corner.name.clone(),
        error: Box::new(error),
    })?;
    Ok(CornerResult {
        name: corner.name.clone(),
        result,
        checks,
    })
}

/// What [`analyze_corners`] returns: the analysis of each corner and the
/// merged view over them.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiCornerResult {
    /// The analysis of each corner, in the order the corners were given.
    pub corners: Vec<CornerResult>,
    /// The least slack over the corners at each endpoint, under each kind
    /// of check and each analysis, with the corner that gives it.
    pub merged: MergedView,
}

/// The analysis of one corner.
#[derive(Debug, Clone, PartialEq)]
pub struct CornerResult {
    /// The name of the corner.
    pub name: String,
    /// The analysis of the corner, as [`analyze_with_options`](super::analyze_with_options) returns it.
    pub result: TimingResult,
    /// The least slack at each endpoint under each kind of check and each
    /// analysis, before the worst of an analysis is kept in
    /// [`TimingResult::paths`]: what the merged view is made of.
    pub checks: Vec<CheckSlack>,
}

/// The corners reduced to one view: for each endpoint, kind of check and
/// analysis that a corner times, the least slack over the corners and the
/// corner that gives it.
///
/// The rows are sorted by endpoint name, then by check in the order of
/// [`CheckKind`], setup, hold, recovery, removal and output, then by
/// analysis, the early path before the late one. An endpoint or a check no
/// corner times has no row. Where two corners give the same slack, compared
/// by their bit patterns, the one whose name comes first wins, so the order
/// of the corners does not change the view.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedView {
    /// One row per endpoint, kind of check and analysis, sorted as the
    /// documentation of this type states.
    pub rows: Vec<MergedRow>,
}

impl MergedView {
    /// The view over the `corners`, in their own order.
    fn over(corners: &[CornerResult]) -> Self {
        let mut rows: BTreeMap<(String, CheckKind, Analysis), MergedRow> = BTreeMap::new();
        for corner in corners {
            for check in &corner.checks {
                let key = (check.endpoint.clone(), check.check, check.analysis);
                match rows.entry(key) {
                    Entry::Occupied(entry) => {
                        let row = entry.into_mut();
                        let better = check.slack.total_cmp(&row.slack);
                        if better.is_lt()
                            || (better.is_eq() && corner.name.as_str() < row.corner.as_str())
                        {
                            row.slack = check.slack;
                            row.corner.clone_from(&corner.name);
                        }
                    }
                    Entry::Vacant(entry) => {
                        entry.insert(MergedRow {
                            endpoint: check.endpoint.clone(),
                            check: check.check,
                            analysis: check.analysis,
                            slack: check.slack,
                            corner: corner.name.clone(),
                        });
                    }
                }
            }
        }
        Self {
            rows: rows.into_values().collect(),
        }
    }

    /// The row for `endpoint`, `check` and `analysis`, if a corner times
    /// it.
    pub fn get(&self, endpoint: &str, check: CheckKind, analysis: Analysis) -> Option<&MergedRow> {
        self.rows
            .iter()
            .find(|row| row.endpoint == endpoint && row.check == check && row.analysis == analysis)
    }
}

/// One row of a [`MergedView`].
#[derive(Debug, Clone, PartialEq)]
pub struct MergedRow {
    /// The port, or `instance/pin`, as a timing report writes it.
    pub endpoint: String,
    /// The kind of the check.
    pub check: CheckKind,
    /// The analysis the check is timed under.
    pub analysis: Analysis,
    /// The least slack in ps over the corners that time the check; negative
    /// when the corner that gives it fails it.
    pub slack: f64,
    /// The name of the corner that gives the slack.
    pub corner: String,
}

/// Why a netlist could not be analyzed at its corners.
#[derive(Debug, Clone, PartialEq)]
pub enum CornerError {
    /// No corner was given.
    NoCorners,
    /// Two corners have one name.
    DuplicateCorner {
        /// The name they share.
        name: String,
    },
    /// The corner states another [`AnalysisOptions::clear_preset_arcs`]
    ///
    GraphOptions {
        /// The name of the corner.
        corner: String,
    },
    /// The module does not link against the library of the corner.
    Link {
        /// The name of the corner.
        corner: String,
        /// What the link refused.
        error: Box<LinkError>,
    },
    /// The first corner has no timing graph: [`CornerGraph::build`] refused it.
    Graph(GraphError),
    /// The cells of the corner's library do not give the timing graph of
    /// the first corner's.
    Topology {
        /// The name of the corner.
        corner: String,
        /// Which cell differs, and how.
        error: TopologyError,
    },
    /// The analysis of the corner failed.
    Analysis {
        /// The name of the corner.
        corner: String,
        /// Why it failed.
        error: Box<StaError>,
    },
}

impl fmt::Display for CornerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCorners => f.write_str("no corner to analyze"),
            Self::DuplicateCorner { name } => write!(f, "two corners are named {name:?}"),
            Self::GraphOptions { corner } => write!(
                f,
                "corner {corner:?} states another clear_preset_arcs than the corner before it, \
                 which gives its timing graph another topology"
            ),
            Self::Link { corner, error } => write!(
                f,
                "the library of corner {corner:?} does not link against the module: {error}"
            ),
            Self::Graph(error) => error.fmt(f),
            Self::Topology { corner, error } => {
                write!(f, "corner {corner:?} does not share the timing graph of the first corner: {error}")
            }
            Self::Analysis { corner, error } => write!(f, "corner {corner:?}: {error}"),
        }
    }
}

impl std::error::Error for CornerError {}

impl From<GraphError> for CornerError {
    fn from(error: GraphError) -> Self {
        Self::Graph(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{liberty, netlist};

    #[test]
    fn option_retry_after_a_successful_reference_check() -> Result<(), Box<dyn std::error::Error>> {
        let cells = include_str!("../../../fixtures/chronos_test_stdcells.lib");
        let library = |src: &str| Library::from_ast(&liberty::parse(src)?);
        let with_clear = library(cells)?;
        let without_clear = cells.replace("timing_type : clear;", "timing_type : minimum_period;");
        let first = library(&without_clear)?;
        let without_hold = library(&without_clear.replace(
            "timing_type : hold_rising;",
            "timing_type : minimum_period;",
        ))?;
        let design = netlist::parse(include_str!("../../../fixtures/async_reset/async_reset.v"))?;
        let module = &design.modules[0];
        let baseline = link(module, &first)?;

        // Seed the worker without a hold check. Both incoming corners restore
        // it and match the first graph when their clear arcs are disabled.
        let mut worker = Some(CornerGraph::build(
            link(module, &without_hold)?,
            GraphOptions::default(),
        )?);
        for (incoming, expected) in [
            (
                &first,
                CornerError::GraphOptions {
                    corner: "incoming".into(),
                },
            ),
            (
                &with_clear,
                CornerError::Topology {
                    corner: "incoming".into(),
                    error: TopologyError::ExtraArc {
                        cell: "DFFRN".to_owned(),
                        pin: "D".to_owned(),
                        arc: 1,
                    },
                },
            ),
        ] {
            let mut corners = [
                Corner::new("first", &first),
                Corner::new("incoming", incoming),
            ];
            corners[1].options.clear_preset_arcs = false;
            // Under the first options, an incoming clear arc prevents a
            // match, so the original worker error (the hold check) wins.
            let result = analyze_corner(
                &mut worker,
                &baseline,
                &TimingConstraints::default(),
                &corners,
                1,
            );
            assert_eq!(result.unwrap_err(), expected);
        }
        Ok(())
    }
}
