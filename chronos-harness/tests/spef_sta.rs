//! Extracted parasitics through `chronos::sta`, on the fixtures.
//!
//! `rc_pipeline` is analyzed with its SPEF file and checked against the
//! loads, wire delays, arrivals and slacks its `README.md` derives by hand,
//! and against its `golden.json`. The fixtures that state `set_load` wire
//! loads are analyzed once more with those loads turned into a SPEF file
//! whose resistances are all zero, which must change nothing.
//!
//! The analysis is then compared with the OpenSTA oracle. No delay
//! calculator of that program uses the wire model of `chronos::sta`, so the
//! two do not agree within [`TOLERANCE`], and the tolerance is not widened
//! to make them: each test below states how far apart they are and why.

use std::error::Error;
use std::fmt::Write as _;

use chronos::graph::build;
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist, Terminal};
use chronos::sta::{self, TimingConstraints, TimingResult};
use chronos::{sdc, spef};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun, DELAY_CALCULATOR_LINE};
use chronos_harness::report::{Analysis, PathPoint, PathReport, TimingReport, Transition};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

const RC_PIPELINE: Fixture = fixtures::RC_PIPELINE;

fn library() -> R<Library> {
    let source = std::fs::read_to_string(fixtures::cells())?;
    Ok(Library::from_ast(&parse_library(&source)?)?)
}

fn golden(fixture: &Fixture) -> R<TimingReport> {
    Ok(TimingReport::from_json(&std::fs::read_to_string(
        fixture.golden(),
    )?)?)
}

/// What `with` makes of `fixture`: its netlist linked against the library,
/// and the constraints of its `.sdc`.
fn with_design<T>(
    fixture: &Fixture,
    with: impl FnOnce(&Netlist<'_>, TimingConstraints) -> R<T>,
) -> R<T> {
    let library = library()?;
    let source = std::fs::read_to_string(fixture.verilog())?;
    let design = parse(&source)?;
    let module = design
        .module(fixture.top())
        .ok_or("the fixture is missing its module")?;
    let netlist = link(module, &library)?;
    let source = std::fs::read_to_string(fixture.sdc())?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, &library)?)?;
    with(&netlist, constraints)
}

/// The analysis of `rc_pipeline` under its `.sdc` and with its `.spef`, and
/// the report made of it.
fn rc_pipeline() -> R<(TimingResult, TimingReport)> {
    with_design(&RC_PIPELINE, |netlist, constraints| {
        let path = RC_PIPELINE.spef().ok_or("the fixture has parasitics")?;
        let parasitics = spef::parse(&std::fs::read_to_string(path)?)?;
        let graph = build(netlist)?;
        let result = sta::analyze_with_spef(netlist, &graph, &constraints, &parasitics)?;
        let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
        Ok((result, report))
    })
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
    for fixture in fixtures::lumped() {
        with_design(fixture, |netlist, constraints| {
            // comb_mux_adder states pin loads alone: it has no wire to move.
            if constraints.wire_caps.is_empty() {
                return Ok(());
            }
            exercised.push(fixture.name);
            let graph = build(netlist)?;
            let lumped = sta::analyze(netlist, &graph, &constraints)?;

            // The same wires, now as extracted parasitics and nowhere else.
            let parasitics = spef::parse(&zero_resistance_spef(netlist, &constraints)?)?;
            assert_eq!(parasitics.nets.len(), constraints.wire_caps.len());
            let mut extracted = constraints.clone();
            extracted.wire_caps.clear();
            let wired = sta::analyze_with_spef(netlist, &graph, &extracted, &parasitics)?;
            assert_eq!(wired.paths, lumped.paths, "{}", fixture.name);
            assert_eq!(wired.annotations.cells, lumped.annotations.cells);
            // The extracted wires state a delay of zero, as they delay nothing.
            assert!(!wired.annotations.wires.is_empty());
            assert!(wired.annotations.wires.iter().all(|wire| wire.delay == 0.0));
            assert!(lumped.annotations.wires.is_empty());

            // Without either statement of its wires the fixture is another
            // one, so the file above is what carries them.
            let bare = sta::analyze(netlist, &graph, &extracted)?;
            assert_ne!(bare.paths, lumped.paths);
            assert_ne!(bare.annotations.cells, lumped.annotations.cells);

            let report = TimingReport::from_sta(&netlist.module, &extracted, &wired);
            let differences = compare(&report, &golden(fixture)?, TOLERANCE);
            assert!(differences.is_empty(), "{}: {differences}", fixture.name);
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

/// What the oracle reports for one endpoint of `rc_pipeline` with its
/// default delay calculator, less what `chronos::sta` reports, in ps:
/// the endpoint and its analysis, then the differences in arrival, in
/// required time and in slack.
type Recorded = (&'static str, Analysis, f64, f64, f64);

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
    assert_eq!(oracle.endpoints.len(), RECORDED.len());

    for (endpoint, analysis, arrival, required, slack) in RECORDED {
        let ours = path(&native, endpoint, analysis);
        let theirs = path(&oracle, endpoint, analysis);
        let what = format!("{endpoint} {analysis}");
        near(theirs.arrival_ps - ours.arrival_ps, arrival, &what);
        near(theirs.required_ps - ours.required_ps, required, &what);
        near(theirs.slack_ps - ours.slack_ps, slack, &what);

        // The same pins, on the same edges, with the same loads and fanouts.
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
    let spef = RC_PIPELINE.spef().ok_or("the fixture has parasitics")?;
    let run = StaRun::new(RC_PIPELINE.top())
        .liberty(fixtures::cells())
        .verilog(RC_PIPELINE.verilog())
        .sdc(RC_PIPELINE.sdc())
        .spef(spef);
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
