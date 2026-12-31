//! The edge-qualified forms of `set_clock_uncertainty` through
//! `chronos::sta`, against the oracle. The cases and the oracle's reports are
//! under `tests/data/opensta/edge_uncertainty/`, each with the constraints as
//! the oracle's `write_sdc` exports them, unedited. Both texts are timed and
//! compared with the one report. The live test skips when `sta` is absent.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, TimingConstraints};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{Analysis, PathReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

const CASES: [&str; 12] = [
    "reg.base",
    "reg.table",
    "reg.reconverge",
    "reg.groups",
    "io.rr",
    "io.rf",
    "io.fr",
    "io.ff",
    "io.fallback",
    "io.replaced",
    "reset",
    "latches",
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta")
}

fn case_file(name: &str) -> PathBuf {
    data_dir().join("edge_uncertainty").join(name)
}

/// The top module, library and netlist of `case`.
fn design(case: &str) -> (&'static str, PathBuf, PathBuf) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures");
    let cells = fixtures.join("chronos_test_stdcells.lib");
    match case.split('.').next() {
        Some("reg") => ("edge_uncertainty", cells, case_file("edge_uncertainty.v")),
        Some("io") => ("io_delays", cells, data_dir().join("io_delays/io_delays.v")),
        Some("reset") => (
            "async_reset",
            cells,
            fixtures.join("async_reset/async_reset.v"),
        ),
        _ => (
            "latches",
            data_dir().join("latches/latches.lib"),
            data_dir().join("latches/latches.v"),
        ),
    }
}

fn read(path: PathBuf) -> R<String> {
    Ok(std::fs::read_to_string(path)?)
}

fn analyze(case: &str, text: &str) -> R<TimingReport> {
    let (top, library, verilog) = design(case);
    let library = Library::from_ast(&parse_library(&read(library)?)?)?;
    let verilog = read(verilog)?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).ok_or("no top module")?, &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    Ok(TimingReport::from_sta(
        &netlist.module,
        &constraints,
        &result,
    ))
}

fn oracle(case: &str) -> R<TimingReport> {
    Ok(parse_report(&read(case_file(&format!("{case}.txt")))?)?)
}

/// Every timed endpoint and analysis, with its paths, arrivals, requirements
/// and slacks. At the data pin of a latch the two programs state the required
/// time differently, as `latches_sta.rs` describes.
fn differential(at: &str, native: &TimingReport, oracle: &TimingReport) {
    native.validate().unwrap_or_else(|e| panic!("{at}: {e}"));
    oracle.validate().unwrap_or_else(|e| panic!("{at}: {e}"));
    if !at.starts_with("latches") {
        let differences = compare(native, oracle, TOLERANCE);
        assert!(
            differences.is_empty(),
            "{at}: chronos::sta against the oracle, in that order: {differences}"
        );
        return;
    }
    assert_eq!(native.paths.len(), oracle.paths.len(), "{at}");
    for (mine, theirs) in native.paths.iter().zip(&oracle.paths) {
        let at = format!("{at}: {} {:?}", theirs.endpoint, theirs.analysis);
        assert_eq!(
            (&mine.endpoint, mine.analysis),
            (&theirs.endpoint, theirs.analysis),
            "{at}"
        );
        let unused = theirs
            .borrows
            .last()
            .map_or(0.0, |borrow| borrow.limit_ps - borrow.borrowed_ps);
        assert!(
            (mine.arrival_ps - theirs.arrival_ps).abs() <= TOLERANCE.ps,
            "{at}"
        );
        assert!(
            (mine.slack_ps - theirs.slack_ps - unused).abs() <= TOLERANCE.ps,
            "{at}: {} against {} and {unused} unused",
            mine.slack_ps,
            theirs.slack_ps
        );
    }
}

#[track_caller]
fn path<'a>(report: &'a TimingReport, endpoint: &str, analysis: Analysis) -> &'a PathReport {
    report
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis:?} path to {endpoint}"))
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= TOLERANCE.ps,
        "{actual} is not {expected}"
    );
}

#[test]
fn every_case_and_its_export_match_the_captured_oracle_report() -> R<()> {
    for case in CASES {
        let theirs = oracle(case)?;
        for name in [format!("{case}.sdc"), format!("{case}.export.sdc")] {
            let mine = analyze(case, &read(case_file(&name))?)?;
            differential(&name, &mine, &theirs);
        }
    }
    Ok(())
}

