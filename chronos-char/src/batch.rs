//! Read a skeleton once and characterize its cells independently at each corner.

use super::{groups, identifier, write, Error, Job, Ngspice, Report, Simulator, Sweep, Thresholds};
use chronos::liberty::{parse, Cell, Group, Item, LibertyError, Library};
use serde::Serialize;
use std::num::NonZeroUsize;
use std::sync::Mutex;
use std::thread;

/// The typed cells and their Liberty groups, in declaration order.
pub struct Skeleton<'a> {
    pub(super) library: Library,
    root: Group<'a>,
    pub(super) thresholds: Thresholds,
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
    /// Parse the shared library model and its measurement thresholds.
    pub fn parse(text: &'a str) -> Result<Self, Error> {
        let ast = parse(text).map_err(LibertyError::from)?;
        let library = Library::from_ast(&ast)?;
        identifier(&library.name)?;
        if library.cells.is_empty() {
            return Err(Error::Invalid("no cells".into()));
        }
        let root = ast
            .items
            .into_iter()
            .find_map(|item| match item {
                Item::Group(group) if group.name == "library" => Some(group),
                _ => None,
            })
            .expect("validated library");
        let thresholds = Thresholds::read(&root, library.slew_thresholds)?;
        Ok(Self {
            library,
            root,
            thresholds,
        })
    }

    pub(super) fn cells(&self) -> impl Iterator<Item = (&Cell, &Group<'_>)> {
        self.library
            .cells
            .iter()
            .zip(groups(&self.root.items, "cell"))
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
        simulator.validate_cells(&self.library.cells)?;
        // Workers take one cell and its output slot at a time. Only handing
        // out the slots is serialized. Reading them after the join preserves order.
        let count = self.library.cells.len();
        let mut results = Vec::with_capacity(count);
        results.resize_with(count, Option::default);
        let queue = Mutex::new(self.cells().zip(&mut results));
        let next = || queue.lock().unwrap().next();
        thread::scope(|scope| {
            for _ in 0..jobs.get().min(count) {
                thread::Builder::new().spawn_scoped(scope, || {
                    while let Some(((cell, group), slot)) = next() {
                        let job = Job {
                            cell,
                            sweep,
                            thresholds: &self.thresholds,
                            simulator: &simulator,
                        };
                        *slot = Some(super::ngspice::count_invocations(|| {
                            let mut text = String::new();
                            job.characterize(group, &mut text, &mut Report::default())?;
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
        for (cell, result) in self.library.cells.iter().zip(results) {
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
