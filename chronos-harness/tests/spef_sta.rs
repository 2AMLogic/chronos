//! Extracted parasitics through `chronos::sta`, on the fixtures.
//!
//! `rc_pipeline` is analyzed with its SPEF file and checked against the
//! loads, wire delays, arrivals and slacks its `README.md` derives by hand,
//! and against its `golden.json`: once under the default wire model, whose
//! derivation is the golden report, once under the two-moment wire model,
//! which degrades the slew along a wire, once under the
//! effective-capacitance model, which loads each driver with less than its
//! whole net, once under the effective-capacitance model with the
//! source of each driver fitted to its own tables, a ramp in place of the
//! step, and once under that fitted source with the wire timed by the ramp
//! model. The fixtures that state `set_load` wire loads are analyzed once
//! more with those loads turned into a SPEF file whose resistances are all
//! zero, which must change nothing.
//!
//! The analysis is then compared with the OpenSTA oracle. No delay
//! calculator of that program uses the wire model of `chronos::sta`, so the
//! two do not agree within [`TOLERANCE`], and the tolerance is not widened
//! to make them: each test below states how far apart they are and why,
//! and one test states the largest arrival, slew and slack difference of
//! every wire model from each captured report. The wires under the
//! two-moment model and under the ramp model are also simulated by ngspice,
//! each driven by a ramp of the slew its driver has in that analysis, and so
//! is the fitted source of each driver of the effective-capacitance model
//! with the ramp, into the tree it drives, at its root and, under the model
//! that times the wire by the ramp, at every receiver; those tests skip
//! when ngspice is not installed, unless `CHRONOS_REQUIRE_NGSPICE` is set,
//! as in CI, when that is a failure instead.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use chronos::liberty::Direction;
use chronos::netlist::{Netlist, Terminal};
use chronos::spef;
use chronos::sta::{self, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::design;
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun, DELAY_CALCULATOR_LINE};
use chronos_harness::report::{Analysis, PathPoint, PathReport, TimingReport, Transition};

#[path = "../../chronos/tests/common/rc_pipeline_drivers.rs"]
mod rc_pipeline_drivers;
use rc_pipeline_drivers::{Fitted, FITTED, WIRED, WIRED_WIRES};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

const RC_PIPELINE: Fixture = fixtures::RC_PIPELINE;

fn golden(fixture: &Fixture) -> R<TimingReport> {
    Ok(TimingReport::from_json(&std::fs::read_to_string(
        fixture.golden(),
    )?)?)
}

/// The analysis of `rc_pipeline` under its `.sdc` and with its `.spef`, and
/// the report made of it.
fn rc_pipeline() -> R<(TimingResult, TimingReport)> {
    rc_pipeline_with(sta::WireModel::default())
}

/// The analysis of `rc_pipeline` under its `.sdc` and with its `.spef`,
/// whose wires act after `wire_model`, and the report made of it. The slews
/// are those of the fixture library, between its own thresholds.
fn rc_pipeline_with(wire_model: sta::WireModel) -> R<(TimingResult, TimingReport)> {
    let library = design::library()?;
    let options = sta::AnalysisOptions {
        wire_model,
        slew_thresholds: library.slew_thresholds,
        ..sta::AnalysisOptions::default()
    };
    design::with_design(
        &RC_PIPELINE,
        &library,
        RC_PIPELINE.sdc(),
        |netlist, constraints| {
            let result = design::analyze(netlist, &RC_PIPELINE, &constraints, &options)?;
            let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
            Ok((result, report))
        },
    )
}

#[track_caller]
fn near(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= TOLERANCE.ps,
        "{what}: {actual} is not {expected}"
    );
}

#[track_caller]
fn path<'a>(report: &'a TimingReport, endpoint: &str, analysis: Analysis) -> &'a PathReport {
    report
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

/// The points of the launch and of the capture network of `path` at `pin`.
fn points<'a>(path: &'a PathReport, pin: &'a str) -> impl Iterator<Item = &'a PathPoint> {
    path.points
        .iter()
        .chain(&path.capture_points)
        .filter(move |point| point.pin == pin)
}

/// The load in fF on the driver of each net of `rc_pipeline`, as its
/// `README.md` derives it: the extracted capacitance, or the wire load of
/// the `.sdc`, and the pins.
const LOADS: [(&str, f64); 6] = [
    ("clk", 2.0),
    ("din", 2.0),
    ("ckbuf/Z", 4.5 + 3.0),
    ("ff1/Q", 4.5 + 5.0),
    ("u1/ZN", 3.0 + 2.0),
    ("ff2/Q", 2.0 + 10.0),
];

/// The Elmore delay in ps of the wire to each receiver of an annotated net
/// of `rc_pipeline`, as its `README.md` derives it.
const WIRE_DELAYS: [(&str, f64); 5] = [
    ("ff1/CK", 6.25),
    ("ff2/CK", 9.75),
    ("u1/A", 7.75),
    ("tap", 11.75),
    ("ff2/D", 7.5),
];

fn wire_delay(pin: &str) -> Option<f64> {
    WIRE_DELAYS
        .iter()
        .find(|(receiver, _)| *receiver == pin)
        .map(|&(_, delay)| delay)
}

#[test]
fn rc_pipeline_matches_its_hand_derivation() -> R<()> {
    let (result, report) = rc_pipeline()?;
    report.validate()?;
    assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");

    // Loads, and the delay of each wire, wherever a path meets them.
    let mut met = std::collections::BTreeSet::new();
    for path in &report.paths {
        for (pin, load) in LOADS {
            for point in points(path, pin) {
                let cap = point.cap_ff.expect("a driver states its load");
                assert!((cap - load).abs() <= TOLERANCE.ff, "{pin}: {cap} fF");
                met.insert(pin);
            }
        }
        for (pin, delay) in WIRE_DELAYS {
            for point in points(path, pin) {
                near(point.delay_ps, delay, pin);
                met.insert(pin);
            }
        }
        // A wire leaves the slew as it is, and a net without a SPEF block
        // delays nothing.
        for points in [&path.points, &path.capture_points] {
            for pair in points.windows(2) {
                let (driver, receiver) = (&pair[0], &pair[1]);
                if receiver.cap_ff.is_none() {
                    assert_eq!(receiver.slew_ps, driver.slew_ps, "{}", receiver.pin);
                    if wire_delay(&receiver.pin).is_none() {
                        assert_eq!(receiver.delay_ps, 0.0, "{}", receiver.pin);
                    }
                }
            }
        }
    }
    assert_eq!(met.len(), LOADS.len() + WIRE_DELAYS.len(), "{met:?}");

    // Arrivals along the path that fails setup at ff2/D.
    let setup = path(&report, "ff2/D", Analysis::Max);
    for (pin, transition, arrival) in [
        ("clk", Transition::Rise, 0.0),
        ("ckbuf/Z", Transition::Rise, 24.5),
        ("ff1/CK", Transition::Rise, 30.75),
        ("ff1/Q", Transition::Fall, 63.775),
        ("u1/A", Transition::Fall, 71.525),
        ("u1/ZN", Transition::Rise, 102.845),
        ("ff2/D", Transition::Rise, 110.345),
    ] {
        let point = setup.points.iter().find(|point| point.pin == pin);
        let point = point.unwrap_or_else(|| panic!("no point {pin}"));
        assert_eq!(point.transition, transition, "{pin}");
        near(point.arrival_ps, arrival, pin);
    }
    // The capture edge, one period later, at the other end of the clock net.
    let captured = setup.capture_points.last().ok_or("a capture network")?;
    assert_eq!(captured.pin, "ff2/CK");
    near(captured.arrival_ps, 80.0 + 34.25, "the capture edge");

    // Arrival, required time and slack of every endpoint.
    for (endpoint, analysis, startpoint, arrival, required, slack) in [
        ("dout", Analysis::Max, "ff2", 71.775, 75.0, 3.225),
        ("dout", Analysis::Min, "ff2", 68.775, -2.0, 70.775),
        ("tap", Analysis::Max, "ff1", 78.525, 75.0, -3.525),
        ("tap", Analysis::Min, "ff1", 75.525, -2.0, 77.525),
        ("ff1/D", Analysis::Max, "din", 40.0, 97.75, 57.75),
        ("ff1/D", Analysis::Min, "din", 40.0, 35.75, 4.25),
        ("ff2/D", Analysis::Max, "ff1", 110.345, 102.21, -8.135),
        ("ff2/D", Analysis::Min, "ff1", 105.515, 37.866, 67.649),
    ] {
        let path = path(&report, endpoint, analysis);
        assert_eq!(path.startpoint, startpoint, "{endpoint} {analysis}");
        assert_eq!(path.clock, "clk");
        near(path.arrival_ps, arrival, endpoint);
        near(path.required_ps, required, endpoint);
        near(path.slack_ps, slack, endpoint);
    }
    // Both failures are the wires': with the same capacitances and no
    // resistance, tap would meet by 14.475 ps and ff2/D by 3.615 ps.
    near(report.worst_negative_slack_ps, -8.135, "WNS");
    near(report.total_negative_slack_ps, -11.66, "TNS");
    Ok(())
}

#[test]
fn rc_pipeline_matches_its_golden_report() -> R<()> {
    let (_, report) = rc_pipeline()?;
    let differences = compare(&report, &golden(&RC_PIPELINE)?, TOLERANCE);
    assert!(differences.is_empty(), "{differences}");
    Ok(())
}

/// How a SPEF file with `:` as its pin delimiter names `terminal`: the
/// record that connects it, and its node.
fn connection(netlist: &Netlist<'_>, terminal: Terminal, drives: bool) -> (String, String) {
    let direction = if drives { "O" } else { "I" };
    match terminal {
        Terminal::Port(net) => {
            // A port that drives its net is an input of the design.
            let direction = if drives { "I" } else { "O" };
            let name = netlist.nets[net.0].name.clone();
            (format!("*P {name} {direction}"), name)
        }
        Terminal::Pin { instance, pin } => {
            let instance = &netlist.instances[instance];
            let node = format!("{}:{}", instance.name, instance.pins[pin].pin.name);
            (format!("*I {node} {direction}"), node)
        }
    }
}

/// A SPEF file that states each wire load of `constraints` as one capacitor
/// at the far end of a net whose resistors, one from the driver to each
/// load, are all 0 ohms.
fn zero_resistance_spef(netlist: &Netlist<'_>, constraints: &TimingConstraints) -> R<String> {
    let mut text = format!(
        "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"{}\"\n*DIVIDER /\n*DELIMITER :\n*BUS_DELIMITER [ ]\n*T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 OHM\n*L_UNIT 1 HENRY\n",
        netlist.module
    );
    for (name, cap) in &constraints.wire_caps {
        let bit = netlist.net(name).ok_or("a wire load names a net")?;
        let driver = bit.driver.ok_or("a net with a wire load has a driver")?;
        let mut loads = bit.loads.clone();
        loads.dedup();
        loads.retain(|&load| load != driver);
        let (record, root) = connection(netlist, driver, true);
        writeln!(text, "*D_NET {name} {cap}\n*CONN\n{record}")?;
        let mut nodes = Vec::new();
        for &load in &loads {
            let (record, node) = connection(netlist, load, false);
            writeln!(text, "{record}")?;
            nodes.push(node);
        }
        writeln!(
            text,
            "*CAP\n1 {} {cap}\n*RES",
            nodes.last().unwrap_or(&root)
        )?;
        for (index, node) in nodes.iter().enumerate() {
            writeln!(text, "{} {root} {node} 0", index + 1)?;
        }
        writeln!(text, "*END")?;
    }
    Ok(text)
}

#[test]
fn a_spef_of_zero_resistances_equals_the_wire_loads_of_a_lumped_fixture() -> R<()> {
    let mut exercised = Vec::new();
    let library = design::library()?;
    for fixture in fixtures::lumped() {
        design::with_design(fixture, &library, fixture.sdc(), |netlist, constraints| {
            // comb_mux_adder states pin loads alone: it has no wire to move.
            if constraints.wire_caps.is_empty() {
                return Ok(());
            }
            exercised.push(fixture.name);
            let lumped = sta::analyze(netlist, &constraints)?;

            // The same wires, now as extracted parasitics and nowhere else.
            let parasitics = spef::parse(&zero_resistance_spef(netlist, &constraints)?)?;
            assert_eq!(parasitics.nets.len(), constraints.wire_caps.len());
            let mut extracted = constraints.clone();
            extracted.wire_caps.clear();
            let wired = sta::analyze_with_spef(netlist, &extracted, &parasitics)?;
            assert_eq!(wired.paths, lumped.paths, "{}", fixture.name);
            assert_eq!(wired.annotations.cells, lumped.annotations.cells);
            // The extracted wires state a delay of zero, as they delay nothing.
            assert!(!wired.annotations.wires.is_empty());
            let none = sta::MinMax {
                min: Some(0.0),
                max: Some(0.0),
            };
            assert!(wired
                .annotations
                .wires
                .iter()
                .all(|wire| (wire.rise, wire.fall) == (none, none)));
            assert!(lumped.annotations.wires.is_empty());

            // Without either statement of its wires the fixture is another
            // one, so the file above is what carries them.
            let bare = sta::analyze(netlist, &extracted)?;
            assert_ne!(bare.paths, lumped.paths);
            assert_ne!(bare.annotations.cells, lumped.annotations.cells);

            let report = TimingReport::from_sta(&netlist.module, &extracted, &wired);
            let differences = compare(&report, &golden(fixture)?, TOLERANCE);
            assert!(differences.is_empty(), "{}: {differences}", fixture.name);

            // The effective-capacitance models read their tables at the total
            // capacitance of a net without resistance, so they change nothing
            // either, the back-annotation included; the one whose wire is
            // timed by the ramp model finds no moments in such a wire and
            // hands the slew on unchanged, so neither does it.
            for wire_model in [
                sta::WireModel::EffectiveCapacitance,
                sta::WireModel::EffectiveCapacitanceRamp,
                sta::WireModel::EffectiveCapacitanceRampWire,
            ] {
                let options = sta::AnalysisOptions {
                    wire_model,
                    slew_thresholds: library.slew_thresholds,
                    ..sta::AnalysisOptions::default()
                };
                let shielded =
                    sta::analyze_with_options(netlist, &extracted, Some(&parasitics), &options)?;
                assert_eq!(shielded.paths, lumped.paths, "{}", fixture.name);
                assert_eq!(
                    shielded.annotations.cells, lumped.annotations.cells,
                    "{}",
                    fixture.name
                );
                let report = TimingReport::from_sta(&netlist.module, &extracted, &shielded);
                let differences = compare(&report, &golden(fixture)?, TOLERANCE);
                assert!(differences.is_empty(), "{}: {differences}", fixture.name);
            }
            Ok(())
        })?;
    }
    // A combinational fixture, and two with a propagated clock tree.
    assert_eq!(exercised, ["inv_chain", "reg_to_reg", "async_reset"]);
    Ok(())
}

