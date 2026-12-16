//! Runs the OpenSTA oracle on a fixture and prints the result.
//!
//! ```text
//! cargo run -p chronos-harness --example sta_report -- <fixture> [--raw]
//! ```
//!
//! Without `--raw` the JSON timing report parsed out of the oracle's text is
//! printed, which is how the `golden.json` of each fixture was produced.
//! With `--raw` the text the oracle printed is shown as is. The executable is
//! taken from `OPENSTA_BIN`, else `sta` on `PATH`.

use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{OpenSta, StaRun};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut raw = false;
    let mut names = Vec::new();
    for arg in std::env::args().skip(1) {
        if arg == "--raw" {
            raw = true;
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
        let run = StaRun::new(fixture.top())
            .liberty(fixtures::cells())
            .verilog(fixture.verilog())
            .sdc(fixture.sdc());
        if raw {
            let scratch =
                std::env::temp_dir().join(format!("chronos-harness-example-{}.tcl", fixture.name));
            std::fs::write(&scratch, run.command_file()).unwrap();
            let status = std::process::Command::new(std::path::absolute(sta.path()).unwrap())
                .args(["-no_init", "-no_splash", "-exit"])
                .arg(&scratch)
                .status()
                .unwrap();
            let _ = std::fs::remove_file(&scratch);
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
