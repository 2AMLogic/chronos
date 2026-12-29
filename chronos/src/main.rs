//! The command line of `chronos`.
//!
//! `report`, `guidance` and `sdf` time a design and write its JSON timing
//! report, its JSON place-and-route guidance or its SDF file:
//!
//! ```text
//! chronos report --liberty cells.lib --verilog design.v --sdc design.sdc
//!             [--spef design.spef] [--top design] [--out report.json]
//!             [--wire-model elmore] [--no-clock-reconvergence]
//! chronos guidance <the same files and --out>
//! chronos sdf <the same files and --out>
//! ```
//!
//! `report` also times several corners in one run, `--corner` and
//! `--corner-spef` taking the place of `--liberty` and `--spef`, and writes
//! the merged report ([`chronos::cli::report::MergedReport`]):
//!
//! ```text
//! chronos report --corner slow=slow.lib --corner fast=fast.lib
//!             [--corner-spef slow=slow.spef] --verilog design.v --sdc design.sdc
//!             [--corner-reports] [--threads 2]
//! ```
//!
//! The document goes to stdout, or with `--out` to that file. The exit status
//! is 0 when the analysis completed and the document is written, whatever the
//! slack, and 1 otherwise, with the reason on stderr.
//!
//! The Verilog netlist may be hierarchical
//! ([`chronos::netlist::link_design`]). `--top` names the module to time;
//! without it the top is the one module that no module instantiates, and a
//! file with several of those is an error. In a file whose modules do not
//! instantiate one another the first is timed.
//!
//! `macro-model` writes the black-box Liberty timing model of a block
//! ([`chronos::timing_model`]):
//!
//! ```text
//! chronos macro-model --liberty cells.lib --verilog block.v --sdc block.sdc
//!             [--spef block.spef] [--top block]
//!             --slews 10,20,30,40 --loads 2,4,6,8
//!             [--reference-load out=6] --out dir
//! ```
//!
//! writes `dir/<block>_min.lib`, `dir/<block>_max.lib` and
//! `dir/<block>_summary.json`, and prints their paths. The exit status is 0
//! when the three files are written and 1 otherwise, with the reason on
//! stderr.

mod corner_workers;
mod corners;
mod input;
mod timing;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use chronos::timing_model::{extract, MacroAxes, MacroModel, MacroRequest};

use crate::input::DesignFiles;
use crate::timing::Command;

const USAGE: &str =
    "usage: chronos macro-model --liberty <leaf.lib> --verilog <block.v> --sdc <block.sdc> \
       [--spef <block.spef>] [--top <module>] --slews <ps,ps,...> --loads <fF,fF,...> \
       [--reference-load <port>=<fF>]... [--out <dir>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = match args.first().map(String::as_str) {
        Some("macro-model") => macro_model(&args[1..]),
        Some("--help" | "-h" | "help") => {
            println!("{}", usage());
            Ok(Vec::new())
        }
        Some(other) => match Command::by_name(other) {
            Some(command) => timing::run(command, &args[1..]).map(|()| Vec::new()),
            None => Err(format!("unknown command {other:?}\n{}", usage())),
        },
        None => Err(format!("a command is needed\n{}", usage())),
    };
    match run {
        Ok(written) => {
            for path in written {
                println!("{}", path.display());
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("chronos: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The usage of every command.
fn usage() -> String {
    let mut usage = USAGE.to_owned();
    for command in [Command::Report, Command::Guidance, Command::Sdf] {
        usage += "\n       ";
        usage += &command.usage();
    }
    usage
}

/// The files written by one run.
type Written = Vec<PathBuf>;

/// What one `macro-model` run reads.
struct Inputs {
    files: DesignFiles,
    slews: Vec<f64>,
    loads: Vec<f64>,
    reference_loads: BTreeMap<String, f64>,
}

fn macro_model(args: &[String]) -> Result<Written, String> {
    let mut liberty: Option<PathBuf> = None;
    let mut verilog: Option<PathBuf> = None;
    let mut sdc_path: Option<PathBuf> = None;
    let mut spef_path: Option<PathBuf> = None;
    let mut top: Option<String> = None;
    let mut slews: Option<String> = None;
    let mut loads: Option<String> = None;
    let mut reference_loads: BTreeMap<String, f64> = BTreeMap::new();
    let mut out = PathBuf::from(".");
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = |what: &str| -> Result<&String, String> {
            rest.next()
                .ok_or_else(|| format!("{flag} needs {what}\n{USAGE}"))
        };
        match flag.as_str() {
            "--liberty" => liberty = Some(value("a Liberty library")?.into()),
            "--verilog" => verilog = Some(value("a Verilog netlist")?.into()),
            "--sdc" => sdc_path = Some(value("an SDC file")?.into()),
            "--spef" => spef_path = Some(value("a SPEF file")?.into()),
            "--top" => top = Some(value("a module name")?.clone()),
            "--slews" => slews = Some(value("a list of slews in ps")?.clone()),
            "--loads" => loads = Some(value("a list of loads in fF")?.clone()),
            "--reference-load" => {
                let spec = value("<port>=<fF>")?;
                let (port, load) = spec
                    .split_once('=')
                    .ok_or_else(|| format!("--reference-load takes <port>=<fF>, not {spec:?}"))?;
                let load: f64 = load
                    .parse()
                    .map_err(|_| format!("--reference-load takes a number of fF, not {load:?}"))?;
                reference_loads.insert(port.to_owned(), load);
            }
            "--out" => out = value("a directory")?.into(),
            other => return Err(format!("unknown argument {other:?}\n{USAGE}")),
        }
    }
    let (Some(liberty), Some(verilog), Some(sdc_path), Some(slews), Some(loads)) =
        (liberty, verilog, sdc_path, slews, loads)
    else {
        return Err(format!(
            "--liberty, --verilog, --sdc, --slews and --loads are needed\n{USAGE}"
        ));
    };
    let inputs = Inputs {
        files: DesignFiles {
            liberty,
            verilog,
            top,
            sdc: sdc_path,
            spef: spef_path,
        },
        slews: list(&slews, "slews", "ps")?,
        loads: list(&loads, "loads", "fF")?,
        reference_loads,
    };
    let model = model(&inputs)?;
    std::fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    let mut written = Vec::new();
    for view in &model.views {
        let path = out.join(view.file_name());
        std::fs::write(&path, &view.liberty)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        written.push(path);
    }
    let path = out.join(format!("{}_summary.json", model.cell));
    std::fs::write(&path, model.summary.to_json())
        .map_err(|error| format!("{}: {error}", path.display()))?;
    written.push(path);
    Ok(written)
}

/// A comma-separated list of numbers.
fn list(text: &str, what: &str, unit: &str) -> Result<Vec<f64>, String> {
    let values: Result<Vec<f64>, _> = text.split(',').map(str::trim).map(str::parse).collect();
    values.map_err(|_| format!("--{what} takes a list of {unit}, not {text:?}"))
}

/// Reads the block and models it.
fn model(inputs: &Inputs) -> Result<MacroModel, String> {
    inputs.files.with_design(|design| {
        extract(&MacroRequest {
            netlist: &design.netlist,
            library: design.library,
            constraints: &design.constraints,
            spef: design.spef.as_ref(),
            axes: MacroAxes {
                slews_ps: inputs.slews.clone(),
                loads_ff: inputs.loads.clone(),
            },
            reference_loads_ff: inputs.reference_loads.clone(),
        })
        .map_err(|error| error.to_string())
    })
}
