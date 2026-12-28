//! The clock latency and the clock uncertainty through `chronos::sta`, and
//! against the oracle.
//!
//! Every `.sdc` file under `fixtures/<fixture>/clocks/` states the source
//! latency and the network latency of a clock (`set_clock_latency`) and its
//! uncertainty (`set_clock_uncertainty`), on the clock or on its port, on
//! top of the fixture's own constraints. Each case is analyzed and compared
//! with the report OpenSTA 3.1.0 printed for it, captured under
//! `tests/data/opensta/<fixture>.<case>.txt`: every clock, endpoint and path
//! within 1e-4 ps, as the fixtures themselves are in `combinational_sta.rs`.
//! The reports were captured with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- <fixture>/clocks/<case>.sdc --raw
//! ```
//!
//! and are produced again by a live run whenever the `sta` executable is
//! installed. Beyond the comparison, the cases are checked by hand against
//! the baseline of their fixture: the latency moves the launch and the
//! capture references by the stated amounts, the uncertainty moves the
//! required time of the checks that pay it and of no other, and the path
//! breakdown states both as terms of their own.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use chronos::sta::{self, Adjustment, Analysis, Path, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::design;
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{parse_report, OpenSta, ParseError, StaRun};
use chronos_harness::report::{Analysis as ReportAnalysis, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// The clock constraint cases of `fixture`: each `.sdc` file under its
/// `clocks/` directory, by file name without the extension.
fn cases(fixture: &Fixture) -> R<Vec<(String, PathBuf)>> {
    let mut cases = Vec::new();
    let directory = fixture.dir().join("clocks");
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

/// The constraint file of `case` under the `clocks/` directory of `fixture`.
fn case(fixture: &Fixture, case: &str) -> R<PathBuf> {
    Ok(fixture.dir().join("clocks").join(format!("{case}.sdc")))
}

/// The analysis of `fixture` under the constraints of `sdc`, and those
/// constraints.
fn analyze(fixture: &Fixture, sdc: &std::path::Path) -> R<(TimingConstraints, TimingResult)> {
    let library = design::library()?;
    design::with_design(fixture, &library, sdc, |netlist, constraints| {
        let result = sta::analyze(netlist, &constraints)?;
        Ok((constraints, result))
    })
}

/// The text the oracle printed for a case, captured from a real run of it.
fn captured(fixture: &Fixture, case: &str) -> R<String> {
    Ok(fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta")
            .join(format!("{}.{}.txt", fixture.name, case)),
    )?)
}

/// Checks the analysis of a case against the oracle's report of it: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`].
fn differential(
    fixture: &Fixture,
    case: &str,
    sdc: &std::path::Path,
    oracle: Result<TimingReport, ParseError>,
) -> R<(TimingResult, TimingReport)> {
    let (constraints, result) = analyze(fixture, sdc)?;
    let native = TimingReport::from_sta(fixture.top(), &constraints, &result);
    let name = format!("{}.{}", fixture.name, case);
    let oracle = oracle.unwrap_or_else(|error| panic!("{name}: {error}"));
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
    Ok((result, native))
}

#[track_caller]
fn near(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{what}: expected {expected}, got {actual}"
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

#[track_caller]
fn point<'a>(path: &'a Path, capture: bool, pin: &str) -> &'a chronos::sta::PathPoint {
    let points = if capture {
        &path.capture_points
    } else {
        &path.points
    };
    points
        .iter()
        .find(|point| point.pin == pin)
        .unwrap_or_else(|| panic!("no pin {pin} on the path to {}", path.endpoint))
}

/// The rows of the oracle's path that `startpoint` launches under
/// `path_type` which state a clock latency or the clock uncertainty, with
/// the delay they print: the rows of the launch first, then those of the
/// capture. The clock pins of a capture are reported one period later
/// under the late analysis, where the first capture edge follows the
/// launch.
fn clock_rows(text: &str, startpoint: &str, path_type: &str) -> Vec<(String, f64)> {
    let mut rows = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("Startpoint:") {
            inside = line.starts_with(&format!("Startpoint: {startpoint} "));
        } else if inside && line.starts_with("Path Type:") {
            inside = line.ends_with(path_type);
        } else if inside && line.starts_with("slack") {
            inside = false;
        } else if inside {
            let words: Vec<&str> = line.split_whitespace().collect();
            if let [delay, _time, description @ ..] = words.as_slice() {
                let row = description.join(" ");
                let latency = row.starts_with("clock source latency")
                    || row.starts_with("clock network delay")
                    || row == "clock uncertainty";
                if latency {
                    rows.push((row, delay.parse().unwrap()));
                }
            }
        }
    }
    rows
}