/// The text the oracle printed for `rc_pipeline` with the delay calculator
/// `calculator`, captured from a real run of it.
fn captured(calculator: &str) -> R<String> {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta")
            .join(format!("{}.{calculator}.txt", RC_PIPELINE.name)),
    )?;
    // The capture itself records the setting it was produced with.
    let setting = format!("{DELAY_CALCULATOR_LINE}\t{calculator}");
    assert!(text.lines().any(|line| line == setting), "no {setting:?}");
    Ok(text)
}

/// The oracle's report of `rc_pipeline` with `calculator`, from its
/// captured text.
fn oracle(calculator: &str) -> R<TimingReport> {
    let report = parse_report(&captured(calculator)?)?;
    report.validate()?;
    Ok(report)
}

/// `points` with every Elmore wire delay of [`WIRE_DELAYS`] taken out again:
/// no delay at the receiver of an annotated net, and every arrival earlier
/// by the wire delays up to it. Returns their sum.
fn without_wire_delays(points: &mut [PathPoint]) -> f64 {
    let mut wires = 0.0;
    for point in points {
        if let Some(delay) = wire_delay(&point.pin) {
            near(point.delay_ps, delay, &point.pin);
            wires += delay;
            point.delay_ps = 0.0;
        }
        point.arrival_ps -= wires;
    }
    wires
}

/// With `lumped_cap` the oracle loads every driver with the total
/// capacitance of its net, extracted capacitance and pins, as `chronos::sta`
/// does, and gives its wires no delay at all.
///
/// The two therefore agree on every load, fanout, slew, cell delay and
/// setup and hold time. They differ by the Elmore delays of the wires and by
/// nothing else: a receiver of an annotated net is later by the delay of its
/// wire, 6.25 to 11.75 ps, and each arrival, capture time and slack by the
/// wire delays on its way, up to 21.5 ps at `ff2/D`. Taking exactly the
/// hand-derived wire delays out of the analysis again leaves the oracle's
/// report, within the tolerance.
#[test]
fn the_oracle_with_lumped_cap_differs_by_the_elmore_wire_delays_alone() -> R<()> {
    let (_, native) = rc_pipeline()?;
    let oracle = oracle("lumped_cap")?;

    // As they stand the reports differ, in every path that crosses a wire.
    assert!(!compare(&native, &oracle, TOLERANCE).is_empty());

    let mut paths = native.paths.clone();
    for path in &mut paths {
        let launch = without_wire_delays(&mut path.points);
        let capture = without_wire_delays(&mut path.capture_points);
        path.arrival_ps -= launch;
        path.required_ps -= capture;
        path.slack_ps = path.slack_from_times();
    }
    let unwired = TimingReport::from_paths(native.design.clone(), native.clocks.clone(), paths);
    let differences = compare(&unwired, &oracle, TOLERANCE);
    assert!(differences.is_empty(), "{differences}");

    // Without the wire delays neither check fails.
    near(oracle.worst_negative_slack_ps, 0.0, "the oracle's WNS");
    let wires = |endpoint, analysis| {
        path(&native, endpoint, analysis).arrival_ps - path(&oracle, endpoint, analysis).arrival_ps
    };
    near(wires("ff2/D", Analysis::Max), 6.25 + 7.75 + 7.5, "ff2/D");
    near(wires("tap", Analysis::Max), 6.25 + 11.75, "tap");
    near(wires("dout", Analysis::Max), 9.75, "dout");
    Ok(())
}

/// What the oracle reports for one endpoint of `rc_pipeline`, less what
/// `chronos::sta` reports under a wire model, in ps: the endpoint and its
/// analysis, then the differences in arrival, in required time and in slack.
type Recorded = (&'static str, Analysis, f64, f64, f64);

/// Checks the report of `chronos::sta`, `native`, against the oracle's,
/// made with the delay calculator `what`, row by row: each report holds
/// exactly one path to the endpoint of every distinct row of `recorded`,
/// under its analysis, and no other, and the oracle's arrival, required time
/// and slack differ from the analysis's by the recorded amounts, within
/// [`TOLERANCE`]. Returns the largest absolute arrival difference measured.
#[track_caller]
fn check_recorded(
    native: &TimingReport,
    oracle: &TimingReport,
    recorded: &[Recorded],
    what: &str,
) -> f64 {
    let rows = recorded
        .iter()
        .map(|&(endpoint, analysis, _, _, _)| (endpoint, analysis))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        rows.len(),
        recorded.len(),
        "{what}: a row is recorded twice"
    );
    for (report, whose) in [(native, "chronos::sta"), (oracle, "the oracle")] {
        assert_eq!(
            report.paths.len(),
            rows.len(),
            "{what}: the paths of {whose}"
        );
    }
    let mut widest = 0.0_f64;
    for &(endpoint, analysis, arrival, required, slack) in recorded {
        let (ours, theirs) = (
            path(native, endpoint, analysis),
            path(oracle, endpoint, analysis),
        );
        let what = format!("{what}: {endpoint} {analysis}");
        let difference = theirs.arrival_ps - ours.arrival_ps;
        near(difference, arrival, &what);
        near(theirs.required_ps - ours.required_ps, required, &what);
        near(theirs.slack_ps - ours.slack_ps, slack, &what);
        widest = widest.max(difference.abs());
    }
    widest
}

/// The differences recorded against `dmp_ceff_elmore`, which is the delay
/// calculator the program uses when none is chosen (OpenSTA 3.1.0).
///
/// Two things in its report differ from the model of `chronos::sta`, on
/// every annotated net. The program is a black box here: the causes are read
/// off the name of the calculator and the numbers it prints.
///
/// * A driver switches sooner than its table gives at the total capacitance
///   of its net, as it would into an effective capacitance below the total:
///   `ckbuf/Z` after 23.2553 ps, the table value at 5.4255 fF, where the
///   7.5 fF of `ck` give 24.5 ps.
/// * A wire is not timed by its Elmore delay under that total load, and the
///   transition grows along it: the wire to `ff2/CK` takes 8.7550 ps where
///   its Elmore delay is 9.75 ps, and the edge arrives with a 22.4549 ps
///   transition where `chronos::sta` passes on 17.75 ps. The slower
///   transition then lengthens the cell and the setup time behind it.
///
/// The loads and the fanouts are the same in both. No arrival of the oracle
/// is the later one: those behind a wire are earlier by 0.8 to 4.3 ps. The
/// worst slack is 0.3759 ps apart; `tap`, which fails by 3.525 ps under
/// `chronos::sta`, meets by 0.7649 ps in the oracle.
const RECORDED: [Recorded; 8] = [
    ("dout", Analysis::Min, -0.8282, 0.0, -0.8282),
    ("dout", Analysis::Max, -0.8282, 0.0, 0.8282),
    ("ff1/D", Analysis::Min, 0.0, -1.5541, 1.5541),
    ("ff1/D", Analysis::Max, 0.0, -1.5541, -1.5541),
    ("ff2/D", Analysis::Min, -3.6021, -1.9111, -1.6910),
    ("ff2/D", Analysis::Max, -3.5589, -3.1830, 0.3759),
    ("tap", Analysis::Min, -4.2899, 0.0, -4.2899),
    ("tap", Analysis::Max, -4.2899, 0.0, 4.2899),
];

#[test]
fn the_oracle_with_its_default_calculator_differs_by_the_recorded_amounts() -> R<()> {
    let (_, native) = rc_pipeline()?;
    let oracle = oracle("dmp_ceff_elmore")?;
    check_recorded(&native, &oracle, &RECORDED, "dmp_ceff_elmore");

    // The same pins, on the same edges, with the same loads and fanouts.
    for (endpoint, analysis, ..) in RECORDED {
        let ours = path(&native, endpoint, analysis);
        let theirs = path(&oracle, endpoint, analysis);
        let what = format!("{endpoint} {analysis}");
        for (ours, theirs) in [
            (&ours.points, &theirs.points),
            (&ours.capture_points, &theirs.capture_points),
        ] {
            assert_eq!(ours.len(), theirs.len(), "{what}");
            for (ours, theirs) in ours.iter().zip(theirs) {
                assert_eq!(
                    (&ours.pin, ours.transition, ours.fanout),
                    (&theirs.pin, theirs.transition, theirs.fanout),
                    "{what}"
                );
                match (ours.cap_ff, theirs.cap_ff) {
                    (Some(ours), Some(theirs)) => {
                        assert!((ours - theirs).abs() <= TOLERANCE.ff, "{what}")
                    }
                    (ours, theirs) => assert_eq!(ours, theirs, "{what}"),
                }
            }
        }
    }
    near(oracle.worst_negative_slack_ps, -7.7591, "the oracle's WNS");
    near(oracle.total_negative_slack_ps, -7.7591, "the oracle's TNS");

    // The two models at one wire: the clock net, from ckbuf/Z to ff2/CK.
    let ours = path(&native, "dout", Analysis::Max);
    let theirs = path(&oracle, "dout", Analysis::Max);
    let at = |path: &'_ PathReport, pin: &str| -> PathPoint {
        let point = path.points.iter().find(|point| point.pin == pin);
        point.unwrap_or_else(|| panic!("no point {pin}")).clone()
    };
    near(at(ours, "ckbuf/Z").delay_ps, 24.5, "total capacitance");
    near(
        at(theirs, "ckbuf/Z").delay_ps,
        23.2553,
        "effective capacitance",
    );
    near(at(ours, "ff2/CK").delay_ps, 9.75, "the Elmore delay");
    near(
        at(theirs, "ff2/CK").delay_ps,
        8.755,
        "the oracle's wire delay",
    );
    near(
        at(ours, "ff2/CK").slew_ps.unwrap(),
        17.75,
        "the slew, passed on",
    );
    near(
        at(theirs, "ff2/CK").slew_ps.unwrap(),
        22.4549,
        "the slew, degraded",
    );
    Ok(())
}

#[test]
fn the_live_oracle_reproduces_the_captured_reports_of_rc_pipeline() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    let run = StaRun::of(&RC_PIPELINE);
    for calculator in ["lumped_cap", "dmp_ceff_elmore"] {
        let live = sta
            .report(&run.clone().delay_calculator(calculator))
            .unwrap_or_else(|e| panic!("{calculator}: {e}"));
        assert!(live.errors.is_empty(), "{calculator}: {:?}", live.errors);
        assert!(
            live.warnings.is_empty(),
            "{calculator}: {:?}",
            live.warnings
        );
        live.report.validate()?;
        let differences = compare(&live.report, &oracle(calculator)?, TOLERANCE);
        assert!(differences.is_empty(), "{calculator}: {differences}");
    }
    // The program's default is the second of the two.
    let default = sta.report(&run).unwrap_or_else(|e| panic!("default: {e}"));
    let differences = compare(&default.report, &oracle("dmp_ceff_elmore")?, TOLERANCE);
    assert!(differences.is_empty(), "default: {differences}");
    Ok(())
}

/// The slew at the driver of each annotated net of `rc_pipeline` under the
/// two-moment wire model, in ps, as its `README.md` derives it: between the
/// 20 % and 80 % thresholds of the fixture library, like every slew of the
/// analysis.
const TWO_MOMENT_DRIVERS: [(&str, f64); 3] =
    [("ckbuf/Z", 17.75), ("ff1/Q", 18.7535), ("u1/ZN", 16.8668)];

/// The delay of the wire to each receiver of an annotated net under the
/// two-moment wire model, the 50 % delay of its step response, and the slew
/// at the receiver: the driver's combined with the 10–90 % transition of that
/// response on the 20 % and 80 % thresholds, in ps.
const TWO_MOMENT_WIRES: [(&str, f64, f64); 5] = [
    ("ff1/CK", 4.1873, 20.0176),
    ("ff2/CK", 7.1602, 21.3981),
    ("u1/A", 5.2635, 21.8342),
    ("tap", 8.6796, 23.5288),
    ("ff2/D", 5.5140, 19.1982),
];

#[test]
fn rc_pipeline_under_the_two_moment_model_matches_its_hand_derivation() -> R<()> {
    let (result, report) = rc_pipeline_with(sta::WireModel::TwoMoment)?;
    report.validate()?;
    assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");

    // The same loads as under the Elmore model: the wire model moves no
    // capacitance. The wires, wherever a path meets them.
    let mut met = std::collections::BTreeSet::new();
    for path in &report.paths {
        for (pin, load) in LOADS {
            for point in points(path, pin) {
                let cap = point.cap_ff.expect("a driver states its load");
                assert!((cap - load).abs() <= TOLERANCE.ff, "{pin}: {cap} fF");
            }
        }
        for (pin, delay, slew) in TWO_MOMENT_WIRES {
            for point in points(path, pin) {
                near(point.delay_ps, delay, pin);
                near(point.slew_ps.unwrap(), slew, pin);
                met.insert(pin);
            }
        }
        for (pin, slew) in TWO_MOMENT_DRIVERS {
            for point in points(path, pin) {
                near(point.slew_ps.unwrap(), slew, pin);
            }
        }
    }
    assert_eq!(met.len(), TWO_MOMENT_WIRES.len(), "{met:?}");

    // Arrivals along the path that fails setup at ff2/D.
    let setup = path(&report, "ff2/D", Analysis::Max);
    for (pin, transition, arrival) in [
        ("clk", Transition::Rise, 0.0),
        ("ckbuf/Z", Transition::Rise, 24.5),
        ("ff1/CK", Transition::Rise, 28.6873),
        ("ff1/Q", Transition::Fall, 62.3926),
        ("u1/A", Transition::Fall, 67.656),
        ("u1/ZN", Transition::Rise, 100.3897),
        ("ff2/D", Transition::Rise, 105.9037),
    ] {
        let point = setup.points.iter().find(|point| point.pin == pin);
        let point = point.unwrap_or_else(|| panic!("no point {pin}"));
        assert_eq!(point.transition, transition, "{pin}");
        near(point.arrival_ps, arrival, pin);
    }
    let captured = setup.capture_points.last().ok_or("a capture network")?;
    assert_eq!(captured.pin, "ff2/CK");
    near(captured.arrival_ps, 80.0 + 31.6602, "the capture edge");

    // Arrival, required time and slack of every endpoint.
    for (endpoint, analysis, startpoint, arrival, required, slack) in [
        ("dout", Analysis::Max, "ff2", 70.2796, 75.0, 4.7204),
        ("dout", Analysis::Min, "ff2", 67.2796, -2.0, 69.2796),
        ("tap", Analysis::Max, "ff1", 74.0722, 75.0, 0.9278),
        ("tap", Analysis::Min, "ff1", 71.0722, -2.0, 73.0722),
        ("ff1/D", Analysis::Max, "din", 40.0, 95.6873, 55.6873),
        ("ff1/D", Analysis::Min, "din", 40.0, 33.6873, 6.3127),
        ("ff2/D", Analysis::Max, "ff1", 105.9037, 98.8607, -7.043),
        ("ff2/D", Analysis::Min, "ff1", 100.7202, 35.58, 65.1402),
    ] {
        let path = path(&report, endpoint, analysis);
        assert_eq!(path.startpoint, startpoint, "{endpoint} {analysis}");
        assert_eq!(path.clock, "clk");
        near(path.arrival_ps, arrival, endpoint);
        near(path.required_ps, required, endpoint);
        near(path.slack_ps, slack, endpoint);
    }
    // Only ff2/D fails now, by less than under the Elmore model: its wire
    // delays are shorter, which helps the data path more than the 3.5 ps
    // shorter clock path to ff2 hurts.
    near(report.worst_negative_slack_ps, -7.043, "WNS");
    near(report.total_negative_slack_ps, -7.043, "TNS");
    Ok(())
}

