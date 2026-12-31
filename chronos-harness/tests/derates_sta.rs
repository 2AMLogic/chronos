//! `set_timing_derate` through `chronos::sta`, and against the oracle.
//!
//! Every `.sdc` file under `fixtures/reg_to_reg/derates/` states one or more
//! `set_timing_derate` commands on top of the fixture's own constraints, on
//! the whole design or on named instances, library cells and nets, on delays or on checks.
//! The cases named `wire*` read the parasitics of `wire.spef` beside them,
//! which extracts the net `n1`, so that a `-net_delay` factor has a wire to
//! scale. Each case is analyzed and compared with the report OpenSTA 3.1.0
//! printed for it, captured under `tests/data/opensta/reg_to_reg.<case>.txt`:
//! every clock, endpoint and path within 1e-4 ps, as the clock cases are in
//! `clocks_sta.rs`. The reports were captured with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- reg_to_reg/derates/<case>.sdc --raw
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- reg_to_reg/derates/<case>.sdc --spef reg_to_reg/derates/wire.spef --raw
//! ```
//!
//! and are produced again by a live run whenever the `sta` executable is
//! installed. Beyond the comparison, the cases are checked by hand against
//! the baseline of the fixture's `README.md`: a late factor scales the
//! launch clock and the data stages of a setup check and an early factor its
//! capture clock, a hold check exchanges early and late, a clock-only or a
//! data-only setting leaves the other stages alone, a net-only setting leaves
//! the cells alone, repeated settings coexist, and every stage states the
//! factor that scaled it.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use chronos::spef;
use chronos::sta::{self, Adjustment, Analysis, Path, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::design;
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{parse_report, OpenSta, ParseError, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// The fixture of the derate cases: a propagated clock with two buffers of
/// different delays, so that the launch and the capture clock of a check
/// take different times.
fn fixture() -> R<&'static Fixture> {
    fixtures::by_name("reg_to_reg").ok_or_else(|| "missing reg_to_reg".into())
}

/// The derate cases: each `.sdc` file under the `derates/` directory of
/// `reg_to_reg`, by file name without the extension.
fn cases() -> R<Vec<(String, PathBuf)>> {
    let mut cases = Vec::new();
    for entry in fs::read_dir(fixture()?.dir().join("derates"))? {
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

/// The constraint file of the case called `name`.
fn case(name: &str) -> R<PathBuf> {
    cases()?
        .into_iter()
        .find(|(case, _)| case == name)
        .map(|(_, sdc)| sdc)
        .ok_or_else(|| format!("no derate case {name}").into())
}

/// The parasitics a case reads: `wire.spef` beside it for a case named
/// `wire` or `wire_<setting>`, and none for the others.
fn spef_of(case: &str) -> Option<PathBuf> {
    (case == "wire" || case.starts_with("wire_")).then(|| {
        fixture()
            .expect("reg_to_reg")
            .dir()
            .join("derates/wire.spef")
    })
}

/// The analysis of `reg_to_reg` under the constraints of `sdc`, with the
/// parasitics of `spef` where it has any, and those constraints.
fn analyze(
    fixture: &Fixture,
    sdc: &std::path::Path,
    spef: Option<&std::path::Path>,
) -> R<(TimingConstraints, TimingResult)> {
    let parasitics = match spef {
        Some(path) => Some(spef::parse(&fs::read_to_string(path)?)?),
        None => None,
    };
    let library = design::library()?;
    let (netlist, constraints) = design::load(fixture, &library, sdc)?;
    let result = sta::analyze_with_options(
        &netlist,
        &constraints,
        parasitics.as_ref(),
        &sta::AnalysisOptions::default(),
    )?;
    Ok((constraints, result))
}

/// The text the oracle printed for a case, captured from a real run of it.
fn captured(case: &str) -> R<String> {
    Ok(fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta")
            .join(format!("reg_to_reg.{case}.txt")),
    )?)
}

/// The oracle's run of a case: the fixture with the case's constraints and
/// parasitics in place of its own.
fn run_of(fixture: &Fixture, sdc: &std::path::Path, spef: Option<&std::path::Path>) -> StaRun {
    let run = StaRun::of(fixture).sdc(sdc);
    match spef {
        Some(path) => run.spef(path),
        None => run,
    }
}

/// Checks the analysis of a case against the oracle's report of it: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`].
fn differential(
    fixture: &Fixture,
    case: &str,
    sdc: &std::path::Path,
    spef: Option<&std::path::Path>,
    oracle: Result<TimingReport, ParseError>,
) -> R<(TimingConstraints, TimingResult, TimingReport)> {
    let (constraints, result) = analyze(fixture, sdc, spef)?;
    let native = TimingReport::from_sta(fixture.top(), &constraints, &result);
    let name = format!("reg_to_reg.{case}");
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
    Ok((constraints, result, native))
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
fn point<'a>(path: &'a Path, capture: bool, pin: &str) -> &'a sta::PathPoint {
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

/// Checks a stage of a path: its increment, and the factor that scaled it,
/// `None` where no factor other than 1 did.
#[track_caller]
fn stage(path: &Path, capture: bool, pin: &str, delay: f64, derate: Option<f64>) {
    let point = point(path, capture, pin);
    near(point.delay, delay, &format!("{pin} delay"));
    assert_eq!(point.derate, derate, "{pin} derate");
}

/// Checks the data stages of the path: the increment and the factor of each
/// of ff1/Q, u1/ZN and ubuf/Z, in the order of the path.
#[track_caller]
fn data_stages(path: &Path, expected: &[(f64, Option<f64>)]) {
    let found: Vec<_> = path
        .points
        .iter()
        .filter(|point| matches!(point.pin.as_str(), "ff1/Q" | "u1/ZN" | "ubuf/Z"))
        .collect();
    assert_eq!(
        found.len(),
        expected.len(),
        "data stages of the path to {}",
        path.endpoint
    );
    for (point, (delay, derate)) in found.iter().zip(expected) {
        near(point.delay, *delay, &format!("{} delay", point.pin));
        assert_eq!(point.derate, *derate, "{} derate", point.pin);
    }
}

/// The baseline of `fixtures/reg_to_reg/README.md`, in ps: the launch clock
/// pin at 22.7, the capture clock pin at 26.3, the data stages of the worst
/// setup path 29.275 + 29.3 + 21.515 = 80.09 behind the launch clock, and
/// those of the worst hold path 32.275 + 21.975 + 21.515 = 75.765.
const LAUNCH: f64 = 22.7;
const CAPTURE: f64 = 26.3;
const SETUP_DATA: [f64; 3] = [29.275, 29.3, 21.515];
const HOLD_DATA: [f64; 3] = [32.275, 21.975, 21.515];
const SETUP: f64 = 11.8775;
const HOLD: f64 = 3.551;

fn scaled(stages: &[f64], factor: f64) -> [f64; 3] {
    [stages[0] * factor, stages[1] * factor, stages[2] * factor]
}

fn derated(stages: &[f64], factor: f64) -> Vec<(f64, Option<f64>)> {
    scaled(stages, factor)
        .into_iter()
        .map(|delay| (delay, Some(factor)))
        .collect()
}

fn nominal(stages: &[f64]) -> Vec<(f64, Option<f64>)> {
    stages.iter().map(|delay| (*delay, None)).collect()
}

fn sum(stages: &[f64]) -> f64 {
    stages.iter().sum()
}

/// A late factor scales the launch clock and the data stages of the setup
/// check, and the capture clock of the hold check; the capture clock of the
/// setup check, which the early analysis times, and the hold check's launch
/// and data stages keep their delays. The clock edges, the input and output
/// delays, the slews and the values of the checks are not scaled.
#[test]
fn late_factors_scale_the_launch_and_data_of_setup_and_the_capture_of_hold() -> R<()> {
    let fixture = fixture()?;
    let (sdc, name) = (case("late_cell")?, "late_cell");
    let (_, result, _) = differential(fixture, name, &sdc, None, parse_report(&captured(name)?))?;
    let factor = 1.1;

    let max = path(&result, "ff2/D", Analysis::Max);
    stage(max, false, "ckbuf1/Z", LAUNCH * factor, Some(factor));
    data_stages(max, &derated(&SETUP_DATA, factor));
    near(
        max.arrival,
        LAUNCH * factor + sum(&scaled(&SETUP_DATA, factor)),
        "arrival",
    );
    stage(max, true, "ckbuf2/Z", CAPTURE, None);
    near(point(max, true, "clk").arrival, 100.0, "capture edge");
    near(max.capture, 100.0 + CAPTURE, "capture");
    assert_eq!(max.adjustments, [Adjustment::Setup(SETUP)]);
    near(max.required, 100.0 + CAPTURE - SETUP, "required");
    near(max.slack, 1.3535, "slack");

    let min = path(&result, "ff2/D", Analysis::Min);
    stage(min, false, "ckbuf1/Z", LAUNCH, None);
    data_stages(min, &nominal(&HOLD_DATA));
    near(min.arrival, LAUNCH + sum(&HOLD_DATA), "hold arrival");
    stage(min, true, "ckbuf2/Z", CAPTURE * factor, Some(factor));
    near(min.capture, CAPTURE * factor, "hold capture");
    assert_eq!(min.adjustments, [Adjustment::Hold(HOLD)]);
    near(min.slack, 65.984, "hold slack");

    // The input delay is not a stage: din arrives at 50 ps, and the hold
    // check gives it up to the late clock pin plus the hold time.
    let input = path(&result, "ff1/D", Analysis::Min);
    near(input.arrival, 50.0, "input arrival");
    stage(input, true, "ckbuf1/Z", LAUNCH * factor, Some(factor));
    near(
        input.slack,
        50.0 - (LAUNCH * factor + 5.0),
        "input hold slack",
    );
    let input = path(&result, "ff1/D", Analysis::Max);
    assert!(input.points.iter().all(|point| point.derate.is_none()));
    assert!(input
        .capture_points
        .iter()
        .all(|point| point.derate.is_none()));
    near(input.slack, 59.7, "input setup slack");

    // The output path launches from the late clock pin of ff2 and captures
    // at the clock edge itself; its early analysis has no factor at all.
    let out = path(&result, "dout", Analysis::Max);
    stage(out, false, "ckbuf2/Z", CAPTURE * factor, Some(factor));
    stage(out, false, "ff2/Q", 37.975 * factor, Some(factor));
    near(out.arrival, (CAPTURE + 37.975) * factor, "output arrival");
    near(out.required, 90.0, "output required");
    near(out.slack, 19.2975, "output slack");
    let out = path(&result, "dout", Analysis::Min);
    assert!(out.points.iter().all(|point| point.derate.is_none()));
    near(out.arrival, 61.275, "early output arrival");
    near(out.slack, 81.275, "early output slack");
    Ok(())
}

/// An early factor scales the capture clock of the setup check and the
/// launch clock and the data stages of the hold check; the setup check's
/// launch and data stages, which the late analysis times, keep their delays.
#[test]
fn early_factors_scale_the_capture_of_setup_and_the_launch_and_data_of_hold() -> R<()> {
    let fixture = fixture()?;
    let (sdc, name) = (case("early_cell")?, "early_cell");
    let (_, result, _) = differential(fixture, name, &sdc, None, parse_report(&captured(name)?))?;
    let factor = 0.9;

    let max = path(&result, "ff2/D", Analysis::Max);
    stage(max, false, "ckbuf1/Z", LAUNCH, None);
    data_stages(max, &nominal(&SETUP_DATA));
    near(max.arrival, LAUNCH + sum(&SETUP_DATA), "arrival");
    stage(max, true, "ckbuf2/Z", CAPTURE * factor, Some(factor));
    near(max.capture, 100.0 + CAPTURE * factor, "capture");
    near(max.required, 100.0 + CAPTURE * factor - SETUP, "required");
    near(max.slack, 9.0025, "slack");

    let min = path(&result, "ff2/D", Analysis::Min);
    stage(min, false, "ckbuf1/Z", LAUNCH * factor, Some(factor));
    data_stages(min, &derated(&HOLD_DATA, factor));
    near(
        min.arrival,
        LAUNCH * factor + sum(&scaled(&HOLD_DATA, factor)),
        "hold arrival",
    );
    stage(min, true, "ckbuf2/Z", CAPTURE, None);
    near(min.slack, 58.7675, "hold slack");

    let input = path(&result, "ff1/D", Analysis::Max);
    near(input.arrival, 50.0, "input arrival");
    stage(input, true, "ckbuf1/Z", LAUNCH * factor, Some(factor));
    near(
        input.slack,
        100.0 + LAUNCH * factor - 13.0 - 50.0,
        "input setup slack",
    );
    let out = path(&result, "dout", Analysis::Min);
    stage(out, false, "ckbuf2/Z", CAPTURE * factor, Some(factor));
    stage(out, false, "ff2/Q", 34.975 * factor, Some(factor));
    near(out.slack, 75.1475, "early output slack");
    let out = path(&result, "dout", Analysis::Max);
    assert!(out.points.iter().all(|point| point.derate.is_none()));
    near(out.slack, 25.725, "late output slack");
    Ok(())
}

/// `-clock` scales the clock network alone and `-data` the data stages
/// alone: each leaves the other at its baseline delay, and states no factor
/// there.
#[test]
fn a_clock_only_or_a_data_only_setting_leaves_the_other_stages_alone() -> R<()> {
    let fixture = fixture()?;
    for name in ["clock_cell", "data_cell"] {
        let sdc = case(name)?;
        let (_, result, _) =
            differential(fixture, name, &sdc, None, parse_report(&captured(name)?))?;
        let factor = 1.1;
        let (launch, data, arrival, slack) = match name {
            "clock_cell" => (
                (LAUNCH * factor, Some(factor)),
                nominal(&SETUP_DATA),
                LAUNCH * factor + sum(&SETUP_DATA),
                9.3625,
            ),
            _ => (
                (LAUNCH, None),
                derated(&SETUP_DATA, factor),
                LAUNCH + sum(&scaled(&SETUP_DATA, factor)),
                3.6235,
            ),
        };
        let max = path(&result, "ff2/D", Analysis::Max);
        stage(max, false, "ckbuf1/Z", launch.0, launch.1);
        data_stages(max, &data);
        near(max.arrival, arrival, "{name}: arrival");
        stage(max, true, "ckbuf2/Z", CAPTURE, None);
        near(max.slack, slack, "{name}: slack");
        // The hold check launches and arrives on early data, which neither
        // setting scales, and captures on the late clock: scaled by the
        // clock-only setting, nominal under the data-only one.
        let min = path(&result, "ff2/D", Analysis::Min);
        assert!(
            min.points.iter().all(|point| point.derate.is_none()),
            "{name}"
        );
        let (capture, slack) = if name == "clock_cell" {
            (CAPTURE * factor, 65.984)
        } else {
            (CAPTURE, 68.614)
        };
        stage(
            min,
            true,
            "ckbuf2/Z",
            capture,
            (capture != CAPTURE).then_some(factor),
        );
        near(min.slack, slack, "{name}: hold slack");
        let input = path(&result, "ff1/D", Analysis::Min);
        let out = path(&result, "dout", Analysis::Max);
        match name {
            "clock_cell" => {
                stage(input, true, "ckbuf1/Z", LAUNCH * factor, Some(factor));
                near(input.slack, 20.03, "input hold slack");
                stage(out, false, "ckbuf2/Z", CAPTURE * factor, Some(factor));
                stage(out, false, "ff2/Q", 37.975, None);
                near(out.slack, 23.095, "output slack");
            }
            _ => {
                stage(input, true, "ckbuf1/Z", LAUNCH, None);
                near(input.slack, 22.3, "input hold slack");
                stage(out, false, "ckbuf2/Z", CAPTURE, None);
                stage(out, false, "ff2/Q", 37.975 * factor, Some(factor));
                near(out.slack, 21.9275, "output slack");
            }
        }
    }
    Ok(())
}

/// A later command replaces what an earlier one set where they overlap and
/// leaves the rest: the five commands of the case give the late clock cells
/// 1.2, the late data cells 1.1, the early clock cells 0.9 and the early
/// data cells 0.95, and every stage states its own factor.
#[test]
fn repeated_settings_coexist_and_each_names_its_own_stages() -> R<()> {
    let fixture = fixture()?;
    let sdc = case("repeated")?;
    let (constraints, result, _) = differential(
        fixture,
        "repeated",
        &sdc,
        None,
        parse_report(&captured("repeated")?),
    )?;
    let (late_clock, late_data, early_clock, early_data) = (1.2, 1.1, 0.9, 0.95);
    // The input path captures ff1: at its early clock pin for the setup
    // check and at its late one for the hold check.
    stage(
        path(&result, "ff1/D", Analysis::Max),
        true,
        "ckbuf1/Z",
        LAUNCH * early_clock,
        Some(early_clock),
    );
    stage(
        path(&result, "ff1/D", Analysis::Min),
        true,
        "ckbuf1/Z",
        LAUNCH * late_clock,
        Some(late_clock),
    );
    let max = path(&result, "ff2/D", Analysis::Max);
    stage(
        max,
        false,
        "ckbuf1/Z",
        LAUNCH * late_clock,
        Some(late_clock),
    );
    data_stages(max, &derated(&SETUP_DATA, late_data));
    near(
        max.arrival,
        LAUNCH * late_clock + sum(&scaled(&SETUP_DATA, late_data)),
        "arrival",
    );
    stage(
        max,
        true,
        "ckbuf2/Z",
        CAPTURE * early_clock,
        Some(early_clock),
    );
    near(max.slack, -3.5465, "slack");
    let min = path(&result, "ff2/D", Analysis::Min);
    stage(
        min,
        false,
        "ckbuf1/Z",
        LAUNCH * early_clock,
        Some(early_clock),
    );
    data_stages(min, &derated(&HOLD_DATA, early_data));
    stage(
        min,
        true,
        "ckbuf2/Z",
        CAPTURE * late_clock,
        Some(late_clock),
    );
    near(
        min.arrival,
        LAUNCH * early_clock + sum(&scaled(&HOLD_DATA, early_data)),
        "hold arrival",
    );
    near(min.slack, 57.29575, "hold slack");
    // What the constraints state is what the stages say.
    assert_eq!(constraints.derate.late.clock.cell, late_clock);
    assert_eq!(constraints.derate.late.data.cell, late_data);
    assert_eq!(constraints.derate.early.clock.cell, early_clock);
    assert_eq!(constraints.derate.early.data.cell, early_data);
    assert_eq!(constraints.derate.late.clock.net, 1.3);
    assert_eq!(constraints.derate.late.data.net, 1.3);
    assert_eq!(constraints.derate.early.clock.net, 1.0);
    assert_eq!(constraints.derate.early.data.net, 1.0);
    Ok(())
}

/// The Elmore delay of the extracted wire of `n1`, 0.25 ohm * 12.0 fF, and
/// the cell delays around it with u1 driving those 12.0 fF, from the
/// formulas of the fixture's `README.md`.
const WIRE: f64 = 0.003;
/// u1/A sees the 15.25 ps transition of ff1/Q on either edge.
const U1_A_SLEW: f64 = 15.25;
const INV_RISE_12: f64 = 20.0 + 0.40 * U1_A_SLEW + 0.8 * 12.0;
const INV_FALL_12: f64 = 15.0 + 0.30 * U1_A_SLEW + 0.6 * 12.0;
const SLEW_12: f64 = 10.0 + 0.20 * U1_A_SLEW + 0.5 * 12.0;
const BUF_RISE_12: f64 = 14.0 + 0.30 * SLEW_12 + 0.6 * 5.0;
const HOLD_12: f64 = 2.0 + 0.10 * (10.0 + 0.20 * SLEW_12 + 0.5 * 5.0);

/// A wire that both engines time the same way agrees nominally within the
/// tolerance; `-net_delay` scales that wire alone, late by 1.2 and early by
/// 0.8, and leaves every cell delay alone; a `-cell_delay` setting, the
/// control, scales the cells and leaves the wire at its nominal delay.
#[test]
fn a_net_only_setting_scales_the_extracted_wire_and_a_cell_only_one_leaves_it() -> R<()> {
    let fixture = fixture()?;

    // Nominal: the wire delays ubuf/A by its Elmore delay and nothing else
    // differs from what the tables give at the 12.0 fF of the net.
    let (_, nominal, _) = differential(
        fixture,
        "wire",
        &case("wire")?,
        spef_of("wire").as_deref(),
        parse_report(&captured("wire")?),
    )?;
    let max = path(&nominal, "ff2/D", Analysis::Max);
    stage(max, false, "u1/ZN", INV_RISE_12, None);
    stage(max, false, "ubuf/A", WIRE, None);
    stage(max, false, "ubuf/Z", BUF_RISE_12, None);
    assert_eq!(point(max, false, "u1/ZN").cap, Some(12.0));
    near(
        max.arrival,
        LAUNCH + 29.275 + INV_RISE_12 + WIRE + BUF_RISE_12,
        "arrival",
    );
    near(max.slack, 3.8295, "slack");
    let min = path(&nominal, "ff2/D", Analysis::Min);
    stage(min, false, "u1/ZN", INV_FALL_12, None);
    stage(min, false, "ubuf/A", WIRE, None);
    near(min.capture, CAPTURE, "hold capture");
    assert!(
        matches!(min.adjustments.as_slice(), [Adjustment::Hold(hold)] if (hold - HOLD_12).abs() < 1e-9),
        "the hold time behind the wire: {:?}",
        min.adjustments
    );
    near(min.slack, 74.537, "hold slack");

    // The net-only setting: the wire takes the factor of each analysis, and
    // no cell does.
    let (_, net, _) = differential(
        fixture,
        "wire_net",
        &case("wire_net")?,
        spef_of("wire_net").as_deref(),
        parse_report(&captured("wire_net")?),
    )?;
    let max = path(&net, "ff2/D", Analysis::Max);
    stage(max, false, "u1/ZN", INV_RISE_12, None);
    stage(max, false, "ubuf/A", WIRE * 1.2, Some(1.2));
    stage(max, false, "ubuf/Z", BUF_RISE_12, None);
    stage(max, false, "ckbuf1/Z", LAUNCH, None);
    stage(max, true, "ckbuf2/Z", CAPTURE, None);
    near(
        max.arrival,
        LAUNCH + 29.275 + INV_RISE_12 + WIRE * 1.2 + BUF_RISE_12,
        "arrival",
    );
    near(max.slack, 3.8289, "slack");
    let min = path(&net, "ff2/D", Analysis::Min);
    stage(min, false, "ubuf/A", WIRE * 0.8, Some(0.8));
    stage(min, false, "u1/ZN", INV_FALL_12, None);
    near(min.slack, 74.5364, "hold slack");
    for found in &net.paths {
        assert!(
            found
                .points
                .iter()
                .chain(&found.capture_points)
                .all(|point| { point.derate.is_none_or(|_factor| point.pin == "ubuf/A") }),
            "{} {}: a factor on a stage other than the wire",
            found.endpoint,
            found.analysis
        );
    }

    // The control: the cells scale and the wire keeps its nominal delay.
    let (_, cell, _) = differential(
        fixture,
        "wire_cell",
        &case("wire_cell")?,
        spef_of("wire_cell").as_deref(),
        parse_report(&captured("wire_cell")?),
    )?;
    let max = path(&cell, "ff2/D", Analysis::Max);
    stage(max, false, "ubuf/A", WIRE, None);
    stage(max, false, "u1/ZN", INV_RISE_12 * 1.1, Some(1.1));
    stage(max, false, "ubuf/Z", BUF_RISE_12 * 1.1, Some(1.1));
    stage(max, false, "ckbuf1/Z", LAUNCH * 1.1, Some(1.1));
    stage(max, true, "ckbuf2/Z", CAPTURE, None);
    near(
        max.arrival,
        LAUNCH * 1.1 + (29.275 + INV_RISE_12 + BUF_RISE_12) * 1.1 + WIRE,
        "arrival",
    );
    near(max.slack, -7.2095, "slack");
    let min = path(&cell, "ff2/D", Analysis::Min);
    stage(min, false, "ubuf/A", WIRE, None);
    assert!(min.points.iter().all(|point| point.derate.is_none()));
    stage(min, true, "ckbuf2/Z", CAPTURE * 1.1, Some(1.1));
    near(min.slack, 71.907, "hold slack");
    Ok(())
}

/// The report of a derated path states at each pin the factor that scaled
/// its stage beside the scaled increment, so that a client reconstructs the
/// arrival from the reference terms and the increments, and the required
/// time from the capture terms and the adjustments, without the SDC. Without
/// a derate command no stage states a factor and the report is the one the
/// golden file holds.
#[test]
fn the_report_states_the_factor_of_each_stage_and_reconstructs_the_times() -> R<()> {
    let fixture = fixture()?;
    for name in ["late_cell", "early_cell", "repeated", "wire_net"] {
        let (_, _, native) = differential(
            fixture,
            name,
            &case(name)?,
            spef_of(name).as_deref(),
            parse_report(&captured(name)?),
        )?;
        let text = native.to_json()?;
        assert!(
            text.contains("\"derate\":"),
            "{name}: the report states a factor"
        );
        let report = TimingReport::from_json(&text)?;
        let mut stated = 0;
        for path in &report.paths {
            near(
                path.slack_from_times(),
                path.slack_ps,
                &format!("{name}: {} slack", path.endpoint),
            );
            let start = path
                .launch_reference
                .as_ref()
                .ok_or("missing launch reference")?;
            let end = path
                .capture_reference
                .as_ref()
                .ok_or("missing capture reference")?;
            near(
                start.edge_ps
                    + start.latency_ps
                    + start.input_delay_ps
                    + path.points.iter().map(|p| p.delay_ps).sum::<f64>(),
                path.arrival_ps,
                "{name}: {} {} arrival",
            );
            // A propagated clock states its network in the capture points.
            near(
                end.edge_ps
                    + end.latency_ps
                    + path.capture_points.iter().map(|p| p.delay_ps).sum::<f64>()
                    + path.adjustments.iter().map(|a| a.delay_ps).sum::<f64>(),
                path.required_ps,
                "{name}: {} {} required time",
            );
            for point in path.points.iter().chain(&path.capture_points) {
                if let Some(factor) = point.derate {
                    stated += 1;
                    assert_ne!(
                        factor, 1.0,
                        "{name}: {}: a factor of 1 is stated",
                        point.pin
                    );
                    assert_ne!(
                        point.delay_ps, 0.0,
                        "{name}: {}: a factor on a stage without delay",
                        point.pin
                    );
                }
            }
        }
        assert!(stated >= 2, "{name}: {stated} stages state their factor");
    }

    // Without a derate command, no stage states a factor and the golden
    // report is unchanged.
    let (constraints, result) = analyze(fixture, &fixture.sdc(), None)?;
    let native = TimingReport::from_sta(fixture.top(), &constraints, &result);
    assert!(
        !native.to_json()?.contains("derate"),
        "a report without a derate command states no factor"
    );
    assert!(result.paths.iter().all(|path| path
        .points
        .iter()
        .chain(&path.capture_points)
        .all(|point| point.derate.is_none())));
    Ok(())
}

#[test]
fn the_derate_cases_match_the_captured_oracle_reports() -> R<()> {
    let fixture = fixture()?;
    let mut count = 0;
    for (name, sdc) in cases()? {
        let spef = spef_of(&name);
        let text = captured(&name)?;
        no_clock_reconvergence_credit(&text, &name)?;
        differential(fixture, &name, &sdc, spef.as_deref(), parse_report(&text))?;
        count += 1;
    }
    assert_eq!(count, 17, "one captured report per case");
    Ok(())
}

/// Checks that the oracle gives no clock reconvergence credit on any path of
/// a report: the row is 0.0000 wherever it states one. The cases have one
/// clock whose source latency is the same early and late and whose launch
/// and capture paths share no cell, so the credit is zero.
fn no_clock_reconvergence_credit(text: &str, case: &str) -> R<()> {
    let mut rows = 0;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let [delay, _time, description @ ..] = words.as_slice() {
            if description.join(" ") == "clock reconvergence pessimism" {
                assert_eq!(delay.parse::<f64>()?, 0.0, "reg_to_reg.{case}: {line}");
                rows += 1;
            }
        }
    }
    assert_eq!(rows, 6, "reg_to_reg.{case}: one row per path");
    Ok(())
}

#[test]
fn the_derate_cases_match_the_live_oracle() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    let fixture = fixture()?;
    for (name, sdc) in cases()? {
        let spef = spef_of(&name);
        let run = run_of(fixture, &sdc, spef.as_deref());
        let oracle = match sta.report(&run) {
            Ok(oracle) => {
                assert!(
                    oracle.errors.is_empty(),
                    "reg_to_reg.{name}: {:?}",
                    oracle.errors
                );
                Ok(oracle.report)
            }
            Err(error) => panic!("reg_to_reg.{name}: {error}"),
        };
        differential(fixture, &name, &sdc, spef.as_deref(), oracle)?;
    }
    Ok(())
}

