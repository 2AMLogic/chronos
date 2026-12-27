//! The fixtures through `chronos::sta`: each fixture's SDC file parsed
//! against its linked netlist, the analysis converted into a
//! `TimingReport` and compared with the `golden.json` next to the fixture.
//! The endpoint times, the slack totals and the path identities asserted
//! below are the hand-derived values of each fixture's `README.md`.
//!
//! The analysis is then compared with the OpenSTA oracle directly, without
//! the golden report in between: with the text the oracle printed for each
//! fixture, and with a live run of it when the `sta` executable is installed.

use std::error::Error;

use chronos::liberty::{parse as parse_library, Library};
use chronos::sta::{self, Adjustment, Analysis, Path, TimingResult, Transition};
use chronos_harness::compare::{compare, Difference, Differences, Tolerance};
use chronos_harness::design;
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{self, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

fn library(source: &str) -> R<Library> {
    Ok(Library::from_ast(&parse_library(source)?)?)
}

fn golden(fixture: &Fixture) -> R<TimingReport> {
    Ok(TimingReport::from_json(&std::fs::read_to_string(
        fixture.golden(),
    )?)?)
}

/// The analysis of `fixture` under the constraints of its `.sdc`, and the
/// report made of it.
fn analyze(fixture: &Fixture) -> R<(TimingResult, TimingReport)> {
    analyze_with(fixture, &design::library()?)
}

/// The analysis of `fixture` under the constraints of its `.sdc`, with
/// `library` in place of the shared cell library, and the report made of it.
fn analyze_with(fixture: &Fixture, library: &Library) -> R<(TimingResult, TimingReport)> {
    design::with_design(fixture, library, fixture.sdc(), |netlist, constraints| {
        let result = sta::analyze(netlist, &constraints)?;
        let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
        Ok((result, report))
    })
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

#[test]
fn false_reconverge_matches_its_golden_report() -> R<()> {
    let fixture = &fixtures::FALSE_RECONVERGE;
    let (result, report) = analyze(fixture)?;
    assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");
    assert!(result.unmatched.is_empty());
    near(result.worst_negative_slack(), -3.02);
    near(result.total_negative_slack(), -3.02);
    // The false path from in2 hides the latest arrival at the shared pin
    // un2/ZN; the register path behind it is reported.
    for endpoint in ["ff2/D", "out1"] {
        let kept = path(&result, endpoint, Analysis::Max);
        assert_eq!(kept.startpoint, "ff1");
        assert!(
            route(kept).iter().any(|pin| pin == "un2/ZN"),
            "the shared pin"
        );
    }
    endpoint(
        &result,
        "ff2/D",
        Analysis::Max,
        "clk",
        "ff1",
        [68.28, 109.85, 41.57],
    );
    endpoint(
        &result,
        "ff2/D",
        Analysis::Min,
        "clk",
        "ff1",
        [67.175, 25.282, 41.893],
    );
    endpoint(
        &result,
        "out1",
        Analysis::Max,
        "clk",
        "ff1",
        [93.02, 90.0, -3.02],
    );
    endpoint(
        &result,
        "out1",
        Analysis::Min,
        "clk",
        "ff1",
        [91.621, -20.0, 111.621],
    );
    assert_eq!(
        route(path(&result, "out1", Analysis::Max)),
        [
            "clk", "ckbuf/A", "ckbuf/Z", "ff1/CK", "ff1/Q", "un2/A", "un2/ZN", "ubuf/A", "ubuf/Z",
            "out1"
        ]
    );

    report.validate()?;
    let differences = compare(&report, &golden(fixture)?, TOLERANCE);
    assert!(differences.is_empty(), "{}", differences);
    Ok(())
}

#[test]
fn async_reset_matches_its_golden_report() -> R<()> {
    let fixture = &fixtures::ALL[3];
    let (result, report) = analyze(fixture)?;

    assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");
    near(result.worst_negative_slack(), -21.95);
    near(result.total_negative_slack(), -26.375);
    endpoint(
        &result,
        "dout",
        Analysis::Max,
        "clk",
        "ff2",
        [59.775, 90.0, 30.225],
    );
    endpoint(
        &result,
        "dout",
        Analysis::Min,
        "clk",
        "ff2",
        [56.775, -20.0, 76.775],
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
    // The recovery and the removal check of the reset pin both fail.
    endpoint(
        &result,
        "ff1/RN",
        Analysis::Max,
        "clk",
        "rn",
        [112.4, 109.6875, -2.7125],
    );
    endpoint(
        &result,
        "ff1/RN",
        Analysis::Min,
        "clk",
        "rn",
        [27.4, 29.1125, -1.7125],
    );

    // Recovery times the rising edge of rn, which ends the reset, against
    // the clock edge a period later; removal its falling edge, which begins
    // the reset, against the clock edge itself.
    let reset = ["rn", "rnbuf/A", "rnbuf/Z", "ff1/RN"];
    let capture = ["clk", "ckbuf/A", "ckbuf/Z", "ff1/CK"];
    let recovery = path(&result, "ff1/RN", Analysis::Max);
    assert_eq!(route(recovery), reset);
    assert_eq!(capture_route(recovery), capture);
    assert_eq!(
        recovery.points.last().map(|point| point.transition),
        Some(Transition::Rise)
    );
    near(recovery.capture, 122.7);
    assert!(matches!(
        recovery.adjustments.as_slice(),
        [Adjustment::Recovery(_)]
    ));
    near(recovery.adjustments[0].signed(), -13.0125);
    let removal = path(&result, "ff1/RN", Analysis::Min);
    assert_eq!(route(removal), reset);
    assert_eq!(capture_route(removal), capture);
    assert_eq!(
        removal.points.last().map(|point| point.transition),
        Some(Transition::Fall)
    );
    near(removal.capture, 22.7);
    assert!(matches!(
        removal.adjustments.as_slice(),
        [Adjustment::Removal(_)]
    ));
    near(removal.adjustments[0].signed(), 6.4125);

    // The assertion of rn clears Q through the clear arc of the cell, and
    // what it launches is both the latest and the earliest arrival at the
    // data pin of the second flop: the falling edge of rn throughout, from
    // the port and not from a register, against the clock edge at ff2.
    let launch = ["rn", "rnbuf/A", "rnbuf/Z", "ff1/RN", "ff1/Q", "ff2/D"];
    let capture = ["clk", "ckbuf2/A", "ckbuf2/Z", "ff2/CK"];
    let setup = path(&result, "ff2/D", Analysis::Max);
    assert_eq!(route(setup), launch);
    assert_eq!(capture_route(setup), capture);
    assert_eq!(
        setup
            .points
            .iter()
            .map(|point| point.transition)
            .collect::<Vec<_>>(),
        [Transition::Fall; 6]
    );
    near(setup.points[4].delay, 23.2);
    near(setup.points[4].slew, 15.25);
    near(setup.capture, 122.7);
    assert!(matches!(
        setup.adjustments.as_slice(),
        [Adjustment::Setup(_)]
    ));
    near(setup.adjustments[0].signed(), -9.05);
    let hold = path(&result, "ff2/D", Analysis::Min);
    assert_eq!(route(hold), launch);
    assert_eq!(capture_route(hold), capture);
    near(hold.points[4].delay, 23.2);
    near(hold.points[4].slew, 15.2);
    near(hold.capture, 22.7);
    assert!(matches!(hold.adjustments.as_slice(), [Adjustment::Hold(_)]));
    near(hold.adjustments[0].signed(), 3.52);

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
    for fixture in fixtures::lumped() {
        let report =
            parse_report(&captured(fixture)?).unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        differential(fixture, &report)?;
    }
    Ok(())
}

/// The field each difference of `differences` names.
fn fields(differences: &Differences) -> Vec<&str> {
    differences
        .iter()
        .map(|difference| match difference {
            Difference::Number { field, .. } | Difference::Name { field, .. } => field.as_str(),
            Difference::Only { item, .. } => item.as_str(),
        })
        .collect()
}

#[test]
fn swapping_the_recovery_and_removal_tables_fails_the_captured_report() -> R<()> {
    let fixture = &fixtures::ALL[3];
    let oracle = parse_report(&captured(fixture)?)?;
    oracle.validate()?;

    // The cell states one table on each check of RN. Given to the other
    // check, each makes the analysis disagree with the oracle on that check
    // alone: the paths to dout and ff1/D are not touched.
    let source = std::fs::read_to_string(fixtures::cells())?;
    let (recovery, removal) = (
        r#""10.25, 19.25", "12.50, 21.50""#,
        r#""4.75, 9.25", "7.00, 11.50""#,
    );
    assert_eq!(source.matches(recovery).count(), 1);
    assert_eq!(source.matches(removal).count(), 1);
    let swapped = source
        .replace(recovery, "swapped")
        .replace(removal, recovery)
        .replace("swapped", removal);
    assert_ne!(swapped, source);
    let (_, native) = analyze_with(fixture, &library(&swapped)?)?;
    native.validate()?;

    let differences = compare(&native, &oracle, TOLERANCE);
    assert!(!differences.is_empty(), "the swapped tables were not read");
    for field in fields(&differences) {
        let reset_check = field.starts_with("endpoint ff1/RN") || field.starts_with("path ff1/RN");
        let total = field.ends_with("_negative_slack_ps");
        assert!(
            reset_check || total,
            "a path the tables of RN take no part in differs: {field}"
        );
    }
    // What the swapped tables give: a recovery time of 4 + 0.10 * 16 +
    // 0.05 * 16.25 = 6.4125 ps, which the release of rn at 112.4 ps meets,
    // and a removal time of 13.0125 ps, which its assertion at 27.4 ps fails
    // by more than the committed table makes it.
    let swapped_check = |endpoint: &str, analysis: report::Analysis| {
        native
            .paths
            .iter()
            .find(|path| path.endpoint == endpoint && path.analysis == analysis)
            .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
    };
    near(
        swapped_check("ff1/RN", report::Analysis::Max).required_ps,
        116.2875,
    );
    near(
        swapped_check("ff1/RN", report::Analysis::Max).slack_ps,
        3.8875,
    );
    near(
        swapped_check("ff1/RN", report::Analysis::Min).required_ps,
        35.7125,
    );
    near(
        swapped_check("ff1/RN", report::Analysis::Min).slack_ps,
        -8.3125,
    );
    // The setup check at ff2/D, which the swapped tables do not touch,
    // fails by 21.95 ps on the clear path from rn.
    near(native.worst_negative_slack_ps, -21.95);
    near(native.total_negative_slack_ps, -30.2625);

    // The same comparison with the library as it is committed.
    let (_, native) = analyze_with(fixture, &library(&source)?)?;
    let differences = compare(&native, &oracle, TOLERANCE);
    assert!(differences.is_empty(), "{differences}");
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
    for fixture in fixtures::lumped() {
        let run = StaRun::of(fixture);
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
