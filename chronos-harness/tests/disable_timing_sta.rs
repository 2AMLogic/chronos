//! `set_disable_timing` through `chronos::sta`, against the oracle: the two
//! designs of the harness's own under `tests/data/opensta/disable_timing/`,
//! one constraint file per case and what OpenSTA 3.1.0 printed for it. Every
//! clock, endpoint and path is compared within 1e-4 ps, so a path that one
//! tool keeps and the other drops fails the test. The live test skips when
//! `sta` is absent.

use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chronos::graph::GraphError;
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, StaError, TimingConstraints};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{Analysis, TimingReport};
use chronos_harness::{design, fixtures};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// Each case: the design, the case, and the startpoint and endpoint pairs
/// that the two analyses report a path for.
const CASES: &[(&str, &str, &[&str])] = &[
    (
        "two_path",
        "none",
        &[
            "a>w",
            "a>y",
            "a>z",
            "b>w",
            "b>y",
            "d>ff1/D",
            "ff1>ff2/D",
            "ff2>q",
        ],
    ),
    (
        "two_path",
        "instance",
        &["a>z", "b>w", "d>ff1/D", "ff1>ff2/D", "ff2>q"],
    ),
    (
        "two_path",
        "flop_instance",
        &["a>w", "a>y", "a>z", "b>w", "b>y", "d>ff1/D", "ff2>q"],
    ),
    (
        "two_path",
        "arc",
        &["a>z", "b>w", "b>y", "d>ff1/D", "ff1>ff2/D", "ff2>q"],
    ),
    (
        "two_path",
        "check",
        &["a>w", "a>y", "a>z", "b>w", "b>y", "d>ff1/D", "ff2>q"],
    ),
    (
        "two_path",
        "clock_to_output",
        &["a>w", "a>y", "a>z", "b>w", "b>y", "d>ff1/D", "ff2>q"],
    ),
    (
        "two_path",
        "input_pin",
        &["a>z", "b>w", "b>y", "d>ff1/D", "ff1>ff2/D", "ff2>q"],
    ),
    (
        "two_path",
        "output_pin",
        &["a>z", "b>w", "d>ff1/D", "ff1>ff2/D", "ff2>q"],
    ),
    (
        "two_path",
        "data_pin",
        &[
            "a>w",
            "a>y",
            "a>z",
            "b>w",
            "b>y",
            "d>ff1/D",
            "ff1>ff2/D",
            "ff2>q",
        ],
    ),
    (
        "two_path",
        "clock_pin",
        &["a>w", "a>y", "a>z", "b>w", "b>y", "d>ff1/D"],
    ),
    (
        "two_path",
        "input_port",
        &["b>w", "b>y", "d>ff1/D", "ff1>ff2/D", "ff2>q"],
    ),
    (
        "two_path",
        "clock_port",
        &["a>w", "a>y", "a>z", "b>w", "b>y"],
    ),
    (
        "two_path",
        "output_port",
        &[
            "a>w",
            "a>y",
            "a>z",
            "b>w",
            "b>y",
            "d>ff1/D",
            "ff1>ff2/D",
            "ff2>q",
        ],
    ),
    (
        "two_path",
        "clock_buffer",
        &["a>w", "a>y", "a>z", "b>w", "b>y", "d>ff1/D"],
    ),
    ("feedback", "cut", &["b>y"]),
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/disable_timing")
}

fn read(name: &str) -> R<String> {
    Ok(fs::read_to_string(data_dir().join(name))?)
}

/// The analysis of `top` under the constraints of `sdc`, as a report.
fn analyze(top: &str, sdc: &str) -> R<TimingReport> {
    let library = design::library()?;
    let verilog = read(&format!("{top}.v"))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).ok_or("no module")?, &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(sdc, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    Ok(TimingReport::from_sta(top, &constraints, &result))
}

#[track_caller]
fn differential(name: &str, native: &TimingReport, oracle: &TimingReport) {
    native
        .validate()
        .unwrap_or_else(|e| panic!("{name}: chronos::sta: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("{name}: the oracle: {e}"));
    let differences = compare(native, oracle, TOLERANCE);
    assert!(
        differences.is_empty(),
        "{name}: chronos::sta against the oracle, in that order: {differences}"
    );
}

fn paths(report: &TimingReport) -> BTreeSet<String> {
    report
        .paths
        .iter()
        .map(|path| format!("{}>{}", path.startpoint, path.endpoint))
        .collect()
}

#[test]
fn the_cases_match_the_captured_oracle_reports() -> R<()> {
    for &(top, case, expected) in CASES {
        let name = format!("{top}.{case}");
        let native = analyze(top, &read(&format!("{name}.sdc"))?)?;
        assert_eq!(
            paths(&native),
            expected.iter().map(|&path| path.to_owned()).collect(),
            "{name}"
        );
        differential(
            &name,
            &native,
            &parse_report(&read(&format!("{name}.txt"))?)?,
        );
    }
    Ok(())
}

#[test]
fn a_feedback_loop_with_no_cut_on_the_cycle_reports_its_timing_edges() -> R<()> {
    let cut = read("feedback.cut.sdc")?;
    let kept: String = cut
        .lines()
        .filter(|line| !line.starts_with("set_disable_timing"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_ne!(cut, kept);
    for command in ["", "set_disable_timing [get_pins u3/Z]"] {
        let error =
            analyze("feedback", &format!("{kept}{command}")).expect_err("the design is a loop");
        let Some(StaError::Graph(GraphError::Loop { cycle })) = error.downcast_ref::<StaError>()
        else {
            panic!("{error}")
        };
        assert_eq!(cycle, &["u1.B", "u1.ZN", "u2.A", "u2.ZN"]);
    }
    Ok(())
}

/// The other arc of the loop: both inputs still reach the output. OpenSTA
/// 3.1.0 does not serve as the reference here, as the data `README.md` says.
#[test]
fn a_cut_at_the_other_arc_times_the_path_from_the_first_input() -> R<()> {
    let sdc = read("feedback.cut.sdc")?.replace(
        "-from A -to ZN [get_cells u2]",
        "-from B -to ZN [get_cells u1]",
    );
    let native = analyze("feedback", &sdc)?;
    native.validate()?;
    let startpoints: BTreeSet<_> = native
        .paths
        .iter()
        .map(|path| (path.analysis, path.startpoint.as_str()))
        .collect();
    // The latest path starts at `a`, through both gates of the loop; the
    // earliest at `b`, which skips one of them.
    assert_eq!(
        startpoints,
        [(Analysis::Max, "a"), (Analysis::Min, "b")].into()
    );
    Ok(())
}

#[test]
fn the_cases_match_the_live_oracle() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    for &(top, case, _) in CASES {
        let name = format!("{top}.{case}");
        let run = StaRun::new(top)
            .liberty(fixtures::cells())
            .verilog(data_dir().join(format!("{top}.v")))
            .sdc(data_dir().join(format!("{name}.sdc")));
        let oracle = sta.report(&run)?;
        assert!(oracle.errors.is_empty(), "{name}: {:?}", oracle.errors);
        let native = analyze(top, &read(&format!("{name}.sdc"))?)?;
        differential(&name, &native, &oracle.report);
    }
    Ok(())
}
