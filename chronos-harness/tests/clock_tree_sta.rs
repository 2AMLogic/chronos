//! Clock reconvergence pessimism on a branching propagated clock, through
//! `chronos::sta` against the oracle: the design of the harness's own under
//! `tests/data/opensta/clock_tree/`, compared with what OpenSTA 3.1.0
//! printed for it under four sets of source latencies, and under a derate. The numbers asserted
//! below are derived by hand in the `README.md` next to the design. The live
//! test skips when `sta` is absent.
//!
//! OpenSTA names the clock behind the inverter `ckB` `clk'`, a derived clock
//! of its own, where `chronos::sta` times that branch on the falling edge of
//! `clk` and names `clk`: the oracle's reports are read with `clk'` as `clk`
//! before they are compared, the one stated difference between the two.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::Library;
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{
    self, Adjustment, Analysis, AnalysisOptions, Path as StaPath, TimingConstraints, TimingResult,
};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::design;
use chronos_harness::fixtures;
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{Analysis as ReportAnalysis, PathReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// The cases of the design: the suffix of the constraint file of each
/// variant of its `README.md` after `clock_tree`, empty for the design's
/// own, and the credit it states in ps from `ff_a` to `ff_c` and from
/// `ff_b` to `ff_c`, the two registers that launch into `ff_c`.
const CASES: [(&str, f64, f64); 4] = [
    ("", 4.0, 0.0),
    ("both_edges", 4.0, 4.0),
    ("rise_5_fall_2", 5.0, 2.0),
    ("rise_2_fall_5", 2.0, 2.0),
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/clock_tree")
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data_dir().join(name))?)
}

/// The constraint file of `case`, and the text the oracle printed for it,
/// with the derived clock `clk'` read as `clk`.
fn inputs(case: &str) -> R<(PathBuf, String)> {
    let stem = format!("clock_tree.{case}");
    let stem = stem.trim_end_matches('.');
    let text = read(&format!("{stem}.txt"))?.replace("clocked by clk'", "clocked by clk");
    Ok((data_dir().join(format!("{stem}.sdc")), text))
}

/// The analysis of the design under `sdc` and `options`, the constraints
/// and the report made of it.
fn analyze(
    library: &Library,
    sdc: &Path,
    options: &AnalysisOptions,
) -> R<(TimingConstraints, TimingResult, TimingReport)> {
    let verilog = read("clock_tree.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design.module("clock_tree").ok_or("no module clock_tree")?,
        library,
    )?;
    let source = std::fs::read_to_string(sdc)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, library)?)?;
    let result = sta::analyze_with_options(&netlist, &constraints, None, options)?;
    let report = TimingReport::from_sta("clock_tree", &constraints, &result);
    Ok((constraints, result, report))
}

fn oracle_run(sdc: &Path) -> StaRun {
    StaRun::new("clock_tree")
        .liberty(fixtures::cells())
        .verilog(data_dir().join("clock_tree.v"))
        .sdc(sdc)
}

/// Checks the report of `chronos::sta` against a report of the oracle:
/// both validated, then every clock, endpoint and path within
/// [`TOLERANCE`].
fn differential(native: &TimingReport, oracle: &TimingReport, name: &str) {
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

#[track_caller]
fn near(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-4,
        "{what}: expected {expected}, got {actual}"
    );
}

#[track_caller]
fn reported<'a>(
    report: &'a TimingReport,
    endpoint: &str,
    analysis: ReportAnalysis,
) -> &'a PathReport {
    report
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis:?} path to {endpoint}"))
}