/// The differences of the two-moment model against `dmp_ceff_elmore`, the
/// delay calculator the program uses when none is chosen (OpenSTA 3.1.0).
///
/// The two agree on every load and fanout. Of what separates the Elmore
/// model from the oracle (`RECORDED`), the two-moment model removes the
/// transition that passed through a wire unchanged: its slews at the five
/// receivers are within 1.92 ps of the oracle's, where 7.15 ps separated
/// them before. What remains has two causes, both outside the model
/// (`fixtures/rc_pipeline/README.md`):
///
/// * The oracle switches a driver sooner than its table gives at the total
///   capacitance of the net, as if into a smaller, effective one:
///   `ckbuf/Z` after 23.2553 ps where the tables give 24.5 ps.
/// * The oracle times a wire from the waveform of its driver, which its
///   effective capacitance made slower still; the two-moment model from the
///   response to an ideal step. Its wires are shorter: 4.1873 ps to `ff1/CK`
///   where the oracle has 5.9406, 5.514 ps to `ff2/D` where it has 6.9553.
///   The first moves every clock pin early, which loosens `ff1/D` and
///   tightens `ff2/D`; the second brings the data to `ff2/D` in.
///
/// So the oracle arrives 0.1629 to 1.1927 ps after the analysis at six
/// endpoints and with it at `ff1/D`. The worst slack is 0.7161 ps apart,
/// against 0.3759 ps under the Elmore model: `ff2/D` fails by 7.043 ps here
/// and by 7.7591 ps in the oracle, and `tap`, which fails by 3.525 ps under
/// the Elmore model and meets by 0.7649 ps in the oracle, meets by 0.9278 ps.
const TWO_MOMENT_RECORDED: [Recorded; 8] = [
    ("dout", Analysis::Min, 0.6672, 0.0, 0.6672),
    ("dout", Analysis::Max, 0.6672, 0.0, -0.6672),
    ("ff1/D", Analysis::Min, 0.0, 0.5086, -0.5086),
    ("ff1/D", Analysis::Max, 0.0, 0.5086, 0.5086),
    ("ff2/D", Analysis::Min, 1.1927, 0.3749, 0.8178),
    ("ff2/D", Analysis::Max, 0.8824, 0.1663, -0.7161),
    ("tap", Analysis::Min, 0.1629, 0.0, 0.1629),
    ("tap", Analysis::Max, 0.1629, 0.0, -0.1629),
];

/// The differences of the two-moment model against `lumped_cap`, which gives
/// a wire no delay and no slew: what the wires of `rc_pipeline` take at
/// every endpoint, the slower edges behind them included.
const TWO_MOMENT_AGAINST_LUMPED: [Recorded; 8] = [
    ("dout", Analysis::Min, -8.2546, 0.0, -8.2546),
    ("dout", Analysis::Max, -8.2546, 0.0, 8.2546),
    ("ff1/D", Analysis::Min, 0.0, -4.1873, 4.1873),
    ("ff1/D", Analysis::Max, 0.0, -4.1873, -4.1873),
    ("ff2/D", Analysis::Min, -16.7052, -7.464, -9.2412),
    ("ff2/D", Analysis::Max, -17.0587, -6.4007, 10.658),
    ("tap", Analysis::Min, -13.5472, 0.0, -13.5472),
    ("tap", Analysis::Max, -13.5472, 0.0, 13.5472),
];

#[test]
fn the_two_moment_model_differs_from_both_oracle_reports_by_the_recorded_amounts() -> R<()> {
    let (_, native) = rc_pipeline_with(sta::WireModel::TwoMoment)?;
    for (calculator, recorded) in [
        ("dmp_ceff_elmore", &TWO_MOMENT_RECORDED),
        ("lumped_cap", &TWO_MOMENT_AGAINST_LUMPED),
    ] {
        let oracle = oracle(calculator)?;
        check_recorded(&native, &oracle, recorded, calculator);
        // The same pins, on the same edges, with the same loads and fanouts.
        for (ours, theirs) in native.paths.iter().zip(&oracle.paths) {
            assert_eq!(ours.endpoint, theirs.endpoint, "{calculator}");
            let what = format!("{calculator}: {}", ours.endpoint);
            for (ours, theirs) in ours
                .points
                .iter()
                .chain(&ours.capture_points)
                .zip(theirs.points.iter().chain(&theirs.capture_points))
            {
                assert_eq!(
                    (&ours.pin, ours.transition, ours.fanout),
                    (&theirs.pin, theirs.transition, theirs.fanout),
                    "{what}"
                );
                if let (Some(ours), Some(theirs)) = (ours.cap_ff, theirs.cap_ff) {
                    assert!((ours - theirs).abs() <= TOLERANCE.ff);
                }
            }
        }
    }
    let oracle = oracle("dmp_ceff_elmore")?;
    near(oracle.worst_negative_slack_ps, -7.7591, "the oracle's WNS");

    // Nearer than the Elmore model to the default calculator, at every
    // receiver of an annotated net and in the worst arrival.
    let (_, elmore) = rc_pipeline()?;
    let native = &native;
    let at = |report: &TimingReport, pin: &str| -> Vec<f64> {
        report
            .paths
            .iter()
            .flat_map(|path| points(path, pin))
            .filter_map(|point| point.slew_ps)
            .collect()
    };
    for (pin, _, _) in TWO_MOMENT_WIRES {
        let theirs = at(&oracle, pin)[0];
        let (ours, before) = (at(native, pin)[0], at(&elmore, pin)[0]);
        assert!(
            (ours - theirs).abs() < (before - theirs).abs(),
            "{pin}: {ours} against {theirs}, was {before}"
        );
    }
    near(
        check_recorded(native, &oracle, &TWO_MOMENT_RECORDED, "dmp_ceff_elmore"),
        1.1927,
        "the widest arrival difference",
    );
    near(
        check_recorded(&elmore, &oracle, &RECORDED, "dmp_ceff_elmore"),
        4.2899,
        "under the Elmore model",
    );
    Ok(())
}

/// A simulated wire: the net, the load, the delay and the transition.
type Simulated = (&'static str, &'static str, f64, f64);

/// The wire of each annotated net of `rc_pipeline` simulated by ngspice-47,
/// driven at the driver by a linear ramp whose transition between 20 % and
/// 80 % is the slew the two-moment analysis reports there: the net, the
/// load, the delay from the 50 % crossing at the driver to that at the load,
/// and the transition at the load, in ps.
const SIMULATED: [Simulated; 5] = [
    ("ck", "ff1/CK", 5.9044, 18.8306),
    ("ck", "ff2/CK", 9.1675, 20.1809),
    ("tap", "u1/A", 7.2253, 20.2552),
    ("tap", "tap", 10.893, 22.214),
    ("n1", "ff2/D", 7.2023, 18.1495),
];

/// The widest error the test allows between the two-moment estimates and the
/// simulated response to the ramp, over the five loads. With ngspice-47 the
/// delay, the 50 % crossing of the response to a step, is low by 20.3 to
/// 29.1 % where the Elmore delay is high by 4.1 to 7.9 %; the slew is high
/// by 5.8 to 7.8 % where the slew passed on unchanged is low by 5.7 to
/// 15.6 %.
const SIMULATED_DELAY_ERROR: f64 = 0.30;
const SIMULATED_SLEW_ERROR: f64 = 0.10;

/// A directory under the system temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> R<Self> {
        // `create_dir` fails on a path that exists, a symlink included, so
        // the directory removed on drop is one that this test made.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos-ramp-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    /// Prints `deck`, writes it to `file` in the scratch directory and runs
    /// `ngspice -b` on it there, so that whatever ngspice writes beside the
    /// deck is removed with the directory. Returns the standard output of the
    /// run followed by its standard error, and fails the test with both when
    /// ngspice does not succeed.
    fn run(&self, ngspice: &Path, file: &str, deck: &str) -> R<String> {
        eprint!("{deck}");
        std::fs::write(self.0.join(file), deck)?;
        let output = Command::new(ngspice)
            .arg("-b")
            .arg(file)
            .current_dir(&self.0)
            .output()?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "ngspice failed on {deck}:\n{text}");
        Ok(text)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Set by CI, which builds the pinned ngspice and puts it on the path, so
/// that a test reaching for a missing simulator fails instead of skipping.
const REQUIRE_NGSPICE: &str = "CHRONOS_REQUIRE_NGSPICE";

/// `ngspice` on `PATH`, with the first line of its banner. `None` when there
/// is none; under `CHRONOS_REQUIRE_NGSPICE`, as in CI, that is a failure
/// instead.
fn ngspice() -> Option<(PathBuf, String)> {
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("ngspice"))
            .find(|ngspice| ngspice.is_file())
    });
    let Some(ngspice) = on_path else {
        if std::env::var_os(REQUIRE_NGSPICE).is_some_and(|value| !value.is_empty()) {
            panic!("{REQUIRE_NGSPICE} is set, so this test cannot skip: ngspice is not on PATH");
        }
        return None;
    };
    let version = Command::new(&ngspice)
        .arg("--version")
        .output()
        .ok()
        .and_then(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .find(|line| line.contains("ngspice-"))
                .map(|line| {
                    line.trim_start_matches("* ")
                        .split(" :")
                        .next()
                        .unwrap_or(line)
                        .to_owned()
                })
        })
        .unwrap_or_else(|| "ngspice".to_owned());
    Some((ngspice, version))
}

