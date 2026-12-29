//! Runs `chronos::sta` on a fixture and prints the result.
//!
//! ```text
//! cargo run -p chronos-harness --example chronos_report -- <fixture> [--wire-model <model>]
//!     [--no-clock-reconvergence]
//! ```
//!
//! The JSON timing report of the analysis is printed with every time and
//! capacitance rounded to the four decimals a report of the oracle carries.
//! This is how the `golden.json` of a fixture with parasitics was produced:
//! the oracle has no delay calculator with the wire model of `chronos::sta`,
//! so its report cannot be that golden report. `tests/golden.rs` checks the
//! file against the numbers derived by hand in the fixture's `README.md`.
//!
//! `--wire-model` is `elmore`, the default, `two-moment`,
//! `two-moment-ramp`, `effective-capacitance`,
//! `effective-capacitance-ramp` or `effective-capacitance-ramp-wire`
//! (`chronos::sta::WireModel`), and matters to
//! a fixture with parasitics alone. The slews are those of the fixture
//! library, between its own thresholds. `--no-clock-reconvergence` times the
//! design without giving the clock reconvergence pessimism back to a check
//! between two registers (`chronos::sta::AnalysisOptions::clock_reconvergence`,
//! on by default).

use chronos::sta::{AnalysisOptions, WireModel};
use chronos_harness::design;
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::report::TimingReport;
use std::error::Error;
use std::process::ExitCode;

fn main() -> ExitCode {
    let usage = || {
        eprintln!(
            "usage: chronos_report <fixture> [--wire-model <model>] [--no-clock-reconvergence]"
        );
        ExitCode::from(2)
    };
    let mut names = Vec::new();
    let mut wire_model = WireModel::default();
    let mut clock_reconvergence = true;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-clock-reconvergence" => clock_reconvergence = false,
            "--wire-model" => {
                let Some(model) = args.next() else {
                    return usage();
                };
                wire_model = match model.as_str() {
                    "elmore" => WireModel::Elmore,
                    "two-moment" => WireModel::TwoMoment,
                    "two-moment-ramp" => WireModel::TwoMomentRamp,
                    "effective-capacitance" => WireModel::EffectiveCapacitance,
                    "effective-capacitance-ramp" => WireModel::EffectiveCapacitanceRamp,
                    "effective-capacitance-ramp-wire" => WireModel::EffectiveCapacitanceRampWire,
                    _ => {
                        eprintln!(
                            "unknown wire model {model:?}: elmore, two-moment, two-moment-ramp, effective-capacitance, effective-capacitance-ramp or effective-capacitance-ramp-wire"
                        );
                        return ExitCode::from(2);
                    }
                };
            }
            _ => names.push(arg),
        }
    }
    let [name] = names.as_slice() else {
        return usage();
    };
    let Some(fixture) = fixtures::by_name(name) else {
        eprintln!("{}", fixtures::unknown_fixture());
        return ExitCode::from(2);
    };
    match report(fixture, wire_model, clock_reconvergence) {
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

/// The report of `chronos::sta` on `fixture`, under its SDC constraints and
/// with its SPEF parasitics if it has any timed by `wire_model`, giving back
/// the clock reconvergence pessimism where `clock_reconvergence` is set,
/// rounded to four decimals.
fn report(
    fixture: &Fixture,
    wire_model: WireModel,
    clock_reconvergence: bool,
) -> Result<TimingReport, Box<dyn Error>> {
    let library = design::library()?;
    let options = AnalysisOptions {
        wire_model,
        clock_reconvergence,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    design::with_design(fixture, &library, fixture.sdc(), |netlist, constraints| {
        let result = design::analyze(netlist, fixture, &constraints, &options)?;
        let mut report = TimingReport::from_sta(&netlist.module, &constraints, &result);
        report.round();
        report.validate()?;
        Ok(report)
    })
}
