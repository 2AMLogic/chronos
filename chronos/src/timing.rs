//! `chronos report`, `chronos guidance` and `chronos sdf`: the static timing
//! analysis of a design, written as one document.

use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use chronos::cli::guidance::GuidanceReport;
use chronos::cli::report::TimingReport;
use chronos::graph::GraphError;
use chronos::liberty::Library;
use chronos::netlist::Netlist;
use chronos::pnr_guidance::{guidance, GuidanceOptions};
use chronos::sdf;
use chronos::spef::TreeError;
use chronos::sta::{
    self, AnalysisOptions, AnnotationError, StaError, TimingConstraints, TimingResult, WireModel,
};

use crate::corners::{self, CornerArgs};
use crate::input::{named, Design, DesignFiles};

/// The options every one of the three commands takes.
pub const COMMON_OPTIONS: &str = "--liberty <file> --verilog <file> --sdc <file> \
     [--spef <file>] [--top <module>] [--out <file>]";

/// The options `report` and `guidance` take beside [`COMMON_OPTIONS`].
pub const ANALYSIS_OPTIONS: &str = "[--wire-model <model>] [--no-clock-reconvergence]";

/// The options that take the place of `--liberty` and `--spef` for `report`
/// and `guidance` at several corners.
pub const CORNER_OPTIONS: &str = "--corner <name>=<liberty>... [--corner-spef <name>=<spef>]... \
     [--corner-reports] [--threads <n>]";

/// The names `--wire-model` takes.
const WIRE_MODELS: [(&str, WireModel); 6] = [
    ("elmore", WireModel::Elmore),
    ("two-moment", WireModel::TwoMoment),
    ("two-moment-ramp", WireModel::TwoMomentRamp),
    ("effective-capacitance", WireModel::EffectiveCapacitance),
    (
        "effective-capacitance-ramp",
        WireModel::EffectiveCapacitanceRamp,
    ),
    (
        "effective-capacitance-ramp-wire",
        WireModel::EffectiveCapacitanceRampWire,
    ),
];

/// The document a command writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Report,
    Guidance,
    Sdf,
}

impl Command {
    pub fn by_name(name: &str) -> Option<Self> {
        match name {
            "report" => Some(Self::Report),
            "guidance" => Some(Self::Guidance),
            "sdf" => Some(Self::Sdf),
            _ => None,
        }
    }

    pub fn usage(self) -> String {
        match self {
            Self::Report => Self::analysis_usage("report"),
            Self::Guidance => Self::analysis_usage("guidance"),
            Self::Sdf => format!("chronos sdf {COMMON_OPTIONS}"),
        }
    }

    /// The usage of both forms of `report` and `guidance`.
    fn analysis_usage(name: &str) -> String {
        format!(
            "chronos {name} {COMMON_OPTIONS} {ANALYSIS_OPTIONS}\n       \
             chronos {name} {CORNER_OPTIONS} --verilog <file> --sdc <file> \
             [--top <module>] [--out <file>] {ANALYSIS_OPTIONS}"
        )
    }
}

