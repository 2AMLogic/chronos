//! `chronos report` and `chronos guidance` at several corners: one netlist and one SDC file, timed
//! with the Liberty library and the parasitics of each corner.
//!
//! The corners are taken in the order of their names, whatever the order of
//! the arguments, so the document and the diagnostics do not depend on it.
//! The first of them is the one the timing graph is built from. The Verilog
//! file is linked against every library, since which instances are cells and
//! which are modules, and so the hierarchy, depends on the library.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use chronos::cli::guidance::GuidanceReport;
use chronos::cli::merged_guidance::{CornerAnalysis, CornerGuidanceReport, MergedGuidanceReport};
use chronos::cli::report::{CornerReport, MergedReport, TimingReport};
use chronos::graph::GraphError;
use chronos::liberty::Library;
use chronos::netlist::{parse as parse_verilog, Netlist};
use chronos::pnr_guidance::{guidance as design_guidance, GuidanceOptions};
use chronos::spef::Spef;
use chronos::sta::{
    self, AnalysisOptions, Corner, CornerError, MultiCornerResult, StaError, TimingConstraints,
};

use crate::input::{link_source, located, read, read_constraints, read_library, read_spef};
use crate::timing::Fault;

/// What the arguments say about the corners.
#[derive(Default)]
pub struct CornerArgs {
    /// The values of `--corner` and `--corner-spef`, as given.
    liberty: Vec<String>,
    spef: Vec<String>,
    /// Whether the report of each corner is written beside the merged view.
    pub reports: bool,
    pub threads: Option<NonZeroUsize>,
}

impl CornerArgs {
    /// Takes the value of `--corner`.
    pub fn corner(&mut self, spec: &str) {
        self.liberty.push(spec.to_owned());
    }

    /// Takes the value of `--corner-spef`.
    pub fn spef(&mut self, spec: &str) {
        self.spef.push(spec.to_owned());
    }

    /// Whether any option of the multi-corner form was given.
    pub fn given(&self) -> bool {
        !self.liberty.is_empty() || !self.spef.is_empty() || self.reports || self.threads.is_some()
    }

