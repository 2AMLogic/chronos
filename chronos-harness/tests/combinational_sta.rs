//! The fixtures through `chronos::sta`: the constraints of each fixture's
//! `.sdc` transcribed into `TimingConstraints`, the analysis converted into a
//! `TimingReport` and compared with the `golden.json` next to the fixture.
//! The endpoint times, the slack totals and the path identities asserted
//! below are the hand-derived values of each fixture's `README.md`.
//!
//! The analysis is then compared with the OpenSTA oracle directly, without
//! the golden report in between: with the text the oracle printed for each
//! fixture, and with a live run of it when the `sta` executable is installed.

use std::collections::BTreeMap;
use std::error::Error;

use chronos::graph::build;
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sta::{
    self, Analysis, Clock, ClockPropagation, InputConstraint, OutputConstraint, Path,
    TimingConstraints, TimingResult,
};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

fn library() -> R<Library> {
    let source = std::fs::read_to_string(fixtures::cells())?;
    Ok(Library::from_ast(&parse_library(&source)?)?)
}

fn golden(fixture: &Fixture) -> R<TimingReport> {
    Ok(TimingReport::from_json(&std::fs::read_to_string(
        fixture.golden(),
    )?)?)
}

/// The analysis of `fixture` under the constraints of its `.sdc`, and the
/// report made of it.
fn analyze(fixture: &Fixture) -> R<(TimingResult, TimingReport)> {
    let constraints = constraints(fixture);
    let library = library()?;
    let source = std::fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, &library)?;
    let graph = build(&netlist)?;
    let result = sta::analyze(&netlist, &graph, &constraints)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((result, report))
}

/// The constraints of `fixture`'s `.sdc`, transcribed for `chronos::sta`.
fn constraints(fixture: &Fixture) -> TimingConstraints {
    match fixture.name {
        "inv_chain" => TimingConstraints {
            clocks: vclk(),
            inputs: [("in1".to_owned(), input(50.0))].into(),
            outputs: [(
                "out1".to_owned(),
                OutputConstraint {
                    clock: "vclk".to_owned(),
                    delay_min: 30.0,
                    delay_max: 50.0,
                    pin_load: 10.0,
                },
            )]
            .into(),
            wire_caps: [
                ("n1".to_owned(), 4.0),
                ("n2".to_owned(), 4.0),
                ("n3".to_owned(), 4.0),
                ("out1".to_owned(), 4.0),
            ]
            .into(),
        },
        "comb_mux_adder" => TimingConstraints {
            clocks: vclk(),
            inputs: [
                ("a".to_owned(), input(20.0)),
                ("b".to_owned(), input(30.0)),
                ("sel".to_owned(), input(40.0)),
                ("ci".to_owned(), input(10.0)),
            ]
            .into(),
            outputs: [
                ("sum".to_owned(), output(8.0)),
                ("cout".to_owned(), output(6.0)),
            ]
            .into(),
            wire_caps: BTreeMap::new(),
        },
        "reg_to_reg" => TimingConstraints {
            clocks: [(
                "clk".to_owned(),
                Clock {
                    period: 100.0,
                    waveform: vec![0.0, 50.0],
                    propagation: ClockPropagation::Propagated,
                    sources: vec!["clk".to_owned()],
                },
            )]
            .into(),
            inputs: [
                ("clk".to_owned(), input(0.0)),
                ("din".to_owned(), input(50.0)),
            ]
            .into(),
            outputs: [(
                "dout".to_owned(),
                OutputConstraint {
                    clock: "clk".to_owned(),
                    delay_min: 20.0,
                    delay_max: 10.0,
                    pin_load: 10.0,
                },
            )]
            .into(),
            wire_caps: [
                ("clk1".to_owned(), 3.0),
                ("clk2".to_owned(), 9.0),
                ("q1".to_owned(), 2.0),
                ("n1".to_owned(), 2.0),
                ("n2".to_owned(), 3.0),
                ("dout".to_owned(), 2.0),
            ]
            .into(),
        },
        other => panic!("no transcribed constraints for {other}"),
    }
}

fn vclk() -> BTreeMap<String, Clock> {
    [(
        "vclk".to_owned(),
        Clock {
            period: 100.0,
            waveform: vec![0.0, 50.0],
            propagation: ClockPropagation::Ideal,
            sources: Vec::new(),
        },
    )]
    .into()
}

fn input(arrival: f64) -> InputConstraint {
    InputConstraint {
        arrival_min: arrival,
        arrival_max: arrival,
        transition_rise: 20.0,
        transition_fall: 20.0,
    }
}

