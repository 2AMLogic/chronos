//! The command line of `chronos`: `macro-model`, which writes the black-box
//! Liberty timing model of a block
//! ([`chronos::timing_model`](chronos::timing_model)).
//!
//! ```text
//! chronos macro-model --liberty cells.lib --verilog block.v --sdc block.sdc
//!             [--spef block.spef] [--top block]
//!             --slews 10,20,30,40 --loads 2,4,6,8
//!             [--reference-load out=6] --out dir
//! ```
//!
//! writes `dir/<block>_min.lib`, `dir/<block>_max.lib` and
//! `dir/<block>_summary.json`. The exit status is 0 when the three files are
//! written and 1 otherwise, with the reason on stderr.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_verilog};
use chronos::sdc;
use chronos::spef;
use chronos::sta::TimingConstraints;
use chronos::timing_model::{extract, MacroAxes, MacroRequest};

const USAGE: &str =
    "usage: chronos macro-model --liberty <leaf.lib> --verilog <block.v> --sdc <block.sdc> \
       [--spef <block.spef>] [--top <module>] --slews <ps,ps,...> --loads <fF,fF,...> \
       [--reference-load <port>=<fF>]... [--out <dir>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = match args.first().map(String::as_str) {
        Some("macro-model") => macro_model(&args[1..]),
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}");
            Ok(Vec::new())
        }
        Some(other) => Err(format!("unknown command {other:?}\n{USAGE}")),
        None => Err(format!("a command is needed\n{USAGE}")),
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

/// The files written by one run.
type Written = Vec<PathBuf>;

/// What one run reads.
struct Inputs {
    liberty: PathBuf,
    verilog: PathBuf,
    top: Option<String>,
    sdc: PathBuf,
    spef: Option<PathBuf>,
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
        liberty,
        verilog,
        top,
        sdc: sdc_path,
        spef: spef_path,
        slews: list(&slews, "slews", "ps")?,
        loads: list(&loads, "loads", "fF")?,
        reference_loads,
    };
    let model = model(&inputs).map_err(|error| error.to_string())?;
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
fn model(inputs: &Inputs) -> Result<chronos::timing_model::MacroModel, Box<dyn Error>> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
    };
    let library = Library::from_ast(&parse_library(&read(&inputs.liberty)?)?)?;
    let verilog = read(&inputs.verilog)?;
    let design = parse_verilog(&verilog)?;
    let module = match &inputs.top {
        Some(name) => design
            .module(name)
            .ok_or_else(|| format!("no module {name:?} in {}", inputs.verilog.display()))?,
        None => design
            .modules
            .first()
            .ok_or_else(|| format!("no module in {}", inputs.verilog.display()))?,
    };
    let netlist = link(module, &library)?;
    let sdc = read(&inputs.sdc)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let spef = match &inputs.spef {
        Some(path) => Some(spef::parse(&read(path)?)?),
        None => None,
    };
    Ok(extract(&MacroRequest {
        netlist: &netlist,
        library: &library,
        constraints: &constraints,
        spef: spef.as_ref(),
        axes: MacroAxes {
            slews_ps: inputs.slews.clone(),
            loads_ff: inputs.loads.clone(),
        },
        reference_loads_ff: inputs.reference_loads.clone(),
    })?)
}
