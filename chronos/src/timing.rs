//! `chronos report`, `chronos guidance` and `chronos sdf`: the static timing
//! analysis of a design, written as one document.

use std::io::Write;
use std::path::PathBuf;

use chronos::cli::guidance::GuidanceReport;
use chronos::cli::report::TimingReport;
use chronos::graph::GraphError;
use chronos::pnr_guidance::{guidance, GuidanceOptions};
use chronos::sdf;
use chronos::spef::TreeError;
use chronos::sta::{self, AnalysisOptions, AnnotationError, StaError, TimingResult, WireModel};

use crate::input::{named, Design, DesignFiles};

/// The options every one of the three commands takes.
pub const COMMON_OPTIONS: &str = "--liberty <file> --verilog <file> --sdc <file> \
     [--spef <file>] [--top <module>] [--out <file>]";

/// The options `report` takes beside [`COMMON_OPTIONS`].
pub const REPORT_OPTIONS: &str = "[--wire-model <model>] [--no-clock-reconvergence]";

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
            Self::Report => format!("chronos report {COMMON_OPTIONS} {REPORT_OPTIONS}"),
            Self::Guidance => format!("chronos guidance {COMMON_OPTIONS}"),
            Self::Sdf => format!("chronos sdf {COMMON_OPTIONS}"),
        }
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
            "--wire-model" if command == Command::Report => {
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
            "--no-clock-reconvergence" if command == Command::Report => clock_reconvergence = false,
            other => return Err(format!("unknown argument {other:?}\n{}", usage())),
        }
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
        let path = match &error {
            StaError::Annotation(
                AnnotationError::NotATree {
                    error: TreeError::InvalidExtraCap { .. },
                    ..
                }
                | AnnotationError::WireLoad { .. },
            ) => None,
            StaError::Annotation(_) => files.spef.as_ref(),
            StaError::Graph(
                GraphError::NoRelatedPin { .. } | GraphError::UnknownRelatedPin { .. },
            )
            | StaError::MissingTable { .. }
            | StaError::InvalidTransition { .. }
            | StaError::DelayVariable { .. }
            | StaError::ConstraintVariable { .. }
            | StaError::SlewThresholds { .. } => Some(&files.liberty),
            StaError::NegativeCapacitance { value, .. } => load_source(files, design, *value),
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
            | StaError::ExceptionBudget { .. } => Some(&files.sdc),
            _ => None,
        };
        match path {
            Some(path) => named(path)(error),
            None => error.to_string(),
        }
    })
}

/// A negative capacitance can come from a wire or port load in the SDC,
/// or a receiver pin in Liberty. Both can state the same value.
fn load_source<'a>(files: &'a DesignFiles, design: &Design<'_>, value: f64) -> Option<&'a PathBuf> {
    let constraints = &design.constraints;
    let sdc = constraints.wire_caps.values().any(|&cap| cap == value)
        || constraints
            .outputs
            .values()
            .any(|port| port.pin_load == value);
    let liberty = design
        .netlist
        .instances
        .iter()
        .flat_map(|instance| &instance.pins)
        .any(|pin| {
            let pin = pin.pin;
            [pin.capacitance, pin.rise_capacitance, pin.fall_capacitance].contains(&Some(value))
        });
    match (sdc, liberty) {
        (true, false) => Some(&files.sdc),
        (false, true) => Some(&files.liberty),
        _ => None,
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
            report.round();
            json(report.to_json())
        }
        Command::Sdf => sdf::write(netlist, &result.annotations).map_err(|error| error.to_string()),
    }
}