/// Checks one case against its captured report.
fn compared(name: &str) -> R<(TimingConstraints, TimingResult, TimingReport)> {
    differential(
        fixture()?,
        name,
        &case(name)?,
        spef_of(name).as_deref(),
        parse_report(&captured(name)?),
    )
}

/// A factor on a named cell overrides the design-wide one whichever command
/// comes first, the last of two on one cell wins, and the unselected stages of
/// the same path keep the design-wide factor. The override takes part in the
/// arrivals: setup launches late and hold early.
#[test]
fn a_factor_on_a_cell_overrides_the_design_wide_one_on_that_cell_alone() -> R<()> {
    let (_, result, _) = compared("instance_cell")?;
    let factored = |stages: [f64; 3], factors: [f64; 3]| {
        [0, 1, 2].map(|at| (stages[at] * factors[at], Some(factors[at])))
    };
    let max = path(&result, "ff2/D", Analysis::Max);
    data_stages(max, &factored(SETUP_DATA, [1.1, 1.3, 1.1]));
    stage(max, false, "ckbuf1/Z", LAUNCH, None);
    stage(max, true, "ckbuf2/Z", CAPTURE, None);
    let min = path(&result, "ff2/D", Analysis::Min);
    data_stages(min, &factored(HOLD_DATA, [0.9, 0.7, 0.7]));

    // Without -cell_delay the cells' delays alone are derated; without
    // -clock and -data both paths are, the clock-to-output arc as data.
    let (_, result, _) = compared("instance_omitted")?;
    let max = path(&result, "ff2/D", Analysis::Max);
    stage(max, false, "ckbuf1/Z", LAUNCH * 1.2, Some(1.2));
    data_stages(max, &factored(SETUP_DATA, [1.2, 1.2, 1.05]));
    stage(max, true, "ckbuf2/Z", CAPTURE * 0.8, Some(0.8));
    assert_eq!(max.check_derate, None);
    assert_eq!(max.adjustments, [Adjustment::Setup(SETUP)]);
    let min = path(&result, "ff2/D", Analysis::Min);
    stage(min, false, "ff1/Q", HOLD_DATA[0] * 0.8, Some(0.8));
    stage(min, true, "ckbuf2/Z", CAPTURE * 1.05, Some(1.05));
    Ok(())
}