/// A node of a SPEF block as a name ngspice accepts and reports back.
fn node(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The resistors in kilohms, the capacitors in femtofarads and their sums
/// of the net `net` of `rc_pipeline`: a coupling capacitor grounded at its
/// full value on whichever terminal belongs to the net, as the analysis
/// grounds it, and at their nodes the capacitance of each library pin and
/// the pin load of each port. The driver's node is named `root` in the deck.
fn elements(
    net: &spef::Net,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    root: &str,
) -> (String, String, f64, f64) {
    let driver = net
        .connections
        .iter()
        .find(|connection| connection.direction == Direction::Output)
        .expect("a driving connection")
        .node
        .clone();
    // The nodes of the tree: its connections, the ends of its resistors and
    // its grounded capacitors. A terminal of a coupling capacitor that no
    // record but its own names is not one, as in the analysis.
    let is_local = |name: &str| {
        net.connections
            .iter()
            .any(|connection| connection.node == name)
            || net
                .resistors
                .iter()
                .any(|resistor| resistor.from == name || resistor.to == name)
            || net
                .capacitors
                .iter()
                .any(|capacitor| capacitor.other.is_none() && capacitor.node == name)
    };
    let mut resistors = String::new();
    let mut resistance = 0.0;
    for (index, resistor) in net.resistors.iter().enumerate() {
        let end = |at: &str| {
            if at == driver {
                root.to_owned()
            } else {
                node(at)
            }
        };
        writeln!(
            resistors,
            "R{index} {} {} {}k",
            end(&resistor.from),
            end(&resistor.to),
            resistor.ohms / 1e3
        )
        .unwrap();
        resistance += resistor.ohms / 1e3;
    }
    // A coupling capacitor lies at its full value on whichever terminal
    // belongs to the net when only one does, and at half its value on each
    // when both do.
    let mut caps = Vec::new();
    for capacitor in &net.capacitors {
        let grounded = |at: &str| vec![(node(at), capacitor.cap_ff)];
        caps.extend(match capacitor.other.as_deref() {
            None => grounded(&capacitor.node),
            Some(other) if is_local(&capacitor.node) && is_local(other) => {
                vec![
                    (node(&capacitor.node), capacitor.cap_ff / 2.0),
                    (node(other), capacitor.cap_ff / 2.0),
                ]
            }
            Some(other) if is_local(other) => grounded(other),
            Some(_) => grounded(&capacitor.node),
        });
    }
    // What each terminal loads its node with, as the analysis adds it.
    for connection in net.connections.iter().filter(|c| c.node != driver) {
        let pin_cap = match connection.kind {
            spef::ConnectionKind::Port => constraints
                .outputs
                .get(&connection.node)
                .map_or(0.0, |output| output.pin_load),
            spef::ConnectionKind::InstancePin => connection
                .node
                .split_once(':')
                .and_then(|(instance, pin)| {
                    let pin = netlist
                        .instance(instance)?
                        .pins
                        .iter()
                        .find(|connected| connected.pin.name == pin)?;
                    Some(pin.pin.capacitance.unwrap_or(0.0))
                })
                .unwrap_or(0.0),
        };
        if pin_cap > 0.0 {
            caps.push((node(&connection.node), pin_cap));
        }
    }
    let mut capacitors = String::new();
    for (index, (at, cap_ff)) in caps.iter().enumerate() {
        writeln!(capacitors, "C{index} {at} 0 {cap_ff}f").unwrap();
    }
    let capacitance = caps.iter().map(|&(_, cap_ff)| cap_ff).sum::<f64>();
    (resistors, capacitors, resistance, capacitance)
}

/// Appends to `deck` the controls every deck of this file shares: the
/// tolerances of the solver, and a transient analysis that stops at `stop` ps
/// in 20,000 steps.
fn controls(deck: &mut String, stop: f64) {
    deck.push_str(".option reltol=1e-6 abstol=1e-20 vntol=1e-10 chgtol=1e-26\n");
    writeln!(deck, ".tran {:.6}p {stop}p", stop / 20_000.0).unwrap();
}

/// The net `net` of `rc_pipeline` as an ngspice deck: the elements of
/// [`elements`], with the driver an ideal source that ramps from 0 to 1 V
/// in the time a linear edge of `driver_slew` ps between 20 % and 80 %
/// takes. The simulation runs for the ramp and five times the sum of the
/// resistances times the sum of the capacitances, in 20,000 steps. `.meas`
/// records `d_<load>`, the time from the 50 % crossing at the source to
/// that at the load, and `s_<load>`, the time between the 20 % and 80 %
/// crossings at the load, for each name in `loads`.
fn ramp_deck(
    net: &spef::Net,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    driver_slew: f64,
    loads: &[&str],
) -> String {
    let (resistors, capacitors, resistance, capacitance) =
        elements(net, netlist, constraints, "src");
    let ramp = (driver_slew / 0.6 * 1e4).round() / 1e4;
    let stop = (ramp + 5.0 * resistance * capacitance)
        .mul_add(1e4, 0.0)
        .round()
        / 1e4;
    let mut deck = format!(
        "* rc_pipeline, net {}: a ramp of {driver_slew:.4} ps between 20 % and 80 %\nVsrc src 0 PWL(0 0 {ramp}p 1 {stop}p 1)\n{resistors}{capacitors}",
        net.name
    );
    controls(&mut deck, stop);
    for load in loads {
        let load = node(load);
        writeln!(
            deck,
            ".meas tran d_{load} TRIG v(src) VAL=0.5 RISE=1 TARG v({load}) VAL=0.5 RISE=1\n\
             .meas tran s_{load} TRIG v({load}) VAL=0.2 RISE=1 TARG v({load}) VAL=0.8 RISE=1"
        )
        .unwrap();
    }
    deck.push_str(".end\n");
    deck
}

/// The fitted source of a driver of `rc_pipeline` behind the net it drives,
/// as an ngspice deck: the elements of [`elements`] behind their root, and
/// the source of [`Fitted`] before it, a resistance `ohms` in series with a
/// ramp from 0 to 1 V that starts at `start` ps and takes `ramp` ps. The
/// simulation runs for the end of the ramp and five times the sum of the
/// resistances, the driver's included, times the sum of the capacitances, in
/// 20,000 steps. `.meas` records `t_root`, the absolute time of the 50 %
/// crossing at the root, and `s_root`, the time between its 20 % and 80 %
/// crossings; the first is what the model states as the driver's delay, since
/// the fit puts that crossing at the tabulated delay from the moment the arc
/// is launched. For each name in `loads` it records `d_<load>`, the time
/// from that crossing at the root to the 50 % crossing at the load, and
/// `s_<load>`, the time between the 20 % and 80 % crossings at the load: the
/// wire delay and the slew the ramp model states there.
fn fitted_deck(
    net: &spef::Net,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    fitted: Fitted,
    loads: &[&str],
) -> String {
    let (resistors, capacitors, resistance, capacitance) =
        elements(net, netlist, constraints, "root");
    let end = (fitted.start + fitted.ramp).mul_add(1e4, 0.0).round() / 1e4;
    let stop = (end + 5.0 * (resistance + fitted.rd_kohm) * capacitance)
        .mul_add(1e4, 0.0)
        .round()
        / 1e4;
    let mut deck = format!(
        "* rc_pipeline, net {}: a ramp of {:.4} ps from {:.4} ps behind {:.4} kΩ\n\
         Vsrc src 0 PWL(0 0 {:.4}p 0 {:.4}p 1 {stop}p 1)\n\
         Rd src root {}k\n{resistors}{capacitors}",
        net.name,
        fitted.ramp,
        fitted.start,
        fitted.rd_kohm,
        (fitted.start * 1e4).round() / 1e4,
        end,
        (fitted.rd_kohm * 1e4).round() / 1e4,
    );
    controls(&mut deck, stop);
    writeln!(
        deck,
        ".meas tran t_root WHEN v(root) = 0.5 RISE=1\n\
         .meas tran s_root TRIG v(root) VAL=0.2 RISE=1 TARG v(root) VAL=0.8 RISE=1"
    )
    .unwrap();
    for load in loads {
        let load = node(load);
        writeln!(
            deck,
            ".meas tran d_{load} TRIG v(root) VAL=0.5 RISE=1 TARG v({load}) VAL=0.5 RISE=1\n\
             .meas tran s_{load} TRIG v({load}) VAL=0.2 RISE=1 TARG v({load}) VAL=0.8 RISE=1"
        )
        .unwrap();
    }
    deck.push_str(".end\n");
    deck
}

/// A `.meas tran` result of an ngspice output, in ps.
fn measurement(output: &str, name: &str) -> R<f64> {
    let line = output
        .lines()
        .find(|line| line.split_whitespace().next() == Some(name));
    let value = line
        .and_then(|line| line.split_whitespace().nth(2))
        .ok_or_else(|| format!("no measurement {name}:\n{output}"))?;
    Ok(value.parse::<f64>()? * 1e12)
}

/// One wire of [`simulate`]: the net and the load, the delay and the slew the
/// analysis states there, and those ngspice measured, in ps.
struct Wire {
    net: &'static str,
    load: &'static str,
    driver: f64,
    delay: f64,
    slew: f64,
    simulated_delay: f64,
    simulated_slew: f64,
}

/// The slew at the driver of the wire to `load`, and the delay and the slew at
/// the load, as `report` states them.
fn wire_of(report: &TimingReport, load: &str) -> (f64, f64, f64) {
    for path in &report.paths {
        for points in [&path.points, &path.capture_points] {
            for pair in points.windows(2) {
                if pair[1].pin == load {
                    return (
                        pair[0].slew_ps.unwrap(),
                        pair[1].delay_ps,
                        pair[1].slew_ps.unwrap(),
                    );
                }
            }
        }
    }
    panic!("no wire to {load}")
}

/// Simulates every annotated wire of `rc_pipeline`, each driven by a ramp of
/// the slew its driver has in `report`, and checks that ngspice reproduces
/// `recorded` within a fiftieth. `None` when ngspice is not installed.
fn simulate(report: &TimingReport, recorded: &[Simulated; 5]) -> R<Option<Vec<Wire>>> {
    let Some((ngspice, version)) = ngspice() else {
        eprintln!(
            "skipping: ngspice is not on PATH, so the wires of rc_pipeline were not simulated"
        );
        return Ok(None);
    };
    eprintln!("simulating with {version}");
    let scratch = Scratch::new()?;
    let spef = spef::parse(&std::fs::read_to_string(
        RC_PIPELINE.spef().ok_or("the fixture has parasitics")?,
    )?)?;
    let library = design::library()?;
    let mut wires = Vec::new();
    design::with_design(
        &RC_PIPELINE,
        &library,
        RC_PIPELINE.sdc(),
        |netlist, constraints| {
            for (index, net) in ["ck", "tap", "n1"].iter().enumerate() {
                let block = spef
                    .nets
                    .iter()
                    .find(|block| block.name == *net)
                    .ok_or("the SPEF file has no net {net}")?;
                let of_net = || recorded.iter().filter(|(name, _, _, _)| name == net);
                let loads: Vec<&str> = of_net().map(|(_, load, _, _)| *load).collect();
                let (driver_slew, _, _) = wire_of(report, loads[0]);
                let deck = ramp_deck(block, netlist, &constraints, driver_slew, &loads);
                let text = scratch.run(&ngspice, &format!("ramp{index}.cir"), &deck)?;
                for &(name, load, recorded_delay, recorded_slew) in of_net() {
                    let (driver, delay, slew) = wire_of(report, load);
                    near(driver, driver_slew, "the slew at the driver");
                    let simulated_delay = measurement(&text, &format!("d_{}", node(load)))?;
                    let simulated_slew = measurement(&text, &format!("s_{}", node(load)))?;
                    let near_recorded = |measured: f64, recorded: f64| {
                        assert!(
                            (measured / recorded - 1.0).abs() < 0.02,
                            "{load}: simulated {measured}, recorded {recorded}"
                        );
                    };
                    near_recorded(simulated_delay, recorded_delay);
                    near_recorded(simulated_slew, recorded_slew);
                    eprintln!(
                        "{name} to {load}: driver {driver:.4} ps; delay {delay:.4} against \
                         {simulated_delay:.4} ps ({:+.1} %); slew {slew:.4} against \
                         {simulated_slew:.4} ps ({:+.1} %)",
                        100.0 * (delay / simulated_delay - 1.0),
                        100.0 * (slew / simulated_slew - 1.0)
                    );
                    wires.push(Wire {
                        net: name,
                        load,
                        driver,
                        delay,
                        slew,
                        simulated_delay,
                        simulated_slew,
                    });
                }
            }
            Ok(())
        },
    )?;
    let all = recorded
        .iter()
        .map(|&(net, _, _, _)| net)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        all.len(),
        spef.nets.len(),
        "every annotated net is simulated"
    );
    Ok(Some(wires))
}

#[test]
fn ngspice_drives_the_wires_of_rc_pipeline_with_a_ramp_of_the_driver_slew() -> R<()> {
    // Reproduce with `cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture`.
    let (_, native) = rc_pipeline_with(sta::WireModel::TwoMoment)?;
    let (_, elmore) = rc_pipeline()?;
    let Some(wires) = simulate(&native, &SIMULATED)? else {
        return Ok(());
    };
    for wire in wires {
        let load = wire.load;
        // The estimates are those the derivation states.
        let (_, recorded, _) = TWO_MOMENT_WIRES
            .iter()
            .find(|&&(pin, _, _)| pin == load)
            .unwrap();
        near(wire.delay, *recorded, load);
        let delay_error = wire.delay / wire.simulated_delay - 1.0;
        let slew_error = wire.slew / wire.simulated_slew - 1.0;
        let elmore = wire_of(&elmore, load).1;
        eprintln!(
            "{} to {load}: Elmore {elmore:.4}, slew passed on {:.4}",
            wire.net, wire.driver
        );
        // A crossing of the response to a step comes early behind a ramp;
        // the combined slew is late.
        assert!(
            (-SIMULATED_DELAY_ERROR..=0.0).contains(&delay_error),
            "{load}: delay error {delay_error:+.4}"
        );
        assert!(
            (0.0..=SIMULATED_SLEW_ERROR).contains(&slew_error),
            "{load}: slew error {slew_error:+.4}"
        );
        // Behind this ramp the Elmore delay is the closer estimate of the two.
        assert!(
            elmore > wire.simulated_delay,
            "{load}: {elmore} against {}",
            wire.simulated_delay
        );
    }
    Ok(())
}

/// [`SIMULATED`] behind the slews the drivers have under the ramp model.
const SIMULATED_BEHIND_RAMP_MODEL: [Simulated; 5] = [
    ("ck", "ff1/CK", 5.9044, 18.8306),
    ("ck", "ff2/CK", 9.1675, 20.1809),
    ("tap", "u1/A", 7.2146, 20.0575),
    ("tap", "tap", 10.8755, 22.054),
    ("n1", "ff2/D", 7.19, 17.8846),
];

/// The widest error the test allows between the ramp model and the simulated
/// response to the ramp, over the five loads. With ngspice-47 the delay is
/// 0.2 % low to 1.1 % high and the slew 1.1 % low to 1.3 % high.
const RAMP_DELAY_ERROR: f64 = 0.02;
const RAMP_SLEW_ERROR: f64 = 0.02;

/// The wire delay and the slew at each receiver of an annotated net under the
/// ramp model, in ps, as `fixtures/rc_pipeline/README.md` derives them.
const RAMP_WIRES: [(&str, f64, f64); 5] = [
    ("ff1/CK", 5.9688, 18.9309),
    ("ff2/CK", 9.1506, 20.0248),
    ("u1/A", 7.2848, 20.3257),
    ("tap", 10.8584, 21.8176),
    ("ff2/D", 7.1901, 17.8459),
];

#[test]
fn rc_pipeline_under_the_ramp_model_matches_its_hand_derivation() -> R<()> {
    let (result, report) = rc_pipeline_with(sta::WireModel::TwoMomentRamp)?;
    report.validate()?;
    assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");
    let mut met = std::collections::BTreeSet::new();
    for path in &report.paths {
        for (pin, delay, slew) in RAMP_WIRES {
            for point in points(path, pin) {
                near(point.delay_ps, delay, pin);
                near(point.slew_ps.unwrap(), slew, pin);
                met.insert(pin);
            }
        }
    }
    assert_eq!(met.len(), RAMP_WIRES.len(), "{met:?}");

    for (endpoint, analysis, arrival, required, slack) in [
        ("dout", Analysis::Max, 71.8581, 75.0, 3.1419),
        ("dout", Analysis::Min, 68.8581, -2.0, 70.8581),
        ("tap", Analysis::Max, 77.7064, 75.0, -2.7064),
        ("tap", Analysis::Min, 74.7064, -2.0, 76.7064),
        ("ff1/D", Analysis::Max, 40.0, 97.4688, 57.4688),
        ("ff1/D", Analysis::Min, 40.0, 35.4688, 4.5312),
        ("ff2/D", Analysis::Max, 110.4533, 101.1892, -9.2641),
        ("ff2/D", Analysis::Min, 105.4207, 37.4352, 67.9855),
    ] {
        let path = path(&report, endpoint, analysis);
        near(path.arrival_ps, arrival, endpoint);
        near(path.required_ps, required, endpoint);
        near(path.slack_ps, slack, endpoint);
    }
    near(report.worst_negative_slack_ps, -9.2641, "WNS");
    near(report.total_negative_slack_ps, -11.9705, "TNS");
    Ok(())
}

/// The differences of the ramp model against `dmp_ceff_elmore` (OpenSTA
/// 3.1.0), as [`Recorded`] holds them.
///
/// The wires are near: the oracle's delays at the five receivers are within
/// 0.6 ps of the model's, 0.03 ps at `ff1/CK`. The arrivals are not: the
/// oracle switches a driver sooner than its table gives at the total
/// capacitance of the net, which this model does not do. Under the step model
/// its shorter wires offset part of that. So every arrival behind a driver
/// with an annotated net is earlier in the oracle, by 0.91 to 3.67 ps, and
/// the worst slack is 1.505 ps apart, against 0.7161 ps under the step model
/// and 0.3759 ps under the Elmore model.
const RAMP_RECORDED: [Recorded; 8] = [
    ("dout", Analysis::Min, -0.9113, 0.0, -0.9113),
    ("dout", Analysis::Max, -0.9113, 0.0, 0.9113),
    ("ff1/D", Analysis::Min, 0.0, -1.2729, 1.2729),
    ("ff1/D", Analysis::Max, 0.0, -1.2729, -1.2729),
    ("ff2/D", Analysis::Min, -3.5078, -1.4803, -2.0275),
    ("ff2/D", Analysis::Max, -3.6672, -2.1622, 1.505),
    ("tap", Analysis::Min, -3.4713, 0.0, -3.4713),
    ("tap", Analysis::Max, -3.4713, 0.0, 3.4713),
];

