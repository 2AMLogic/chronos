//! Runs `chronos::sta` on a fixture and prints the result.
//!
//! ```text
//! cargo run -p chronos-harness --example chronos_report -- <fixture> [--wire-model <model>]
//! ```
//!
//! The JSON timing report of the analysis is printed with every time and
//! capacitance rounded to the four decimals a report of the oracle carries.
//! This is how the `golden.json` of a fixture with parasitics was produced:
//! the oracle has no delay calculator with the wire model of `chronos::sta`,
//! so its report cannot be that golden report. `tests/golden.rs` checks the
//! file against the numbers derived by hand in the fixture's `README.md`.
//!
//! `--wire-model` is `elmore`, the default, or `two-moment`
//! (`chronos::sta::WireModel`), and matters to a fixture with parasitics
//! alone. The slews are those of the fixture library, between its own
//! thresholds.

use chronos::graph::build;
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sta::{self, TimingConstraints, WireModel};
use chronos::{sdc, spef};
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::report::{PathPoint, TimingReport};
use std::error::Error;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (name, wire_model) = match args.as_slice() {
        [name] => (name, WireModel::default()),
        [name, flag, model] if flag == "--wire-model" => {
            let wire_model = match model.as_str() {
                "elmore" => WireModel::Elmore,
                "two-moment" => WireModel::TwoMoment,
                _ => {
                    eprintln!("unknown wire model {model:?}: elmore or two-moment");
                    return ExitCode::from(2);
                }
            };
            (name, wire_model)
        }
        _ => {
            eprintln!("usage: chronos_report <fixture> [--wire-model <model>]");
            return ExitCode::from(2);
        }
    };
    let Some(fixture) = fixtures::ALL.iter().find(|f| f.name == name.as_str()) else {
        eprintln!(
            "unknown fixture; choose from: {}",
            fixtures::ALL
                .iter()
                .map(|f| f.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
        return ExitCode::from(2);
    };
    match report(fixture, wire_model) {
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
/// with its SPEF parasitics if it has any timed by `wire_model`, rounded to
/// four decimals.
fn report(fixture: &Fixture, wire_model: WireModel) -> Result<TimingReport, Box<dyn Error>> {
    let library = std::fs::read_to_string(fixtures::cells())?;
    let library = Library::from_ast(&parse_library(&library)?)?;
    let source = std::fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, &library)?;
    let source = std::fs::read_to_string(fixture.sdc())?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, &library)?)?;
    let graph = build(&netlist)?;
    let options = sta::AnalysisOptions {
        wire_model,
        slew_thresholds: library.slew_thresholds,
    };
    let parasitics = match fixture.spef() {
        Some(path) => Some(spef::parse(&std::fs::read_to_string(path)?)?),
        None => None,
    };
    let result = sta::analyze_with_options(
        &netlist,
        &graph,
        &constraints,
        parasitics.as_ref(),
        &options,
    )?;
    let mut report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    report.worst_negative_slack_ps = rounded(report.worst_negative_slack_ps);
    report.total_negative_slack_ps = rounded(report.total_negative_slack_ps);
    for endpoint in &mut report.endpoints {
        endpoint.slack_ps = rounded(endpoint.slack_ps);
        endpoint.arrival_ps = rounded(endpoint.arrival_ps);
        endpoint.required_ps = rounded(endpoint.required_ps);
    }
    for path in &mut report.paths {
        path.slack_ps = rounded(path.slack_ps);
        path.arrival_ps = rounded(path.arrival_ps);
        path.required_ps = rounded(path.required_ps);
        for point in path.points.iter_mut().chain(&mut path.capture_points) {
            round_point(point);
        }
        for adjustment in &mut path.adjustments {
            adjustment.delay_ps = rounded(adjustment.delay_ps);
        }
    }
    report.validate()?;
    Ok(report)
}

fn round_point(point: &mut PathPoint) {
    point.arrival_ps = rounded(point.arrival_ps);
    point.delay_ps = rounded(point.delay_ps);
    point.slew_ps = point.slew_ps.map(rounded);
    point.cap_ff = point.cap_ff.map(rounded);
}

/// `value` to the nearest 0.0001.
fn rounded(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}