/// The checks of `reg_to_reg` with the latency and the uncertainty of its
/// clock, by hand: against the baseline of its `README.md`, the source
/// latency moves every clock reference and the uncertainty every required
/// time that pays it, each stated as a term of the path.
#[test]
fn latency_moves_both_references_and_uncertainty_the_required_time() -> R<()> {
    let fixture = &fixtures::ALL[2];
    let sdc = case(fixture, "latency_uncertainty")?;
    let text = captured(fixture, "latency_uncertainty")?;
    let (result, _) = differential(fixture, "latency_uncertainty", &sdc, parse_report(&text))?;
    let (latency, setup, hold) = (8.0, 5.0, 7.0);

    // The register path: the launch and the capture each pay the source
    // latency of 8 ps before their buffers. The network latency of 3 ps
    // takes no part: the clock is propagated.
    let max = path(&result, "ff2/D", Analysis::Max);
    assert_eq!(max.startpoint, "ff1");
    near(point(max, false, "clk").arrival, latency, "launch source");
    near(
        point(max, false, "ff1/CK").arrival,
        latency + 22.7,
        "launch clock pin",
    );
    near(max.arrival, latency + 102.79, "arrival");
    near(
        point(max, true, "clk").arrival,
        100.0 + latency,
        "capture source",
    );
    near(
        point(max, true, "ff2/CK").arrival,
        100.0 + latency + 26.3,
        "capture clock pin",
    );
    near(max.capture, 100.0 + latency + 26.3, "capture");
    assert_eq!(
        max.adjustments,
        [
            Adjustment::SetupUncertainty(setup),
            Adjustment::Setup(11.8775)
        ]
    );
    near(max.required, max.capture - setup - 11.8775, "required");
    // The baseline slack of 11.6325 ps loses the latency of the slower
    // capture buffer twice over, on the launch and on the capture, and
    // the setup uncertainty.
    near(max.slack, 11.6325 - 5.0, "slack");
    let min = path(&result, "ff2/D", Analysis::Min);
    near(point(min, false, "clk").arrival, latency, "launch source");
    near(point(min, true, "clk").arrival, latency, "capture source");
    assert_eq!(
        min.adjustments,
        [Adjustment::HoldUncertainty(hold), Adjustment::Hold(3.551)]
    );
    near(min.required, latency + 26.3 + hold + 3.551, "required");
    near(min.slack, 68.614 - 7.0, "slack");
    assert_eq!(
        clock_rows(&text, "ff1 (rising", "max"),
        [
            ("clock source latency".to_owned(), latency),
            ("clock source latency".to_owned(), latency),
            ("clock uncertainty".to_owned(), -setup)
        ]
    );

    // The input delay counts from the clock as it reaches the port: the
    // late analysis launches din 50 ps after the late edge.
    let input = path(&result, "ff1/D", Analysis::Max);
    assert_eq!(input.startpoint, "din");
    assert_eq!(point(input, false, "din").arrival, latency + 50.0);
    assert_eq!(point(input, true, "clk").arrival, 100.0 + latency);
    near(
        input.required,
        100.0 + latency + 22.7 - setup - 13.0,
        "input required",
    );
    near(input.slack, 59.7 - 5.0, "input slack");
    assert_eq!(
        clock_rows(&text, "din", "max"),
        [
            ("clock network delay (propagated)".to_owned(), latency),
            ("clock source latency".to_owned(), latency),
            ("clock uncertainty".to_owned(), -setup)
        ]
    );

    // The output delay counts from the clock as well: the early analysis
    // captures dout against the late edge, and gives up the hold
    // uncertainty.
    let out = path(&result, "dout", Analysis::Min);
    assert!(out.capture_points.is_empty());
    near(out.arrival, latency + 26.3 + 34.975, "output arrival");
    near(out.capture, latency, "output capture");
    assert_eq!(
        out.adjustments,
        [
            Adjustment::HoldUncertainty(hold),
            Adjustment::OutputDelay(20.0)
        ]
    );
    near(out.required, latency + hold - 20.0, "output required");
    near(out.slack, 81.275 - 7.0, "output slack");
    assert_eq!(
        clock_rows(&text, "ff2", "min"),
        [
            ("clock source latency".to_owned(), latency),
            ("clock network delay (propagated)".to_owned(), latency),
            ("clock uncertainty".to_owned(), hold)
        ]
    );
    let out = path(&result, "dout", Analysis::Max);
    near(out.capture, 100.0 + latency, "output capture");
    assert_eq!(
        out.adjustments,
        [
            Adjustment::SetupUncertainty(setup),
            Adjustment::OutputDelay(10.0)
        ]
    );
    near(
        out.required,
        100.0 + latency - setup - 10.0,
        "output required",
    );
    near(out.slack, 25.725 - 5.0, "output slack");
    Ok(())
}