/// Analyzes the design the arguments name and writes the document of
/// `command`. A negative slack is a result of the analysis, not a failure.
pub fn run(command: Command, args: &[String]) -> Result<(), String> {
    let usage = || format!("usage: {}", command.usage());
    let mut liberty: Option<PathBuf> = None;
    let mut verilog: Option<PathBuf> = None;
    let mut sdc: Option<PathBuf> = None;
    let mut spef: Option<PathBuf> = None;
    let mut top: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut wire_model = WireModel::default();
    let mut clock_reconvergence = true;
    let mut corner_args = CornerArgs::default();
    // `sdf` states the delays of one corner under the default analysis.
    let timed = command != Command::Sdf;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = |what: &str| -> Result<&String, String> {
            rest.next()
                .ok_or_else(|| format!("{flag} needs {what}\n{}", usage()))
        };
        match flag.as_str() {
            "--liberty" => liberty = Some(value("a Liberty library")?.into()),
            "--verilog" => verilog = Some(value("a Verilog netlist")?.into()),
            "--sdc" => sdc = Some(value("an SDC file")?.into()),
            "--spef" => spef = Some(value("a SPEF file")?.into()),
            "--top" => top = Some(value("a module name")?.clone()),
            "--out" => out = Some(value("a file")?.into()),
            "--wire-model" if timed => {
                let name = value("a wire model")?;
                wire_model = WIRE_MODELS
                    .iter()
                    .find(|(known, _)| known == name)
                    .map(|&(_, model)| model)
                    .ok_or_else(|| {
                        let known: Vec<&str> = WIRE_MODELS.iter().map(|&(name, _)| name).collect();
                        format!("unknown wire model {name:?}: {}", known.join(", "))
                    })?;
            }
            "--no-clock-reconvergence" if timed => clock_reconvergence = false,
            "--corner" if timed => corner_args.corner(value("<name>=<liberty>")?),
            "--corner-spef" if timed => corner_args.spef(value("<name>=<spef>")?),
            "--corner-reports" if timed => corner_args.reports = true,
            "--threads" if timed => {
                let text = value("a number of threads")?;
                let threads: NonZeroUsize = text
                    .parse()
                    .map_err(|_| format!("--threads takes a number of at least 1, not {text:?}"))?;
                corner_args.threads = Some(threads);
            }
            other => return Err(format!("unknown argument {other:?}\n{}", usage())),
        }
    }
    if corner_args.given() {
        corner_args
            .need_corner()
            .map_err(|error| format!("{error}\n{}", usage()))?;
        if liberty.is_some() || spef.is_some() {
            return Err(format!(
                "--corner takes the place of --liberty and --spef\n{}",
                usage()
            ));
        }
        let (Some(verilog), Some(sdc)) = (verilog, sdc) else {
            return Err(format!("--verilog and --sdc are needed\n{}", usage()));
        };
        let options = AnalysisOptions {
            wire_model,
            clock_reconvergence,
            ..AnalysisOptions::default()
        };
        let write = match command {
            Command::Guidance => corners::guidance,
            _ => corners::report,
        };
        let document = write(corner_args, &verilog, &sdc, top.as_deref(), &options)?;
        return write_document(out, &document);
    }
    let (Some(liberty), Some(verilog), Some(sdc)) = (liberty, verilog, sdc) else {
        return Err(format!(
            "--liberty, --verilog and --sdc are needed\n{}",
            usage()
        ));
    };
    let files = DesignFiles {
        liberty,
        verilog,
        sdc,
        spef,
        top,
    };
    let document = files.with_design(|design| {
        let options = AnalysisOptions {
            wire_model,
            clock_reconvergence,
            slew_thresholds: design.library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        let result = analyze(&files, design, &options)?;
        document(command, design, &result)
    })?;
    write_document(out, &document)
}

/// Writes the document to `out`, or to stdout.
fn write_document(out: Option<PathBuf>, document: &str) -> Result<(), String> {
    match out {
        Some(path) => std::fs::write(&path, document).map_err(named(&path)),
        None => {
            let mut stdout = std::io::stdout().lock();
            stdout
                .write_all(document.as_bytes())
                .and_then(|()| stdout.flush())
                .map_err(|error| format!("stdout: {error}"))
        }
    }
}

/// Name the input when the error identifies one source. Otherwise keep the
/// engine's diagnostic about the design object.
fn analyze(
    files: &DesignFiles,
    design: &Design<'_>,
    options: &AnalysisOptions,
) -> Result<TimingResult, String> {
    sta::analyze_with_options(
        &design.netlist,
        &design.constraints,
        design.spef.as_ref(),
        options,
    )
    .map_err(|error| {
        let fault = Fault {
            liberty: &files.liberty,
            spef: files.spef.as_deref(),
            sdc: &files.sdc,
            netlist: &design.netlist,
            library: design.library,
            constraints: &design.constraints,
        };
        match fault.file(&error) {
            Some(path) => named(path)(error),
            None => error.to_string(),
        }
    })
}