fn output(pin_load: f64) -> OutputConstraint {
    OutputConstraint {
        clock: "vclk".to_owned(),
        delay_min: 20.0,
        delay_max: 60.0,
        pin_load,
    }
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

#[track_caller]
fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a Path {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

/// The pins along `path`, from its startpoint to its endpoint. A register
/// launch lists its clock network first: its startpoint is then the instance
/// of the clock pin its clock-to-output arc leaves.
fn route(path: &Path) -> Vec<String> {
    let pins: Vec<String> = path.points.iter().map(|point| point.pin.clone()).collect();
    let instance = |pin: &str| pin.split('/').next() == Some(path.startpoint.as_str());
    assert!(
        pins.iter()
            .any(|pin| pin == &path.startpoint || instance(pin)),
        "{} does not start at {}",
        pins.join(" > "),
        path.startpoint
    );
    pins
}

#[track_caller]
fn endpoint(
    result: &TimingResult,
    endpoint: &str,
    analysis: Analysis,
    clock: &str,
    startpoint: &str,
    [arrival, required, slack]: [f64; 3],
) {
    let path = path(result, endpoint, analysis);
    assert_eq!(path.startpoint, startpoint);
    assert_eq!(path.clock, clock);
    near(path.arrival, arrival);
    near(path.required, required);
    near(path.slack, slack);
}

#[test]
fn inv_chain_matches_its_golden_report() -> R<()> {
    let fixture = &fixtures::ALL[0];
    let (result, report) = analyze(fixture)?;

    assert_eq!(result.paths.len(), 2, "one path per analysis");
    near(result.worst_negative_slack(), -117.432);
    near(result.total_negative_slack(), -117.432);
    endpoint(
        &result,
        "out1",
        Analysis::Max,
        "vclk",
        "in1",
        [167.432, 50.0, -117.432],
    );
    endpoint(
        &result,
        "out1",
        Analysis::Min,
        "vclk",
        "in1",
        [166.144, -30.0, 196.144],
    );
    let pins = [
        "in1", "u1/A", "u1/ZN", "u2/A", "u2/ZN", "u3/A", "u3/ZN", "u4/A", "u4/ZN", "out1",
    ];
    assert_eq!(route(path(&result, "out1", Analysis::Max)), pins);
    assert_eq!(route(path(&result, "out1", Analysis::Min)), pins);

    report.validate()?;
    let differences = compare(&report, &golden(fixture)?, TOLERANCE);
    assert!(differences.is_empty(), "{}", differences);
    Ok(())
}

#[test]
fn comb_mux_adder_matches_its_golden_report() -> R<()> {
    let fixture = &fixtures::ALL[1];
    let (result, report) = analyze(fixture)?;

    assert_eq!(result.paths.len(), 4, "one path per output and analysis");
    near(result.worst_negative_slack(), -106.2);
    near(result.total_negative_slack(), -196.25);
    endpoint(
        &result,
        "sum",
        Analysis::Max,
        "vclk",
        "sel",
        [146.2, 40.0, -106.2],
    );
    endpoint(
        &result,
        "cout",
        Analysis::Max,
        "vclk",
        "sel",
        [130.05, 40.0, -90.05],
    );
    endpoint(
        &result,
        "sum",
        Analysis::Min,
        "vclk",
        "ci",
        [45.8, -20.0, 65.8],
    );
    endpoint(
        &result,
        "cout",
        Analysis::Min,
        "vclk",
        "ci",
        [48.7, -20.0, 68.7],
    );

    let through_mux = [
        "sel", "umux/S", "umux/Z", "ubuf/A", "ubuf/Z", "un1/A", "un1/ZN",
    ];
    let mut sum_max = through_mux.to_vec();
    sum_max.extend(["uq/B", "uq/ZN", "usum/B", "usum/ZN", "sum"]);
    assert_eq!(route(path(&result, "sum", Analysis::Max)), sum_max);
    let mut cout_max = through_mux.to_vec();
    cout_max.extend(["uc/B", "uc/ZN", "cout"]);
    assert_eq!(route(path(&result, "cout", Analysis::Max)), cout_max);
    assert_eq!(
        route(path(&result, "sum", Analysis::Min)),
        ["ci", "uq/A", "uq/ZN", "usum/B", "usum/ZN", "sum"]
    );
    assert_eq!(
        route(path(&result, "cout", Analysis::Min)),
        ["ci", "un1/B", "un1/ZN", "uc/B", "uc/ZN", "cout"]
    );

    report.validate()?;
    let differences = compare(&report, &golden(fixture)?, TOLERANCE);
    assert!(differences.is_empty(), "{}", differences);
    Ok(())
}

#[test]
fn reg_to_reg_matches_its_golden_report() -> R<()> {
    let fixture = &fixtures::ALL[2];
    let (result, report) = analyze(fixture)?;

    assert_eq!(result.paths.len(), 6, "one path per endpoint and analysis");
    near(result.worst_negative_slack(), 0.0);
    near(result.total_negative_slack(), 0.0);
    endpoint(
        &result,
        "dout",
        Analysis::Max,
        "clk",
        "ff2",
        [64.275, 90.0, 25.725],
    );
    endpoint(
        &result,
        "dout",
        Analysis::Min,
        "clk",
        "ff2",
        [61.275, -20.0, 81.275],
    );
    endpoint(
        &result,
        "ff1/D",
        Analysis::Max,
        "clk",
        "din",
        [50.0, 109.7, 59.7],
    );
    endpoint(
        &result,
        "ff1/D",
        Analysis::Min,
        "clk",
        "din",
        [50.0, 27.7, 22.3],
    );
    endpoint(
        &result,
        "ff2/D",
        Analysis::Max,
        "clk",
        "ff1",
        [102.79, 114.4225, 11.6325],
    );
    endpoint(
        &result,
        "ff2/D",
        Analysis::Min,
        "clk",
        "ff1",
        [98.465, 29.851, 68.614],
    );

    // The launch clock network comes first on a path a register launches, and
    // the capture clock network is reported beside a register's check.
    let launch = ["clk", "ckbuf1/A", "ckbuf1/Z", "ff1/CK"];
    let capture = ["clk", "ckbuf2/A", "ckbuf2/Z", "ff2/CK"];
    let to_d = path(&result, "ff2/D", Analysis::Max);
    assert_eq!(
        route(to_d),
        [
            "clk", "ckbuf1/A", "ckbuf1/Z", "ff1/CK", "ff1/Q", "u1/A", "u1/ZN", "ubuf/A", "ubuf/Z",
            "ff2/D"
        ]
    );
    assert_eq!(capture_route(to_d), capture);
    let to_out = path(&result, "dout", Analysis::Max);
    assert_eq!(
        route(to_out),
        ["clk", "ckbuf2/A", "ckbuf2/Z", "ff2/CK", "ff2/Q", "dout"]
    );
    assert!(
        capture_route(to_out).is_empty(),
        "an output port has no capture clock network"
    );
    let from_input = path(&result, "ff1/D", Analysis::Min);
    assert_eq!(route(from_input), ["din", "ff1/D"]);
    assert_eq!(capture_route(from_input), launch);

    report.validate()?;
    let differences = compare(&report, &golden(fixture)?, TOLERANCE);
    assert!(differences.is_empty(), "{}", differences);
    Ok(())
}

/// The pins along the capture clock network of `path`.
fn capture_route(path: &Path) -> Vec<String> {
    path.capture_points
        .iter()
        .map(|point| point.pin.clone())
        .collect()
}

/// The text the oracle printed for `fixture`, captured from a real run of it.
fn captured(fixture: &Fixture) -> R<String> {
    Ok(std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta")
            .join(format!("{}.txt", fixture.name)),
    )?)
}

/// Checks the analysis of `fixture` against the oracle's report of it: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`].
fn differential(fixture: &Fixture, oracle: &TimingReport) -> R<()> {
    let (_, native) = analyze(fixture)?;
    native
        .validate()
        .unwrap_or_else(|e| panic!("{}: chronos::sta: {e}", fixture.name));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("{}: the oracle: {e}", fixture.name));
    let differences = compare(&native, oracle, TOLERANCE);
    assert!(
        differences.is_empty(),
        "{}: chronos::sta against the oracle, in that order: {differences}",
        fixture.name
    );
    Ok(())
}

#[test]
fn the_fixtures_match_the_captured_oracle_reports() -> R<()> {
    for fixture in fixtures::ALL {
        let report =
            parse_report(&captured(fixture)?).unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        differential(fixture, &report)?;
    }
    Ok(())
}

#[test]
fn the_fixtures_match_the_live_oracle_report() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    for fixture in fixtures::ALL {
        let run = StaRun::new(fixture.top())
            .liberty(fixtures::cells())
            .verilog(fixture.verilog())
            .sdc(fixture.sdc());
        let oracle = sta
            .report(&run)
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        assert!(
            oracle.errors.is_empty(),
            "{}: {:?}",
            fixture.name,
            oracle.errors
        );
        differential(fixture, &oracle.report)?;
    }
    Ok(())
}
