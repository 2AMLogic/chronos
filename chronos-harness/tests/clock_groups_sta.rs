//! `set_clock_groups` and `set_clock_uncertainty -from -to` through
//! `chronos::sta`, against the oracle: the design of the harness's own under
//! `tests/data/opensta/clock_groups/`, with two and with three clocks, and
//! the latches of `tests/data/opensta/latches/` under both commands. The
//! comparison is of every timed endpoint and analysis, so a check one side
//! makes and the other does not is a difference. The live test skips when
//! `sta` is absent.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, Analysis, Path as StaPath, TimingConstraints, TimingResult};
use chronos::timing_model::{extract, MacroAxes, MacroRequest, ModelError};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

const CASES: [&str; 11] = [
    "two",
    "two.pair",
    "two.groups",
    "three",
    "three.pair",
    "three.single_group",
    "three.two_groups",
    "three.three_groups",
    "three.renamed",
    "latches.groups",
    "latches.pair",
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta")
}

/// The top module, library and netlist of `case`.
fn design(case: &str) -> (&'static str, PathBuf, PathBuf) {
    if case.starts_with("latches") {
        let dir = data_dir().join("latches");
        ("latches", dir.join("latches.lib"), dir.join("latches.v"))
    } else {
        (
            "clock_groups",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/chronos_test_stdcells.lib"),
            data_dir().join("clock_groups/clock_groups.v"),
        )
    }
}

fn sdc_path(case: &str) -> PathBuf {
    data_dir().join(format!("clock_groups/{case}.sdc"))
}

fn read(path: PathBuf) -> R<String> {
    Ok(std::fs::read_to_string(path)?)
}

/// The analysis of the design of `case` under the SDC text `text`.
fn analyze_text(case: &str, text: &str) -> R<(TimingResult, TimingReport)> {
    let (top, library, verilog) = design(case);
    let library = Library::from_ast(&parse_library(&read(library)?)?)?;
    let verilog = read(verilog)?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).ok_or("no top module")?, &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((result, report))
}

fn analyze(case: &str) -> R<(TimingResult, TimingReport)> {
    analyze_text(case, &read(sdc_path(case))?)
}

/// The three-clock design under its own constraints and `extra`.
fn with(extra: &str) -> R<TimingResult> {
    let text = read(sdc_path("three"))? + extra;
    Ok(analyze_text("three", &text)?.0)
}