/// What an analysis ran on, to tell which file its error is about.
pub struct Fault<'a> {
    pub liberty: &'a Path,
    pub spef: Option<&'a Path>,
    pub sdc: &'a Path,
    pub netlist: &'a Netlist<'a>,
    pub library: &'a Library,
    pub constraints: &'a TimingConstraints,
}

impl<'a> Fault<'a> {
    /// The one input file at fault, where the error identifies one.
    pub fn file(&self, error: &StaError) -> Option<&'a Path> {
        match error {
            StaError::Annotation(
                AnnotationError::NotATree {
                    error: TreeError::InvalidExtraCap { .. },
                    ..
                }
                | AnnotationError::WireLoad { .. },
            ) => None,
            StaError::Annotation(_) => self.spef,
            StaError::Graph(
                GraphError::NoRelatedPin { .. } | GraphError::UnknownRelatedPin { .. },
            )
            | StaError::MissingTable { .. }
            | StaError::InvalidTransition { .. }
            | StaError::DelayVariable { .. }
            | StaError::ConstraintVariable { .. }
            | StaError::SlewThresholds { .. } => Some(self.liberty),
            StaError::NegativeCapacitance { value, .. } => self.load_source(*value),
            StaError::NoEdges { .. }
            | StaError::NonPositivePeriod { .. }
            | StaError::InvalidDerate { .. }
            | StaError::ConflictingWireLoads { .. }
            | StaError::UnknownInputPort { .. }
            | StaError::UnknownOutputPort { .. }
            | StaError::UnknownNet { .. }
            | StaError::UnknownClock { .. }
            | StaError::UnknownClockSource { .. }
            | StaError::UnconstrainedClockSource { .. }
            | StaError::SharedClockSource { .. }
            | StaError::UnsupportedException { .. }
            | StaError::ExceptionBudget { .. } => Some(self.sdc),
            _ => None,
        }
    }

    /// A negative capacitance can come from a wire or port load in the SDC,
    /// or a receiver pin in Liberty. Both can state the same value.
    fn load_source(&self, value: f64) -> Option<&'a Path> {
        let constraints = self.constraints;
        let sdc = constraints.wire_caps.values().any(|&cap| cap == value)
            || constraints
                .outputs
                .values()
                .any(|port| port.pin_load == value);
        let liberty = self.netlist.instances.iter().any(|instance| {
            let cell = self.library.cell(&instance.cell.name);
            instance.pins.iter().any(|connection| {
                cell.and_then(|cell| cell.pin(&connection.pin.name))
                    .is_some_and(|pin| {
                        [pin.capacitance, pin.rise_capacitance, pin.fall_capacitance]
                            .contains(&Some(value))
                    })
            })
        });
        match (sdc, liberty) {
            (true, false) => Some(self.sdc),
            (false, true) => Some(self.liberty),
            _ => None,
        }
    }
}

/// The text of the document of `command`, ending in a newline.
fn document(
    command: Command,
    design: &Design<'_>,
    result: &TimingResult,
) -> Result<String, String> {
    let netlist = &design.netlist;
    let json = |text: serde_json::Result<String>| {
        text.map(|text| text + "\n")
            .map_err(|error| error.to_string())
    };
    match command {
        Command::Report => {
            let mut report = TimingReport::from_sta(&netlist.module, &design.constraints, result);
            report.round();
            report.validate()?;
            json(report.to_json())
        }
        Command::Guidance => {
            let guidance = guidance(
                netlist,
                design.library,
                &design.constraints,
                result,
                &GuidanceOptions::default(),
            )
            .map_err(|error| error.to_string())?;
            let mut report = GuidanceReport::from_guidance(&netlist.module, &guidance);
            report.round_checked()?;
            json(report.to_json())
        }
        Command::Sdf => sdf::write(netlist, &result.annotations).map_err(|error| error.to_string()),
    }
}
