//! `set_case_analysis` and netlist constants through `chronos::sta`, against
//! the oracle: the designs and cells of the harness's own under
//! `tests/data/opensta/case_analysis/`, one constraint file per case and what
//! OpenSTA 3.1.0 printed for it. Every clock, endpoint and path is compared
//! within 1e-4 ps, so a path that one tool keeps and the other drops fails the
//! test. The live test skips when `sta` is absent.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{Analysis, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// Each design and its cases.
const CASES: &[(&str, &[&str])] = &[
    // A multiplexed data path: the select, then the data, held constant.
    (
        "mux",
        &[
            "select_0",
            "select_1",
            "data_fixed",
            "data_equal",
            "one_data",
            "driver_pin",
            "later_wins",
            "output_port",
        ],
    ),
    // A multiplexed clock path.
    ("clock_mux", &["select_fast", "select_slow"]),
    // XOR polarity, with and without `when` conditions.
    (
        "xorp",
        &["none", "b_0", "b_1", "output_pin", "load_pin", "override"],
    ),
    // Constants of the netlist alone, and a case value that overrides one.
    ("tied", &["netlist", "override"]),
    // Scan enable, reset and latch enable.
    (
        "scan",
        &["functional", "shift", "reset", "transparent", "clock_off"],
    ),
];

/// A known difference. Behind a latch whose enable a case value holds open,
/// OpenSTA 3.1.0 gives the latch output no transition time and the buffer
/// after it no delay, and reports no early path to the port there.
/// `chronos::sta` times both from the library, so the port is left out of the
/// comparison; every other endpoint of the case is compared.
const DIFFERS: (&str, &str) = ("scan.transparent", "l");

fn without_known_difference(name: &str, mut report: TimingReport) -> TimingReport {
    if name == DIFFERS.0 {
        report
            .endpoints
            .retain(|endpoint| endpoint.pin != DIFFERS.1);
        report.paths.retain(|path| path.endpoint != DIFFERS.1);
    }
    report
}

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/case_analysis")
}

fn read(name: &str) -> R<String> {
    Ok(fs::read_to_string(data_dir().join(name))?)
}

fn analyze(top: &str, case: &str) -> R<(TimingReport, TimingResult)> {
    let library = Library::from_ast(&parse_library(&read("case_cells.lib")?)?)?;
    let verilog = read(&format!("{top}.v"))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).ok_or("no module")?, &library)?;
    let text = read(&format!("{top}.{case}.sdc"))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    let report = TimingReport::from_sta(top, &constraints, &result);
    Ok((report, result))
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

#[test]
fn the_cases_match_the_captured_oracle_reports() -> R<()> {
    for &(top, cases) in CASES {
        for case in cases {
            let name = format!("{top}.{case}");
            let native = analyze(top, case).map_err(|e| format!("{name}: {e}"))?.0;
            let oracle = parse_report(&read(&format!("{name}.txt"))?)?;
            differential(
                &name,
                &without_known_difference(&name, native),
                &without_known_difference(&name, oracle),
            );
        }
    }
    Ok(())
}

/// The path the known difference leaves out is timed with the library's arcs.
#[test]
fn a_latch_held_open_is_timed_as_a_gate() -> R<()> {
    let (report, _) = analyze("scan", "transparent")?;
    for analysis in [Analysis::Min, Analysis::Max] {
        let path = report
            .paths
            .iter()
            .find(|path| path.endpoint == DIFFERS.1 && path.analysis == analysis)
            .ok_or("no path through the latch")?;
        let buffer = path
            .points
            .iter()
            .find(|point| point.pin == "b2/Z")
            .ok_or("no buffer")?;
        assert!(path.points.iter().any(|point| point.pin == "lat/D"));
        assert!(buffer.delay_ps > 0.0);
        assert!(path.borrows.is_empty());
    }
    Ok(())
}

/// The cases the oracle warns of: a stated value against the propagated one.
#[test]
fn a_case_value_against_the_logic_is_reported() -> R<()> {
    for (top, case, pin, value) in [
        ("xorp", "override", "g3/B", false),
        ("tied", "override", "g1/B", true),
    ] {
        let (_, result) = analyze(top, case)?;
        let [conflict] = result.case_conflicts.as_slice() else {
            panic!("{top}.{case}: {:?}", result.case_conflicts)
        };
        assert_eq!(
            (conflict.pin.as_str(), conflict.value, conflict.propagated),
            (pin, value, !value)
        );
    }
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
    for &(top, cases) in CASES {
        for case in cases {
            let name = format!("{top}.{case}");
            let run = StaRun::new(top)
                .liberty(data_dir().join("case_cells.lib"))
                .verilog(data_dir().join(format!("{top}.v")))
                .sdc(data_dir().join(format!("{name}.sdc")))
                .preset_clear_arcs(top == "scan");
            let oracle = sta.report(&run)?;
            assert!(oracle.errors.is_empty(), "{name}: {:?}", oracle.errors);
            differential(
                &name,
                &without_known_difference(&name, analyze(top, case)?.0),
                &without_known_difference(&name, oracle.report),
            );
        }
    }
    Ok(())
}

#[test]
fn rebound_corners_report_their_own_case_conflicts() -> R<()> {
    let cells = read("case_cells.lib")?;
    let low = Library::from_ast(&parse_library(&cells)?)?;
    let high = Library::from_ast(&parse_library(
        &cells.replace("function : \"0\"", "function : \"1\""),
    )?)?;
    let verilog = read("tied.v")?;
    let design = parse(&verilog)?;
    let module = design.module("tied").ok_or("no module")?;
    let netlist = link(module, &low)?;
    let sdc = read("tied.override.sdc")? + "\nset_case_analysis 0 [get_pins t/Z]\n";
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &low)?)?;

    let low_result = sta::analyze(&netlist, &constraints)?;
    let high_result = sta::analyze(&link(module, &high)?, &constraints)?;
    assert_ne!(low_result.case_conflicts, high_result.case_conflicts);

    // Introduce a conflict in the second corner, then clear it in the third.
    let corners = [
        sta::Corner::new("low", &low),
        sta::Corner::new("high", &high),
        sta::Corner::new("low-again", &low),
    ];
    for threads in [1, 2, 8] {
        let timing = sta::analyze_linked_corners_threaded(
            &netlist,
            &constraints,
            &corners,
            threads.try_into()?,
        )?;
        for (corner, single) in timing
            .corners
            .iter()
            .zip([&low_result, &high_result, &low_result])
        {
            assert_eq!(
                corner.result.case_conflicts, single.case_conflicts,
                "{}",
                corner.name
            );
        }
    }
    Ok(())
}
