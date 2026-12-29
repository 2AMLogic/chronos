//! Read a skeleton once and characterize its cells independently at each corner.

use super::{identifier, write, Error, Job, Ngspice, Report, Sweep, Thresholds};
use chronos::liberty::{parse, Cell, Group, Item, LibertyError, Library};
use serde::Serialize;
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::sync::Mutex;
use std::thread;

/// The shared library model, and each cell's group with its typed model or
/// the reason it has none, in declaration order.
pub struct Skeleton<'a> {
    /// The library without its cells.
    pub(super) library: Library,
    cells: Vec<SkeletonCell<'a>>,
    pub(super) thresholds: Thresholds,
}

struct SkeletonCell<'a> {
    name: String,
    group: Group<'a>,
    typed: Result<Cell, LibertyError>,
}

/// The outcome and cost of one cell, including work before a refusal.
#[derive(Debug, Serialize)]
pub struct CellReport {
    pub name: String,
    pub simulator_invocations: usize,
    #[serde(flatten)]
    pub status: CellStatus,
}

/// Whether this cell contributed tables to the output library.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CellStatus {
    Completed,
    Refused { reason: String },
}

impl<'a> Skeleton<'a> {
    /// Parse the shared library model, its measurement thresholds and each
    /// cell. An error in the syntax, the shared model or a cell's name fails
    /// the file. A cell whose typed model cannot be read keeps its diagnostic.
    pub fn parse(text: &'a str) -> Result<Self, Error> {
        let mut ast = parse(text).map_err(LibertyError::from)?;
        let mut groups = Vec::new();
        let mut at = None;
        for (i, item) in ast.items.iter_mut().enumerate() {
            if let Item::Group(root) = item {
                if root.name == "library" {
                    let (cells, shared) = std::mem::take(&mut root.items)
                        .into_iter()
                        .partition(|item| matches!(item, Item::Group(g) if g.name == "cell"));
                    root.items = shared;
                    groups = cells;
                    at = Some(i);
                }
            }
        }
        // This also rejects a file without exactly one library group.
        let library = Library::from_ast(&ast)?;
        identifier(&library.name)?;
        if groups.is_empty() {
            return Err(Error::Invalid("no cells".into()));
        }
        let at = at.expect("validated library");
        let Item::Group(root) = &mut ast.items[at] else {
            unreachable!("the library is a group")
        };
        let thresholds = Thresholds::read(root, library.slew_thresholds)?;

        let mut names = BTreeSet::new();
        let mut cells = Vec::with_capacity(groups.len());
        for item in groups {
            let Item::Group(group) = item else {
                unreachable!("partitioned as a group")
            };
            // Convert the cell beside the shared model alone.
            let Item::Group(root) = &mut ast.items[at] else {
                unreachable!("the library is a group")
            };
            root.items.push(Item::Group(group.clone()));
            let typed = Library::from_ast(&ast);
            let Item::Group(root) = &mut ast.items[at] else {
                unreachable!("the library is a group")
            };
            root.items.pop();
            let name = match group.args.as_slice() {
                [name] => name.unquoted().to_owned(),
                // A cell without a name cannot be reported.
                _ => return Err(typed.expect_err("a cell needs one name").into()),
            };
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(Error::AmbiguousSubcircuit(name));
            }
            let typed = typed.map(|mut library| library.cells.remove(0));
            cells.push(SkeletonCell { name, group, typed });
        }
        Ok(Self {
            library,
            cells,
            thresholds,
        })
    }

    /// The cells with a typed model, which is all of them once
    /// [`Library::from_ast`] has accepted the whole file.
    pub(super) fn cells(&self) -> impl Iterator<Item = (&Cell, &Group<'_>)> {
        self.cells
            .iter()
            .filter_map(|c| Some((c.typed.as_ref().ok()?, &c.group)))
    }

    /// Measure a corner with at most `jobs` cells in flight. Invalid sweeps,
    /// ambiguous cell names and process I/O errors fail the run. A cell
    /// that cannot be characterized contributes a diagnostic and no Liberty.
    pub fn characterize_corner(
        &self,
        sweep: &Sweep,
        source: &str,
        jobs: NonZeroUsize,
    ) -> Result<(String, Vec<CellReport>), Error> {
        sweep.validate()?;
        let simulator = Ngspice::new(source);
        // Workers take one cell and its output slot at a time. Only handing
        // out the slots is serialized. Reading them after the join preserves order.
        let count = self.cells.len();
        let mut results = Vec::with_capacity(count);
        results.resize_with(count, Option::default);
        let queue = Mutex::new(self.cells.iter().zip(&mut results));
        let next = || queue.lock().unwrap().next();
        thread::scope(|scope| {
            for _ in 0..jobs.get().min(count) {
                thread::Builder::new().spawn_scoped(scope, || {
                    while let Some((entry, slot)) = next() {
                        let cell = match &entry.typed {
                            Ok(cell) => cell,
                            Err(e) => {
                                *slot = Some((Err(e.clone().into()), 0));
                                continue;
                            }
                        };
                        let job = Job {
                            cell,
                            sweep,
                            thresholds: &self.thresholds,
                            simulator: &simulator,
                        };
                        *slot = Some(super::ngspice::count_invocations(|| {
                            let mut text = String::new();
                            job.characterize(&entry.group, &mut text, &mut Report::default())?;
                            Ok(text)
                        }));
                    }
                })?;
            }
            Ok::<(), std::io::Error>(())
        })
        .map_err(|e| Error::Invalid(format!("--jobs: cannot start cell worker: {e}")))?;

        let mut library = write::header(&self.library.name, sweep, &self.thresholds);
        let mut reports = Vec::with_capacity(count);
        for (cell, result) in self.cells.iter().zip(results) {
            let (measured, simulator_invocations) = result.expect("worker completed the cell");
            let status = match measured {
                Ok(text) => {
                    library.push_str(&text);
                    CellStatus::Completed
                }
                Err(e @ Error::SimulatorIo(_)) => return Err(e),
                Err(e) => CellStatus::Refused {
                    reason: e.to_string(),
                },
            };
            reports.push(CellReport {
                name: cell.name.clone(),
                simulator_invocations,
                status,
            });
        }
        library.push_str("}\n");
        Ok((library, reports))
    }
}