#[test]
fn the_ramp_model_differs_from_the_default_oracle_report_by_the_recorded_amounts() -> R<()> {
    let (_, native) = rc_pipeline_with(sta::WireModel::TwoMomentRamp)?;
    let oracle = oracle("dmp_ceff_elmore")?;
    check_recorded(&native, &oracle, &RAMP_RECORDED, "dmp_ceff_elmore");
    // The wire delays alone.
    for (pin, delay, _) in RAMP_WIRES {
        let theirs = oracle
            .paths
            .iter()
            .flat_map(|path| points(path, pin))
            .next()
            .ok_or_else(|| format!("no point {pin}"))?
            .delay_ps;
        assert!((theirs - delay).abs() < 0.6, "{pin}: {theirs} and {delay}");
    }
    Ok(())
}

#[test]
fn ngspice_agrees_with_the_ramp_model_on_the_wires_of_rc_pipeline() -> R<()> {
    // Reproduce with `cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture`.
    let (_, native) = rc_pipeline_with(sta::WireModel::TwoMomentRamp)?;
    let Some(wires) = simulate(&native, &SIMULATED_BEHIND_RAMP_MODEL)? else {
        return Ok(());
    };
    for wire in wires {
        let load = wire.load;
        let delay_error = wire.delay / wire.simulated_delay - 1.0;
        let slew_error = wire.slew / wire.simulated_slew - 1.0;
        assert!(
            delay_error.abs() <= RAMP_DELAY_ERROR,
            "{} to {load}: delay error {delay_error:+.4}",
            wire.net
        );
        assert!(
            slew_error.abs() <= RAMP_SLEW_ERROR,
            "{load}: slew error {slew_error:+.4}"
        );
        // Negative control: the response to a step, the delay of the step
        // model, does not pass behind the same ramp.
        let (_, step_delay, _) = TWO_MOMENT_WIRES
            .iter()
            .find(|&&(pin, _, _)| pin == load)
            .unwrap();
        let step_error = step_delay / wire.simulated_delay - 1.0;
        assert!(
            step_error.abs() > RAMP_DELAY_ERROR,
            "{load}: the step response passes, {step_error:+.4}"
        );
    }
    Ok(())
}

