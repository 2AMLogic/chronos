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
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut raw = false;
    let mut delay_calculator = None;
    let mut top = None;
    let mut lib = Vec::new();
    let mut verilog = Vec::new();
    let mut sdc = None;
    let mut names = Vec::new();
    let mut args = std::env::args().skip(1);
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
    if let Some(top) = top {
        let Some(sdc) = &sdc else {
            eprintln!("--top needs --lib, --verilog and --sdc");
            return ExitCode::from(2);
        };
        let library = match load(&lib, &verilog, &top) {
            Ok(library) => library,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        };
        let mut run = StaRun::new(&top).digits(6);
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
        return run_design(&sta, &run, &top, &library.1, raw);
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
fn load(
    lib: &[PathBuf],
    verilog: &[PathBuf],
    top: &str,
) -> Result<(chronos::liberty::Library, Objects), Box<dyn std::error::Error>> {
    let library = {
        let source = std::fs::read_to_string(&lib[0])?;
        chronos::liberty::Library::from_ast(&chronos::liberty::parse(&source)?)?
    };
    let names = {
        let source = std::fs::read_to_string(&verilog[0])?;
        let design = chronos::netlist::parse(&source)?;
        let module = design.module(top).ok_or("no such module")?;
        // The netlist borrows the library and lives for the call alone; the
        // names are all that is kept.
        pins_and_nets(&chronos::netlist::link(module, &library)?)
    };
    Ok((library, names))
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
    println!("{:#?}", out.guidance);
    if !out.errors.is_empty() {
        for error in &out.errors {
            eprintln!("{name}: {error}");
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
