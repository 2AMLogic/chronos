//! Runs the OpenSTA oracle on a fixture and prints the result.
//!
//! ```text
//! cargo run -p chronos-harness --example sta_report -- <fixture> [--raw]
//!     [--delay-calculator <name>]
//! cargo run -p chronos-harness --example sta_report -- <path/to/file.sdc> [--raw]
//! ```
//!
//! Without `--raw` the JSON timing report parsed out of the oracle's text is
//! printed, which is how the `golden.json` of each fixture without
//! parasitics was produced. With `--raw` the text the oracle printed is shown
//! as is. A fixture with parasitics is run with its SPEF file, and
//! `--delay-calculator` chooses the oracle's delay calculator in place of its
//! default. An argument that names an `.sdc` file times the netlist of the
//! fixture directory the file is in or under, such as the exception cases
//! under `<fixture>/exceptions/`, with that file in place of the fixture's
//! own. The executable is taken from `OPENSTA_BIN`, else `sta` on `PATH`.

use chronos_harness::fixtures;
use chronos_harness::opensta::{OpenSta, StaRun};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut raw = false;
    let mut delay_calculator = None;
    let mut names = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--raw" {
            raw = true;
        } else if arg == "--delay-calculator" {
            let Some(name) = args.next() else {
                eprintln!("--delay-calculator needs the name of a delay calculator");
                return ExitCode::from(2);
            };
            delay_calculator = Some(name);
        } else {
            names.push(arg);
        }
    }
    let mut runs: Vec<(String, StaRun)> = Vec::new();
    for name in &names {
        if name.ends_with(".sdc") {
            let Some(fixture) = fixtures::of_sdc(name) else {
                eprintln!(
                    "unknown constraint file; choose a fixture name or an .sdc file under one: {}",
                    name
                );
                return ExitCode::from(2);
            };
            let fixture = *fixture;
            let run = StaRun::new(fixture.top())
                .liberty(fixtures::cells())
                .verilog(fixture.verilog())
                .sdc(name);
            runs.push((name.clone(), run));
            continue;
        }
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
        let mut run = StaRun::new(fixture.top())
            .liberty(fixtures::cells())
            .verilog(fixture.verilog())
            .sdc(fixture.sdc());
        if let Some(spef) = fixture.spef() {
            run = run.spef(spef);
        }
        runs.push((fixture.name.to_owned(), run));
    }
    let chosen: Vec<(String, StaRun)> = if runs.is_empty() {
        fixtures::ALL
            .iter()
            .map(|fixture| {
                let mut run = StaRun::new(fixture.top())
                    .liberty(fixtures::cells())
                    .verilog(fixture.verilog())
                    .sdc(fixture.sdc());
                if let Some(spef) = fixture.spef() {
                    run = run.spef(spef);
                }
                (fixture.name.to_owned(), run)
            })
            .collect()
    } else {
        runs
    };
    let sta = match OpenSta::discover() {
        Ok(sta) => sta,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let Some(sta) = sta else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH");
        return ExitCode::SUCCESS;
    };
    for (name, mut run) in chosen {
        if let Some(calculator) = &delay_calculator {
            run = run.delay_calculator(calculator);
        }
        if raw {
            let status = sta.run_raw(&run).unwrap_or_else(|e| {
                eprintln!("{name}: {e}");
                std::process::exit(1);
            });
            if !status.success() {
                return ExitCode::FAILURE;
            }
            continue;
        }
        let out = sta.report(&run).unwrap_or_else(|e| {
            eprintln!("{name}: {e}");
            std::process::exit(1);
        });
        for warning in &out.warnings {
            eprintln!("{name}: {warning}");
        }
        if !out.errors.is_empty() {
            for error in &out.errors {
                eprintln!("{name}: {error}");
            }
            return ExitCode::FAILURE;
        }
        println!("{}", out.report.to_json().unwrap());
    }
    ExitCode::SUCCESS
}