#[test]
fn no_latency_moves_the_requirement_of_a_bounded_output() -> R<()> {
    let fixture = &fixtures::ALL[2];
    let sdc = case(fixture, "bounded_output")?;
    let text = captured(fixture, "bounded_output")?;
    let (result, _) = differential(fixture, "bounded_output", &sdc, parse_report(&text))?;
    for (analysis, required, bound) in [
        (Analysis::Max, 70.0, Adjustment::MaxDelay(80.0)),
        (Analysis::Min, 20.0, Adjustment::MinDelay(40.0)),
    ] {
        let found = path(&result, "dout", analysis);
        near(found.required, required, "required");
        near(found.capture, 0.0, "capture");
        assert_eq!(found.adjustments[0], bound);
        let reference = found.capture_reference.ok_or("no capture reference")?;
        near(reference.latency, 0.0, "capture latency");
        let launch = found.launch_reference.ok_or("no launch reference")?;
        near(launch.latency, 8.0, "launch latency");
    }

    // Without the bounds the output counts from its clock, latency and all.
    let unbounded = fs::read_to_string(&sdc)?
        .lines()
        .filter(|line| !line.starts_with("set_max_delay") && !line.starts_with("set_min_delay"))
        .collect::<Vec<_>>()
        .join("\n");
    let library = design::library()?;
    let verilog = fs::read_to_string(fixture.verilog())?;
    let design = chronos::netlist::parse(&verilog)?;
    let netlist =
        chronos::netlist::link(design.module(fixture.top()).ok_or("missing top")?, &library)?;
    let constraints = chronos::sdc::parse(&unbounded, &netlist, &library)?;
    let result = sta::analyze(&netlist, &TimingConstraints::try_from(&constraints)?)?;
    let found = path(&result, "dout", Analysis::Max);
    near(found.capture, 108.0, "capture");
    near(found.required, 98.0, "required");
    Ok(())
}