/// The analysis of `rc_pipeline` under `wire_model`, with the netlist it was
/// made from, for a caller that names the instances of its annotations.
fn rc_pipeline_netlist<T>(
    wire_model: sta::WireModel,
    with: impl FnOnce(&Netlist<'_>, &TimingResult, &TimingReport) -> T,
) -> R<T> {
    let library = design::library()?;
    let options = sta::AnalysisOptions {
        wire_model,
        slew_thresholds: library.slew_thresholds,
        ..sta::AnalysisOptions::default()
    };
    design::with_design(
        &RC_PIPELINE,
        &library,
        RC_PIPELINE.sdc(),
        |netlist, constraints| {
            let result = design::analyze(netlist, &RC_PIPELINE, &constraints, &options)?;
            let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
            Ok(with(netlist, &result, &report))
        },
    )
}

/// The delay in ps the back-annotation states for the arcs from the pin
/// `from` to the pin `to` of `instance`, for the edge `edge` at `to` under
/// `analysis`.
#[track_caller]
fn annotated(
    netlist: &Netlist<'_>,
    result: &TimingResult,
    instance: &str,
    from: &str,
    to: &str,
    edge: Transition,
    analysis: Analysis,
) -> f64 {
    let (index, cell) = netlist
        .instances
        .iter()
        .enumerate()
        .find(|(_, found)| found.name == instance)
        .unwrap_or_else(|| panic!("no instance {instance}"));
    let pin = |name: &str| {
        cell.pins
            .iter()
            .position(|connected| connected.pin.name == name)
            .unwrap_or_else(|| panic!("no pin {name} of {instance}"))
    };
    let arcs = &result
        .annotations
        .cells
        .iter()
        .find(|cell| cell.instance == index)
        .unwrap_or_else(|| panic!("{instance} is not annotated"))
        .arcs;
    let delays = arcs
        .iter()
        .find(|arc| arc.from == pin(from) && arc.to == pin(to))
        .unwrap_or_else(|| panic!("no arc from {from} to {to} of {instance}"));
    let delays = match edge {
        Transition::Rise => delays.rise,
        Transition::Fall => delays.fall,
    };
    match analysis {
        Analysis::Min => delays.min,
        Analysis::Max => delays.max,
    }
    .unwrap_or_else(|| panic!("no {edge} delay under {analysis}"))
}

/// The cell delay and the slew at the output of each driver of an annotated
/// net of `rc_pipeline` under the effective-capacitance model, in ps, as its
/// `README.md` derives them: the delay table at the effective capacitance
/// for the delay and the transition table at that for the transition.
const CEFF_DRIVERS: [(&str, Transition, f64, f64); 7] = [
    ("ckbuf/Z", Transition::Rise, 20.8005, 18.6354),
    ("ff1/Q", Transition::Rise, 31.6604, 19.6581),
    ("ff1/Q", Transition::Fall, 28.6604, 19.6581),
    ("u1/ZN", Transition::Rise, 28.1648, 17.1565),
    ("u1/ZN", Transition::Fall, 21.0703, 16.9884),
    // `dout` has no SPEF block: `ff2/Q` reads its tables at the lumped 12 fF.
    ("ff2/Q", Transition::Rise, 37.7906, 19.7271),
    ("ff2/Q", Transition::Fall, 34.7906, 19.7271),
];

#[test]
fn rc_pipeline_under_the_effective_capacitance_model_matches_its_hand_derivation() -> R<()> {
    rc_pipeline_netlist(
        sta::WireModel::EffectiveCapacitance,
        |netlist, result, report| -> R<()> {
            report.validate()?;
            assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");

            // The loads are the totals, as under the Elmore model: the model
            // moves no capacitance, it changes what the tables of a driver
            // read. The wires delay by their Elmore delay and keep the slew.
            let mut met = std::collections::BTreeSet::new();
            for path in &report.paths {
                for (pin, load) in LOADS {
                    for point in points(path, pin) {
                        let cap = point.cap_ff.expect("a driver states its load");
                        assert!((cap - load).abs() <= TOLERANCE.ff, "{pin}: {cap} fF");
                        met.insert(pin);
                    }
                }
                for (pin, delay) in WIRE_DELAYS {
                    for point in points(path, pin) {
                        near(point.delay_ps, delay, pin);
                        met.insert(pin);
                    }
                }
                for points in [&path.points, &path.capture_points] {
                    for pair in points.windows(2) {
                        let (driver, receiver) = (&pair[0], &pair[1]);
                        if receiver.cap_ff.is_none() {
                            assert_eq!(receiver.slew_ps, driver.slew_ps, "{}", receiver.pin);
                        }
                    }
                }
            }
            assert_eq!(met.len(), LOADS.len() + WIRE_DELAYS.len(), "{met:?}");

            // The drivers, wherever a path meets them.
            let mut driven = Vec::new();
            for path in &report.paths {
                for (pin, edge, delay, slew) in CEFF_DRIVERS {
                    for point in points(path, pin) {
                        if point.transition == edge {
                            near(point.delay_ps, delay, pin);
                            near(point.slew_ps.unwrap(), slew, pin);
                            if !driven.contains(&(pin, edge)) {
                                driven.push((pin, edge));
                            }
                        }
                    }
                }
            }
            assert_eq!(driven.len(), CEFF_DRIVERS.len(), "{driven:?}");

            // The driver of the propagated clock switches sooner than into
            // the 7.5 fF of its net as one lump, 24.5 ps, and is loaded with
            // all of it on the report.
            let setup = path(report, "ff2/D", Analysis::Max);
            let buffer = points(setup, "ckbuf/Z").next().unwrap();
            assert!(buffer.delay_ps < 24.5, "{}", buffer.delay_ps);
            assert!((buffer.cap_ff.unwrap() - 7.5).abs() <= TOLERANCE.ff);
            for (pin, transition, arrival) in [
                ("clk", Transition::Rise, 0.0),
                ("ckbuf/Z", Transition::Rise, 20.8005),
                ("ff1/CK", Transition::Rise, 27.0505),
                ("ff1/Q", Transition::Fall, 55.7109),
                ("u1/A", Transition::Fall, 63.4609),
                ("u1/ZN", Transition::Rise, 91.6257),
                ("ff2/D", Transition::Rise, 99.1257),
            ] {
                let point = setup.points.iter().find(|point| point.pin == pin);
                let point = point.unwrap_or_else(|| panic!("no point {pin}"));
                assert_eq!(point.transition, transition, "{pin}");
                near(point.arrival_ps, arrival, pin);
            }
            let captured = setup.capture_points.last().ok_or("a capture network")?;
            assert_eq!(captured.pin, "ff2/CK");
            near(captured.arrival_ps, 80.0 + 30.5505, "the capture edge");

            // Arrival, required time and slack of every endpoint.
            for (endpoint, analysis, arrival, required, slack) in [
                ("dout", Analysis::Max, 68.3411, 75.0, 6.6589),
                ("dout", Analysis::Min, 65.3411, -2.0, 67.3411),
                ("tap", Analysis::Max, 70.4609, 75.0, 4.5391),
                ("tap", Analysis::Min, 67.4609, -2.0, 69.4609),
                ("ff1/D", Analysis::Max, 40.0, 94.0505, 54.0505),
                ("ff1/D", Analysis::Min, 40.0, 32.0505, 7.9495),
                ("ff2/D", Analysis::Max, 99.1257, 98.2613, -0.8643),
                ("ff2/D", Analysis::Min, 95.0311, 34.2493, 60.7818),
            ] {
                let path = path(report, endpoint, analysis);
                near(path.arrival_ps, arrival, endpoint);
                near(path.required_ps, required, endpoint);
                near(path.slack_ps, slack, endpoint);
            }
            // ff2/D is the only endpoint with negative slack.
            near(report.worst_negative_slack_ps, -0.8643, "WNS");
            near(report.total_negative_slack_ps, -0.8643, "TNS");

            // A back-annotation states the delay the forward sweep gave, for
            // the driver of the clock and for a data driver alike, on every
            // edge a path was timed on.
            for (instance, from, to, pin, edge, analysis, endpoint) in [
                (
                    "ckbuf",
                    "A",
                    "Z",
                    "ckbuf/Z",
                    Transition::Rise,
                    Analysis::Max,
                    "dout",
                ),
                (
                    "ckbuf",
                    "A",
                    "Z",
                    "ckbuf/Z",
                    Transition::Rise,
                    Analysis::Min,
                    "dout",
                ),
                (
                    "ff1",
                    "CK",
                    "Q",
                    "ff1/Q",
                    Transition::Fall,
                    Analysis::Max,
                    "ff2/D",
                ),
                (
                    "ff1",
                    "CK",
                    "Q",
                    "ff1/Q",
                    Transition::Rise,
                    Analysis::Min,
                    "ff2/D",
                ),
                (
                    "u1",
                    "A",
                    "ZN",
                    "u1/ZN",
                    Transition::Rise,
                    Analysis::Max,
                    "ff2/D",
                ),
                (
                    "u1",
                    "A",
                    "ZN",
                    "u1/ZN",
                    Transition::Fall,
                    Analysis::Min,
                    "ff2/D",
                ),
                (
                    "ff2",
                    "CK",
                    "Q",
                    "ff2/Q",
                    Transition::Rise,
                    Analysis::Max,
                    "dout",
                ),
            ] {
                let path = path(report, endpoint, analysis);
                let point = points(path, pin)
                    .find(|point| point.transition == edge)
                    .unwrap_or_else(|| panic!("no {edge} at {pin}"));
                let stated = annotated(netlist, result, instance, from, to, edge, analysis);
                assert!(
                    (stated - point.delay_ps).abs() <= 1e-9,
                    "{instance}: {stated} annotated, {} propagated",
                    point.delay_ps
                );
            }
            Ok(())
        },
    )??;
    Ok(())
}

/// OpenSTA 3.1.0 `dmp_ceff_elmore` minus the effective-capacitance model, in ps.
const CEFF_RECORDED: [Recorded; 8] = [
    ("dout", Analysis::Min, 2.6057, 0.0, 2.6057),
    ("dout", Analysis::Max, 2.6057, 0.0, -2.6057),
    ("ff1/D", Analysis::Min, 0.0, 2.1454, -2.1454),
    ("ff1/D", Analysis::Max, 0.0, 2.1454, 2.1454),
    ("ff2/D", Analysis::Min, 6.8818, 1.7056, 5.1762),
    ("ff2/D", Analysis::Max, 7.6604, 0.7657, -6.8948),
    ("tap", Analysis::Min, 3.7742, 0.0, 3.7742),
    ("tap", Analysis::Max, 3.7742, 0.0, -3.7742),
];

/// OpenSTA 3.1.0 `lumped_cap` minus the effective-capacitance model, in ps.
const CEFF_AGAINST_LUMPED: [Recorded; 8] = [
    ("dout", Analysis::Min, -6.3161, 0.0, -6.3161),
    ("dout", Analysis::Max, -6.3161, 0.0, 6.3161),
    ("ff1/D", Analysis::Min, 0.0, -2.5505, 2.5505),
    ("ff1/D", Analysis::Max, 0.0, -2.5505, -2.5505),
    ("ff2/D", Analysis::Min, -11.0161, -6.1333, -4.8828),
    ("ff2/D", Analysis::Max, -10.2807, -5.8013, 4.4793),
    ("tap", Analysis::Min, -9.9359, 0.0, -9.9359),
    ("tap", Analysis::Max, -9.9359, 0.0, 9.9359),
];

/// Signed arrival, incremental delay and slew differences in ps at a pin.
/// The first triple is for `dmp_ceff_elmore`, the second for `lumped_cap`.
/// Shared clock and data pins have the same deltas on each path using them.
fn ceff_pin_deltas(pin: &str, edge: Transition) -> [[f64; 3]; 2] {
    match (pin, edge) {
        ("clk" | "ckbuf/A" | "din" | "ff1/D", Transition::Rise) => [[0.0; 3]; 2],
        ("ckbuf/Z", Transition::Rise) => [[2.4548, 2.4548, -0.8517], [3.6995, 3.6995, -0.8854]],
        ("ff1/CK", Transition::Rise) => [[2.1454, -0.3094, 0.9201], [-2.5505, -6.25, -0.8854]],
        ("ff2/CK", Transition::Rise) => [[1.4598, -0.995, 3.8195], [-6.0505, -9.75, -0.8854]],
        ("ff1/Q", Transition::Rise) => [[5.2578, 3.1124, -1.1687], [1.8141, 4.3646, -1.3581]],
        ("ff1/Q", Transition::Fall) => [[5.2577, 3.1124, -1.1687], [1.8141, 4.3646, -1.3581]],
        ("tap", _) => [[3.7742, -1.4836, 5.7913], [-9.9359, -11.75, -1.3581]],
        ("u1/A", _) => [[4.7255, -0.5322, 2.0528], [-5.9359, -7.75, -1.3581]],
        ("u1/ZN", Transition::Rise) => [[8.205, 3.4795, 0.015], [-2.7807, 3.1552, -0.9965]],
        ("u1/ZN", Transition::Fall) => [[7.4125, 2.6868, 0.0022], [-3.5161, 2.4197, -0.8284]],
        ("ff2/D", Transition::Rise) => [[7.6604, -0.5447, 2.7769], [-10.2807, -7.5, -0.9965]],
        ("ff2/D", Transition::Fall) => [[6.8818, -0.5307, 2.4569], [-11.0161, -7.5, -0.8284]],
        ("ff2/Q", _) => [[2.6057, 1.1459, 0.7639], [-6.3161, -0.2656, -0.1771]],
        ("dout", _) => [[2.6057, 0.0, 0.7639], [-6.3161, 0.0, -0.1771]],
        _ => panic!("no recorded differences for {pin} {edge}"),
    }
}

#[test]
fn the_effective_capacitance_model_differs_from_both_oracle_reports_by_the_recorded_amounts(
) -> R<()> {
    // Reproduce with `cargo test --locked -p chronos-harness --test spef_sta`.
    let (result, native) = rc_pipeline_with(sta::WireModel::EffectiveCapacitance)?;
    assert!(result.annotations.wires.len() >= 3);
    for (index, (calculator, recorded)) in [
        ("dmp_ceff_elmore", &CEFF_RECORDED),
        ("lumped_cap", &CEFF_AGAINST_LUMPED),
    ]
    .into_iter()
    .enumerate()
    {
        let oracle = oracle(calculator)?;
        check_recorded(&native, &oracle, recorded, calculator);
        for ours in &native.paths {
            let theirs = path(&oracle, &ours.endpoint, ours.analysis);
            for (side, ours_pins, their_pins) in [
                ("launch", &ours.points, &theirs.points),
                ("capture", &ours.capture_points, &theirs.capture_points),
            ] {
                let what = format!("{calculator} {} {} {side}", ours.endpoint, ours.analysis);
                assert_eq!(ours_pins.len(), their_pins.len(), "{what}");
                for (point, reference) in ours_pins.iter().zip(their_pins) {
                    assert_eq!(
                        (&point.pin, point.transition, point.fanout),
                        (&reference.pin, reference.transition, reference.fanout),
                        "{what}"
                    );
                    let what = format!("{what} {} {}", point.pin, point.transition);
                    match (point.cap_ff, reference.cap_ff) {
                        (Some(a), Some(b)) => assert!((a - b).abs() <= TOLERANCE.ff, "{what}"),
                        (a, b) => assert_eq!(a, b, "{what}"),
                    }
                    let [arrival, delay, slew] =
                        ceff_pin_deltas(&point.pin, point.transition)[index];
                    near(reference.arrival_ps - point.arrival_ps, arrival, &what);
                    near(reference.delay_ps - point.delay_ps, delay, &what);
                    near(
                        reference.slew_ps.unwrap() - point.slew_ps.unwrap(),
                        slew,
                        &what,
                    );
                }
            }
        }
    }

    // A data driver behind annotated resistance is timed differently from
    // the total-load result: ff1/Q falls 4.3646 ps sooner.
    let (_, elmore) = rc_pipeline()?;
    let fall = |report: &TimingReport| {
        points(path(report, "ff2/D", Analysis::Max), "ff1/Q")
            .find(|point| point.transition == Transition::Fall)
            .unwrap()
            .delay_ps
    };
    near(fall(&elmore) - fall(&native), 4.3646, "ff1/Q");
    Ok(())
}

#[test]
fn rc_pipeline_under_the_fitted_effective_capacitance_model_matches_its_hand_derivation() -> R<()> {
    rc_pipeline_netlist(
        sta::WireModel::EffectiveCapacitanceRamp,
        |netlist, result, report| -> R<()> {
            report.validate()?;
            assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");

            // The loads are the totals and the wires the Elmore delays, as
            // under the step source: the fit changes what the tables of a
            // driver are read at, nothing else.
            let mut met = std::collections::BTreeSet::new();
            for path in &report.paths {
                for (pin, load) in LOADS {
                    for point in points(path, pin) {
                        let cap = point.cap_ff.expect("a driver states its load");
                        assert!((cap - load).abs() <= TOLERANCE.ff, "{pin}: {cap} fF");
                        met.insert(pin);
                    }
                }
                for (pin, delay) in WIRE_DELAYS {
                    for point in points(path, pin) {
                        near(point.delay_ps, delay, pin);
                        met.insert(pin);
                    }
                }
                for points in [&path.points, &path.capture_points] {
                    for pair in points.windows(2) {
                        let (driver, receiver) = (&pair[0], &pair[1]);
                        if receiver.cap_ff.is_none() {
                            assert_eq!(receiver.slew_ps, driver.slew_ps, "{}", receiver.pin);
                        }
                    }
                }
            }
            assert_eq!(met.len(), LOADS.len() + WIRE_DELAYS.len(), "{met:?}");

            // Every driver behind an annotated net, on every edge a path
            // times it on, is read at the fitted loads: its delay and slew
            // are the tables at them, and the fit converged to a ramp.
            let mut driven = Vec::new();
            for path in &report.paths {
                for (pin, edge, delay, slew, _, _, _) in FITTED {
                    for point in points(path, pin) {
                        if point.transition == edge {
                            near(point.delay_ps, delay, pin);
                            near(point.slew_ps.unwrap(), slew, pin);
                            if !driven.contains(&(pin, edge)) {
                                driven.push((pin, edge));
                            }
                        }
                    }
                }
            }
            assert_eq!(driven.len(), FITTED.len(), "{driven:?}");

            // The clock buffer switches between the step source and the
            // whole net as a lump, nearer the table at the total: the
            // driver's own transition lets it see more of the net than a
            // step does, and less than a lump.
            let setup = path(report, "ff2/D", Analysis::Max);
            let buffer = points(setup, "ckbuf/Z").next().unwrap();
            assert!(
                buffer.delay_ps > 20.8005 && buffer.delay_ps < 24.5,
                "{}",
                buffer.delay_ps
            );
            for (pin, transition, arrival) in [
                ("clk", Transition::Rise, 0.0),
                ("ckbuf/Z", Transition::Rise, 23.4304),
                ("ff1/CK", Transition::Rise, 29.6804),
                ("ff1/Q", Transition::Fall, 61.3289),
                ("u1/A", Transition::Fall, 69.0789),
                ("u1/ZN", Transition::Rise, 100.2481),
                ("ff2/D", Transition::Rise, 107.7481),
            ] {
                let point = setup.points.iter().find(|point| point.pin == pin);
                let point = point.unwrap_or_else(|| panic!("no point {pin}"));
                assert_eq!(point.transition, transition, "{pin}");
                near(point.arrival_ps, arrival, pin);
            }
            let captured = setup.capture_points.last().ok_or("a capture network")?;
            assert_eq!(captured.pin, "ff2/CK");
            near(captured.arrival_ps, 80.0 + 33.1804, "the capture edge");

            // Arrival, required time and slack of every endpoint.
            for (endpoint, analysis, arrival, required, slack) in [
                ("dout", Analysis::Max, 71.0689, 75.0, 3.9311),
                ("dout", Analysis::Min, 68.0689, -2.0, 70.0689),
                ("tap", Analysis::Max, 76.0789, 75.0, -1.0789),
                ("tap", Analysis::Min, 73.0789, -2.0, 75.0789),
                ("ff1/D", Analysis::Max, 40.0, 96.6804, 56.6804),
                ("ff1/D", Analysis::Min, 40.0, 34.6804, 5.3196),
                ("ff2/D", Analysis::Max, 107.7481, 100.8205, -6.9276),
                ("ff2/D", Analysis::Min, 103.0663, 37.0101, 66.0563),
            ] {
                let path = path(report, endpoint, analysis);
                near(path.arrival_ps, arrival, endpoint);
                near(path.required_ps, required, endpoint);
                near(path.slack_ps, slack, endpoint);
            }
            near(report.worst_negative_slack_ps, -6.9276, "WNS");
            near(report.total_negative_slack_ps, -8.0065, "TNS");

            // A back-annotation states the delay the forward sweep gave, on
            // both edges of the inverter, which fits a source per edge.
            for (instance, from, to, pin, edge, endpoint) in [
                ("ckbuf", "A", "Z", "ckbuf/Z", Transition::Rise, "dout"),
                ("ff1", "CK", "Q", "ff1/Q", Transition::Rise, "tap"),
                ("ff1", "CK", "Q", "ff1/Q", Transition::Fall, "tap"),
                ("u1", "A", "ZN", "u1/ZN", Transition::Rise, "ff2/D"),
                ("u1", "A", "ZN", "u1/ZN", Transition::Fall, "ff2/D"),
                ("ff2", "CK", "Q", "ff2/Q", Transition::Rise, "dout"),
            ] {
                let analysis = if matches!(
                    (pin, edge),
                    ("ff1/Q", Transition::Fall) | ("u1/ZN", Transition::Fall)
                ) {
                    Analysis::Min
                } else {
                    Analysis::Max
                };
                let path = path(report, endpoint, analysis);
                let point = points(path, pin)
                    .find(|point| point.transition == edge)
                    .unwrap_or_else(|| panic!("no {edge} at {pin}"));
                let stated = annotated(netlist, result, instance, from, to, edge, analysis);
                assert!(
                    (stated - point.delay_ps).abs() <= 1e-9,
                    "{instance}: {stated} annotated, {} propagated",
                    point.delay_ps
                );
            }
            Ok(())
        },
    )??;
    Ok(())
}

/// OpenSTA 3.1.0 `dmp_ceff_elmore` minus the effective-capacitance model
/// with the fitted ramp, in ps.
const FITTED_RECORDED: [Recorded; 8] = [
    ("dout", Analysis::Min, -0.1221, 0.0, -0.1221),
    ("dout", Analysis::Max, -0.1221, 0.0, 0.1221),
    ("ff1/D", Analysis::Min, 0.0, -0.4845, 0.4845),
    ("ff1/D", Analysis::Max, 0.0, -0.4845, -0.4845),
    ("ff2/D", Analysis::Min, -1.1534, -1.0552, -0.0982),
    ("ff2/D", Analysis::Max, -0.962, -1.7935, -0.8315),
    ("tap", Analysis::Min, -1.8438, 0.0, -1.8438),
    ("tap", Analysis::Max, -1.8438, 0.0, 1.8438),
];

/// OpenSTA 3.1.0 `lumped_cap` minus the same model, in ps.
const FITTED_AGAINST_LUMPED: [Recorded; 8] = [
    ("dout", Analysis::Min, -9.0439, 0.0, -9.0439),
    ("dout", Analysis::Max, -9.0439, 0.0, 9.0439),
    ("ff1/D", Analysis::Min, 0.0, -5.1804, 5.1804),
    ("ff1/D", Analysis::Max, 0.0, -5.1804, -5.1804),
    ("ff2/D", Analysis::Min, -19.0513, -8.8941, -10.1572),
    ("ff2/D", Analysis::Max, -18.9031, -8.3605, 10.5426),
    ("tap", Analysis::Min, -15.5539, 0.0, -15.5539),
    ("tap", Analysis::Max, -15.5539, 0.0, 15.5539),
];

#[test]
fn the_fitted_effective_capacitance_model_differs_from_both_oracle_reports_by_the_recorded_amounts(
) -> R<()> {
    // Reproduce with `cargo test --locked -p chronos-harness --test spef_sta`.
    let (_, native) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRamp)?;
    for (calculator, recorded) in [
        ("dmp_ceff_elmore", &FITTED_RECORDED),
        ("lumped_cap", &FITTED_AGAINST_LUMPED),
    ] {
        let oracle = oracle(calculator)?;
        check_recorded(&native, &oracle, recorded, calculator);
        // The same pins, on the same edges, with the same loads and fanouts.
        for ours in &native.paths {
            let theirs = path(&oracle, &ours.endpoint, ours.analysis);
            for (side, ours_pins, their_pins) in [
                ("launch", &ours.points, &theirs.points),
                ("capture", &ours.capture_points, &theirs.capture_points),
            ] {
                let what = format!("{calculator} {} {} {side}", ours.endpoint, ours.analysis);
                assert_eq!(ours_pins.len(), their_pins.len(), "{what}");
                for (point, reference) in ours_pins.iter().zip(their_pins) {
                    assert_eq!(
                        (&point.pin, point.transition, point.fanout),
                        (&reference.pin, reference.transition, reference.fanout),
                        "{what}"
                    );
                    if let (Some(a), Some(b)) = (point.cap_ff, reference.cap_ff) {
                        assert!((a - b).abs() <= TOLERANCE.ff, "{what}");
                    }
                }
            }
        }
    }

    // The driver of the clock is within a quarter of a ps of the oracle in
    // delay, where the step source was 2.4548 ps early, and within 1.2 ps
    // in slew, where it was 0.85 ps low. So the arrival at the latest data
    // path ends is within 1 ps, where it was 7.66 ps early.
    let oracle = oracle("dmp_ceff_elmore")?;
    let at = |report: &TimingReport, pin: &str| -> (f64, f64) {
        let point = report
            .paths
            .iter()
            .flat_map(|path| points(path, pin))
            .next()
            .ok_or_else(|| format!("no point {pin}"))
            .unwrap();
        (point.delay_ps, point.slew_ps.unwrap())
    };
    let (ours, theirs) = (at(&native, "ckbuf/Z"), at(&oracle, "ckbuf/Z"));
    assert!(
        (ours.0 - theirs.0).abs() < 0.25,
        "{ours:?} against {theirs:?}"
    );
    assert!(
        (ours.1 - theirs.1).abs() < 1.2,
        "{ours:?} against {theirs:?}"
    );
    let (ours, theirs) = (at(&native, "ff2/D"), at(&oracle, "ff2/D"));
    assert!(
        (ours.0 - theirs.0).abs() < 1.0,
        "{ours:?} against {theirs:?}"
    );
    Ok(())
}

