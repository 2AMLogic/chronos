//! Clocks of two periods through `chronos::sta`, against the oracle: the
//! design of the harness's own under `tests/data/opensta/multi_period/`,
//! registers between clocks of periods in the ratios 1:2, 2:1 and 2:3, with
//! an input delay and two output delays counted from virtual clocks of other
//! periods and two waveforms that do not start at zero, compared with what
//! OpenSTA 3.1.0 printed for it, and with what it printed for four multicycle
//! path cases between the 1:2 clocks. The numbers asserted below are derived
//! by hand in the `README.md` next to the design. The live test skips when
//! `sta` is absent.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, Analysis, Path as StaPath, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// The cases the oracle was captured for: the design's own constraints, and
/// a multicycle path from `f2` to `s2`, between the 50 ps and the 100 ps
/// clock, under each form of the command.
const CASES: [&str; 5] = [
    "multi_period",
    "multi_period.multicycle_setup_2",
    "multi_period.multicycle_setup_2_start",
    "multi_period.multicycle_hold_1",
    "multi_period.multicycle_setup_2_hold_1",
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/multi_period")
}

fn library_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/chronos_test_stdcells.lib")
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data_dir().join(name))?)
}

/// The analysis of the design under the constraints of `case`, the
/// constraints, and the report made of it.
fn analyze(case: &str) -> R<(TimingConstraints, TimingResult, TimingReport)> {
    let library = Library::from_ast(&parse_library(&std::fs::read_to_string(library_path())?)?)?;
    let verilog = read("multi_period.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design
            .module("multi_period")
            .ok_or("no module multi_period")?,
        &library,
    )?;
    let sdc = read(&format!("{case}.sdc"))?;
    let parsed = sdc::parse(&sdc, &netlist, &library)?;
    let constraints = TimingConstraints::try_from(&parsed)?;
    let result = sta::analyze(&netlist, &constraints)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((constraints, result, report))
}

/// The run of the oracle on the design under the constraints of `case`.
fn oracle_run(case: &str) -> StaRun {
    StaRun::new("multi_period")
        .liberty(library_path())
        .verilog(data_dir().join("multi_period.v"))
        .sdc(data_dir().join(format!("{case}.sdc")))
}

