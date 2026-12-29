//! `chronos report` at several corners: one netlist and one SDC file, timed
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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use chronos::cli::report::{CornerReport, MergedReport, TimingReport};
use chronos::graph::GraphError;
use chronos::liberty::Library;
use chronos::netlist::{parse as parse_verilog, Netlist};
use chronos::spef::Spef;
use chronos::sta::{self, AnalysisOptions, Corner, CornerError, StaError};

use crate::input::{link_source, located, read, read_constraints, read_library, read_spef};
use crate::timing::Fault;

/// What the arguments say about the corners.
#[derive(Default)]
pub struct CornerArgs {
    liberty: Vec<(String, PathBuf)>,
    spef: Vec<(String, PathBuf)>,
    /// Whether the report of each corner is written beside the merged view.
    pub reports: bool,
    pub threads: Option<NonZeroUsize>,
}

impl CornerArgs {
    /// Takes the value of `--corner`.
    pub fn corner(&mut self, spec: &str) -> Result<(), String> {
        self.liberty.push(named_file("--corner", spec)?);
        Ok(())
    }

    /// Takes the value of `--corner-spef`.
    pub fn spef(&mut self, spec: &str) -> Result<(), String> {
        self.spef.push(named_file("--corner-spef", spec)?);
        Ok(())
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

/// `<name>=<file>` as `option` takes it.
fn named_file(option: &str, spec: &str) -> Result<(String, PathBuf), String> {
    match spec.split_once('=') {
        Some((name, path)) if !name.is_empty() && !path.is_empty() => {
            Ok((name.to_owned(), path.into()))
        }
        _ => Err(format!("{option} takes <name>=<file>, not {spec:?}")),
    }
}

fn by_name(option: &str, files: &[(String, PathBuf)]) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut named = BTreeMap::new();
    let mut twice = Vec::new();
    for (name, path) in files {
        if named.insert(name.clone(), path.clone()).is_some() {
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

/// `work` of each of `items`, in their order, on up to `threads` threads.
fn each<T: Sync, U: Send>(items: &[T], threads: usize, work: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((index, item)) = {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    items.get(index).map(|item| (index, item))
                } {
                    let result = work(item);
                    done.lock()
                        .expect("no thread panics while it holds the lock")
                        .push((index, result));
                }
            });
        }
    });
    let mut done = done
        .into_inner()
        .expect("no thread panics while it holds the lock");
    done.sort_by_key(|&(index, _)| index);
    done.into_iter().map(|(_, result)| result).collect()
}

/// The merged report of the design at the corners of `args`, each analyzed
/// with `options` at the slew thresholds of its library.
pub fn report(
    args: CornerArgs,
    verilog: &Path,
    sdc: &Path,
    top: Option<&str>,
    options: &AnalysisOptions,
) -> Result<String, String> {
    let files = args.files()?;
    let threads = args.threads.unwrap_or(NonZeroUsize::MIN);
    let verilog_text = read(verilog)?;
    let source = parse_verilog(&verilog_text).map_err(located(verilog))?;
    let read_corners = each(&files, threads.get(), |corner| {
        let library = read_library(&corner.liberty).map_err(|error| corner.error(error))?;
        let spef = corner
            .spef
            .as_deref()
            .map(read_spef)
            .transpose()
            .map_err(|error| corner.error(error))?;
        Ok::<(Library, Option<Spef>), String>((library, spef))
    });
    let read_corners = read_corners.into_iter().collect::<Result<Vec<_>, _>>()?;
    let first = &files[0];
    let library = &read_corners[0].0;
    let netlist = link_source(&source, top, library, verilog)
        .map_err(|error| first.error(format!("{}: {error}", first.liberty.display())))?;

    // One set of constraints and one flat netlist serve every corner, so
    // every library has to elaborate the Verilog file alike, and to read the
    // SDC file alike: its units and the cells it drives ports with.
    let text = read(sdc)?;
    let constraints =
        read_constraints(&text, &netlist, library, sdc).map_err(|error| first.error(error))?;
    for (corner, (library, _)) in files.iter().zip(&read_corners).skip(1) {
        let liberty = corner.liberty.display();
        let linked = link_source(&source, top, library, verilog)
            .map_err(|error| corner.error(format!("{liberty}: {error}")))?;
        if !same_instances(&netlist, &linked) {
            return Err(corner.error(format!(
                "{liberty}: {} elaborates to other instances than with the library of \
                 corner {:?} (a name is a cell of one library and a module in the other)",
                verilog.display(),
                first.name
            )));
        }
        let own =
            read_constraints(&text, &linked, library, sdc).map_err(|error| corner.error(error))?;
        if own != constraints {
            return Err(corner.error(format!(
                "{liberty}: reads {} otherwise than the library of corner {:?} does (other \
                 units, or another pin order in a driving cell)",
                sdc.display(),
                first.name
            )));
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
    let timing = sta::analyze_linked_corners_threaded(&netlist, &constraints, &corners, threads)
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
                        netlist: &netlist,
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

    let mut merged = MergedReport::from_sta(&netlist.module, &timing, usize::MAX);
    merged.round();
    // JSON has no number for these: it would be written as `null`.
    if let Some(row) = merged.rows.iter().find(|row| !row.slack_ps.is_finite()) {
        return Err(format!(
            "corner {:?}: the slack at {:?} is not a finite number",
            row.corner, row.endpoint
        ));
    }
    if args.reports {
        for corner in &timing.corners {
            let mut report = TimingReport::from_sta(&netlist.module, &constraints, &corner.result);
            report.round();
            report.validate()?;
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
