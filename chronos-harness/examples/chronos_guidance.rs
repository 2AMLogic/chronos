//! Runs `chronos::pnr_guidance` on a fixture and prints its JSON.
//!
//! ```text
//! cargo run -p chronos-harness --example chronos_guidance -- <fixture>
//!     [--max-nets <n>] [--cell-groups] [--reference-slack <ps>] [--exponent <a>]
//!     [--no-clock-reconvergence]
//! ```
//!
//! The JSON timing guidance of the fixture under its SDC constraints, with
//! its SPEF parasitics if it has any timed by the default wire model, is
//! printed with every time, capacitance and drive resistance rounded to the
//! four decimals a report of the oracle carries. This is how the
//! `golden.guidance.json` of each fixture was produced:
//!
//! ```sh
//! cargo run -q -p chronos-harness --example chronos_guidance -- inv_chain \
//!   > fixtures/inv_chain/golden.guidance.json
//! ```
//!
//! `tests/guidance.rs` compares the committed file with a fresh run byte
//! for byte. `--max-nets` keeps the `n` most critical nets, `--cell-groups`
//! adds sizing groups and buffer candidates for repeater insertion,
//! `--reference-slack` sets `T_ref` of the criticality in ps, and
//! `--exponent` its `α`. `--no-clock-reconvergence` times the design without
//! giving the clock reconvergence pessimism back, as `chronos_report` does.

use chronos::pnr_guidance::GuidanceOptions;
use chronos::sta::AnalysisOptions;
use chronos_harness::{design, fixtures, guidance::GuidanceReport};
use std::error::Error;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut options = GuidanceOptions::default();
    let mut clock_reconvergence = true;
    let mut names = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        fn number<T: std::str::FromStr>(
            args: &mut impl Iterator<Item = String>,
            what: &str,
        ) -> Result<T, String> {
            args.next()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| format!("{what} needs a number"))
        }
        match arg.as_str() {
            "--max-nets" => match number::<usize>(&mut args, "--max-nets") {
                Ok(n) => options.max_nets = Some(n),
                Err(error) => return usage(&error),
            },
            "--cell-groups" => options.cell_groups = true,
            "--no-clock-reconvergence" => clock_reconvergence = false,
            "--reference-slack" => match number::<f64>(&mut args, "--reference-slack") {
                Ok(ps) => options.reference_slack_ps = Some(ps),
                Err(error) => return usage(&error),
            },
            "--exponent" => match number::<f64>(&mut args, "--exponent") {
                Ok(a) => options.criticality_exponent = a,
                Err(error) => return usage(&error),
            },
            name => names.push(name.to_owned()),
        }
    }
    let [name] = names.as_slice() else {
        return usage("one fixture name is needed");
    };
    let Some(fixture) = fixtures::by_name(name) else {
        eprintln!("{}", fixtures::unknown_fixture());
        return ExitCode::from(2);
    };
    match report(fixture, &options, clock_reconvergence) {
        Ok(report) => {
            println!("{}", report.to_json().unwrap());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}: {error}", fixture.name);
            ExitCode::FAILURE
        }
    }
}

fn usage(error: &str) -> ExitCode {
    eprintln!("{error}");
    eprintln!(
        "usage: chronos_guidance <fixture> [--max-nets <n>] [--cell-groups] \
         [--reference-slack <ps>] [--exponent <a>] [--no-clock-reconvergence]"
    );
    ExitCode::from(2)
}

/// The JSON guidance report of `chronos::pnr_guidance` on `fixture`, under
/// its SDC constraints and with its SPEF parasitics if it has any, rounded
/// to four decimals.
fn report(
    fixture: &fixtures::Fixture,
    options: &GuidanceOptions,
    clock_reconvergence: bool,
) -> Result<GuidanceReport, Box<dyn Error>> {
    let library = design::library()?;
    let analysis = AnalysisOptions {
        slew_thresholds: library.slew_thresholds,
        clock_reconvergence,
        ..AnalysisOptions::default()
    };
    let (netlist, constraints) = design::load(fixture, &library, fixture.sdc())?;
    let mut report = design::guidance(
        &netlist,
        &library,
        fixture,
        &constraints,
        &analysis,
        options,
    )?;
    report.round();
    Ok(report)
}
