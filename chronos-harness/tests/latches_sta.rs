//! Latches and time borrowing through `chronos::sta`, against the oracle:
//! the design of the harness's own under `tests/data/opensta/latches/`, a
//! two-phase chain of three transparent latches, compared with what OpenSTA
//! 3.1.0 printed for it. The numbers asserted below are derived by hand in
//! the `README.md` next to the design. The two tools state the required time
//! at the data pin of a latch differently, and the test checks the relation
//! between the two rather than equality, as the `README.md` sets out. The
//! live test skips when `sta` is absent.

mod common;

use common::live_oracle;
use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, Analysis, Path as StaPath, TimingConstraints, TimingResult};
use chronos_harness::opensta::{parse_report, StaRun};
use chronos_harness::report::{Analysis as ReportAnalysis, PathReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps.
const TOLERANCE: f64 = 1e-4;

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/latches")
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data_dir().join(name))?)
}

/// The analysis of the design, the constraints it was analyzed under, and
/// the report made of it.
fn analyze() -> R<(TimingConstraints, TimingResult, TimingReport)> {
    analyze_with("latches.lib", "latches.sdc")
}

/// [`analyze`] with another library and constraint file of the directory.
fn analyze_with(lib: &str, sdc: &str) -> R<(TimingConstraints, TimingResult, TimingReport)> {
    let liberty = read(lib)?;
    let library = Library::from_ast(&parse_library(&liberty)?)?;
    let verilog = read("latches.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design.module("latches").ok_or("no module latches")?,
        &library,
    )?;
    let sdc = read(sdc)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((constraints, result, report))
}

fn oracle_run() -> StaRun {
    StaRun::new("latches")
        .liberty(data_dir().join("latches.lib"))
        .verilog(data_dir().join("latches.v"))
        .sdc(data_dir().join("latches.sdc"))
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < TOLERANCE,
        "{actual} is not {expected}"
    );
}

#[track_caller]
fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a StaPath {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis:?} path to {endpoint}"))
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

