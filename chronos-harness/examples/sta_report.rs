//! Runs the OpenSTA oracle on a fixture and prints the result.
//!
//! ```text
//! cargo run -p chronos-harness --example sta_report -- <fixture> [--raw]
//!     [--delay-calculator <name>] [--write-sdf <file>]
//! ```
//!
//! Without `--raw` the JSON timing report parsed out of the oracle's text is
//! printed, which is how the `golden.json` of each fixture without
//! parasitics was produced. With `--raw` the text the oracle printed is shown
//! as is. With `--write-sdf` the run ends by writing the oracle's own SDF
//! file of the fixture, with six decimals, to `file`, and prints nothing:
//! this is how the captured SDF files of `tests/data/opensta/` were produced.
//! A fixture with parasitics is run with its SPEF file, and
//! `--delay-calculator` chooses the oracle's delay calculator in place of its
//! default. The executable is taken from `OPENSTA_BIN`, else `sta` on `PATH`.

use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{OpenSta, StaRun};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut raw = false;
    let mut delay_calculator = None;
    let mut write_sdf = None;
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
        } else if arg == "--write-sdf" {
            let Some(path) = args.next() else {
                eprintln!("--write-sdf needs the path of the file to write");
                return ExitCode::from(2);
            };
            write_sdf = Some(path);
        } else {
            names.push(arg);
        }
    }
    let chosen: Vec<&Fixture> = if names.is_empty() {
        fixtures::ALL.iter().collect()
    } else {
        match names
            .iter()
            .map(|name| fixtures::ALL.iter().find(|f| f.name == name.as_str()))
            .collect::<Option<Vec<_>>>()
        {
            Some(found) => found,
            None => {
                eprintln!(
                    "unknown fixture; choose from: {}",
                    fixtures::ALL
                        .iter()
                        .map(|f| f.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                return ExitCode::from(2);
            }
        }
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
    for fixture in chosen {
        let mut run = StaRun::new(fixture.top())
            .liberty(fixtures::cells())
            .verilog(fixture.verilog())
            .sdc(fixture.sdc());
        if let Some(spef) = fixture.spef() {
            run = run.spef(spef);
        }
        if let Some(name) = &delay_calculator {
            run = run.delay_calculator(name);
        }
        if let Some(path) = &write_sdf {
            // The oracle writes its file; what it prints is not captured.
            run = run.write_sdf(path).digits(6);
            let status = sta.run_raw(&run).unwrap_or_else(|e| {
                eprintln!("{}: {e}", fixture.name);
                std::process::exit(1);
            });
            if !status.success() {
                return ExitCode::FAILURE;
            }
            continue;
        }
        if raw {
            let status = sta.run_raw(&run).unwrap_or_else(|e| {
                eprintln!("{}: {e}", fixture.name);
                std::process::exit(1);
            });
            if !status.success() {
                return ExitCode::FAILURE;
            }
            continue;
        }
        let out = sta.report(&run).unwrap_or_else(|e| {
            eprintln!("{}: {e}", fixture.name);
            std::process::exit(1);
        });
        for warning in &out.warnings {
            eprintln!("{}: {warning}", fixture.name);
        }
        if !out.errors.is_empty() {
            for error in &out.errors {
                eprintln!("{}: {error}", fixture.name);
            }
            return ExitCode::FAILURE;
        }
        println!("{}", out.report.to_json().unwrap());
    }
    ExitCode::SUCCESS
}