/// OpenSTA 3.1.0 `dmp_ceff_elmore` minus the fitted model whose wire is
/// timed by the ramp model, in ps.
const WIRED_RECORDED: [Recorded; 8] = [
    ("dout", Analysis::Min, -0.2087, 0.0, -0.2087),
    ("dout", Analysis::Max, -0.2087, 0.0, 0.2087),
    ("ff1/D", Analysis::Min, 0.0, -0.2442, 0.2442),
    ("ff1/D", Analysis::Max, 0.0, -0.2442, -0.2442),
    ("ff2/D", Analysis::Min, -1.1987, -0.6741, -0.5246),
    ("ff2/D", Analysis::Max, -1.1616, -0.8792, 0.2824),
    ("tap", Analysis::Min, -1.2058, 0.0, -1.2058),
    ("tap", Analysis::Max, -1.2058, 0.0, 1.2058),
];

/// OpenSTA 3.1.0 `lumped_cap` minus the same model, in ps.
const WIRED_AGAINST_LUMPED: [Recorded; 8] = [
    ("dout", Analysis::Min, -9.1305, 0.0, -9.1305),
    ("dout", Analysis::Max, -9.1305, 0.0, 9.1305),
    ("ff1/D", Analysis::Min, 0.0, -4.9401, 4.9401),
    ("ff1/D", Analysis::Max, 0.0, -4.9401, -4.9401),
    ("ff2/D", Analysis::Min, -19.0966, -8.5130, -10.5836),
    ("ff2/D", Analysis::Max, -19.1027, -7.4462, 11.6565),
    ("tap", Analysis::Min, -14.9159, 0.0, -14.9159),
    ("tap", Analysis::Max, -14.9159, 0.0, 14.9159),
];

/// The cell delay and the slew at the output of `ff2/Q` under the same
/// model, in ps: `dout` has no SPEF block, so the flop reads its tables at
/// the lumped 12 fF, at the 21.0124 ps its clock pin has.
const WIRED_LUMPED: [(&str, Transition, f64, f64); 2] = [
    ("ff2/Q", Transition::Rise, 38.5037, 20.2025),
    ("ff2/Q", Transition::Fall, 35.5037, 20.2025),
];

/// The wire delay the back-annotation states from the driver of the net
/// bit to the pin `load`, for `edge` under `analysis`.
#[track_caller]
fn annotated_wire(
    netlist: &Netlist<'_>,
    result: &TimingResult,
    load: &str,
    edge: Transition,
    analysis: Analysis,
) -> f64 {
    let wire = result
        .annotations
        .wires
        .iter()
        .find(|wire| netlist.report_name(wire.load) == load)
        .unwrap_or_else(|| panic!("no annotated wire to {load}"));
    let delays = match edge {
        Transition::Rise => wire.rise,
        Transition::Fall => wire.fall,
    };
    match analysis {
        Analysis::Min => delays.min,
        Analysis::Max => delays.max,
    }
    .unwrap_or_else(|| panic!("no {edge} wire delay to {load} under {analysis}"))
}

#[test]
fn rc_pipeline_under_the_fitted_model_with_ramp_wires_matches_its_hand_derivation() -> R<()> {
    rc_pipeline_netlist(
        sta::WireModel::EffectiveCapacitanceRampWire,
        |netlist, result, report| -> R<()> {
            report.validate()?;
            assert_eq!(result.paths.len(), 8, "one path per endpoint and analysis");

            // The loads are the totals, as under every model that reads a
            // driver at an effective capacitance: the model moves no
            // capacitance. The wires, wherever a path meets them on the edge
            // it times, and the drivers at their fitted loads.
            let mut met = Vec::new();
            let mut driven = Vec::new();
            for path in &report.paths {
                for (pin, load) in LOADS {
                    for point in points(path, pin) {
                        let cap = point.cap_ff.expect("a driver states its load");
                        assert!((cap - load).abs() <= TOLERANCE.ff, "{pin}: {cap} fF");
                    }
                }
                for (_, edge, load, _, delay, slew) in WIRED_WIRES {
                    for point in points(path, load).filter(|point| point.transition == edge) {
                        near(point.delay_ps, delay, load);
                        near(point.slew_ps.unwrap(), slew, load);
                        if !met.contains(&(load, edge)) {
                            met.push((load, edge));
                        }
                    }
                }
                for (pin, edge, delay, slew, _, _, _) in WIRED {
                    for point in points(path, pin).filter(|point| point.transition == edge) {
                        near(point.delay_ps, delay, pin);
                        near(point.slew_ps.unwrap(), slew, pin);
                        if !driven.contains(&(pin, edge)) {
                            driven.push((pin, edge));
                        }
                    }
                }
                for (pin, edge, delay, slew) in WIRED_LUMPED {
                    for point in points(path, pin).filter(|point| point.transition == edge) {
                        near(point.delay_ps, delay, pin);
                        near(point.slew_ps.unwrap(), slew, pin);
                    }
                }
            }
            // Every driver edge of `WIRED` is on a path, and so are eight
            // of the ten wire ends of `WIRED_WIRES`: the falling edges of
            // the clock net, which no path times, are the other two.
            assert_eq!(driven.len(), WIRED.len(), "{driven:?}");
            assert_eq!(met.len(), 8, "{met:?}");

            // The path that fails setup at ff2/D: the clock buffer switches
            // at its fitted delay and the wire to ff1/CK hands its slew on,
            // slowed by the wire.
            let setup = path(report, "ff2/D", Analysis::Max);
            for (pin, transition, arrival) in [
                ("clk", Transition::Rise, 0.0),
                ("ckbuf/Z", Transition::Rise, 23.4304),
                ("ff1/CK", Transition::Rise, 29.4401),
                ("ff1/Q", Transition::Fall, 61.4471),
                ("u1/A", Transition::Fall, 68.8173),
                ("u1/ZN", Transition::Rise, 100.7098),
                ("ff2/D", Transition::Rise, 107.9477),
            ] {
                let point = setup.points.iter().find(|point| point.pin == pin);
                let point = point.unwrap_or_else(|| panic!("no point {pin}"));
                assert_eq!(point.transition, transition, "{pin}");
                near(point.arrival_ps, arrival, pin);
            }
            let captured = setup.capture_points.last().ok_or("a capture network")?;
            assert_eq!(captured.pin, "ff2/CK");
            near(captured.arrival_ps, 80.0 + 32.6518, "the capture edge");

            // Arrival, required time and slack of every endpoint.
            for (endpoint, analysis, arrival, required, slack) in [
                ("dout", Analysis::Max, 71.1555, 75.0, 3.8445),
                ("dout", Analysis::Min, 68.1555, -2.0, 70.1555),
                ("tap", Analysis::Max, 75.4409, 75.0, -0.4409),
                ("tap", Analysis::Min, 72.4409, -2.0, 74.4409),
                ("ff1/D", Analysis::Max, 40.0, 96.4401, 56.4401),
                ("ff1/D", Analysis::Min, 40.0, 34.4401, 5.5599),
                ("ff2/D", Analysis::Max, 107.9477, 99.9062, -8.0415),
                ("ff2/D", Analysis::Min, 103.1116, 36.629, 66.4826),
            ] {
                let path = path(report, endpoint, analysis);
                near(path.arrival_ps, arrival, endpoint);
                near(path.required_ps, required, endpoint);
                near(path.slack_ps, slack, endpoint);
            }
            near(report.worst_negative_slack_ps, -8.0415, "WNS");
            near(report.total_negative_slack_ps, -8.4824, "TNS");

            // A back-annotation states the delay the forward sweep gave,
            // for the arcs of the fitted drivers and for the wires behind
            // them alike, on every edge a path was timed on.
            for (instance, from, to, pin, edge, endpoint) in [
                ("ckbuf", "A", "Z", "ckbuf/Z", Transition::Rise, "dout"),
                ("ff1", "CK", "Q", "ff1/Q", Transition::Rise, "tap"),
                ("ff1", "CK", "Q", "ff1/Q", Transition::Fall, "tap"),
                ("u1", "A", "ZN", "u1/ZN", Transition::Rise, "ff2/D"),
                ("u1", "A", "ZN", "u1/ZN", Transition::Fall, "ff2/D"),
                ("ff2", "CK", "Q", "ff2/Q", Transition::Rise, "dout"),
            ] {
                let analysis = if matches!(
                    (pin, edge),
                    ("ff1/Q", Transition::Fall) | ("u1/ZN", Transition::Fall)
                ) {
                    Analysis::Min
                } else {
                    Analysis::Max
                };
                let path = path(report, endpoint, analysis);
                let point = points(path, pin)
                    .find(|point| point.transition == edge)
                    .unwrap_or_else(|| panic!("no {edge} at {pin}"));
                let stated = annotated(netlist, result, instance, from, to, edge, analysis);
                assert!(
                    (stated - point.delay_ps).abs() <= 1e-9,
                    "{instance}: {stated} annotated, {} propagated",
                    point.delay_ps
                );
            }
            for (_, edge, load, _, delay, _) in WIRED_WIRES {
                for analysis in [Analysis::Min, Analysis::Max] {
                    near(
                        annotated_wire(netlist, result, load, edge, analysis),
                        delay,
                        &format!("the wire to {load} {edge} under {analysis}"),
                    );
                }
            }
            Ok(())
        },
    )??;
    Ok(())
}

#[test]
fn the_fitted_model_with_ramp_wires_differs_from_both_oracle_reports_by_the_recorded_amounts(
) -> R<()> {
    // Reproduce with `cargo test --locked -p chronos-harness --test spef_sta`.
    let (_, native) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRampWire)?;
    for (calculator, recorded) in [
        ("dmp_ceff_elmore", &WIRED_RECORDED),
        ("lumped_cap", &WIRED_AGAINST_LUMPED),
    ] {
        let oracle = oracle(calculator)?;
        check_recorded(&native, &oracle, recorded, calculator);
        // The same pins, on the same edges, with the same loads and fanouts.
        for ours in &native.paths {
            let theirs = path(&oracle, &ours.endpoint, ours.analysis);
            for (side, ours_pins, their_pins) in [
                ("launch", &ours.points, &theirs.points),
                ("capture", &ours.capture_points, &theirs.capture_points),
            ] {
                let what = format!("{calculator} {} {} {side}", ours.endpoint, ours.analysis);
                assert_eq!(ours_pins.len(), their_pins.len(), "{what}");
                for (point, reference) in ours_pins.iter().zip(their_pins) {
                    assert_eq!(
                        (&point.pin, point.transition, point.fanout),
                        (&reference.pin, reference.transition, reference.fanout),
                        "{what}"
                    );
                    if let (Some(ours), Some(theirs)) = (point.cap_ff, reference.cap_ff) {
                        assert!((ours - theirs).abs() <= TOLERANCE.ff, "{what}");
                    }
                }
            }
        }
    }

    // The clock buffer is the fitted driver, within a quarter of a ps of the
    // oracle in delay and 1.2 ps in slew, as under the fitted model without
    // the ramp wire; and its wire to ff2/CK is within 0.6 ps of the oracle's,
    // where the Elmore delay was 1.0 ps away.
    let oracle = oracle("dmp_ceff_elmore")?;
    let at = |report: &TimingReport, pin: &str| -> (f64, f64) {
        let point = report
            .paths
            .iter()
            .flat_map(|path| points(path, pin))
            .next()
            .ok_or_else(|| format!("no point {pin}"))
            .unwrap();
        (point.delay_ps, point.slew_ps.unwrap())
    };
    let (ours, theirs) = (at(&native, "ckbuf/Z"), at(&oracle, "ckbuf/Z"));
    assert!(
        (ours.0 - theirs.0).abs() < 0.25,
        "{ours:?} against {theirs:?}"
    );
    assert!(
        (ours.1 - theirs.1).abs() < 1.2,
        "{ours:?} against {theirs:?}"
    );
    for (load, _) in [("ff1/CK", ()), ("ff2/CK", ())] {
        let ours = at(&native, load).0;
        let theirs = at(&oracle, load).0;
        assert!(
            (ours - theirs).abs() < 0.6,
            "{load}: {ours} against {theirs}"
        );
    }
    // The receivers see the oracle's slews nearer than the fitted model
    // without the ramp wire, which handed the drivers' slews on unchanged:
    // no receiver is more than 2.21 ps from the oracle, where the slews
    // passed on were up to 5.25 ps away.
    let (_, fitted) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRamp)?;
    for (_, edge, load, ..) in WIRED_WIRES {
        let Some(theirs) = oracle
            .paths
            .iter()
            .flat_map(|path| points(path, load))
            .find(|point| point.transition == edge)
        else {
            continue;
        };
        let slew = |report: &TimingReport| {
            report
                .paths
                .iter()
                .flat_map(|path| points(path, load))
                .find(|point| point.transition == edge)
                .map(|point| point.slew_ps.unwrap())
        };
        let (Some(ours), Some(before)) = (slew(&native), slew(&fitted)) else {
            continue;
        };
        assert!(
            (ours - theirs.slew_ps.unwrap()).abs() <= (before - theirs.slew_ps.unwrap()).abs(),
            "{load} {edge}: {ours} against {}, was {before}",
            theirs.slew_ps.unwrap()
        );
    }
    Ok(())
}

/// The widest arrival difference from the default calculator of the oracle
/// over the endpoints of `rc_pipeline`, under each wire model.
#[test]
fn the_widest_arrival_difference_of_every_wire_model_is_the_recorded_one() -> R<()> {
    // Reproduce with `cargo test --locked -p chronos-harness --test spef_sta`.
    let oracle = oracle("dmp_ceff_elmore")?;
    let (_, elmore) = rc_pipeline()?;
    let (_, step) = rc_pipeline_with(sta::WireModel::TwoMoment)?;
    let (_, ramp) = rc_pipeline_with(sta::WireModel::TwoMomentRamp)?;
    let (_, ceff) = rc_pipeline_with(sta::WireModel::EffectiveCapacitance)?;
    let (_, fitted) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRamp)?;
    let (_, wired) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRampWire)?;
    for (native, recorded, widest, what) in [
        (&elmore, &RECORDED, 4.2899, "Elmore"),
        (&step, &TWO_MOMENT_RECORDED, 1.1927, "the step model"),
        (&ramp, &RAMP_RECORDED, 3.6672, "the ramp model"),
        (
            &ceff,
            &CEFF_RECORDED,
            7.6604,
            "the effective capacitance behind a step",
        ),
        (
            &fitted,
            &FITTED_RECORDED,
            1.8438,
            "the effective capacitance behind the fitted ramp",
        ),
        (
            &wired,
            &WIRED_RECORDED,
            1.2058,
            "the fitted ramp behind the ramp-driven wire",
        ),
    ] {
        near(
            check_recorded(native, &oracle, recorded, what),
            widest,
            what,
        );
    }
    // The fitted driver improves on the step source, and is the nearest of
    // the two effective-capacitance models at every endpoint.
    for ours in &fitted.paths {
        let theirs = path(&oracle, &ours.endpoint, ours.analysis);
        let before = path(&ceff, &ours.endpoint, ours.analysis).arrival_ps;
        let now = ours.arrival_ps;
        assert!(
            (now - theirs.arrival_ps).abs() <= (before - theirs.arrival_ps).abs(),
            "{} {}: {now} against {}, was {before}",
            ours.endpoint,
            ours.analysis,
            theirs.arrival_ps
        );
    }
    Ok(())
}

