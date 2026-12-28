//! Runs the OpenSTA oracle on a fixture and prints the result.
//!
//! ```text
//! cargo run -p chronos-harness --example sta_report -- <fixture> [--raw]
//!     [--delay-calculator <name>] [--write-sdf <file>]
//! cargo run -p chronos-harness --example sta_report -- <path/to/file.sdc> [--spef <file.spef>] [--raw]
//! cargo run -p chronos-harness --example sta_report -- --top <module>
//!     --lib <file.lib> --verilog <file.v> --sdc <file.sdc>
//!     [--spef <file.spef>] [--preset-clear-arcs] [--raw] [--write-sdf <file>]
//!     [--clock-limits] [--no-crpr]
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
//! default. `--spef` reads that file in place of the fixture's own, or beside
//! the constraints of a fixture that has none. An argument that names an
//! `.sdc` file times the netlist of the
//! fixture directory the file is in or under, such as the exception cases
//! under `<fixture>/exceptions/`, with that file in place of the fixture's
//! own. `--top` with `--lib`, `--verilog` and `--sdc` times a design of the
//! harness's own instead of a fixture, as `tests/data/opensta/clear_preset/`
//! is; `--preset-clear-arcs` then has the oracle search the `clear` and
//! `preset` arcs of the library, which the run of a fixture does when the
//! fixture says it has some. `--clock-limits` prints the minimum pulse width
//! and minimum period violations of the oracle instead of paths, as
//! `tests/data/opensta/clock_limits/` holds them. `--no-crpr` turns off the
//! oracle's clock reconvergence pessimism removal. The executable is taken from `OPENSTA_BIN`, else
//! `sta` on `PATH`.

use chronos_harness::fixtures;
use chronos_harness::opensta::{OpenSta, StaRun};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut raw = false;
    let mut delay_calculator = None;
    let mut write_sdf = None;
    let mut preset_clear_arcs = false;
    let mut clock_limits = false;
    let mut no_crpr = false;
    let mut own: Option<(String, StaRun)> = None;
    let mut top = None;
    let mut lib = Vec::new();
    let mut verilog = Vec::new();
    let mut sdc = None;
    let mut spef = None;
    let mut names = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--raw" {
            raw = true;
        } else if arg == "--preset-clear-arcs" {
            preset_clear_arcs = true;
        } else if arg == "--clock-limits" {
            clock_limits = true;
        } else if arg == "--no-crpr" {
            no_crpr = true;
        } else if arg == "--top" {
            top = args.next();
        } else if arg == "--lib" {
            lib.extend(args.next().map(PathBuf::from));
        } else if arg == "--verilog" {
            verilog.extend(args.next().map(PathBuf::from));
        } else if arg == "--sdc" {
            sdc = args.next().map(PathBuf::from);
        } else if arg == "--spef" {
            spef = args.next().map(PathBuf::from);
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
    match (top.as_deref(), lib.first(), verilog.first(), sdc.as_ref()) {
        (Some(top), Some(_), Some(_), Some(_)) => {
            let mut run = StaRun::new(top).preset_clear_arcs(preset_clear_arcs);
            for lib in &lib {
                run = run.liberty(lib);
            }
            for verilog in &verilog {
                run = run.verilog(verilog);
            }
            own = Some((top.to_owned(), run.sdc(sdc.expect("--sdc"))));
        }
        (Some(_), _, _, _) => {
            eprintln!("--top needs --lib, --verilog and --sdc");
            return ExitCode::from(2);
        }
        (None, _, _, _) => {}
    }
    if names.is_empty() && own.is_none() {
        names = fixtures::ALL.iter().map(|f| f.name.to_owned()).collect();
    }
    let mut runs: Vec<(String, StaRun)> = Vec::new();
    runs.extend(own);
    for name in &names {
        if name.ends_with(".sdc") {
            let Some(fixture) = fixtures::of_sdc(name) else {
                eprintln!(
                    "unknown constraint file; choose a fixture name or an .sdc file under one: {}",
                    name
                );
                return ExitCode::from(2);
            };
            runs.push((name.clone(), StaRun::of(fixture).sdc(name)));
            continue;
        }
        let Some(fixture) = fixtures::by_name(name) else {
            eprintln!("{}", fixtures::unknown_fixture());
            return ExitCode::from(2);
        };
        runs.push((fixture.name.to_owned(), StaRun::of(fixture)));
    }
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
    for (name, mut run) in runs {
        if let Some(path) = &spef {
            run = run.spef(path);
        }
        if let Some(calculator) = &delay_calculator {
            run = run.delay_calculator(calculator);
        }
        if clock_limits {
            run = run.clock_limits();
        }
        if no_crpr {
            run = run.without_crpr();
        }
        if let Some(path) = &write_sdf {
            // The oracle writes its file; what it prints is not captured.
            run = run.write_sdf(path).digits(6);
        }
        if raw || clock_limits || write_sdf.is_some() {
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