/// Checks the analysis of the design under `case` against an oracle report
/// of it: both reports validated, then every clock, endpoint and path
/// compared within [`TOLERANCE`].
fn differential(case: &str, oracle: &TimingReport) -> R<()> {
    let (_, _, native) = analyze(case)?;
    native
        .validate()
        .unwrap_or_else(|e| panic!("chronos::sta under {case}: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("the oracle under {case}: {e}"));
    let differences = compare(&native, oracle, TOLERANCE);
    assert!(
        differences.is_empty(),
        "chronos::sta against the oracle under {case}, in that order: {differences}"
    );
    Ok(())
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

#[track_caller]
fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a StaPath {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

/// The endpoints of the design with a path, by analysis.
fn summary(timing: &TimingResult) -> Vec<(&str, Analysis)> {
    let mut summary: Vec<_> = timing
        .paths
        .iter()
        .map(|path| (path.endpoint.as_str(), path.analysis))
        .collect();
    summary.sort();
    summary
}

#[test]
fn the_analysis_matches_the_captured_oracle_report() -> R<()> {
    differential("multi_period", &parse_report(&read("multi_period.txt")?)?)
}

#[test]
fn the_multicycle_cases_match_the_captured_oracle_reports() -> R<()> {
    for case in &CASES[1..] {
        differential(case, &parse_report(&read(&format!("{case}.txt"))?)?)?;
    }
    Ok(())
}

#[test]
fn the_live_oracle_agrees_on_every_case() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    for case in CASES {
        let out = sta
            .report(&oracle_run(case))
            .unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        differential(case, &out.report)?;
    }
    Ok(())
}

#[test]
fn every_endpoint_is_timed_under_both_analyses() -> R<()> {
    let (constraints, timing, _) = analyze("multi_period")?;
    assert_eq!(
        constraints
            .clocks
            .iter()
            .map(|(name, clock)| (name.as_str(), clock.period))
            .collect::<Vec<_>>(),
        [
            ("fast", 50.0),
            ("mid", 150.0),
            ("slow", 100.0),
            ("vin", 70.0),
            ("vout", 70.0),
            ("vout2", 50.0)
        ]
    );
    assert_eq!(
        constraints.clocks["slow"].waveform,
        [20.0, 70.0],
        "a waveform that does not start at zero"
    );
    let mut expected: Vec<_> = ["f1/D", "f2/D", "m1/D", "out", "out2", "s1/D", "s2/D"]
        .into_iter()
        .flat_map(|endpoint| [(endpoint, Analysis::Min), (endpoint, Analysis::Max)])
        .collect();
    expected.sort();
    assert_eq!(summary(&timing), expected);
    assert!(timing.unmatched.is_empty());
    Ok(())
}

#[test]
fn setup_pairs_the_closest_edges_and_hold_the_matching_pair() -> R<()> {
    let (_, timing, _) = analyze("multi_period")?;
    // The arcs of the library at the slews of the design: the clock-to-Q
    // delay of a `DFF` is 32.2 ps to a rising and 29.2 ps to a falling
    // output at 2.0 fF, 31.0 and 28.0 at no load, with a 15.0 ps and a
    // 14.0 ps transition; the inverter takes 27.6 ps to rise and 20.7 ps to
    // fall at 2.0 fF from a 15.0 ps transition, which leaves a 14.0 ps one.
    // Each row is an endpoint, its analysis, the launch edge, the capture
    // edge, the arrival, the required time and the slack, in ps, as the
    // `README.md` derives them from the pairs of edges.
    #[rustfmt::skip]
    let expected: [(&str, Analysis, f64, f64, f64, f64, f64); 14] = [
        ("s1/D",  Analysis::Max, 210.0, 220.0, 220.0, 207.0, -13.0),
        ("s1/D",  Analysis::Min, 420.0, 420.0, 430.0, 425.0,   5.0),
        ("f2/D",  Analysis::Max, 140.0, 150.0, 150.0, 137.0, -13.0),
        ("f2/D",  Analysis::Min,   0.0,   0.0,  10.0,   5.0,   5.0),
        ("f1/D",  Analysis::Max,  20.0,  50.0,  76.8,  38.5, -38.3),
        ("f1/D",  Analysis::Min,  20.0,   0.0,  72.9,   3.4,  69.5),
        ("s2/D",  Analysis::Max,   0.0,  20.0,  32.2,   8.25,-23.95),
        ("s2/D",  Analysis::Min,  50.0,  20.0,  79.2,  23.5,  55.7),
        ("m1/D",  Analysis::Max,  20.0,  50.0,  52.2,  38.25,-13.95),
        ("m1/D",  Analysis::Min, 220.0, 200.0, 249.2, 203.5,  45.7),
        ("out",   Analysis::Max, 200.0, 210.0, 231.0, 200.0, -31.0),
        ("out",   Analysis::Min,   0.0,   0.0,  28.0,  -5.0,  33.0),
        ("out2",  Analysis::Max,  50.0, 100.0,  81.0,  90.0,   9.0),
        ("out2",  Analysis::Min,  50.0,  50.0,  78.0,  45.0,  33.0),
    ];
    for (endpoint, analysis, launch, capture, arrival, required, slack) in expected {
        let path = path(&timing, endpoint, analysis);
        assert_eq!(
            (
                path.launch_reference.map(|r| r.edge),
                path.capture_reference.map(|r| r.edge)
            ),
            (Some(launch), Some(capture)),
            "{analysis} path to {endpoint}: the launch and capture edges"
        );
        near(path.capture, capture);
        near(path.arrival, arrival);
        near(path.required, required);
        near(path.slack, slack);
    }
    // The data pins are reported on the cycle of the launch edge the pair
    // names, and the capture clock network on that of the capture edge.
    let to_s1 = path(&timing, "s1/D", Analysis::Max);
    assert_eq!(
        (
            to_s1.points.last().map(|p| p.arrival),
            to_s1.capture_points.last().map(|p| p.arrival)
        ),
        (Some(220.0), Some(220.0))
    );
    let to_m1 = path(&timing, "m1/D", Analysis::Min);
    assert_eq!(
        (
            to_m1.points.first().map(|p| p.arrival),
            to_m1.points.last().map(|p| p.arrival),
            to_m1.capture_points.last().map(|p| p.arrival)
        ),
        (Some(220.0), Some(249.2), Some(200.0))
    );
    Ok(())
}

#[test]
fn a_multicycle_path_counts_the_cycles_of_the_clock_its_flags_name() -> R<()> {
    // The path from `f2` to `s2` is launched by the 50 ps clock at 0 and
    // captured by the 100 ps clock at 20: the hold pair is the launch at 50
    // against the capture at 20. A setup multiplier of 2 moves the capture
    // edge on by one cycle of the capture clock under `-end`, 100 ps, and
    // of the launch clock under `-start`, 50 ps, and moves the hold capture
    // edge with it. A hold multiplier of 1 moves the hold capture edge back
    // by one cycle of the launch clock, 50 ps, where neither `-start` nor
    // `-end` is stated, and of the capture clock under `-end`. The setup
    // time of the path is 11.75 ps and its hold time 3.5 ps.
    #[rustfmt::skip]
    let expected: [(&str, f64, f64); 5] = [
        ("multi_period",                           20.0,  20.0),
        ("multi_period.multicycle_setup_2",       120.0, 120.0),
        ("multi_period.multicycle_setup_2_start",  70.0,  70.0),
        ("multi_period.multicycle_hold_1",          20.0, -30.0),
        ("multi_period.multicycle_setup_2_hold_1",  70.0, -30.0),
    ];
    for (case, setup_capture, hold_capture) in expected {
        let (_, timing, _) = analyze(case)?;
        let setup = path(&timing, "s2/D", Analysis::Max);
        assert_eq!(setup.capture, setup_capture, "{case}: setup");
        near(setup.required, setup_capture - 11.75);
        let hold = path(&timing, "s2/D", Analysis::Min);
        assert_eq!(hold.capture, hold_capture, "{case}: hold");
        near(hold.required, hold_capture + 3.5);
        // The launch edges do not move, and neither does the arrival.
        assert_eq!(
            (
                setup.launch_reference.map(|r| r.edge),
                setup.arrival,
                hold.launch_reference.map(|r| r.edge),
                hold.arrival
            ),
            (Some(0.0), 32.2, Some(50.0), 79.2),
            "{case}"
        );
    }
    Ok(())
}