#[test]
fn library_cell_delays_select_the_data_or_propagated_clock_arcs() -> R<()> {
    let (_, result, _) = compared("lib_data")?;
    let max = path(&result, "ff2/D", Analysis::Max);
    stage(max, false, "ckbuf1/Z", LAUNCH, None);
    stage(max, false, "u1/ZN", SETUP_DATA[1], None);
    stage(max, false, "ubuf/Z", SETUP_DATA[2] * 1.1, Some(1.1));
    let min = path(&result, "ff2/D", Analysis::Min);
    stage(min, true, "ckbuf2/Z", CAPTURE, None);
    stage(min, false, "u1/ZN", HOLD_DATA[1] * 0.9, Some(0.9));
    stage(min, false, "ubuf/Z", HOLD_DATA[2] * 0.9, Some(0.9));

    let (_, result, _) = compared("lib_clock")?;
    let max = path(&result, "ff2/D", Analysis::Max);
    stage(max, false, "ckbuf1/Z", LAUNCH * 1.2, Some(1.2));
    stage(max, true, "ckbuf2/Z", CAPTURE, None);
    data_stages(max, &nominal(&SETUP_DATA));
    let min = path(&result, "ff2/D", Analysis::Min);
    stage(min, false, "ckbuf1/Z", LAUNCH, None);
    stage(min, true, "ckbuf2/Z", CAPTURE * 1.2, Some(1.2));
    data_stages(min, &nominal(&HOLD_DATA));
    Ok(())
}