/// What ngspice-47 measured at the root of each fitted source of
/// `rc_pipeline`, driven into the tree of its net as the deck of
/// [`fitted_deck`] states it: the time of the 50 % crossing and the 20–80 %
/// transition there, in ps, for the drivers of [`FITTED`] in their order.
/// The model's delay at the driver is within 0.07 % of the crossing and its
/// slew within 0.58 % of the transition: the pi model stands for the tree
/// at its root.
const SIMULATED_ROOTS: [(f64, f64); 5] = [
    (23.4428, 19.0307),
    (34.6702, 20.3143),
    (31.6702, 20.3143),
    (31.1705, 17.4393),
    (23.4881, 18.2915),
];

/// The widest relative error the test allows between the delay and the slew
/// the fitted model states at a driver and what ngspice measures at the root
/// of the same source in the real tree, which the pi model approximates.
const ROOT_DELAY_ERROR: f64 = 0.002;
const ROOT_SLEW_ERROR: f64 = 0.01;

#[test]
fn ngspice_measures_the_fitted_sources_at_the_roots_of_their_trees() -> R<()> {
    // Reproduce with `cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture`.
    let Some((ngspice, version)) = ngspice() else {
        eprintln!(
            "skipping: ngspice is not on PATH, so the fitted sources of rc_pipeline were not simulated"
        );
        return Ok(());
    };
    eprintln!("simulating with {version}");
    let (_, native) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRamp)?;
    let scratch = Scratch::new()?;
    let spef = spef::parse(&std::fs::read_to_string(
        RC_PIPELINE.spef().ok_or("the fixture has parasitics")?,
    )?)?;
    let library = design::library()?;
    let nets = [("ckbuf/Z", "ck"), ("ff1/Q", "tap"), ("u1/ZN", "n1")];
    design::with_design(
        &RC_PIPELINE,
        &library,
        RC_PIPELINE.sdc(),
        |netlist, constraints| {
            for (index, (pin, edge, _, _, _, _, fitted)) in FITTED.into_iter().enumerate() {
                let net = nets
                    .iter()
                    .find(|&&(driver, _)| driver == pin)
                    .ok_or_else(|| format!("no annotated net is driven by {pin}"))?
                    .1;
                let block = spef
                    .nets
                    .iter()
                    .find(|block| block.name == net)
                    .ok_or_else(|| format!("the SPEF file has no net {net}"))?;
                let deck = fitted_deck(block, netlist, &constraints, fitted, &[]);
                let text = scratch.run(&ngspice, &format!("fitted{index}.cir"), &deck)?;
                let simulated_delay = measurement(&text, "t_root")?;
                let simulated_slew = measurement(&text, "s_root")?;
                let (recorded_delay, recorded_slew) = SIMULATED_ROOTS[index];
                for (measured, recorded, what) in [
                    (simulated_delay, recorded_delay, "the crossing"),
                    (simulated_slew, recorded_slew, "the transition"),
                ] {
                    assert!(
                        (measured / recorded - 1.0).abs() < 0.02,
                        "{pin}: simulated {what} {measured}, recorded {recorded}"
                    );
                }
                // The analysis states at the driver what the tables give at
                // the fitted loads, and the fitted source reproduces in the
                // real tree, within the error the pi model makes.
                let stated = native
                    .paths
                    .iter()
                    .flat_map(|path| points(path, pin))
                    .find(|point| point.transition == edge)
                    .ok_or_else(|| format!("no {edge} at {pin}"))?;
                let delay = stated.delay_ps;
                let slew = stated.slew_ps.ok_or("missing driver slew")?;
                let delay_error = delay / simulated_delay - 1.0;
                let slew_error = slew / simulated_slew - 1.0;
                eprintln!(
                    "{net} driven as {pin} {edge}: source {fitted:?}; crossing {delay:.4} against \
                     {simulated_delay:.4} ps ({:+.2} %); transition {slew:.4} against \
                     {simulated_slew:.4} ps ({:+.2} %)",
                    100.0 * delay_error,
                    100.0 * slew_error
                );
                assert!(
                    delay_error.abs() <= ROOT_DELAY_ERROR,
                    "{pin}: crossing error {delay_error:+.4}"
                );
                assert!(
                    slew_error.abs() <= ROOT_SLEW_ERROR,
                    "{pin}: transition error {slew_error:+.4}"
                );
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// The slew at the driver of the wire to `load` on the edge `edge`, and the
/// delay and the slew at the load, as `report` states them on a path that
/// times that edge there.
fn wire_timed(report: &TimingReport, load: &str, edge: Transition) -> Option<(f64, f64, f64)> {
    report
        .paths
        .iter()
        .flat_map(|path| [&path.points, &path.capture_points])
        .flat_map(|points| points.windows(2))
        .find(|pair| pair[1].pin == load && pair[1].transition == edge)
        .map(|pair| {
            (
                pair[0].slew_ps.unwrap(),
                pair[1].delay_ps,
                pair[1].slew_ps.unwrap(),
            )
        })
}

/// What ngspice-47 measured at each receiver of an annotated net of
/// `rc_pipeline` behind the fitted source of its driver, as the deck of
/// [`fitted_deck`] states it with the source of [`WIRED`]: the driver and its
/// edge, the receiver, the delay from the 50 % crossing at the root to that
/// at the receiver, and the 20–80 % transition there, in ps. The clock
/// buffer drives both edges with the same source, so its rising source
/// stands for its falling edge too; the two edges of `ff1/Q` differ in the
/// start of their source alone, which moves the whole response and neither
/// the delay nor the transition.
const WIRED_SIMULATED: [(&str, Transition, &str, f64, f64); 8] = [
    ("ckbuf/Z", Transition::Rise, "ff1/CK", 5.807, 22.5564),
    ("ckbuf/Z", Transition::Rise, "ff2/CK", 9.0125, 24.5673),
    ("ff1/Q", Transition::Rise, "u1/A", 7.0331, 25.2243),
    ("ff1/Q", Transition::Rise, "tap", 10.7485, 27.701),
    ("ff1/Q", Transition::Fall, "u1/A", 7.0331, 25.2243),
    ("ff1/Q", Transition::Fall, "tap", 10.7485, 27.701),
    ("u1/ZN", Transition::Rise, "ff2/D", 7.0719, 21.5864),
    ("u1/ZN", Transition::Fall, "ff2/D", 7.1347, 21.2129),
];

/// The widest relative error the test allows between the wire of the fitted
/// model with ramp wires and the simulated response to the fitted source, at
/// every receiver of `rc_pipeline`. With ngspice-47 the delay is 1.8 to
/// 4.8 % high and the slew 6.8 to 16.1 % low: the root of a fitted source
/// is not a linear edge, and its tail, which the far capacitance of the pi
/// gives it, stretches the transition at every load beyond what a linear
/// edge of the stated slew produces.
const WIRED_DELAY_ERROR: f64 = 0.05;
const WIRED_SLEW_ERROR: f64 = 0.17;

#[test]
fn ngspice_agrees_with_the_fitted_model_with_ramp_wires_on_the_wires_of_rc_pipeline() -> R<()> {
    // Reproduce with `cargo test -p chronos-harness --test spef_sta ngspice -- --nocapture`.
    let Some((ngspice, version)) = ngspice() else {
        eprintln!(
            "skipping: ngspice is not on PATH, so the wires of rc_pipeline were not simulated behind their fitted sources"
        );
        return Ok(());
    };
    eprintln!("simulating with {version}");
    let (_, native) = rc_pipeline_with(sta::WireModel::EffectiveCapacitanceRampWire)?;
    let scratch = Scratch::new()?;
    let spef = spef::parse(&std::fs::read_to_string(
        RC_PIPELINE.spef().ok_or("the fixture has parasitics")?,
    )?)?;
    let library = design::library()?;
    let nets = [("ckbuf/Z", "ck"), ("ff1/Q", "tap"), ("u1/ZN", "n1")];
    let receivers = |net: &str| -> Vec<&'static str> {
        match net {
            "ck" => vec!["ff1/CK", "ff2/CK"],
            "tap" => vec!["u1/A", "tap"],
            _ => vec!["ff2/D"],
        }
    };
    design::with_design(
        &RC_PIPELINE,
        &library,
        RC_PIPELINE.sdc(),
        |netlist, constraints| {
            for (index, (pin, edge, _, _, _, _, fitted)) in WIRED.into_iter().enumerate() {
                let net = nets
                    .iter()
                    .find(|&&(driver, _)| driver == pin)
                    .ok_or_else(|| format!("no annotated net is driven by {pin}"))?
                    .1;
                let block = spef
                    .nets
                    .iter()
                    .find(|block| block.name == net)
                    .ok_or_else(|| format!("the SPEF file has no net {net}"))?;
                let loads = receivers(net);
                let deck = fitted_deck(block, netlist, &constraints, fitted, &loads);
                let text = scratch.run(&ngspice, &format!("wired{index}.cir"), &deck)?;
                for load in &loads {
                    let (driver, delay, slew) =
                        wire_timed(&native, load, edge).ok_or("no timed wire")?;
                    let simulated_delay = measurement(&text, &format!("d_{}", node(load)))?;
                    let simulated_slew = measurement(&text, &format!("s_{}", node(load)))?;
                    let (_, _, _, recorded_delay, recorded_slew) = *WIRED_SIMULATED
                        .iter()
                        .find(|&&(at, on, receiver, ..)| {
                            at == pin && on == edge && receiver == *load
                        })
                        .ok_or("a recorded receiver")?;
                    let delay_error = delay / simulated_delay - 1.0;
                    let slew_error = slew / simulated_slew - 1.0;
                    eprintln!(
                        "{net} driven as {pin} {edge:?}: driver slew {driver:.4} ps; to {load}: \
                         delay {delay:.4} against {simulated_delay:.4} ps ({:+.2} %); \
                         slew {slew:.4} against {simulated_slew:.4} ps ({:+.2} %)",
                        100.0 * delay_error,
                        100.0 * slew_error
                    );
                    for (measured, recorded, what) in [
                        (simulated_delay, recorded_delay, "the delay"),
                        (simulated_slew, recorded_slew, "the slew"),
                    ] {
                        assert!(
                            (measured / recorded - 1.0).abs() < 0.02,
                            "{pin} {edge:?} to {load}: simulated {what} {measured}, recorded {recorded}"
                        );
                    }
                    assert!(
                        delay_error.abs() <= WIRED_DELAY_ERROR,
                        "{pin} {edge:?} to {load}: delay error {delay_error:+.4}"
                    );
                    assert!(
                        slew_error.abs() <= WIRED_SLEW_ERROR,
                        "{pin} {edge:?} to {load}: slew error {slew_error:+.4}"
                    );
                }
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// The largest difference between a wire model of `chronos::sta` and each
/// captured report of OpenSTA 3.1.0 over the eight paths of `rc_pipeline`:
/// the arrival at the endpoint, the slew at any pin of the path, launch and
/// capture alike, and the slack, in ps. The first triple is against
/// `dmp_ceff_elmore`, its default calculator, the second against
/// `lumped_cap`.
const LARGEST: [(sta::WireModel, [f64; 3], [f64; 3]); 6] = [
    (
        sta::WireModel::Elmore,
        [4.2899, 7.1494, 4.2899],
        [21.5, 0.0, 18.0],
    ),
    (
        sta::WireModel::TwoMoment,
        [1.1927, 1.9206, 0.8178],
        [17.0587, 5.2288, 13.5472],
    ),
    (
        sta::WireModel::TwoMomentRamp,
        [3.6672, 3.6318, 3.4713],
        [21.6083, 3.5176, 17.1814],
    ),
    (
        sta::WireModel::EffectiveCapacitance,
        [7.6604, 5.7913, 6.8948],
        [11.0161, 1.3581, 9.9359],
    ),
    (
        sta::WireModel::EffectiveCapacitanceRamp,
        [1.8438, 5.2539, 1.8438],
        [19.0513, 2.1367, 15.5539],
    ),
    (
        sta::WireModel::EffectiveCapacitanceRampWire,
        [1.2058, 2.2025, 1.2058],
        [19.1027, 4.9469, 14.9159],
    ),
];

/// The largest absolute difference of arrival, slew and slack between the
/// paths of `native` and those of `oracle`, in ps.
fn largest(native: &TimingReport, oracle: &TimingReport) -> [f64; 3] {
    let mut widest = [0.0_f64; 3];
    for ours in &native.paths {
        let (ours_pin, ours_edge) = (&ours.endpoint, ours.analysis);
        let theirs = path(oracle, &ours.endpoint, ours.analysis);
        widest[0] = widest[0].max((ours.arrival_ps - theirs.arrival_ps).abs());
        widest[2] = widest[2].max((ours.slack_ps - theirs.slack_ps).abs());
        for (ours, theirs) in [
            (&ours.points, &theirs.points),
            (&ours.capture_points, &theirs.capture_points),
        ] {
            assert_eq!(ours.len(), theirs.len(), "{} {}", ours_pin, ours_edge);
            for (ours, theirs) in ours.iter().zip(theirs) {
                if let (Some(ours), Some(theirs)) = (ours.slew_ps, theirs.slew_ps) {
                    widest[1] = widest[1].max((ours - theirs).abs());
                }
            }
        }
    }
    widest
}

#[test]
fn the_largest_differences_of_every_wire_model_from_both_oracle_reports_are_the_recorded_ones(
) -> R<()> {
    // Reproduce with `cargo test --locked -p chronos-harness --test spef_sta`.
    for (index, calculator) in ["dmp_ceff_elmore", "lumped_cap"].into_iter().enumerate() {
        let oracle = oracle(calculator)?;
        for (wire_model, against_default, against_lumped) in LARGEST {
            let (_, native) = rc_pipeline_with(wire_model)?;
            let recorded = if index == 0 {
                against_default
            } else {
                against_lumped
            };
            let widest = largest(&native, &oracle);
            for (what, measured, recorded) in [
                ("the arrival", widest[0], recorded[0]),
                ("the slew", widest[1], recorded[1]),
                ("the slack", widest[2], recorded[2]),
            ] {
                near(
                    measured,
                    recorded,
                    &format!("{wire_model:?} against {calculator}: {what}"),
                );
            }
        }
    }
    Ok(())
}