#[test]
fn physical_clock_latency_round_trips_on_each_trace() -> R<()> {
    let fixture = fixtures::by_name("reg_to_reg").ok_or("missing reg_to_reg")?;
    let library = design::library()?;
    let sdc = fs::read_to_string(fixture.sdc())?.replace(
        "set_propagated_clock [get_clocks clk]",
        "set_clock_latency 10 [get_clocks clk]",
    );
    let verilog = fs::read_to_string(fixture.verilog())?;
    let design = chronos::netlist::parse(&verilog)?;
    let netlist =
        chronos::netlist::link(design.module(fixture.top()).ok_or("missing top")?, &library)?;
    let constraints = TimingConstraints::try_from(&chronos::sdc::parse(&sdc, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    let native = TimingReport::from_sta(fixture.top(), &constraints, &result);
    let report = TimingReport::from_json(&native.to_json()?)?;
    let path = report
        .paths
        .iter()
        .find(|p| p.endpoint == "ff2/D" && p.analysis == chronos_harness::report::Analysis::Max)
        .ok_or("missing setup path")?;
    for (points, pin) in [(&path.points, "ff1/CK"), (&path.capture_points, "ff2/CK")] {
        let sink = points
            .iter()
            .find(|p| p.pin == pin)
            .ok_or("missing clock pin")?;
        assert_eq!(sink.clock_latency_ps, Some(10.0), "{pin}");
        near(sink.delay_ps, 10.0, "total delay at the clock pin");
        let latency: Option<f64> = points.iter().map(|p| p.clock_latency_ps).sum();
        assert_eq!(
            latency,
            Some(10.0),
            "network latency is paid once per trace"
        );
    }
    Ok(())
}

/// A virtual clock has no network, so its network latency adds to its
/// source latency at every input and output delay, under the ideal clock.
#[test]
fn a_virtual_clock_pays_its_network_latency_at_its_io_delays() -> R<()> {
    let fixture = &fixtures::ALL[0];
    let sdc = case(fixture, "latency_uncertainty")?;
    let text = captured(fixture, "latency_uncertainty")?;
    let (result, native) = differential(fixture, "latency_uncertainty", &sdc, parse_report(&text))?;
    let (early, late, setup, hold) = (6.0 + 3.0, 9.0 + 3.0, 5.0, 7.0);
    // in1 arrives 167.432 ps after its input delay; out1 is due 50 ps before
    // the capture, or 30 ps after it, in the baseline.
    let max = path(&result, "out1", Analysis::Max);
    near(max.arrival, late + 50.0 + 117.432, "late arrival");
    near(max.capture, 100.0 + early, "late capture");
    assert_eq!(
        max.adjustments,
        [
            Adjustment::SetupUncertainty(setup),
            Adjustment::OutputDelay(50.0)
        ]
    );
    near(max.required, 100.0 + early - setup - 50.0, "late required");
    near(max.slack, -117.432 - 8.0, "late slack");
    let min = path(&result, "out1", Analysis::Min);
    near(min.arrival, early + 50.0 + 116.144, "early arrival");
    near(min.capture, late, "early capture");
    assert_eq!(
        min.adjustments,
        [
            Adjustment::HoldUncertainty(hold),
            Adjustment::OutputDelay(30.0)
        ]
    );
    near(min.required, late + hold - 30.0, "early required");
    near(min.slack, 196.144 - 10.0, "early slack");
    // Read the native JSON as a client does. Both reference times can be
    // reconstructed without consulting the SDC or an oracle report.
    let report = TimingReport::from_json(&native.to_json()?)?;
    for path in &report.paths {
        let (timed, edge, launch, capture) = match path.analysis {
            chronos_harness::report::Analysis::Max => (max, 100.0, late, early),
            chronos_harness::report::Analysis::Min => (min, 0.0, early, late),
        };
        let start = path.launch_reference.ok_or("missing launch reference")?;
        let end = path.capture_reference.ok_or("missing capture reference")?;
        assert_eq!(timed.launch_reference.map(Into::into), Some(start));
        assert_eq!(timed.capture_reference.map(Into::into), Some(end));
        assert_eq!(
            (start.edge_ps, start.latency_ps, start.input_delay_ps),
            (0.0, launch, 50.0)
        );
        assert_eq!(
            (end.edge_ps, end.latency_ps, end.input_delay_ps),
            (edge, capture, 0.0)
        );
        near(
            start.edge_ps
                + start.latency_ps
                + start.input_delay_ps
                + path.points.iter().map(|p| p.delay_ps).sum::<f64>(),
            path.arrival_ps,
            "JSON arrival",
        );
        near(
            end.edge_ps + end.latency_ps + path.adjustments.iter().map(|a| a.delay_ps).sum::<f64>(),
            path.required_ps,
            "JSON required time",
        );
    }
    assert_eq!(
        clock_rows(&text, "in1", "min"),
        [
            ("clock network delay (ideal)".to_owned(), early),
            ("clock network delay (ideal)".to_owned(), late),
            ("clock uncertainty".to_owned(), hold)
        ]
    );
    Ok(())
}

/// The recovery check pays the setup uncertainty and the removal check the
/// hold uncertainty, each with the source latency on both sides of it.
#[test]
fn recovery_pays_the_setup_uncertainty_and_removal_the_hold_uncertainty() -> R<()> {
    let fixture = &fixtures::ALL[3];
    let sdc = case(fixture, "uncertainty")?;
    let text = captured(fixture, "uncertainty")?;
    let (result, _) = differential(fixture, "uncertainty", &sdc, parse_report(&text))?;
    let (latency, setup, hold) = (4.0, 5.0, 7.0);
    // In the baseline the recovery check has 2.7125 ps of negative slack and
    // the removal check 1.7125 ps, with rn at 90 and 5 ps past its edge, 22.4
    // ps behind its buffer, and the clock pin at 22.7 ps.
    let recovery = path(&result, "ff1/RN", Analysis::Max);
    assert_eq!(recovery.startpoint, "rn");
    near(
        point(recovery, false, "rn").arrival,
        latency + 90.0,
        "recovery launch",
    );
    near(recovery.arrival, latency + 112.4, "recovery arrival");
    near(
        point(recovery, true, "clk").arrival,
        100.0 + latency,
        "recovery capture source",
    );
    near(
        point(recovery, true, "ff1/CK").arrival,
        100.0 + latency + 22.7,
        "recovery capture pin",
    );
    near(recovery.capture, 100.0 + latency + 22.7, "recovery capture");
    assert_eq!(
        recovery.adjustments,
        [
            Adjustment::SetupUncertainty(setup),
            Adjustment::Recovery(13.0125)
        ]
    );
    near(recovery.slack, -2.7125 - setup, "recovery slack");
    let removal = path(&result, "ff1/RN", Analysis::Min);
    near(removal.arrival, latency + 27.4, "removal arrival");
    near(removal.capture, latency + 22.7, "removal capture");
    assert_eq!(
        removal.adjustments,
        [
            Adjustment::HoldUncertainty(hold),
            Adjustment::Removal(6.4125)
        ]
    );
    near(removal.slack, -1.7125 - hold, "removal slack");
    // The oracle states the launch latency of rn, then the capture latency
    // and the setup uncertainty; the path rn launches through the clear arc
    // to ff2/D follows with the same rows.
    assert_eq!(
        clock_rows(&text, "rn", "max")[..3],
        [
            ("clock network delay (propagated)".to_owned(), latency),
            ("clock source latency".to_owned(), latency),
            ("clock uncertainty".to_owned(), -setup)
        ]
    );
    let out = path(&result, "dout", Analysis::Min);
    near(out.capture, latency, "output capture");
    assert_eq!(
        out.adjustments,
        [
            Adjustment::HoldUncertainty(hold),
            Adjustment::OutputDelay(20.0)
        ]
    );
    Ok(())
}

/// The `clock reconvergence pessimism` rows the oracle prints for the paths
/// `startpoint` launches under `path_type`, with the delay they print.
fn credit_rows(text: &str, startpoint: &str, path_type: &str) -> Vec<f64> {
    let mut rows = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("Startpoint:") {
            inside = line.starts_with(&format!("Startpoint: {startpoint} "));
        } else if inside && line.starts_with("Path Type:") {
            inside = line.ends_with(path_type);
        } else if inside && line.starts_with("slack") {
            inside = false;
        } else if inside && line.ends_with("clock reconvergence pessimism") {
            rows.push(line.split_whitespace().next().unwrap().parse().unwrap());
        }
    }
    rows
}

/// The credit a path states in ps, positive where it relaxes its check.
fn credit_of(path: &Path) -> f64 {
    path.adjustments
        .iter()
        .filter(|adjustment| {
            matches!(
                adjustment,
                Adjustment::SetupReconvergence(_) | Adjustment::HoldReconvergence(_)
            )
        })
        .map(|adjustment| adjustment.signed())
        .sum::<f64>()
        * if path.analysis == Analysis::Max {
            1.0
        } else {
            -1.0
        }
}

fn reported<'a>(
    report: &'a TimingReport,
    endpoint: &str,
    analysis: ReportAnalysis,
) -> &'a chronos_harness::report::PathReport {
    report
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis:?} path to {endpoint}"))
}

