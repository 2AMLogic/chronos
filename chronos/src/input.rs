//! The design a command reads, from the files it is given.
//!
//! Every diagnostic names the file at fault. Where the reader of that file
//! states a position, it follows the path as `path:line:column: message`.

use std::fmt::Display;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link_design, parse as parse_verilog, Design as Source, Netlist};
use chronos::sdc::{self, SdcErrorKind};
use chronos::spef::{self, Spef};
use chronos::sta::{SdcConversionError, TimingConstraints};

/// The files of one design.
pub struct DesignFiles {
    pub liberty: PathBuf,
    pub verilog: PathBuf,
    pub sdc: PathBuf,
    pub spef: Option<PathBuf>,
    /// The module to time; without it, the one that no module of the Verilog
    /// file instantiates, or the first where none instantiates another.
    pub top: Option<String>,
}

/// A design as read and linked.
pub struct Design<'a> {
    pub library: &'a Library,
    pub netlist: Netlist<'a>,
    pub constraints: TimingConstraints,
    pub spef: Option<Spef>,
}

impl DesignFiles {
    /// What `with` makes of the design in these files. The netlist borrows
    /// the library and the Verilog text, so it lives for the call alone.
    pub fn with_design<T>(
        &self,
        with: impl FnOnce(&Design<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let library = read_library(&self.liberty)?;
        let verilog = read(&self.verilog)?;
        let source = parse_verilog(&verilog).map_err(located(&self.verilog))?;
        let netlist = link_source(&source, self.top.as_deref(), &library, &self.verilog)?;
        let text = read(&self.sdc)?;
        let constraints = read_constraints(&text, &netlist, &library, &self.sdc)
            .map_err(|error| error.message)?;
        let spef = self.spef.as_deref().map(read_spef).transpose()?;
        with(&Design {
            library: &library,
            netlist,
            constraints,
            spef,
        })
    }
}

/// The Liberty library at `path`.
pub fn read_library(path: &Path) -> Result<Library, String> {
    let text = read(path)?;
    let ast = parse_library(&text).map_err(located(path))?;
    Library::from_ast(&ast).map_err(located(path))
}

/// The SPEF file at `path`.
pub fn read_spef(path: &Path) -> Result<Spef, String> {
    spef::parse(&read(path)?).map_err(located(path))
}

/// `source` linked against `library`, from the module `top` or, without it,
/// the one that no module of the file instantiates.
pub fn link_source<'a>(
    source: &Source<'_>,
    top: Option<&str>,
    library: &'a Library,
    path: &Path,
) -> Result<Netlist<'a>, String> {
    // Modules that do not instantiate one another are no hierarchy, and the
    // first of them is timed.
    let hierarchical = source
        .modules
        .iter()
        .flat_map(|module| &module.instances)
        .any(|instance| {
            library.cell(instance.cell).is_none() && source.module(instance.cell).is_some()
        });
    let first = source.modules.first().filter(|_| !hierarchical);
    let top = top.or(first.map(|module| module.name));
    link_design(source, top, library).map_err(located(path))
}

/// Why [`read_constraints`] failed.
pub struct ConstraintError {
    /// The diagnostic, naming the SDC file.
    pub message: String,
    /// Whether the library's cells or arcs are what was being looked at, so
    /// that the fault may be in the Liberty file and not in the SDC file.
    pub library: bool,
}

/// The constraints of the SDC `text`, read from `path`, in the units and with
/// the cells of `library`.
pub fn read_constraints(
    text: &str,
    netlist: &Netlist<'_>,
    library: &Library,
    path: &Path,
) -> Result<TimingConstraints, ConstraintError> {
    let sdc = sdc::parse(text, netlist, library).map_err(|error| ConstraintError {
        library: matches!(
            error.kind,
            SdcErrorKind::UnknownLibCell { .. }
                | SdcErrorKind::UnknownLibPin { .. }
                | SdcErrorKind::DrivingPinNeeded { .. }
                | SdcErrorKind::NoDrivingArc { .. }
                | SdcErrorKind::NoTimingArc { .. }
        ),
        message: located(path)(error),
    })?;
    TimingConstraints::try_from(&sdc).map_err(|error| ConstraintError {
        library: matches!(
            error,
            SdcConversionError::ClockGraph { .. }
                | SdcConversionError::MissingMaster { .. }
                | SdcConversionError::AmbiguousMaster { .. }
        ),
        message: named(path)(error),
    })
}

pub fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(named(path))
}

/// An error that starts with its `line:column`, in the file at `path`.
pub fn located<E: Display>(path: &Path) -> impl Fn(E) -> String + '_ {
    move |error| format!("{}:{error}", path.display())
}

/// An error about the file at `path` that states no position.
pub fn named<E: Display>(path: &Path) -> impl Fn(E) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}