/// Checks the report of `chronos::sta` against a report of the oracle.
///
/// The arrival times agree throughout. At the data pin of a latch under
/// `Max` the oracle states the opening edge of the latch plus the time the
/// data borrowed as the required time, so that its slack there is zero
/// while the data borrows within the limit and negative only over it;
/// `chronos::sta` states the closing edge less the setup time, the latest
/// the data may arrive, so that its slack is the time left to borrow. The
/// two differ by exactly the limit less the borrowed time, which both state
/// alike. Every other check has the same required time in both.
fn differential(native: &TimingReport, oracle: &TimingReport) {
    native
        .validate()
        .unwrap_or_else(|e| panic!("chronos::sta: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("the oracle: {e}"));
    assert_eq!(native.endpoints.len(), oracle.endpoints.len());
    for (mine, theirs) in native.paths.iter().zip(&oracle.paths) {
        assert_eq!(mine.endpoint, theirs.endpoint, "the endpoints agree");
        assert_eq!(mine.analysis, theirs.analysis, "the analyses agree");
        near(mine.arrival_ps, theirs.arrival_ps);
        // The oracle states the borrow of the latch a path ends at alone.
        let unused = match theirs.borrows.last() {
            Some(theirs) => {
                let mine = mine
                    .borrows
                    .last()
                    .filter(|mine| mine.pin == theirs.pin)
                    .unwrap_or_else(|| {
                        panic!(
                            "{} {:#?}: no borrow at {} on the chronos path",
                            mine.endpoint, mine.analysis, theirs.pin
                        )
                    });
                near(mine.borrowed_ps, theirs.borrowed_ps);
                near(mine.limit_ps, theirs.limit_ps);
                mine.limit_ps - mine.borrowed_ps
            }
            None => 0.0,
        };
        near(mine.slack_ps, theirs.slack_ps + unused);
    }
}

#[test]
fn the_chain_times_as_derived_by_hand() -> R<()> {
    let (_, result, _) = analyze()?;

    // `d` arrives at 1 ps, while `l1` is open since 0 ps, and goes through
    // at 2 ps; the first gate brings the data to `l2` at 62 ps, 12 ps after
    // `l2` opened at 50 ps: `l2` lends those, and the check at `l2/D` is
    // against the closing edge at 90 ps.
    let at_l2 = path(&result, "l2/D", Analysis::Max);
    near(at_l2.arrival, 62.0);
    near(at_l2.required, 90.0);
    near(at_l2.slack, 28.0);
    // `l2` launches at 63 ps; 45 ps later the data is at `l3/D` at 108 ps,
    // 8 ps after `l3` opened at 100 ps, and `l3` lends those in turn. The
    // capture is the closing edge at 140 ps, not the one at 40 ps that a
    // path launched by `p1` would be checked against.
    let at_l3 = path(&result, "l3/D", Analysis::Max);
    near(at_l3.arrival, 108.0);
    near(at_l3.required, 140.0);
    near(at_l3.slack, 32.0);
    // `l3` launches at 109 ps, and the output is captured by the next
    // rising edge of `p1`, 100 ps after the launch from `l3` counted.
    let to_z = path(&result, "z", Analysis::Max);
    near(to_z.arrival, 9.0);
    near(to_z.required, 100.0);
    near(to_z.slack, 91.0);
    // The holds: against the closing edges, with the data a period on where
    // the launch precedes the closing edge in the cycle.
    for (endpoint, arrival, required, slack) in [
        ("l1/D", 101.0, 40.0, 61.0),
        ("l2/D", 161.0, 90.0, 71.0),
        ("l3/D", 96.0, 40.0, 56.0),
        ("z", 1.0, 0.0, 1.0),
    ] {
        let hold = path(&result, endpoint, Analysis::Min);
        near(hold.arrival, arrival);
        near(hold.required, required);
        near(hold.slack, slack);
        assert!(hold.borrows.is_empty(), "no borrow under Min at {endpoint}");
    }
    let at_l1 = path(&result, "l1/D", Analysis::Max);
    near(at_l1.arrival, 1.0);
    near(at_l1.required, 40.0);
    near(at_l1.slack, 39.0);
    Ok(())
}

#[test]
fn the_report_states_what_each_latch_lent() -> R<()> {
    let (_, _, report) = analyze()?;
    let to_z = reported(&report, "z", ReportAnalysis::Max);
    let stated: Vec<_> = to_z
        .borrows
        .iter()
        .map(|borrow| (borrow.pin.as_str(), borrow.borrowed_ps, borrow.limit_ps))
        .collect();
    assert_eq!(
        stated,
        [
            ("l1/D", 1.0, 40.0),
            ("l2/D", 12.0, 40.0),
            ("l3/D", 8.0, 40.0)
        ]
    );
    // The latch a path ends at is stated last.
    let at_l3 = reported(&report, "l3/D", ReportAnalysis::Max);
    assert_eq!(at_l3.borrows.len(), 3);
    assert_eq!(at_l3.borrows[2].pin, "l3/D");
    near(at_l3.borrows[2].limit_ps, 40.0);
    // A hold path borrows nothing, and says so by saying nothing.
    assert!(reported(&report, "z", ReportAnalysis::Min)
        .borrows
        .is_empty());
    // The JSON carries the borrows and reads them back.
    let json = report.to_json()?;
    assert!(json.contains("\"borrows\""), "{json}");
    let back = TimingReport::from_json(&json)?;
    assert_eq!(back, report);
    Ok(())
}

#[test]
fn the_agrees_with_the_captured_oracle_report() -> R<()> {
    let (_, _, native) = analyze()?;
    let oracle = parse_report(&read("latches.txt")?)?;
    differential(&native, &oracle);
    Ok(())
}

#[test]
fn the_agrees_with_the_oracle_when_it_is_installed() -> R<()> {
    let Some(oracle) = live_oracle()? else {
        return Ok(());
    };
    let (_, _, native) = analyze()?;
    let output = oracle.report(&oracle_run())?;
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    differential(&native, &output.report);
    // The program's own text, parsed, is the capture.
    differential(&native, &parse_report(&read("latches.txt")?)?);
    Ok(())
}

#[test]
fn the_setup_uncertainty_comes_off_what_a_latch_can_lend() -> R<()> {
    let liberty = read("latches.lib")?;
    let library = Library::from_ast(&parse_library(&liberty)?)?;
    let verilog = read("latches.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design.module("latches").ok_or("no module latches")?,
        &library,
    )?;
    let sdc = format!(
        "{}\nset_clock_uncertainty -setup 30 [get_clocks p2]\n\
         set_clock_latency -source -max -rise 3 [get_clocks p2]\n\
         set_clock_latency -source -max -fall 20 [get_clocks p2]\n",
        read("latches.sdc")?
    );
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    let check = path(&result, "l2/D", Analysis::Max);
    near(check.arrival, 62.0);
    near(check.capture, 90.0);
    near(check.required, 60.0);
    near(check.slack, -2.0);
    // The late waveform opens at 53 ps and closes at 110 ps. The setup
    // window at the latch and on paths through it runs from 50 to 90 ps.
    for endpoint in ["l2/D", "l3/D", "z"] {
        let lent = path(&result, endpoint, Analysis::Max)
            .borrows
            .iter()
            .find(|borrow| borrow.pin == "l2/D")
            .ok_or("l2 lends nothing")?;
        near(lent.borrowed, 12.0);
        near(lent.limit, 10.0);
    }
    Ok(())
}

/// A late `-cell_check` factor scales the setup time a latch holds back from
/// what it can lend, as the oracle does.
#[test]
fn a_check_factor_scales_the_borrow_limit() -> R<()> {
    let (_, _, native) = analyze_with("latches_setup.lib", "latches_setup.sdc")?;
    let captured = parse_report(&read("latches_setup.txt")?)?;
    differential(&native, &captured);
    // l2 is open for 40 ps and holds back twice its 5 ps setup time.
    let through = reported(&native, "l2/D", ReportAnalysis::Max);
    near(through.borrows.last().ok_or("no borrow")?.limit_ps, 30.0);
    Ok(())
}

/// A generated enable whose selected edges are late pairs the data a cycle
/// on: the borrow is measured on that cycle too, as OpenSTA 3.1.0 does, at
/// the latch and on the path through it.
#[test]
fn a_late_generated_enable_keeps_the_time_borrowed() -> R<()> {
    let library = Library::from_ast(&parse_library(&read("latches.lib")?)?)?;
    let verilog = read("latches.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design.module("latches").ok_or("no module latches")?,
        &library,
    )?;
    let text = format!(
        "{}create_generated_clock -name late -source [get_ports ck2] -edges {{5 6 7}} \
         [get_pins l2/E]\n",
        read("latches.sdc")?
    );
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    for endpoint in ["l2/D", "z"] {
        let through = path(&result, endpoint, Analysis::Max);
        let borrow = through
            .borrows
            .iter()
            .find(|borrow| borrow.pin == "l2/D")
            .ok_or("nothing borrowed at l2/D")?;
        near(borrow.borrowed, 12.0);
    }
    Ok(())
}