#[track_caller]
fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a StaPath {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

/// The terms of a path as the report states them: the label of each and
/// its signed value in ps.
fn terms(path: &StaPath) -> Vec<(&'static str, f64)> {
    path.adjustments
        .iter()
        .map(|adjustment| {
            let label = match adjustment {
                Adjustment::MaxDelay(_) => "max_delay",
                Adjustment::MinDelay(_) => "min_delay",
                Adjustment::OutputDelay(_) => "output external delay",
                Adjustment::Setup(_) => "library setup time",
                Adjustment::Hold(_) => "library hold time",
                Adjustment::NonSeqSetup(_) => "library non-sequential setup time",
                Adjustment::NonSeqHold(_) => "library non-sequential hold time",
                Adjustment::Recovery(_) => "library recovery time",
                Adjustment::Removal(_) => "library removal time",
                Adjustment::GatingSetup(_) => "clock gating setup time",
                Adjustment::GatingHold(_) => "clock gating hold time",
                Adjustment::SetupUncertainty(_) | Adjustment::HoldUncertainty(_) => {
                    "clock uncertainty"
                }
                Adjustment::SetupReconvergence(_) | Adjustment::HoldReconvergence(_) => {
                    "clock reconvergence pessimism"
                }
            };
            (label, adjustment.signed())
        })
        .collect()
}

#[track_caller]
fn check_terms(path: &StaPath, expected: &[(&'static str, f64)]) {
    let found = terms(path);
    assert_eq!(
        found.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
        expected.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
        "{} {:?}: the terms of the path",
        path.endpoint,
        path.analysis
    );
    for ((_, found), (_, expected)) in found.iter().zip(expected) {
        near(
            *found,
            *expected,
            &format!("{} {:?}: a term", path.endpoint, path.analysis),
        );
    }
}

/// The credit of a path in ps, positive where it relaxes the check: the
/// reconvergence terms with the sign of its analysis undone, zero where it
/// states none.
fn credit(path: &StaPath) -> f64 {
    path.adjustments
        .iter()
        .filter(|adjustment| {
            matches!(
                adjustment,
                Adjustment::SetupReconvergence(_) | Adjustment::HoldReconvergence(_)
            )
        })
        .map(|adjustment| adjustment.signed())
        .sum::<f64>()
        * if path.analysis == Analysis::Max {
            1.0
        } else {
            -1.0
        }
}

/// Every case matches the oracle, and the credit of each register-to-
/// register check is what the edges of its clock paths at the last common
/// pin give back: the lesser of the two where they differ.
#[test]
fn the_cases_match_the_captured_oracle_reports() -> R<()> {
    let library = design::library()?;
    for (case, from_a, from_b) in CASES {
        let (sdc, text) = inputs(case)?;
        let name = format!("clock_tree.{case}");
        let (_, result, native) = analyze(&library, &sdc, &AnalysisOptions::default())?;
        differential(&native, &parse_report(&text)?, &name);
        for analysis in [Analysis::Max, Analysis::Min] {
            // ff_c captures from ff_a on the rising edge at c0 and from
            // ff_b, behind the inverter, on the falling edge.
            let to_c = path(&result, "ff_c/D", analysis);
            let expected = match to_c.startpoint.as_str() {
                "ff_a" => from_a,
                "ff_b" => from_b,
                other => panic!("{name} {analysis}: launched by {other}"),
            };
            near(credit(to_c), expected, &format!("{name} {analysis} ff_c/D"));
            // The recovery and removal checks at ff_r are launched by ff_a
            // on the rising edge, like the path from ff_a to ff_c.
            let check = path(&result, "ff_r/RN", analysis);
            assert_eq!(check.startpoint, "ff_a", "{name} {analysis}");
            near(credit(check), from_a, &format!("{name} {analysis} ff_r/RN"));
            near(
                check.required,
                check.capture + check.adjustments.iter().map(|a| a.signed()).sum::<f64>(),
                &format!("{name} {analysis} ff_r/RN required"),
            );
            // Launched from clk2 and captured from clk, launched from an
            // input port, or captured at an output: nothing is given back.
            assert_eq!(path(&result, "ff_e/D", analysis).startpoint, "ff_d");
            for endpoint in ["ff_e/D", "ff_a/D", "ff_b/D", "ff_d/D", "ff_r/D", "dout"] {
                let path = path(&result, endpoint, analysis);
                assert_eq!(credit(path), 0.0, "{name} {analysis} {endpoint}");
            }
        }
    }
    Ok(())
}

/// The worst path to an endpoint is chosen after the credit: the path from
/// `ff_a` to `ff_c/D` is the worse one before it under both analyses and
/// the path from `ff_b` the worse one after, since only the first is
/// credited. Without the option the first is reported: the merged arrival
/// at `ff_c/D` is its own.
#[test]
fn the_worst_path_is_chosen_after_the_credit() -> R<()> {
    let library = design::library()?;
    let (sdc, _) = inputs("")?;
    let (_, credited, _) = analyze(&library, &sdc, &AnalysisOptions::default())?;
    let (_, uncredited, _) = analyze(
        &library,
        &sdc,
        &AnalysisOptions {
            clock_reconvergence: false,
            ..AnalysisOptions::default()
        },
    )?;
    for (analysis, before, after) in [
        (Analysis::Max, ("ff_a", -41.0181), ("ff_b", -39.0931)),
        (Analysis::Min, ("ff_a", 104.5664), ("ff_b", 106.49)),
    ] {
        let (launcher, expected) = before;
        let before = path(&uncredited, "ff_c/D", analysis);
        assert_eq!(before.startpoint, launcher, "{analysis} without the credit");
        near(
            before.slack,
            expected,
            &format!("{analysis} without the credit"),
        );
        assert_eq!(credit(before), 0.0);
        let (launcher, expected) = after;
        let after = path(&credited, "ff_c/D", analysis);
        assert_eq!(after.startpoint, launcher, "{analysis} with the credit");
        near(
            after.slack,
            expected,
            &format!("{analysis} with the credit"),
        );
    }
    // The credit moves the totals of the design.
    near(
        uncredited.worst_negative_slack(),
        -41.0181,
        "worst without the credit",
    );
    near(
        credited.worst_negative_slack(),
        -39.0931,
        "worst with the credit",
    );
    Ok(())
}

/// The credit is a term of the path: the uncertainty of the clock comes
/// first, then the credit, then the check, and the capture time plus the
/// signed terms is the required time of every path. The per-pin slack of
/// each endpoint is that of its credited path, and no pin on the data path
/// is better off than the path: the required time of the credited check
/// reaches back through it.
#[test]
fn the_credit_is_a_term_of_the_path_and_reaches_the_pin_slacks() -> R<()> {
    let library = design::library()?;
    let (sdc, _) = inputs("")?;
    let (constraints, result, native) = analyze(&library, &sdc, &AnalysisOptions::default())?;
    // The path from ff_b to ff_c is given nothing back, the falling edge
    // of clk stating the same latency early and late.
    check_terms(
        path(&result, "ff_c/D", Analysis::Max),
        &[
            ("clock uncertainty", -5.0),
            ("library setup time", -11.9513),
        ],
    );
    check_terms(
        path(&result, "ff_c/D", Analysis::Min),
        &[("clock uncertainty", 7.0), ("library hold time", 3.5005)],
    );
    check_terms(
        path(&result, "ff_r/RN", Analysis::Max),
        &[
            ("clock uncertainty", -5.0),
            ("clock reconvergence pessimism", 4.0),
            ("library recovery time", -13.1327),
        ],
    );
    check_terms(
        path(&result, "ff_r/RN", Analysis::Min),
        &[
            ("clock uncertainty", 7.0),
            ("clock reconvergence pessimism", -4.0),
            ("library removal time", 6.5701),
        ],
    );
    for path in &result.paths {
        let required = path.capture
            + path
                .adjustments
                .iter()
                .map(|adjustment| adjustment.signed())
                .sum::<f64>();
        near(
            path.required,
            required,
            &format!("{} {:?} required", path.endpoint, path.analysis),
        );
        let pin = result
            .slacks
            .iter()
            .find(|slack| slack.pin == path.endpoint && slack.analysis == path.analysis)
            .unwrap_or_else(|| panic!("no pin slack at {}", path.endpoint));
        near(
            pin.slack,
            path.slack,
            &format!("{} {:?} pin slack", path.endpoint, path.analysis),
        );
        for point in &path.points {
            let Some(pin) = result
                .slacks
                .iter()
                .find(|slack| slack.pin == point.pin && slack.analysis == path.analysis)
            else {
                continue;
            };
            assert!(
                pin.slack <= path.slack + 1e-4,
                "{} {:?}: pin {} at {} is better off than its path at {}",
                path.endpoint,
                path.analysis,
                point.pin,
                pin.slack,
                path.slack
            );
        }
    }
    // The report states the credit under the oracle's label, and round-trips.
    let adjustments = &reported(&native, "ff_r/RN", ReportAnalysis::Max).adjustments;
    assert_eq!(
        adjustments
            .iter()
            .map(|adjustment| adjustment.label.as_str())
            .collect::<Vec<_>>(),
        [
            "clock uncertainty",
            "clock reconvergence pessimism",
            "library recovery time"
        ]
    );
    for (adjustment, expected) in adjustments.iter().zip([-5.0, 4.0, -13.1327]) {
        near(
            adjustment.delay_ps,
            expected,
            "ff_r/RN max: a reported term",
        );
    }
    // The removal path keeps its credit through a round trip of the JSON.
    let back = TimingReport::from_json(&native.to_json()?)?;
    let removal = reported(&back, "ff_r/RN", ReportAnalysis::Min)
        .adjustments
        .clone();
    assert_eq!(
        removal
            .iter()
            .map(|adjustment| adjustment.label.as_str())
            .collect::<Vec<_>>(),
        [
            "clock uncertainty",
            "clock reconvergence pessimism",
            "library removal time"
        ]
    );
    for (adjustment, expected) in removal.iter().zip([7.0, -4.0, 6.5701]) {
        near(
            adjustment.delay_ps,
            expected,
            "ff_r/RN min: a reported term",
        );
    }
    assert_eq!(native.clocks.len(), constraints.clocks.len());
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
    let library = design::library()?;
    for (case, _, _) in CASES {
        let (sdc, _) = inputs(case)?;
        let (_, _, native) = analyze(&library, &sdc, &AnalysisOptions::default())?;
        let name = format!("clock_tree.{case}");
        let mut oracle = match sta.report(&oracle_run(&sdc)) {
            Ok(oracle) => {
                assert!(oracle.errors.is_empty(), "{name}: {:?}", oracle.errors);
                oracle.report
            }
            Err(error) => panic!("{name}: {error}"),
        };
        for path in &mut oracle.paths {
            if path.clock == "clk'" {
                path.clock = "clk".to_owned();
            }
        }
        differential(&native, &oracle, &name);
    }
    Ok(())
}

/// A factor on the shared buffer and factors on the checks: the credit is
/// read from the arrivals behind the overridden factor, and recovery, removal,
/// setup and hold match the oracle.
#[test]
fn a_factor_on_a_shared_cell_reaches_the_credit() -> R<()> {
    let library = design::library()?;
    let (sdc, text) = inputs("instance_derated")?;
    let (_, result, native) = analyze(&library, &sdc, &AnalysisOptions::default())?;
    differential(
        &native,
        &parse_report(&text)?,
        "clock_tree.instance_derated",
    );
    let (sdc, _) = inputs("derated")?;
    let (_, design_wide, _) = analyze(&library, &sdc, &AnalysisOptions::default())?;
    for analysis in [Analysis::Max, Analysis::Min] {
        for endpoint in ["ff_c/D", "ff_r/RN"] {
            let found = credit(path(&result, endpoint, analysis));
            let before = credit(path(&design_wide, endpoint, analysis));
            assert!(
                found > before + 1.0,
                "{analysis} {endpoint}: {found} {before}"
            );
        }
    }
    if let Some(sta) = OpenSta::discover()? {
        let mut oracle = sta
            .report(&oracle_run(&inputs("instance_derated")?.0))?
            .report;
        for path in &mut oracle.paths {
            if path.clock == "clk'" {
                path.clock = "clk".to_owned();
            }
        }
        differential(&native, &oracle, "clock_tree.instance_derated, live");
    }
    Ok(())
}

/// Compare the worst capture and the backward slack at its driving pin.
struct LaunchCase {
    native: TimingResult,
    oracle: Option<TimingReport>,
}

impl LaunchCase {
    fn run(netlist: &str, constraints: &str) -> R<Self> {
        let verilog = data_dir().join(format!("{netlist}.v"));
        let sdc = data_dir().join(format!("{constraints}.sdc"));
        let mut library = design::library()?;
        let mut run = StaRun::new("top")
            .liberty(fixtures::cells())
            .verilog(&verilog)
            .sdc(&sdc);
        if netlist == "open_latch" {
            let latch_lib = data_dir().join("../latches/latches.lib");
            let source = std::fs::read_to_string(&latch_lib)?;
            library
                .cells
                .extend(Library::from_ast(&chronos::liberty::parse(&source)?)?.cells);
            run = run.liberty(latch_lib);
        }
        let verilog = std::fs::read_to_string(verilog)?;
        let design = parse(&verilog)?;
        let netlist = link(design.module("top").ok_or("missing top")?, &library)?;
        let source = std::fs::read_to_string(sdc)?;
        let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, &library)?)?;
        let native = sta::analyze(&netlist, &constraints)?;
        let oracle = if let Some(sta) = OpenSta::discover()? {
            let oracle = sta.report(&run)?;
            assert!(oracle.errors.is_empty(), "{:?}", oracle.errors);
            Some(oracle.report)
        } else {
            None
        };
        Ok(Self { native, oracle })
    }

    /// Check the OpenSTA 3.1.0 measurements even when CI has no oracle.
    #[track_caller]
    fn check(
        &self,
        analysis: Analysis,
        endpoint: &str,
        driver: &str,
        slack: f64,
        expected_credit: f64,
    ) {
        let path = path(&self.native, endpoint, analysis);
        near(path.slack, slack, endpoint);
        near(credit(path), expected_credit, endpoint);
        for pin in [endpoint, driver] {
            let at_pin = self
                .native
                .slacks
                .iter()
                .find(|s| s.pin == pin && s.analysis == analysis)
                .unwrap();
            near(at_pin.slack, slack, pin);
        }
        if let Some(oracle) = &self.oracle {
            let analysis = match analysis {
                Analysis::Min => ReportAnalysis::Min,
                Analysis::Max => ReportAnalysis::Max,
            };
            let expected = reported(oracle, endpoint, analysis);
            near(path.arrival, expected.arrival_ps, endpoint);
            near(path.required, expected.required_ps, endpoint);
        }
    }
}

#[test]
fn two_clocks_can_launch_from_the_same_register_pin() -> R<()> {
    let case = LaunchCase::run("mux_launch", "mux_launch")?;
    let setup = path(&case.native, "capture/D", Analysis::Max);
    assert_eq!(setup.points[0].pin, "b");
    case.check(Analysis::Max, "capture/D", "launch/Q", -7.1625, 0.0);
    case.check(Analysis::Min, "capture/D", "launch/Q", 39.2800, 0.0);
    Ok(())
}

#[test]
fn independent_clocks_share_no_source_latency_after_a_mux() -> R<()> {
    let case = LaunchCase::run("mux_shared", "mux_shared")?;
    case.check(Analysis::Max, "capture/D", "launch/Q", -2.3750, 0.0);
    case.check(Analysis::Min, "capture/D", "launch/Q", 4.4400, 0.0);
    Ok(())
}

#[test]
fn a_transparent_latch_only_credits_a_path_launched_by_the_enable() -> R<()> {
    let case = LaunchCase::run("open_latch", "open_latch")?;
    case.check(Analysis::Max, "capture/D", "latch1/Q", -4.2500, 0.0);
    case.check(Analysis::Max, "reg_capture/D", "latch2/Q", -17.8500, 0.0);
    case.check(Analysis::Min, "capture/D", "latch1/Q", 57.9000, 20.0);
    Ok(())
}

#[test]
fn the_credit_can_change_which_event_controls_a_latch_departure() -> R<()> {
    // Data arrives at 5 ps, between the 0 ps early and 20 ps late openings.
    let case = LaunchCase::run("open_latch", "latch_opening")?;
    case.check(Analysis::Max, "capture/D", "latch1/Q", 25.7500, 0.0);
    case.check(Analysis::Min, "capture/D", "latch1/Q", 57.9000, 20.0);
    Ok(())
}

/// A derate of the cells parts the late arrival of the common clock path
/// from its early one, and the credit is read from the derated arrivals:
/// the report still matches the oracle's, and `ff_a` is given back more
/// than the 4 ps of the source latency alone.
#[test]
fn a_derated_clock_path_is_credited_from_its_derated_arrivals() -> R<()> {
    let library = design::library()?;
    let (sdc, text) = inputs("derated")?;
    let (_, result, native) = analyze(&library, &sdc, &AnalysisOptions::default())?;
    differential(&native, &parse_report(&text)?, "clock_tree.derated");
    for analysis in [Analysis::Max, Analysis::Min] {
        let check = path(&result, "ff_r/RN", analysis);
        assert!(credit(check) > 4.0, "{analysis}: {}", credit(check));
    }
    Ok(())
}