/// A source latency that differs early from late is paid twice over at a
/// check between two registers, once on the late launch and once on the
/// early capture, and the difference is given back to the check as clock
/// reconvergence pessimism, after the uncertainty and before the check: the
/// slack of `reg_to_reg` is that of its baseline again. The path from `din`
/// and the path to `dout` have a clock network on one side alone and keep
/// paying it. Without the option the check pays the difference, and the
/// comparison with the oracle fails.
#[test]
fn the_difference_of_an_early_and_a_late_source_latency_is_given_back() -> R<()> {
    let fixture = &fixtures::ALL[2];
    let sdc = case(fixture, "source_latency_early_late")?;
    let text = captured(fixture, "source_latency_early_late")?;
    let (result, native) = differential(
        fixture,
        "source_latency_early_late",
        &sdc,
        parse_report(&text),
    )?;
    let (early, late, setup, hold) = (8.0, 12.0, 5.0, 7.0);
    let credit = late - early;
    // The late analysis launches ff1 from the late source and captures ff2
    // on the early edge a period later: the baseline slack of 11.6325 ps is
    // paid the difference twice over and given it back once.
    let max = path(&result, "ff2/D", Analysis::Max);
    assert_eq!(max.startpoint, "ff1");
    near(point(max, false, "clk").arrival, late, "launch source");
    near(
        point(max, true, "clk").arrival,
        100.0 + early,
        "capture source",
    );
    near(max.arrival, late + 102.79, "arrival");
    near(max.capture, 100.0 + early + 26.3, "capture");
    assert_eq!(
        max.adjustments,
        [
            Adjustment::SetupUncertainty(setup),
            Adjustment::SetupReconvergence(credit),
            Adjustment::Setup(11.8775)
        ]
    );
    near(
        max.required,
        max.capture - setup + credit - 11.8775,
        "required",
    );
    near(max.slack, 11.6325 - setup, "slack");
    let min = path(&result, "ff2/D", Analysis::Min);
    near(point(min, false, "clk").arrival, early, "launch source");
    near(point(min, true, "clk").arrival, late, "capture source");
    near(min.arrival, early + 98.465, "arrival");
    near(min.capture, late + 26.3, "capture");
    assert_eq!(
        min.adjustments,
        [
            Adjustment::HoldUncertainty(hold),
            Adjustment::HoldReconvergence(credit),
            Adjustment::Hold(3.551)
        ]
    );
    near(min.slack, 68.614 - hold, "slack");
    // The oracle states the credit with the sign of its analysis, after the
    // uncertainty and before the check.
    assert_eq!(
        credit_rows(&text, "ff1", "max"),
        [credit],
        "the oracle states the setup credit"
    );
    assert_eq!(
        credit_rows(&text, "ff1", "min"),
        [-credit],
        "the oracle states the hold credit"
    );
    assert_eq!(
        reported(&native, "ff2/D", ReportAnalysis::Max)
            .adjustments
            .iter()
            .map(|adjustment| adjustment.label.as_str())
            .collect::<Vec<_>>(),
        [
            "clock uncertainty",
            "clock reconvergence pessimism",
            "library setup time"
        ]
    );
    // The input and the output path count the late source once against the
    // early capture, or the other way round, and are given nothing back:
    // the baseline slacks of 59.7, 25.725 and 81.275 ps lose the difference
    // and the uncertainty.
    for (endpoint, analysis, before, uncertainty) in [
        ("ff1/D", Analysis::Max, 59.7, setup),
        ("dout", Analysis::Max, 25.725, setup),
        ("dout", Analysis::Min, 81.275, hold),
    ] {
        let path = path(&result, endpoint, analysis);
        assert_eq!(
            credit_of(path),
            0.0,
            "{endpoint} {analysis}: nothing is given back"
        );
        near(
            path.slack,
            before - uncertainty - credit,
            &format!("{endpoint} {analysis}"),
        );
    }
    for (startpoint, analysis) in [
        ("din", "max"),
        ("din", "min"),
        ("ff2", "max"),
        ("ff2", "min"),
    ] {
        assert_eq!(
            credit_rows(&text, startpoint, analysis),
            [0.0],
            "{startpoint} {analysis}: the oracle states no credit"
        );
    }

    // Without the option the check pays the difference: its setup slack is
    // 4 ps worse, and the report no longer matches the oracle's.
    let library = design::library()?;
    let (constraints, uncredited) =
        design::with_design(fixture, &library, &sdc, |netlist, constraints| {
            let result = sta::analyze_with_options(
                netlist,
                &constraints,
                None,
                &sta::AnalysisOptions {
                    clock_reconvergence: false,
                    ..sta::AnalysisOptions::default()
                },
            )?;
            Ok((constraints, result))
        })?;
    let max = path(&uncredited, "ff2/D", Analysis::Max);
    assert_eq!(
        credit_of(max),
        0.0,
        "nothing is given back without the option"
    );
    near(
        max.slack,
        11.6325 - setup - credit,
        "slack without the credit",
    );
    let uncredited = TimingReport::from_sta(fixture.top(), &constraints, &uncredited);
    let differences = compare(&uncredited, &parse_report(&text)?, TOLERANCE);
    assert!(
        differences
            .iter()
            .any(|difference| { format!("{difference:?}").contains("reconvergence") }),
        "the uncredited report differs from the oracle on the credit: {differences}"
    );
    Ok(())
}