    /// Refuses the other options of the multi-corner form without a corner.
    pub fn need_corner(&self) -> Result<(), String> {
        if self.liberty.is_empty() {
            return Err(
                "--corner-spef, --corner-reports and --threads need --corner <name>=<liberty>"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// The files of each corner, in the order of the names.
    fn files(&self) -> Result<Vec<CornerFiles>, String> {
        let liberty = by_name("--corner", &self.liberty)?;
        let mut spef = by_name("--corner-spef", &self.spef)?;
        let corners = liberty
            .into_iter()
            .map(|(name, liberty)| CornerFiles {
                spef: spef.remove(&name),
                name,
                liberty,
            })
            .collect();
        match spef.keys().next() {
            Some(name) => Err(format!(
                "--corner-spef names {name:?}, which is no --corner"
            )),
            None => Ok(corners),
        }
    }
}

/// The `<name>=<file>` values of `option`, by name. Of several faults, the one
/// reported does not depend on the order of the arguments.
fn by_name(option: &str, specs: &[String]) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut specs: Vec<&str> = specs.iter().map(String::as_str).collect();
    specs.sort_unstable();
    let mut named = BTreeMap::new();
    let mut twice = Vec::new();
    for spec in specs {
        let Some((name, path)) = spec
            .split_once('=')
            .filter(|(name, path)| !name.is_empty() && !path.is_empty())
        else {
            return Err(format!("{option} takes <name>=<file>, not {spec:?}"));
        };
        if named.insert(name.to_owned(), PathBuf::from(path)).is_some() {
            twice.push(name);
        }
    }
    match twice.into_iter().min() {
        Some(name) => Err(format!("{option} names the corner {name:?} twice")),
        None => Ok(named),
    }
}

/// The files of one corner.
struct CornerFiles {
    name: String,
    liberty: PathBuf,
    spef: Option<PathBuf>,
}

impl CornerFiles {
    /// Read the input files specific to this corner.
    fn read(&self) -> Result<(Library, Option<Spef>), String> {
        let library = read_library(&self.liberty).map_err(|error| self.error(error))?;
        let spef = self
            .spef
            .as_deref()
            .map(read_spef)
            .transpose()
            .map_err(|error| self.error(error))?;
        Ok((library, spef))
    }

    /// A failure to read the SDC file with this corner's library. The names
    /// the file looks up are those of the library, so the fault may be in
    /// either file, and both are named.
    fn constraint_error(&self, message: String) -> String {
        self.error(format!("{}: {message}", self.liberty.display()))
    }

    /// `message` as a diagnostic of this corner.
    fn error(&self, message: impl std::fmt::Display) -> String {
        format!("corner {:?}: {message}", self.name)
    }
}

/// Whether two elaborations of one Verilog file have the same top module and
/// the same leaf instances, each of the same cell.
fn same_instances(first: &Netlist<'_>, other: &Netlist<'_>) -> bool {
    let cells = |netlist| {
        let netlist: &Netlist<'_> = netlist;
        netlist
            .instances
            .iter()
            .map(|instance| (&instance.name, &instance.cell.name))
    };
    first.module == other.module && cells(first).eq(cells(other))
}

/// The design analyzed at every corner, in the order of the corner names.
struct Analyzed<'a, 'lib> {
    constraints: &'a TimingConstraints,
    /// The first corner's netlist, plus each other corner's for guidance.
    netlists: &'a [Netlist<'lib>],
    libraries: &'a [(Library, Option<Spef>)],
    timing: MultiCornerResult,
}

enum CornerDocument {
    Report,
    Guidance,
}

/// Reads the files of the corners of `args`, analyzes each with `options` at
/// the slew thresholds of its library, and writes the document of the result.
fn with_corners(
    args: &CornerArgs,
    verilog: &Path,
    sdc: &Path,
    top: Option<&str>,
    options: &AnalysisOptions,
    document: CornerDocument,
) -> Result<String, String> {
    let files = args.files()?;
    let threads = args.threads.unwrap_or(NonZeroUsize::MIN);
    let verilog_text = read(verilog)?;
    let source = parse_verilog(&verilog_text).map_err(located(verilog))?;
    let read_corners =
        crate::corner_workers::try_map(files.len(), threads, || |index| files[index].read())?;
    let first = &files[0];
    let library = &read_corners[0].0;
    let netlist = link_source(&source, top, library, verilog)
        .map_err(|error| first.error(format!("{}: {error}", first.liberty.display())))?;

    // One set of constraints and one flat netlist serve every corner, so
    // every library has to elaborate the Verilog file alike, and to read the
    // SDC file alike: its units and the cells it drives ports with.
    let text = read(sdc)?;
    let constraints = read_constraints(&text, &netlist, library, sdc)
        .map_err(|error| first.constraint_error(error))?;
    let mut netlists = vec![netlist];
    for (corner, (library, _)) in files.iter().zip(&read_corners).skip(1) {
        let liberty = corner.liberty.display();
        let linked = link_source(&source, top, library, verilog)
            .map_err(|error| corner.error(format!("{liberty}: {error}")))?;
        if !same_instances(&netlists[0], &linked) {
            return Err(corner.error(format!(
                "{liberty}: {} elaborates to other instances than with the library of \
                 corner {:?} (a name is a cell of one library and a module in the other)",
                verilog.display(),
                first.name
            )));
        }
        let own = read_constraints(&text, &linked, library, sdc)
            .map_err(|error| corner.constraint_error(error))?;
        if own != constraints {
            return Err(corner.error(format!(
                "{liberty}: reads {} otherwise than the library of corner {:?} does (other \
                 units, or another pin order in a driving cell)",
                sdc.display(),
                first.name
            )));
        }
        if matches!(document, CornerDocument::Guidance) {
            netlists.push(linked);
        }
    }

    let corners: Vec<Corner<'_>> = files
        .iter()
        .zip(&read_corners)
        .map(|(files, (library, spef))| {
            let mut corner = Corner::new(files.name.clone(), library);
            corner.spef = spef.as_ref();
            corner.options = AnalysisOptions {
                slew_thresholds: library.slew_thresholds,
                ..*options
            };
            corner
        })
        .collect();
    let netlist = &netlists[0];
    let timing = sta::analyze_linked_corners_threaded(netlist, &constraints, &corners, threads)
        .map_err(|error| {
            let name = match &error {
                CornerError::Link { corner, .. }
                | CornerError::Topology { corner, .. }
                | CornerError::Analysis { corner, .. } => Some(corner),
                _ => None,
            };
            let index = files
                .iter()
                .position(|files| Some(&files.name) == name)
                .unwrap_or(0);
            let corner = &files[index];
            let liberty = corner.liberty.display();
            match &error {
                CornerError::Link { .. } | CornerError::Topology { .. } => {
                    format!("{liberty}: {error}")
                }
                CornerError::Graph(
                    GraphError::NoRelatedPin { .. } | GraphError::UnknownRelatedPin { .. },
                ) => corner.error(format!("{liberty}: {error}")),
                CornerError::Analysis { error, .. } => {
                    let fault = Fault {
                        liberty: &corner.liberty,
                        spef: corner.spef.as_deref(),
                        sdc,
                        netlist,
                        library: &read_corners[index].0,
                        constraints: &constraints,
                    };
                    let error: &StaError = error;
                    match fault.file(error) {
                        Some(path) => corner.error(format!("{}: {error}", path.display())),
                        None => corner.error(error),
                    }
                }
                _ => corner.error(error),
            }
        })?;
    let analyzed = Analyzed {
        constraints: &constraints,
        netlists: &netlists,
        libraries: &read_corners,
        timing,
    };
    match document {
        CornerDocument::Report => merged_report(args.reports, &analyzed),
        CornerDocument::Guidance => merged_guidance(args.reports, &analyzed),
    }
}

/// The merged report of the design at the corners of `args`.
pub fn report(
    args: CornerArgs,
    verilog: &Path,
    sdc: &Path,
    top: Option<&str>,
    options: &AnalysisOptions,
) -> Result<String, String> {
    with_corners(&args, verilog, sdc, top, options, CornerDocument::Report)
}

fn merged_report(reports: bool, analyzed: &Analyzed<'_, '_>) -> Result<String, String> {
    let Analyzed {
        constraints,
        netlists,
        timing,
        ..
    } = analyzed;
    let netlist = &netlists[0];
    let mut merged = MergedReport::from_sta(&netlist.module, timing, usize::MAX);
    merged.round();
    // JSON has no number for these: it would be written as `null`.
    if let Some(row) = merged.rows.iter().find(|row| !row.slack_ps.is_finite()) {
        return Err(format!(
            "corner {:?}: the slack at {:?} is not a finite number",
            row.corner, row.endpoint
        ));
    }
    if reports {
        for corner in &timing.corners {
            let mut report = TimingReport::from_sta(&netlist.module, constraints, &corner.result);
            report.round();
            report
                .check_finite()
                .and_then(|()| report.validate())
                .map_err(|error| format!("corner {:?}: {error}", corner.name))?;
            merged.reports.push(CornerReport {
                corner: corner.name.clone(),
                report,
            });
        }
    }
    merged
        .to_json()
        .map(|text| text + "\n")
        .map_err(|error| error.to_string())
}

/// The merged guidance of the design at the corners of `args`.
pub fn guidance(
    args: CornerArgs,
    verilog: &Path,
    sdc: &Path,
    top: Option<&str>,
    options: &AnalysisOptions,
) -> Result<String, String> {
    with_corners(&args, verilog, sdc, top, options, CornerDocument::Guidance)
}

fn merged_guidance(reports: bool, analyzed: &Analyzed<'_, '_>) -> Result<String, String> {
    let options = GuidanceOptions::default();
    let mut corners = analyzed
        .timing
        .corners
        .iter()
        .zip(analyzed.netlists)
        .zip(analyzed.libraries)
        .map(|((corner, netlist), (library, _))| {
            let guidance = design_guidance(
                netlist,
                library,
                analyzed.constraints,
                &corner.result,
                &options,
            )
            .map_err(|error| format!("corner {:?}: {error}", corner.name))?;
            Ok(CornerAnalysis {
                name: &corner.name,
                guidance,
                timing: &corner.result,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let design = &analyzed.netlists[0].module;
    let mut merged =
        MergedGuidanceReport::merge(design, &mut corners, options.criticality_exponent);
    merged.round();
    merged.check_finite()?;
    if reports {
        for corner in &corners {
            let mut report = GuidanceReport::from_guidance(design, &corner.guidance);
            report
                .round_checked()
                .map_err(|error| format!("corner {:?}: {error}", corner.name))?;
            merged.reports.push(CornerGuidanceReport {
                corner: corner.name.to_owned(),
                report,
            });
        }
    }
    merged
        .to_json()
        .map(|text| text + "\n")
        .map_err(|error| error.to_string())
}