#[test]
fn a_qualified_factor_follows_its_library_when_corners_are_relinked() -> R<()> {
    let fixture = fixture()?;
    let library = design::library()?;
    let mut other = library.clone();
    other.name = "other".into();
    let (netlist, constraints) = design::load(fixture, &library, case("lib_data")?)?;
    let corners = [
        sta::Corner::new("selected", &library),
        sta::Corner::new("other", &other),
    ];
    let result = sta::analyze_linked_corners(&netlist, &constraints, &corners)?;
    let selected = path(&result.corners[0].result, "ff2/D", Analysis::Max);
    let other = path(&result.corners[1].result, "ff2/D", Analysis::Max);
    stage(selected, false, "ubuf/Z", SETUP_DATA[2] * 1.1, Some(1.1));
    stage(other, false, "ubuf/Z", SETUP_DATA[2], None);
    Ok(())
}

#[test]
fn each_factor_uses_the_most_specific_setting_in_either_command_order() -> R<()> {
    let (_, result, _) = compared("lib_overlap")?;
    for (analysis, data, instance, buf, design) in [
        (Analysis::Max, SETUP_DATA, 1.3, 1.2, 1.1),
        (Analysis::Min, HOLD_DATA, 0.7, 0.8, 0.9),
    ] {
        let path = path(&result, "ff2/D", analysis);
        stage(path, false, "ckbuf1/Z", LAUNCH * instance, Some(instance));
        stage(path, false, "ubuf/Z", data[2] * buf, Some(buf));
        stage(path, false, "u1/ZN", data[1] * design, Some(design));
        stage(path, false, "ff1/Q", data[0] * design, Some(design));
    }
    checked(
        path(&result, "ff1/D", Analysis::Max),
        Adjustment::Setup(13.0),
        1.6,
    );
    checked(
        path(&result, "ff2/D", Analysis::Max),
        Adjustment::Setup(SETUP),
        1.5,
    );
    checked(
        path(&result, "ff2/D", Analysis::Min),
        Adjustment::Hold(HOLD),
        0.65,
    );
    Ok(())
}