/// An uncertainty stated on the port of a clock is paid by the checks the
/// clock captures and by no output delay: `dout` is the control, and keeps
/// the baseline required time, while the four checks of the registers give
/// up the stated margins.
#[test]
fn an_uncertainty_on_the_port_reaches_the_checks_and_not_the_output() -> R<()> {
    let fixture = &fixtures::ALL[3];
    let sdc = case(fixture, "port_uncertainty")?;
    let text = captured(fixture, "port_uncertainty")?;
    let (result, _) = differential(fixture, "port_uncertainty", &sdc, parse_report(&text))?;
    let (latency, setup, hold) = (4.0, 5.0, 7.0);
    for (endpoint, analysis, uncertainty) in [
        ("ff1/D", Analysis::Max, -setup),
        ("ff1/D", Analysis::Min, hold),
        ("ff1/RN", Analysis::Max, -setup),
        ("ff1/RN", Analysis::Min, hold),
    ] {
        let path = path(&result, endpoint, analysis);
        let paid = if analysis == Analysis::Max {
            Adjustment::SetupUncertainty(setup)
        } else {
            Adjustment::HoldUncertainty(hold)
        };
        assert_eq!(
            path.adjustments.first(),
            Some(&paid),
            "{endpoint} {analysis}"
        );
        // The source latency stated on the port is the clock's own: the
        // capture network starts 4 ps late, one period on under the late
        // analysis.
        let cycle = if analysis == Analysis::Max {
            100.0
        } else {
            0.0
        };
        assert_eq!(
            point(path, true, "clk").arrival,
            cycle + latency,
            "{endpoint} {analysis}"
        );
        let rows = clock_rows(&text, path.startpoint.as_str(), &analysis.to_string());
        assert!(
            rows.contains(&("clock uncertainty".to_owned(), uncertainty)),
            "{endpoint} {analysis}: the oracle states the uncertainty: {rows:?}"
        );
    }
    for analysis in [Analysis::Min, Analysis::Max] {
        let out = path(&result, "dout", analysis);
        assert!(
            out.adjustments.iter().all(|adjustment| !matches!(
                adjustment,
                Adjustment::SetupUncertainty(_) | Adjustment::HoldUncertainty(_)
            )),
            "{analysis}: dout pays no uncertainty"
        );
    }
    near(
        path(&result, "dout", Analysis::Max).required,
        100.0 + latency - 10.0,
        "dout max",
    );
    near(
        path(&result, "dout", Analysis::Min).required,
        latency - 20.0,
        "dout min",
    );
    for analysis in ["min", "max"] {
        assert!(
            clock_rows(&text, "ff2", analysis)
                .iter()
                .all(|(row, _)| row != "clock uncertainty"),
            "{analysis}: the oracle states no uncertainty at dout"
        );
    }
    Ok(())
}

#[test]
fn the_clock_cases_match_the_captured_oracle_reports() -> R<()> {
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
    assert_eq!(count, 7, "one captured report per case");
    Ok(())
}

#[test]
fn the_clock_cases_match_the_live_oracle() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    for fixture in fixtures::lumped() {
        for (case, sdc) in cases(fixture)? {
            let run = StaRun::of(fixture).sdc(&sdc);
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
                Err(error) => panic!("{}.{}: {error}", fixture.name, case),
            };
            differential(fixture, &case, &sdc, oracle)?;
        }
    }
    Ok(())
}