/// Without its margins the case states other slacks, so the comparisons above
/// depend on the edge each margin is stated for.
#[test]
fn the_margins_of_each_edge_pair_reach_their_checks() -> R<()> {
    // The margin a check paid: what the required time moved by, from a run
    // with none stated between the clocks.
    let paid = |case: &str, endpoint: &str, analysis: Analysis| -> R<f64> {
        let text = read(case_file(&format!("{case}.sdc")))?;
        let plain: String = text
            .lines()
            .filter(|line| !line.contains("-from") && !line.contains("_from"))
            .map(|line| format!("{line}\n"))
            .chain(["set_clock_uncertainty 0 [get_clocks B]\n".to_owned()])
            .collect();
        let (with, without) = (analyze(case, &text)?, analyze(case, &plain)?);
        let moved = path(&with, endpoint, analysis).required_ps
            - path(&without, endpoint, analysis).required_ps;
        Ok(match analysis {
            Analysis::Max => -moved,
            Analysis::Min => moved,
        })
    };
    // The launch edge of A by the capture edge of B; the zero replaces the
    // 2 ps of B.
    for (case, setup, hold) in [
        ("io.rr", 21.0, 11.0),
        ("io.rf", 22.0, 11.0),
        ("io.fr", 21.0, 12.0),
        ("io.ff", 33.0, 0.0),
        // No entry for the pair: the margin of the capture clock.
        ("io.fallback", 2.0, 2.0),
        // The plain command replaced the narrow one; the zero came after it.
        ("io.replaced", 11.0, 0.0),
    ] {
        near(paid(case, "out1", Analysis::Max)?, setup);
        near(paid(case, "out1", Analysis::Min)?, hold);
    }
    Ok(())
}

/// The register clock pins behind the inverters rise where their waveforms
/// fall, and the margins follow the waveforms.
#[test]
fn an_inverted_clock_keeps_the_edge_of_its_waveform() -> R<()> {
    let base = oracle("reg.base")?;
    let table = oracle("reg.table")?;
    // `rc` is behind an inverter: `ra`, behind one too, launches on the fall
    // of A, and `rp` on its rise. Both capture on the fall of B.
    let was = path(&base, "rc/D", Analysis::Max);
    assert_eq!(was.startpoint, "ra");
    let reconverged = oracle("reg.reconverge")?;
    for analysis in [Analysis::Max, Analysis::Min] {
        let (was, is) = (
            path(&base, "rc/D", analysis),
            path(&reconverged, "rc/D", analysis),
        );
        // The margin, and not the arrival, chose the other launch.
        assert_ne!(was.startpoint, is.startpoint, "{analysis:?}");
        assert!(is.slack_ps < was.slack_ps);
    }
    assert_ne!(
        path(&table, "rc/D", Analysis::Max).required_ps,
        was.required_ps
    );
    // Cut apart, the two clocks have no check between them, margins or not.
    let groups = oracle("reg.groups")?;
    for endpoint in ["rc/D", "ro/D"] {
        assert!(groups.paths.iter().all(|path| path.endpoint != endpoint));
    }
    Ok(())
}

/// The reset is released against the falling edge of its virtual clock, so
/// recovery and removal pay the margins of that edge, not those of the rise.
#[test]
fn recovery_and_removal_take_the_edge_of_the_reset_reference() -> R<()> {
    let report = analyze("reset", &read(case_file("reset.sdc"))?)?;
    for (analysis, margin) in [(Analysis::Max, -7.0), (Analysis::Min, 9.0)] {
        let uncertainty = path(&report, "ff1/RN", analysis)
            .adjustments
            .iter()
            .find(|adjustment| adjustment.label == "clock uncertainty")
            .ok_or("no uncertainty")?;
        near(uncertainty.delay_ps, margin);
    }
    Ok(())
}

/// The setup check of a latch pays the margin to the edge that opens it, in
/// its borrow limit too, and the hold check that to the closing edge. `l2`
/// opens on the rise of p2, is open 40 ps and closes at 90 ps.
#[test]
fn a_latch_pays_the_opening_margin_for_setup_and_the_closing_one_for_hold() -> R<()> {
    let report = analyze("latches", &read(case_file("latches.sdc"))?)?;
    let setup = path(&report, "l2/D", Analysis::Max);
    near(setup.required_ps, 90.0 - 5.0);
    near(
        setup.borrows.last().ok_or("no borrow")?.limit_ps,
        40.0 - 5.0,
    );
    near(path(&report, "l2/D", Analysis::Min).required_ps, 90.0 + 9.0);
    Ok(())
}

#[test]
fn the_live_oracle_agrees_on_every_case() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!("skipped: no sta executable");
        return Ok(());
    };
    for case in CASES {
        let (top, library, verilog) = design(case);
        let file = case_file(&format!("{case}.sdc"));
        let run = StaRun::new(top)
            // `chronos::sta` searches the clear arc of the reset flip-flop.
            .preset_clear_arcs(case == "reset")
            .liberty(library)
            .verilog(verilog)
            .sdc(file.clone());
        let out = sta.report(&run).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        differential(case, &analyze(case, &read(file)?)?, &out.report);
    }
    Ok(())
}