/// A net named by itself takes its own factor on its extracted wire, in place
/// of the design-wide one; the cells keep theirs.
#[test]
fn a_factor_on_a_net_scales_its_wire_alone() -> R<()> {
    let (_, result, _) = compared("wire_local")?;
    let max = path(&result, "ff2/D", Analysis::Max);
    stage(max, false, "ubuf/A", WIRE * 2.0, Some(2.0));
    stage(max, false, "u1/ZN", INV_RISE_12 * 1.1, Some(1.1));
    stage(max, false, "ubuf/Z", BUF_RISE_12, None);
    let min = path(&result, "ff2/D", Analysis::Min);
    stage(min, false, "ubuf/A", WIRE * 0.5, Some(0.5));
    stage(min, false, "u1/ZN", INV_FALL_12, None);
    Ok(())
}

/// Checks the single library check of a path: its value scaled once, the
/// factor the path states, and the times that follow from it.
#[track_caller]
fn checked(path: &Path, check: Adjustment, factor: f64) {
    assert_eq!(path.adjustments.len(), 1, "{:?}", path.adjustments);
    let found = path.adjustments[0];
    assert_eq!(
        std::mem::discriminant(&found),
        std::mem::discriminant(&check)
    );
    near(found.signed(), check.signed() * factor, "check value");
    assert_eq!(path.check_derate, Some(factor));
    near(path.required, path.capture + found.signed(), "required");
}

