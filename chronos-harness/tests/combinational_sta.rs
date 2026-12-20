//! The combinational fixtures through `chronos::sta`: the constraints of each
//! fixture's `.sdc` transcribed into `TimingConstraints`, the analysis
//! converted into a `TimingReport` and compared with the `golden.json` next to
//! the fixture. The endpoint times, the slack totals and the path identities
//! asserted below are the hand-derived values of each fixture's `README.md`.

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

/// The analysis of `fixture` under `constraints`, and the report made of it.
fn analyze(fixture: &Fixture, constraints: &TimingConstraints) -> R<(TimingResult, TimingReport)> {
    let library = library()?;
    let source = std::fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, &library)?;
    let graph = build(&netlist)?;
    let result = sta::analyze(&netlist, &graph, constraints)?;
    let report = TimingReport::from_sta(&netlist.module, constraints, &result);
    Ok((result, report))
}

fn vclk() -> BTreeMap<String, Clock> {
    [(
        "vclk".to_owned(),
        Clock {
            period: 100.0,
            waveform: vec![0.0, 50.0],
            propagation: ClockPropagation::Ideal,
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

/// The pins along `path`, from its startpoint to its endpoint.
fn route(path: &Path) -> Vec<String> {
    assert_eq!(path.points[0].pin, path.startpoint);
    path.points.iter().map(|point| point.pin.clone()).collect()
}

#[track_caller]
fn endpoint(
    result: &TimingResult,
    endpoint: &str,
    analysis: Analysis,
    startpoint: &str,
    arrival: f64,
    required: f64,
    slack: f64,
) {
    let path = path(result, endpoint, analysis);
    assert_eq!(path.startpoint, startpoint);
    assert_eq!(path.clock, "vclk");
    near(path.arrival, arrival);
    near(path.required, required);
    near(path.slack, slack);
}

#[test]
fn inv_chain_matches_its_golden_report() -> R<()> {
    let fixture = &fixtures::ALL[0];
    let constraints = TimingConstraints {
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
    };
    let (result, report) = analyze(fixture, &constraints)?;

    assert_eq!(result.paths.len(), 2, "one path per analysis");
    near(result.worst_negative_slack(), -117.432);
    near(result.total_negative_slack(), -117.432);
    endpoint(
        &result,
        "out1",
        Analysis::Max,
        "in1",
        167.432,
        50.0,
        -117.432,
    );
    endpoint(
        &result,
        "out1",
        Analysis::Min,
        "in1",
        166.144,
        -30.0,
        196.144,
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
    let constraints = TimingConstraints {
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
    };
    let (result, report) = analyze(fixture, &constraints)?;

    assert_eq!(result.paths.len(), 4, "one path per output and analysis");
    near(result.worst_negative_slack(), -106.2);
    near(result.total_negative_slack(), -196.25);
    endpoint(&result, "sum", Analysis::Max, "sel", 146.2, 40.0, -106.2);
    endpoint(&result, "cout", Analysis::Max, "sel", 130.05, 40.0, -90.05);
    endpoint(&result, "sum", Analysis::Min, "ci", 45.8, -20.0, 65.8);
    endpoint(&result, "cout", Analysis::Min, "ci", 48.7, -20.0, 68.7);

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
