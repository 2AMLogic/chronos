//! The timing exceptions through `chronos::sta`, and against the oracle.
//!
//! Every `.sdc` file under `fixtures/<fixture>/exceptions/` holds the
//! constraints of its fixture and one or two exception commands, a false path
//! or a multicycle path. Each case is analyzed and compared with the report
//! OpenSTA 3.1.0 printed for it, captured under
//! `tests/data/opensta/<fixture>.<case>.txt`: every clock, endpoint and path
//! within 1e-4 ps, as the fixtures themselves are in `combinational_sta.rs`.
//! A case the oracle times no path for must time none here either. The
//! reports were captured with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- <fixture>/exceptions/<case>.sdc --raw
//! ```
//!
//! and are produced again by a live run whenever the `sta` executable is
//! installed.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chronos::graph::build;
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, Analysis, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::fixtures::{self, Fixture, FALSE_RECONVERGE};
use chronos_harness::opensta::{parse_report, OpenSta, OracleError, ParseError, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

fn library() -> R<Library> {
    let source = fs::read_to_string(fixtures::cells())?;
    Ok(Library::from_ast(&parse_library(&source)?)?)
}

/// The exception cases of `fixture`: each `.sdc` file under its
/// `exceptions/` directory, by file name without the extension.
fn cases(fixture: &Fixture) -> R<Vec<(String, PathBuf)>> {
    let mut cases = Vec::new();
    let directory = fixture.dir().join("exceptions");
    let Ok(entries) = fs::read_dir(&directory) else {
        return Ok(cases);
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "sdc") {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or("a case without a name")?;
            cases.push((name.to_owned(), path));
        }
    }
    cases.sort();
    Ok(cases)
}

/// The analysis of `fixture` under the constraints of `sdc`, and those
/// constraints.
fn analyze(fixture: &Fixture, sdc: &Path) -> R<(TimingConstraints, TimingResult)> {
    let library = library()?;
    let source = fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, &library)?;
    let source = fs::read_to_string(sdc)?;
    let parsed = sdc::parse(&source, &netlist, &library)?;
    let constraints = TimingConstraints::try_from(&parsed)?;
    let result = sta::analyze(&netlist, &build(&netlist)?, &constraints)?;
    Ok((constraints, result))
}

/// The text the oracle printed for a case, captured from a real run of it.
fn captured(fixture: &Fixture, case: &str) -> R<String> {
    Ok(fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta")
            .join(format!("{}.{}.txt", fixture.name, case)),
    )?)
}

/// Checks the analysis of a case against the oracle's report of it: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`]; a report with no path at all is compared by its absence.
fn differential(
    fixture: &Fixture,
    case: &str,
    sdc: &Path,
    oracle: Result<TimingReport, ParseError>,
) -> R<()> {
    let (constraints, result) = analyze(fixture, sdc)?;
    let native = TimingReport::from_sta(fixture.top(), &constraints, &result);
    let name = format!("{}.{}", fixture.name, case);
    match oracle {
        Ok(oracle) => {
            native
                .validate()
                .unwrap_or_else(|e| panic!("{name}: chronos::sta: {e}"));
            oracle
                .validate()
                .unwrap_or_else(|e| panic!("{name}: the oracle: {e}"));
            let differences = compare(&native, &oracle, TOLERANCE);
            assert!(
                differences.is_empty(),
                "{name}: chronos::sta against the oracle, in that order: {differences}"
            );
        }
        Err(ParseError::NoPaths) => assert!(
            result.paths.is_empty(),
            "{name}: the oracle times no path, but chronos::sta reports {}",
            result.paths.len()
        ),
        Err(error) => panic!("{name}: {error}"),
    }
    // An exception that matches no path is listed, never an error.
    let unmatched: Vec<&str> = result
        .unmatched
        .iter()
        .map(|exception| exception.command.as_str())
        .collect();
    assert_eq!(unmatched, expected_unmatched(case), "{name}");
    assert!(
        result
            .unmatched
            .iter()
            .enumerate()
            .all(|(index, exception)| index == exception.index),
        "{name}: unmatched exceptions are listed in the order of the constraints"
    );
    Ok(())
}

