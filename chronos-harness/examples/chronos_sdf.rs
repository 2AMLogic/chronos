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
    use chronos::sdf;
    use chronos::sta::AnalysisOptions;
    use chronos_harness::design;

    let library = design::library()?;
    design::with_design(fixture, &library, fixture.sdc(), |netlist, constraints| {
        let result = design::analyze(netlist, fixture, &constraints, &AnalysisOptions::default())?;
        Ok(sdf::write(netlist, &result.annotations)?)
    })
}