/// `-cell_check` scales the library checks and nothing else: a setup check by
/// the late factor, a hold check by the early one, the factor on a named cell
/// in place of the design-wide one. Arrivals, slews and clock terms keep their
/// baseline values.
#[test]
fn a_check_factor_scales_the_library_check_alone() -> R<()> {
    let fixture = fixture()?;
    let (_, baseline) = analyze(fixture, &fixture.sdc(), None)?;
    for (name, ff1_setup, ff1_hold, ff2_setup, ff2_hold) in [
        ("check_global", 1.3, 0.8, 1.3, 0.8),
        ("check_instance", 1.3, 0.8, 1.6, 0.5),
        ("lib_check", 1.4, 0.7, 1.4, 0.7),
    ] {
        let (_, result, native) = compared(name)?;
        for found in &result.paths {
            let nominal = path(&baseline, &found.endpoint, found.analysis);
            assert_eq!(found.points, nominal.points, "{name}: {}", found.endpoint);
            assert_eq!(found.capture_points, nominal.capture_points, "{name}");
            near(found.arrival, nominal.arrival, "arrival");
        }
        let max = path(&result, "ff2/D", Analysis::Max);
        checked(max, Adjustment::Setup(SETUP), ff2_setup);
        let min = path(&result, "ff2/D", Analysis::Min);
        checked(min, Adjustment::Hold(HOLD), ff2_hold);
        let max = path(&result, "ff1/D", Analysis::Max);
        checked(max, Adjustment::Setup(13.0), ff1_setup);
        let min = path(&result, "ff1/D", Analysis::Min);
        checked(min, Adjustment::Hold(5.0), ff1_hold);
        assert_eq!(path(&result, "dout", Analysis::Max).check_derate, None);

        // The report states the factor beside the scaled term alone.
        let report = TimingReport::from_json(&native.to_json()?)?;
        report.validate()?;
        let mut stated = 0;
        for path in &report.paths {
            for adjustment in &path.adjustments {
                assert_eq!(
                    adjustment.derate.is_some(),
                    adjustment.label.starts_with("library"),
                    "{name}: {adjustment:?}"
                );
                stated += usize::from(adjustment.derate.is_some());
            }
            let end = path.capture_reference.as_ref().ok_or("no reference")?;
            near(
                end.edge_ps
                    + end.latency_ps
                    + path.capture_points.iter().map(|p| p.delay_ps).sum::<f64>()
                    + path.adjustments.iter().map(|a| a.delay_ps).sum::<f64>(),
                path.required_ps,
                "required time",
            );
        }
        assert_eq!(stated, 4, "{name}");
    }
    Ok(())
}