/// The commands a case leaves unmatched: the case made for it, the two
/// `-through` stages in the reverse order, which no path passes through, and
/// a `-through` in the clock network, which is part of no path.
fn expected_unmatched(case: &str) -> &'static [&'static str] {
    match case {
        "unmatched_exception" => &["set_false_path -from [get_ports din] -to [get_ports dout]"],
        "false_through_reversed" => {
            &["set_false_path -through [get_pins ubuf/A] -through [get_pins u1/ZN]"]
        }
        "false_through_clock_buffer" => &["set_false_path -through [get_pins ckbuf1/A]"],
        _ => &[],
    }
}

#[test]
fn the_exception_cases_match_the_captured_oracle_reports() -> R<()> {
    let mut count = 0;
    for fixture in fixtures::lumped() {
        for (case, sdc) in cases(fixture)? {
            differential(
                fixture,
                &case,
                &sdc,
                parse_report(&captured(fixture, &case)?),
            )?;
            count += 1;
        }
    }
    assert_eq!(count, 29, "one captured report per case");
    Ok(())
}

#[test]
fn the_exception_cases_match_the_live_oracle() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    for fixture in fixtures::lumped() {
        for (case, sdc) in cases(fixture)? {
            let run = StaRun::new(fixture.top())
                .liberty(fixtures::cells())
                .verilog(fixture.verilog())
                .sdc(&sdc);
            let oracle = match sta.report(&run) {
                Ok(oracle) => {
                    assert!(
                        oracle.errors.is_empty(),
                        "{}.{}: {:?}",
                        fixture.name,
                        case,
                        oracle.errors
                    );
                    Ok(oracle.report)
                }
                // The oracle reads a report without a path as a parse error.
                Err(OracleError::Parse(ParseError::NoPaths)) => Err(ParseError::NoPaths),
                Err(error) => panic!("{}.{}: {error}", fixture.name, case),
            };
            differential(fixture, &case, &sdc, oracle)?;
        }
    }
    Ok(())
}

/// The path of `timing` to `endpoint` under `analysis`, if any.
fn path<'a>(timing: &'a TimingResult, endpoint: &str, analysis: Analysis) -> Option<&'a sta::Path> {
    timing
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
}

/// The path of `timing` to `endpoint` under `analysis`, which has to exist.
#[track_caller]
fn timed<'a>(timing: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a sta::Path {
    path(timing, endpoint, analysis).unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

#[test]
fn a_false_path_leaves_the_register_path_behind_it() -> R<()> {
    let fixture = &FALSE_RECONVERGE;
    let exceptions = fixture.dir().join("exceptions");
    let (_, with) = analyze(fixture, &fixture.sdc())?;
    let (_, without) = analyze(fixture, &exceptions.join("without_false_path.sdc"))?;
    let (_, through) = analyze(fixture, &exceptions.join("false_through_branch.sdc"))?;
    assert!(with.unmatched.is_empty());
    assert_eq!(with, through, "-from the port and -through the branch");

    // The shared pin un2/ZN is the end of the check at ff2/D and on the way
    // to out1. Without the false path the path from in2 is the latest at it
    // and is reported at both; with it, the register path behind it is.
    let endpoints = ["ff2/D", "out1"];
    for endpoint in endpoints {
        let other = timed(&without, endpoint, Analysis::Max);
        assert_eq!(other.startpoint, "in2", "{endpoint} without the false path");
        let kept = timed(&with, endpoint, Analysis::Max);
        assert_eq!(kept.startpoint, "ff1", "{endpoint} with the false path");
        assert_ne!(kept.slack, other.slack, "{endpoint}");
    }
    let out1 = timed(&with, "out1", Analysis::Max);
    // The hand-derived values of the fixture's README.
    near(out1.arrival, 93.02);
    near(out1.required, 90.0);
    near(out1.slack, -3.02);
    let shared = out1
        .points
        .iter()
        .find(|point| point.pin == "un2/ZN")
        .ok_or("the path passes the shared pin")?;
    // The false path sets the transition at the shared pin: 15.8 ps from the
    // branch through un1, not the 14.82 ps of the register path itself.
    near(shared.arrival, 68.28);
    near(shared.slew, 15.8);

    // The earliest path at the shared pin is the register path with or
    // without the false path, so the hold checks do not move.
    for endpoint in endpoints {
        assert_eq!(
            timed(&with, endpoint, Analysis::Min),
            timed(&without, endpoint, Analysis::Min),
            "{endpoint}"
        );
    }
    near(without.worst_negative_slack(), -13.09);
    near(with.worst_negative_slack(), -3.02);
    Ok(())
}
