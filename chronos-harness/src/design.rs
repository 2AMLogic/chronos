//! A fixture design loaded for `chronos::sta`.
//!
//! The examples and the tests load a fixture the same way: its Verilog
//! netlist linked against a cell library, the constraints of an SDC file
//! parsed against that netlist, and the timing analysis of the two. The
//! functions here hold that sequence once, for all of them; what a caller
//! makes of the analysis is its own. Nothing here computes timing:
//! [`analyze`] calls `chronos::sta`, as its callers did before, and
//! [`guidance`] calls `chronos::pnr_guidance` on its result.

use std::error::Error;
use std::path::Path;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist};
use chronos::sdc;
use chronos::spef;
use chronos::sta::{self, AnalysisOptions, TimingConstraints, TimingResult};

use crate::fixtures::{self, Fixture};
use crate::guidance::GuidanceReport;

/// The shared cell library of the fixtures, parsed.
pub fn library() -> Result<Library, Box<dyn Error>> {
    let source = std::fs::read_to_string(fixtures::cells())?;
    Ok(Library::from_ast(&parse_library(&source)?)?)
}

/// What `with` makes of `fixture`: its netlist linked against `library`,
/// and the constraints of the SDC file at `sdc`. That file is the fixture's
/// own, or one of its other constraint files for a caller that times the
/// fixture under that one instead.
///
/// The netlist borrows `library` and lives for the call alone, so `with`
/// returns what it owns of the design and never the netlist itself.
pub fn with_design<T>(
    fixture: &Fixture,
    library: &Library,
    sdc: impl AsRef<Path>,
    with: impl FnOnce(&Netlist<'_>, TimingConstraints) -> Result<T, Box<dyn Error>>,
) -> Result<T, Box<dyn Error>> {
    let source = std::fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, library)?;
    let source = std::fs::read_to_string(sdc)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, library)?)?;
    with(&netlist, constraints)
}

/// The analysis of the netlist of `fixture` under `constraints`: with the
/// extracted parasitics of its SPEF file if it has any, and with none else,
/// timed by `options`.
pub fn analyze(
    netlist: &Netlist<'_>,
    fixture: &Fixture,
    constraints: &TimingConstraints,
    options: &AnalysisOptions,
) -> Result<TimingResult, Box<dyn Error>> {
    let parasitics = match fixture.spef() {
        Some(path) => Some(spef::parse(&std::fs::read_to_string(path)?)?),
        None => None,
    };
    Ok(sta::analyze_with_options(
        netlist,
        constraints,
        parasitics.as_ref(),
        options,
    )?)
}

/// The timing guidance of the netlist of `fixture` under `constraints`:
/// the analysis [`analyze`] makes of it, read by `chronos::pnr_guidance`
/// under `guidance`, as the JSON report states it. The netlist must be
/// linked against `library`.
pub fn guidance(
    netlist: &Netlist<'_>,
    library: &Library,
    fixture: &Fixture,
    constraints: &TimingConstraints,
    options: &AnalysisOptions,
    guidance: &chronos::pnr_guidance::GuidanceOptions,
) -> Result<GuidanceReport, Box<dyn Error>> {
    let result = analyze(netlist, fixture, constraints, options)?;
    let guidance =
        chronos::pnr_guidance::guidance(netlist, library, constraints, &result, guidance)?;
    Ok(GuidanceReport::from_guidance(&netlist.module, &guidance))
}
