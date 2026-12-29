//! The ideal clock transition and the per-edge pin capacitance of
//! `chronos::sta` against OpenSTA 3.1.0, on the hand-written fixtures under
//! `chronos/tests/fixtures/sta/`. The slacks are derived by hand in
//! `chronos/tests/clock_and_load.rs`; here the slack of every endpoint of the
//! two engines is compared, against what OpenSTA printed
//! (`tests/data/opensta/`, written by the `sta_report` example with `--raw`)
//! and against a live run, which is skipped when `sta` is absent.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, TimingConstraints};
use chronos_harness::compare::slack_statistics;
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints.
const TOLERANCE_PS: f64 = 1e-4;

/// Each case: the design, its constraints and the captured report.
const CASES: [(&str, &str, &str); 3] = [
    ("ideal_clock", "ideal_clock.sdc", "ideal_clock.txt"),
    (
        "ideal_clock",
        "ideal_clock.transition.sdc",
        "ideal_clock.clock_transition.txt",
    ),
    ("edge_load", "edge_load.sdc", "edge_load.txt"),
];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../chronos/tests/fixtures/sta")
        .join(name)
}

fn native(top: &str, commands: &str) -> R<TimingReport> {
    let read = |name: String| std::fs::read_to_string(fixture(&name));
    let library = Library::from_ast(&parse_library(&read(format!("{top}.lib"))?)?)?;
    let verilog = read(format!("{top}.v"))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).ok_or("no top module")?, &library)?;
    let constraints = sdc::parse(&read(commands.to_owned())?, &netlist, &library)?;
    let constraints = TimingConstraints::try_from(&constraints)?;
    let result = sta::analyze(&netlist, &constraints)?;
    Ok(TimingReport::from_sta(
        &netlist.module,
        &constraints,
        &result,
    ))
}

/// Compares the least slack of every endpoint. The paths are left out: the
/// two engines list the capture path of an ideal clock differently, `chronos`
/// from the source port and the oracle from the clock pin alone.
fn differential(top: &str, commands: &str, oracle: &TimingReport) -> R<()> {
    let native = native(top, commands)?;
    native.validate()?;
    oracle.validate()?;
    let statistics = slack_statistics(&native, oracle, TOLERANCE_PS);
    assert!(statistics.matched > 0, "{commands}: nothing matched");
    assert!(
        statistics.only_left.is_empty() && statistics.only_right.is_empty(),
        "{commands}: {statistics:?}"
    );
    for analysis in &statistics.analyses {
        assert!(
            analysis.beyond_threshold.is_empty(),
            "{commands}: {analysis:?}"
        );
    }
    Ok(())
}

#[test]
fn the_analysis_matches_the_captured_oracle_reports() -> R<()> {
    for (top, commands, capture) in CASES {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta")
            .join(capture);
        let report = parse_report(&std::fs::read_to_string(path)?)?;
        differential(top, commands, &report)?;
    }
    Ok(())
}

#[test]
fn the_live_oracle_agrees() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    for (top, commands, _) in CASES {
        let run = StaRun::new(top)
            .liberty(fixture(&format!("{top}.lib")))
            .verilog(fixture(&format!("{top}.v")))
            .sdc(fixture(commands));
        let out = sta.report(&run)?;
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        differential(top, commands, &out.report)?;
    }
    Ok(())
}
