//! Runs the OpenSTA oracle's guidance queries on a design and prints them.
//!
//! ```text
//! cargo run -p chronos-harness --example sta_guidance -- <fixture> [--raw]
//!     [--delay-calculator <name>]
//! cargo run -p chronos-harness --example sta_guidance -- --top <module>
//!     --lib <file.lib> --verilog <file.v> --sdc <file.sdc> [--raw]
//! ```
//!
//! Without `--raw`, what the oracle states is printed, as
//! `chronos_harness::opensta` parses it: for each pin the worst path through
//! it under each analysis, the load of each net, and the drive limits
//! broken.
//! With `--raw` the text the oracle printed is shown as is; this is how the
//! captured guidance reports of `tests/data/opensta/guidance/` were taken
//! down. A fixture with parasitics is run with its SPEF file, and
//! `--delay-calculator` sets the oracle's delay calculator. The executable
//! is taken from `OPENSTA_BIN`, else `sta` on `PATH`.

use chronos::netlist::{Netlist, Terminal};
use chronos_harness::fixtures;
use chronos_harness::opensta::{OpenSta, StaRun};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    run(std::env::args().skip(1))
}

fn run(mut args: impl Iterator<Item = String>) -> ExitCode {
    let mut raw = false;
    let mut delay_calculator = None;
    let mut top = None;
    let mut lib = Vec::new();
    let mut verilog = Vec::new();
    let mut sdc = None;
    let mut names = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--raw" => raw = true,
            "--delay-calculator" => delay_calculator = args.next(),
            "--top" => top = args.next(),
            "--lib" => lib.extend(args.next().map(PathBuf::from)),
            "--verilog" => verilog.extend(args.next().map(PathBuf::from)),
            "--sdc" => sdc = args.next().map(PathBuf::from),
            name => names.push(name.to_owned()),
        }
    }
    let custom = match (top.as_deref(), lib.first(), verilog.first(), sdc.as_ref()) {
        (Some(top), Some(lib), Some(verilog), Some(sdc)) => Some((top, lib, verilog, sdc)),
        (Some(_), _, _, _) => {
            eprintln!("--top needs --lib, --verilog and --sdc");
            return ExitCode::from(2);
        }
        (None, _, _, _) => None,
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
    if let Some((top, first_lib, first_verilog, sdc)) = custom {
        let objects = match load(first_lib, first_verilog, top) {
            Ok(objects) => objects,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        };
        let mut run = StaRun::new(top).digits(6);
        for lib in &lib {
            run = run.liberty(lib);
        }
        for verilog in &verilog {
            run = run.verilog(verilog);
        }
        run = run.sdc(sdc);
        if let Some(calculator) = delay_calculator {
            run = run.delay_calculator(calculator);
        }
        return run_design(&sta, &run, top, &objects, raw);
    }
    let [name] = names.as_slice() else {
        eprintln!("usage: sta_guidance <fixture> [--raw] [--delay-calculator <name>]");
        return ExitCode::from(2);
    };
    let Some(fixture) = fixtures::by_name(name) else {
        eprintln!("{}", fixtures::unknown_fixture());
        return ExitCode::from(2);
    };
    let mut run = StaRun::of(fixture).digits(6);
    if let Some(calculator) = delay_calculator {
        run = run.delay_calculator(calculator);
    }
    let library = match chronos_harness::design::library() {
        Ok(library) => library,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let loaded = match chronos_harness::design::with_design(
        fixture,
        &library,
        fixture.sdc(),
        |netlist, _| Ok(pins_and_nets(netlist)),
    ) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    run_design(&sta, &run, fixture.top(), &loaded, raw)
}

/// The pins and the nets of a design, by name.
type Objects = (Vec<String>, Vec<String>);

/// Parses `lib` and `verilog`, links `top`, and lists its pins and nets.
fn load(lib: &Path, verilog: &Path, top: &str) -> Result<Objects, Box<dyn std::error::Error>> {
    let liberty = std::fs::read_to_string(lib)?;
    let library = chronos::liberty::Library::from_ast(&chronos::liberty::parse(&liberty)?)?;
    let source = std::fs::read_to_string(verilog)?;
    let design = chronos::netlist::parse(&source)?;
    let module = design.module(top).ok_or("no such module")?;
    Ok(pins_and_nets(&chronos::netlist::link(module, &library)?))
}

/// The pins and the nets of a linked netlist, by name and in its order.
fn pins_and_nets(netlist: &Netlist<'_>) -> Objects {
    let pins = netlist
        .instances
        .iter()
        .enumerate()
        .flat_map(|(instance, cell)| {
            cell.pins
                .iter()
                .enumerate()
                .filter_map(move |(pin, connection)| {
                    connection
                        .net
                        .map(|_| netlist.report_name(Terminal::Pin { instance, pin }))
                })
        })
        .chain(
            netlist
                .nets
                .iter()
                .filter(|bit| bit.port.is_some())
                .map(|bit| bit.name.clone()),
        )
        .collect();
    let nets = netlist.nets.iter().map(|bit| bit.name.clone()).collect();
    (pins, nets)
}

fn run_design(sta: &OpenSta, run: &StaRun, name: &str, objects: &Objects, raw: bool) -> ExitCode {
    let (pins, nets) = objects;
    let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
    let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
    if raw {
        return match sta.guidance_raw(run, &pins, &nets) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{name}: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let out = match sta.guidance(run, &pins, &nets) {
        Ok(out) => out,
        Err(error) => {
            eprintln!("{name}: {error}");
            return ExitCode::FAILURE;
        }
    };
    for warning in &out.warnings {
        eprintln!("{name}: {warning}");
    }
    if !out.errors.is_empty() {
        for error in &out.errors {
            eprintln!("{name}: {error}");
        }
        return ExitCode::FAILURE;
    }
    println!("{:#?}", out.guidance);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_design_requires_liberty_verilog_and_sdc() {
        for provided in [
            ["--lib", "test.lib", "--sdc", "test.sdc"],
            ["--verilog", "test.v", "--sdc", "test.sdc"],
            ["--lib", "test.lib", "--verilog", "test.v"],
        ] {
            let args = ["--top", "top"]
                .into_iter()
                .chain(provided)
                .map(str::to_owned);
            assert_eq!(run(args), ExitCode::from(2));
        }
    }
}