fn differential(case: &str, oracle: &TimingReport) -> R<()> {
    let (_, native) = analyze(case)?;
    native
        .validate()
        .unwrap_or_else(|e| panic!("chronos::sta under {case}: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("the oracle under {case}: {e}"));
    if case.starts_with("latches") {
        latch_differential(case, &native, oracle);
    } else {
        let differences = compare(&native, oracle, TOLERANCE);
        assert!(
            differences.is_empty(),
            "chronos::sta against the oracle under {case}, in that order: {differences}"
        );
    }
    Ok(())
}

/// The same endpoints, analyses, arrivals and slacks, with the required time
/// at the data pin of a latch stated as `latches_sta.rs` describes: the two
/// slacks differ there by the borrow limit less the borrowed time.
fn latch_differential(case: &str, native: &TimingReport, oracle: &TimingReport) {
    assert_eq!(native.paths.len(), oracle.paths.len(), "{case}");
    for (mine, theirs) in native.paths.iter().zip(&oracle.paths) {
        let at = format!("{case}: {} {:?}", theirs.endpoint, theirs.analysis);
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
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

fn find<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> Option<&'a StaPath> {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
}

#[track_caller]
fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a StaPath {
    find(result, endpoint, analysis).unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

#[test]
fn every_case_matches_the_captured_oracle_report() -> R<()> {
    for case in CASES {
        let oracle = read(data_dir().join(format!("clock_groups/{case}.txt")))?;
        differential(case, &parse_report(&oracle)?)?;
    }
    Ok(())
}

#[test]
fn a_margin_between_two_clocks_moves_the_required_time_alone() -> R<()> {
    let base = with("")?;
    // Without a flag both analyses, with one that analysis alone. An explicit
    // zero replaces the 2 ps of the capture clock. `ro` and the output `qo`
    // are launched by A and captured by A and C.
    for (flag, setup, hold) in [
        ("", true, true),
        ("-setup", true, false),
        ("-hold", false, true),
    ] {
        for margin in [5.0, 0.0] {
            let result = with(&format!(
                "set_clock_uncertainty {flag} -from [get_clocks A] -to C {margin}\n\
                 set_clock_uncertainty {flag} -from V -to A {margin}\n"
            ))?;
            for endpoint in ["qo", "ro/D"] {
                for (analysis, stated) in [(Analysis::Max, setup), (Analysis::Min, hold)] {
                    let (was, is) = (
                        path(&base, endpoint, analysis),
                        path(&result, endpoint, analysis),
                    );
                    let moved = if stated { margin - 2.0 } else { 0.0 };
                    let sign = match analysis {
                        Analysis::Max => -1.0,
                        Analysis::Min => 1.0,
                    };
                    near(is.arrival, was.arrival);
                    near(is.required, was.required + sign * moved);
                    near(is.slack, was.slack - moved);
                }
            }
        }
    }
    // The other direction and another launch clock keep their margins.
    let other = with("set_clock_uncertainty -from C -to A 50\n")?;
    assert_eq!(other.paths, base.paths);
    Ok(())
}

#[test]
fn launch_clocks_of_one_waveform_are_treated_apart_where_they_reconverge() -> R<()> {
    // `ra` (A) and `rb` (B) reach `rc/D` through one mux, `rb` later by a
    // buffer, so under one margin its arrival is the worst. It does not hide
    // the check of the other.
    let base = with("")?;
    let was = path(&base, "rc/D", Analysis::Max).clone();
    assert_eq!(was.startpoint, "rb");
    // Cutting B off leaves A to be checked.
    let cut = with("set_clock_groups -asynchronous -group B -group C\n")?;
    let is = path(&cut, "rc/D", Analysis::Max);
    assert_eq!(is.startpoint, "ra");
    assert!(is.slack > was.slack);
    let earlier = was.arrival - is.arrival;
    // A margin of 50 ps on A makes the earlier arrival the worst.
    let margin = with("set_clock_uncertainty -setup -from A -to C 50\n")?;
    let worst = path(&margin, "rc/D", Analysis::Max);
    assert_eq!(worst.startpoint, "ra");
    near(worst.arrival, was.arrival - earlier);
    near(worst.required, was.required - 48.0);
    near(worst.slack, was.slack - 48.0 + earlier);
    Ok(())
}

#[test]
fn a_suppressed_crossing_is_not_paired_at_all() -> R<()> {
    // No common period within the limit: an error unless the two are cut.
    let text = read(sdc_path("three"))?.replace("-name C -period 100 ", "-name C -period 99.999 ");
    let error = analyze_text("three", &text).err().ok_or("no error")?;
    assert!(error.to_string().contains("common period"), "{error}");
    let (result, _) = analyze_text(
        "three",
        &format!("{text}set_clock_groups -asynchronous -group C\n"),
    )?;
    assert!(find(&result, "rc/D", Analysis::Max).is_none());
    assert!(find(&result, "qo", Analysis::Max).is_none());
    assert!(find(&result, "q", Analysis::Max).is_none());
    assert!(find(&result, "rb/D", Analysis::Max).is_some());
    Ok(())
}

#[test]
fn a_latch_between_periods_is_no_error_across_groups() -> R<()> {
    let text = read(data_dir().join("latches/latches.sdc"))?
        .replace("-name p2 -period 100 ", "-name p2 -period 50 ")
        .replace("-waveform {50 90}", "-waveform {25 45}");
    let error = analyze_text("latches.groups", &text)
        .err()
        .ok_or("no error")?;
    assert!(error.to_string().contains("period"), "{error}");
    let (result, _) = analyze_text(
        "latches.groups",
        &format!("{text}\nset_clock_groups -asynchronous -group p2\n"),
    )?;
    assert!(find(&result, "l2/D", Analysis::Max).is_none());
    assert!(find(&result, "l1/D", Analysis::Max).is_some());
    Ok(())
}

#[test]
fn an_exception_does_not_bring_a_suppressed_check_back() -> R<()> {
    let result = with(
        "set_clock_groups -asynchronous -group A -group C\n\
         set_max_delay 30 -from [get_clocks A] -to [get_clocks C]\n",
    )?;
    assert!(find(&result, "qo", Analysis::Max).is_none());
    assert_eq!(path(&result, "rc/D", Analysis::Max).startpoint, "rb");
    Ok(())
}

#[test]
fn a_macro_model_refuses_what_it_cannot_carry() -> R<()> {
    let library = Library::from_ast(&parse_library(&read(design("three").1)?)?)?;
    let verilog = "module m (ck, d, q);\n  input ck, d;\n  output q;\n  \
                   DFF r (.CK(ck), .D(d), .Q(q));\nendmodule\n";
    let design = parse(verilog)?;
    let netlist = link(&design.modules[0], &library)?;
    let base = "create_clock -name k -period 100 [get_ports ck]\n\
                set_input_transition 20 [get_ports {ck d}]\n\
                set_input_delay 1 -clock k [get_ports d]\n\
                set_output_delay 1 -clock k [get_ports q]\n";
    for (extra, command) in [
        (
            "set_clock_groups -asynchronous -group k",
            "set_clock_groups",
        ),
        (
            "set_clock_uncertainty -from k -to k 5",
            "set_clock_uncertainty -from/-to",
        ),
    ] {
        let sdc = sdc::parse(&format!("{base}{extra}\n"), &netlist, &library)?;
        let constraints = TimingConstraints::try_from(&sdc)?;
        let error = extract(&MacroRequest {
            netlist: &netlist,
            library: &library,
            constraints: &constraints,
            spef: None,
            axes: MacroAxes {
                slews_ps: vec![10.0, 20.0],
                loads_ff: vec![2.0, 4.0],
            },
            reference_loads_ff: Default::default(),
        })
        .err()
        .ok_or("no error")?;
        assert_eq!(error, ModelError::TimingException { command });
    }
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
        let run = StaRun::new(top)
            .liberty(library)
            .verilog(verilog)
            .sdc(sdc_path(case));
        let out = sta.report(&run).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        differential(case, &out.report)?;
    }
    Ok(())
}