/// Recovery takes the late factor and removal the early one, as setup and
/// hold do, and a factor on the register wins over the design-wide one.
#[test]
fn recovery_and_removal_checks_take_the_check_factors() -> R<()> {
    let fixture = fixtures::by_name("async_reset").ok_or("missing async_reset")?;
    for (name, early, late) in [("check_global", 0.8, 1.3), ("check_instance", 0.5, 1.6)] {
        let sdc = fixture.dir().join(format!("derates/{name}.sdc"));
        let text = fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/data/opensta/async_reset.derate_{name}.txt")),
        )?;
        let library = design::library()?;
        let (netlist, constraints) = design::load(fixture, &library, &sdc)?;
        let result = sta::analyze(&netlist, &constraints)?;
        let native = TimingReport::from_sta(fixture.top(), &constraints, &result);
        let mut oracles = vec![parse_report(&text)?];
        if let Some(sta) = OpenSta::discover()? {
            oracles.push(sta.report(&run_of(fixture, &sdc, None))?.report);
        }
        for oracle in &oracles {
            let differences = compare(&native, oracle, TOLERANCE);
            assert!(differences.is_empty(), "{name}: {differences}");
        }
        let max = path(&result, "ff1/RN", Analysis::Max);
        checked(max, Adjustment::Recovery(13.0125), late);
        let min = path(&result, "ff1/RN", Analysis::Min);
        checked(min, Adjustment::Removal(6.4125), early);
    }
    Ok(())
}
