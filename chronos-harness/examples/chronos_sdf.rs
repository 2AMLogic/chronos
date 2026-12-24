//! Runs `chronos::sta` on a fixture and prints its SDF file.
//!
//! ```text
//! cargo run -p chronos-harness --example chronos_sdf -- <fixture>
//! ```
//!
//! The analysis is the one `chronos_report` prints a JSON report of: the
//! fixture under its SDC constraints, with its SPEF parasitics if it has
//! any. `chronos::sdf::write` turns its annotations into the file. This is
//! how the `golden.sdf` of each fixture was produced:
//!
//! ```sh
//! cargo run -q -p chronos-harness --example chronos_sdf -- inv_chain \
//!   > fixtures/inv_chain/golden.sdf
//! ```
//!
//! `tests/sdf.rs` compares the committed file with the analysis byte for
//! byte, and the arc delays on it with the hand-derived report.

use std::error::Error;
use std::process::ExitCode;

fn main() -> ExitCode {
    let names: Vec<String> = std::env::args().skip(1).collect();
    let [name] = names.as_slice() else {
        eprintln!("usage: chronos_sdf <fixture>");
        return ExitCode::from(2);
    };
    let Some(fixture) = chronos_harness::fixtures::ALL
        .iter()
        .find(|f| f.name == name.as_str())
    else {
        eprintln!(
            "unknown fixture; choose from: {}",
            chronos_harness::fixtures::ALL
                .iter()
                .map(|f| f.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
        return ExitCode::from(2);
    };
    match sdf(fixture) {
        Ok(file) => {
            print!("{file}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}: {error}", fixture.name);
            ExitCode::FAILURE
        }
    }
}

/// The SDF file of `chronos::sta` on `fixture`.
fn sdf(fixture: &chronos_harness::fixtures::Fixture) -> Result<String, Box<dyn Error>> {
    use chronos::graph::build;
    use chronos::liberty::{parse as parse_library, Library};
    use chronos::netlist::{link, parse};
    use chronos::sta::TimingConstraints;
    use chronos::{sdc, sdf, spef, sta};

    let library = Library::from_ast(&parse_library(&std::fs::read_to_string(
        chronos_harness::fixtures::cells(),
    )?)?)?;
    let source = std::fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, &library)?;
    let graph = build(&netlist)?;
    let source = std::fs::read_to_string(fixture.sdc())?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, &library)?)?;
    let result = match fixture.spef() {
        Some(path) => {
            let parasitics = spef::parse(&std::fs::read_to_string(path)?)?;
            sta::analyze_with_spef(&netlist, &graph, &constraints, &parasitics)?
        }
        None => sta::analyze(&netlist, &graph, &constraints)?,
    };
    Ok(sdf::write(&netlist, &result.annotations)?)
}
