//! `set_driving_cell` through `chronos::sta`, and against the oracle.
//!
//! `tests/data/opensta/driving_cell/` is a design of the harness's own: four
//! inputs, each through one cell to a register, and a clock through a
//! buffer, with a library whose NAND2X has two input pins of different arcs.
//! Its constraint files state a driving cell on the inputs in the ways the
//! command allows, and each is analyzed and compared with the report
//! OpenSTA 3.1.0 printed for it, captured as `<case>.txt` beside it: every
//! clock, endpoint and path within 1e-4 ps, as the clock cases are in
//! `clocks_sta.rs`. The reports were captured with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
//!     --top driving_cell --lib tests/data/opensta/driving_cell/driving_cell.lib \
//!     --verilog tests/data/opensta/driving_cell/driving_cell.v \
//!     --sdc tests/data/opensta/driving_cell/<case>.sdc [--spef tests/data/opensta/driving_cell/spef.spef]
//! ```
//!
//! and are produced again by a live run whenever the `sta` executable is
//! installed. Beyond the comparison, the port of each case is checked by
//! hand against the numbers its `README.md` derives: a driving cell gives
//! the port the load-dependent part of the delay of its arc and the
//! transition of its table, at the load of the port's net; the same cell
//! behind two loads gives two transitions; `-from_pin` selects the arc where
//! no command does the first input pin; `-rise`, `-fall`, `-min` and `-max`
//! set edges and analyses apart; an ideal clock takes no notice of the
//! driving cell of its port and a propagated one pays it; and the
//! capacitance of a SPEF file loads the driving cell.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::spef;
use chronos::sta::{
    self, Analysis, AnalysisOptions, EdgeArrival, TimingConstraints, TimingDetail, TimingResult,
    Transition,
};
use chronos_harness::compare::{compare, slack_statistics, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// Each case: its constraint file, by name without the extension, and the
/// parasitics it reads, if any.
const CASES: [(&str, Option<&str>); 6] = [
    ("driving_cell", None),
    ("from_pin", None),
    ("edges_bounds", None),
    ("clock", None),
    ("clock_ideal", None),
    ("spef", Some("spef.spef")),
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/driving_cell")
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data_dir().join(name))?)
}

fn path(name: &str) -> PathBuf {
    data_dir().join(name)
}

/// The design linked against its library, for `with` to time.
fn with_design<T>(with: impl FnOnce(&chronos::netlist::Netlist<'_>, &Library) -> R<T>) -> R<T> {
    let library = Library::from_ast(&parse_library(&read("driving_cell.lib")?)?)?;
    let verilog = read("driving_cell.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design
            .module("driving_cell")
            .ok_or("no module driving_cell")?,
        &library,
    )?;
    with(&netlist, &library)
}

/// The constraints of a case, read against the linked design.
fn constraints(
    netlist: &chronos::netlist::Netlist<'_>,
    library: &Library,
    case: &str,
) -> R<TimingConstraints> {
    let source = read(&format!("{case}.sdc"))?;
    Ok(TimingConstraints::try_from(&sdc::parse(
        &source, netlist, library,
    )?)?)
}

/// The parasitics a case reads, if any.
fn parasitics(case: &str) -> R<Option<spef::Spef>> {
    Ok(match CASES.iter().find(|(name, _)| *name == case) {
        Some((_, Some(name))) => Some(spef::parse(&read(name)?)?),
        _ => None,
    })
}

/// The analysis of the design under the constraints of `case`, with the
/// parasitics of its SPEF file where it has one: the constraints, the
/// timing, and what reaches every vertex.
fn analyze(case: &str) -> R<(TimingConstraints, TimingResult, TimingDetail)> {
    let parasitics = parasitics(case)?;
    with_design(|netlist, library| {
        let constraints = constraints(netlist, library, case)?;
        let detail = sta::analyze_detailed(
            netlist,
            &constraints,
            parasitics.as_ref(),
            &AnalysisOptions::default(),
        )?;
        Ok((constraints, detail.result.clone(), detail))
    })
}

/// The run of the oracle on a case.
fn oracle_run(case: &str) -> StaRun {
    let run = StaRun::new("driving_cell")
        .liberty(path("driving_cell.lib"))
        .verilog(path("driving_cell.v"))
        .sdc(path(&format!("{case}.sdc")));
    match CASES.iter().find(|(name, _)| *name == case) {
        Some((_, Some(spef))) => run.spef(path(spef)),
        _ => run,
    }
}

/// Checks the analysis of a case against an oracle report of it: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`].
fn differential(case: &str, result: &TimingResult, oracle: &TimingReport) -> R<()> {
    let native = report_of(case, result)?;
    native
        .validate()
        .unwrap_or_else(|e| panic!("{case}: chronos::sta: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("{case}: the oracle: {e}"));
    let differences = compare(&native, oracle, TOLERANCE);
    assert!(
        differences.is_empty(),
        "{case}: chronos::sta against the oracle, in that order: {differences}"
    );
    Ok(())
}

fn report_of(case: &str, result: &TimingResult) -> R<TimingReport> {
    with_design(|netlist, library| {
        let constraints = constraints(netlist, library, case)?;
        Ok(TimingReport::from_sta(
            &netlist.module,
            &constraints,
            result,
        ))
    })
}

fn captured(case: &str) -> R<TimingReport> {
    Ok(parse_report(&read(&format!("{case}.txt"))?)?)
}

#[track_caller]
fn near(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{what}: expected {expected}, got {actual}"
    );
}

/// What reaches `pin` as data on `edge` under `analysis`: its arrival and
/// its transition.
#[track_caller]
fn at(
    detail: &TimingDetail,
    netlist: &chronos::netlist::Netlist<'_>,
    pin: &str,
    analysis: Analysis,
    edge: Transition,
) -> (f64, f64) {
    let vertex = detail
        .vertices
        .iter()
        .find(|vertex| netlist.report_name(vertex.terminal) == pin)
        .unwrap_or_else(|| panic!("no pin {pin}"));
    let found = match analysis {
        Analysis::Min => &vertex.data.min,
        Analysis::Max => &vertex.data.max,
    };
    let EdgeArrival { time, slew } = match edge {
        Transition::Rise => found.rise,
        Transition::Fall => found.fall,
    }
    .unwrap_or_else(|| panic!("nothing reaches {pin} on {edge} under {analysis}"));
    (time, slew)
}

/// What reaches `pin` as a clock on `edge` under `analysis`: its arrival
/// and its transition.
#[track_caller]
fn clock_at(
    detail: &TimingDetail,
    netlist: &chronos::netlist::Netlist<'_>,
    pin: &str,
    analysis: Analysis,
    edge: Transition,
) -> (f64, f64) {
    let vertex = detail
        .vertices
        .iter()
        .find(|vertex| netlist.report_name(vertex.terminal) == pin)
        .unwrap_or_else(|| panic!("no pin {pin}"));
    let found = match analysis {
        Analysis::Min => &vertex.clock.min,
        Analysis::Max => &vertex.clock.max,
    };
    let EdgeArrival { time, slew } = match edge {
        Transition::Rise => found.rise,
        Transition::Fall => found.fall,
    }
    .unwrap_or_else(|| panic!("no clock reaches {pin} on {edge} under {analysis}"));
    (time, slew)
}

#[track_caller]
fn near_clock(
    detail: &TimingDetail,
    netlist: &chronos::netlist::Netlist<'_>,
    pin: &str,
    analysis: Analysis,
    edge: Transition,
    expected: (f64, f64),
) {
    let found = clock_at(detail, netlist, pin, analysis, edge);
    near(
        found.0,
        expected.0,
        &format!("{pin} {edge} {analysis} clock arrival"),
    );
    near(
        found.1,
        expected.1,
        &format!("{pin} {edge} {analysis} clock transition"),
    );
}

/// Checks what reaches `pin` as data on `edge` under `analysis` against
/// the arrival and the transition the README derives.
#[track_caller]
fn near_at(
    detail: &TimingDetail,
    netlist: &chronos::netlist::Netlist<'_>,
    pin: &str,
    analysis: Analysis,
    edge: Transition,
    expected: (f64, f64),
) {
    let found = at(detail, netlist, pin, analysis, edge);
    near(
        found.0,
        expected.0,
        &format!("{pin} {edge} {analysis} arrival"),
    );
    near(
        found.1,
        expected.1,
        &format!("{pin} {edge} {analysis} transition"),
    );
}

/// Checks the start port of every reported path from `port` under both
/// analyses against the README: the first point states the delay of the
/// driving cell and the arrival that pays it.
#[track_caller]
fn starts(
    result: &TimingResult,
    port: &str,
    arrival: impl Fn(Transition, Analysis) -> f64,
    delay: impl Fn(Transition, Analysis) -> f64,
    slew: impl Fn(Transition, Analysis) -> f64,
) {
    let mut checked = 0;
    for path in result.paths.iter().filter(|path| path.startpoint == port) {
        let first = &path.points[0];
        assert_eq!(first.pin, port, "the first point of the path");
        let edge = first.transition;
        near(
            first.arrival,
            arrival(edge, path.analysis),
            &format!("{port} {edge} {} arrival", path.analysis),
        );
        near(
            first.delay,
            delay(edge, path.analysis),
            &format!("{port} {edge} {} delay", path.analysis),
        );
        near(
            first.slew,
            slew(edge, path.analysis),
            &format!("{port} {edge} {} slew", path.analysis),
        );
        checked += 1;
    }
    assert!(checked > 0, "no path from {port}");
}

/// Runs `check` on the analysis of `case` with the netlist to name its pins.
fn checked(
    case: &str,
    check: impl FnOnce(&TimingResult, &TimingDetail, &chronos::netlist::Netlist<'_>) -> R<()>,
) -> R<()> {
    let (_, result, detail) = analyze(case)?;
    with_design(|netlist, _| check(&result, &detail, netlist))
}

#[test]
fn the_analysis_matches_the_captured_oracle_reports() -> R<()> {
    for (case, _) in CASES.iter().filter(|(case, _)| *case != "clock_ideal") {
        let (_, result, _) = analyze(case)?;
        differential(case, &result, &captured(case)?)?;
    }
    Ok(())
}

#[test]
fn the_live_oracle_agrees() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    for (case, _) in CASES.iter().filter(|(case, _)| *case != "clock_ideal") {
        let (_, result, _) = analyze(case)?;
        let out = sta.report(&oracle_run(case))?;
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        differential(case, &result, &out.report)?;
    }
    Ok(())
}

/// The base file. A driving cell gives its port the load-dependent part of
/// the delay of its arc and the transition of its table, read at the
/// transition at its input pin; the edge of the input is the one the sense
/// of the arc launches the edge of the output with. The transition that
/// `set_input_transition` states, before or after, gives way to the cell.
#[test]
fn a_driving_cell_gives_its_port_the_delay_and_transition_of_its_arc() -> R<()> {
    checked("driving_cell", |result, detail, netlist| {
        // a: BUF at 2.0 fF: 0.6 * 2.0 and 10 + 0.5 * 2.0, both edges.
        for analysis in [Analysis::Min, Analysis::Max] {
            for edge in [Transition::Rise, Transition::Fall] {
                near_at(detail, netlist, "a", analysis, edge, (21.2, 11.0));
            }
        }
        // b: the same cell at 6.0 fF, the 2.0 fF of BUF/A and 4 fF of wire.
        for analysis in [Analysis::Min, Analysis::Max] {
            for edge in [Transition::Rise, Transition::Fall] {
                near_at(detail, netlist, "b", analysis, edge, (23.6, 13.0));
            }
        }
        // c: INV inverts. Its rising output comes from the 20 ps fall at A:
        // 0.8 * 2.0 and 10 + 0.2 * 20 + 0.5 * 2.0; its falling output from
        // the 10 ps rise: 0.6 * 2.0 and 10 + 0.2 * 10 + 0.5 * 2.0.
        for analysis in [Analysis::Min, Analysis::Max] {
            near_at(
                detail,
                netlist,
                "c",
                analysis,
                Transition::Rise,
                (21.6, 15.0),
            );
            near_at(
                detail,
                netlist,
                "c",
                analysis,
                Transition::Fall,
                (21.2, 13.0),
            );
        }
        // d: NAND2X names no -from_pin: its first input pin, A, drives.
        // Rise 0.6 * 2.0 and 8 + 0.3 * 2.0; fall 0.5 * 2.0 and 9 + 0.35 * 2.0.
        for analysis in [Analysis::Min, Analysis::Max] {
            near_at(
                detail,
                netlist,
                "d",
                analysis,
                Transition::Rise,
                (21.2, 8.6),
            );
            near_at(
                detail,
                netlist,
                "d",
                analysis,
                Transition::Fall,
                (21.0, 9.7),
            );
        }
        // The start of each reported path states the delay the arrival pays.
        starts(result, "a", |_, _| 21.2, |_, _| 1.2, |_, _| 11.0);
        starts(result, "b", |_, _| 23.6, |_, _| 3.6, |_, _| 13.0);
        starts(
            result,
            "c",
            |edge, _| if edge == Transition::Rise { 21.6 } else { 21.2 },
            |edge, _| if edge == Transition::Rise { 1.6 } else { 1.2 },
            |edge, _| if edge == Transition::Rise { 15.0 } else { 13.0 },
        );
        starts(
            result,
            "d",
            |edge, _| if edge == Transition::Rise { 21.2 } else { 21.0 },
            |edge, _| if edge == Transition::Rise { 1.2 } else { 1.0 },
            |edge, _| if edge == Transition::Rise { 8.6 } else { 9.7 },
        );
        Ok(())
    })
}

/// Two inputs with the same driving cell and different loads show different
/// transitions at the two ports, in the analysis and in the oracle's report.
#[test]
fn the_same_cell_behind_two_loads_gives_two_transitions() -> R<()> {
    checked("driving_cell", |_, detail, netlist| {
        let a = at(detail, netlist, "a", Analysis::Max, Transition::Rise);
        let b = at(detail, netlist, "b", Analysis::Max, Transition::Rise);
        near(a.1, 11.0, "a transition");
        near(b.1, 13.0, "b transition");
        assert!(a.1 < b.1, "the larger load switches more slowly");
        Ok(())
    })?;
    let oracle = captured("driving_cell")?;
    let slew_from = |port: &str| {
        oracle
            .paths
            .iter()
            .filter(|path| path.startpoint == port)
            .map(|path| {
                path.points
                    .first()
                    .map(|point| point.slew_ps.expect("a slew"))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
    };
    assert!(
        slew_from("a")
            .iter()
            .all(|&slew| (slew - 11.0).abs() < 1e-4),
        "{:?}",
        slew_from("a")
    );
    assert!(
        slew_from("b")
            .iter()
            .all(|&slew| (slew - 13.0).abs() < 1e-4),
        "{:?}",
        slew_from("b")
    );
    Ok(())
}

/// `-from_pin` names the input pin whose arc drives.
#[test]
fn from_pin_selects_the_arc() -> R<()> {
    checked("from_pin", |result, detail, netlist| {
        // B: rise 0.70 * 2.0 and 11 + 0.40 * 2.0; fall 0.65 * 2.0 and 13 + 0.45 * 2.0.
        for analysis in [Analysis::Min, Analysis::Max] {
            near_at(
                detail,
                netlist,
                "d",
                analysis,
                Transition::Rise,
                (21.4, 11.8),
            );
            near_at(
                detail,
                netlist,
                "d",
                analysis,
                Transition::Fall,
                (21.3, 13.9),
            );
        }
        starts(
            result,
            "d",
            |edge, _| if edge == Transition::Rise { 21.4 } else { 21.3 },
            |edge, _| if edge == Transition::Rise { 1.4 } else { 1.3 },
            |edge, _| if edge == Transition::Rise { 11.8 } else { 13.9 },
        );
        Ok(())
    })
}

/// `-rise` and `-fall` choose the edge of the port, `-min` and `-max` the
/// analysis; where no driving cell drives, `set_input_transition` states
/// the transition, with no delay.
#[test]
fn edges_and_analyses_are_set_apart() -> R<()> {
    checked("edges_bounds", |_, detail, netlist| {
        for analysis in [Analysis::Min, Analysis::Max] {
            near_at(
                detail,
                netlist,
                "a",
                analysis,
                Transition::Rise,
                (21.2, 11.0),
            );
            near_at(
                detail,
                netlist,
                "a",
                analysis,
                Transition::Fall,
                (20.0, 30.0),
            );
        }
        // b: BUF early, 0.6 * 6.0 and 10 + 0.5 * 6.0; INV late with no input
        // transition, 0.8 * 6.0 and 0.6 * 6.0 behind 13.0.
        near_at(
            detail,
            netlist,
            "b",
            Analysis::Min,
            Transition::Rise,
            (23.6, 13.0),
        );
        near_at(
            detail,
            netlist,
            "b",
            Analysis::Min,
            Transition::Fall,
            (23.6, 13.0),
        );
        near_at(
            detail,
            netlist,
            "b",
            Analysis::Max,
            Transition::Rise,
            (24.8, 13.0),
        );
        near_at(
            detail,
            netlist,
            "b",
            Analysis::Max,
            Transition::Fall,
            (23.6, 13.0),
        );
        // d: the early rising edge from A, the late falling edge from B, the
        // other two edges in 20 ps with no delay.
        near_at(
            detail,
            netlist,
            "d",
            Analysis::Min,
            Transition::Rise,
            (21.2, 8.6),
        );
        near_at(
            detail,
            netlist,
            "d",
            Analysis::Min,
            Transition::Fall,
            (20.0, 20.0),
        );
        near_at(
            detail,
            netlist,
            "d",
            Analysis::Max,
            Transition::Rise,
            (20.0, 20.0),
        );
        near_at(
            detail,
            netlist,
            "d",
            Analysis::Max,
            Transition::Fall,
            (21.3, 13.9),
        );
        Ok(())
    })
}

/// An ideal clock takes no notice of the driving cell of its port: the
/// analysis is that of the same constraints without the command, and the
/// slacks agree with the oracle's report. The paths are left out of that
/// comparison: the two engines list the capture path of an ideal clock
/// differently, `chronos` from the source port and the oracle from the clock
/// pin alone, as `clock_and_load_sta.rs` records.
#[test]
fn an_ideal_clock_takes_no_notice_of_its_driving_cell() -> R<()> {
    let (_, ideal, _) = analyze("clock_ideal")?;
    let without = read("clock_ideal.sdc")?
        .lines()
        .filter(|line| !line.starts_with("set_driving_cell -lib_cell INV -pin ZN [get_ports clk]"))
        .collect::<Vec<_>>()
        .join("\n");
    let plain = with_design(|netlist, library| {
        let constraints = TimingConstraints::try_from(&sdc::parse(&without, netlist, library)?)?;
        let result = sta::analyze(netlist, &constraints)?;
        Ok(result)
    })?;
    // The physical transition at the port is the cell's, for the clock timed
    // as data; the clock network and every path keep those of the plain file.
    assert_eq!(
        ideal.paths, plain.paths,
        "the driving cell changes no path at an ideal clock"
    );
    assert_eq!(ideal.slacks, plain.slacks);
    assert_eq!(ideal.annotations, plain.annotations);
    let native = report_of("clock_ideal", &ideal)?;
    let oracle = captured("clock_ideal")?;
    native.validate()?;
    oracle.validate()?;
    let statistics = slack_statistics(&native, &oracle, TOLERANCE.ps);
    assert!(statistics.matched > 0, "nothing matched");
    assert!(
        statistics.only_left.is_empty() && statistics.only_right.is_empty(),
        "{statistics:?}"
    );
    for analysis in &statistics.analyses {
        assert!(analysis.beyond_threshold.is_empty(), "{analysis:?}");
    }
    Ok(())
}

/// A propagated clock pays the driving cell of its port: the delay of the
/// edge moves the clock and its transition travels the network.
#[test]
fn a_propagated_clock_pays_the_driving_cell_of_its_port() -> R<()> {
    checked("clock", |result, detail, netlist| {
        // clk: INV at 2.0 fF. Rise 1.6 behind 11.0, fall 1.2 behind 11.0,
        // after the falling edge of the waveform at 50.
        for analysis in [Analysis::Min, Analysis::Max] {
            near_clock(
                detail,
                netlist,
                "clk",
                analysis,
                Transition::Rise,
                (1.6, 11.0),
            );
            near_clock(
                detail,
                netlist,
                "clk",
                analysis,
                Transition::Fall,
                (51.2, 11.0),
            );
        }
        // ckbuf: 14 + 0.30 * 11.0 + 0.6 * 6.0 = 20.9 behind 10 + 0.2 * 11.0 + 0.5 * 6.0 = 15.2.
        // The early path from ff1 to dout launches on the rising edge and
        // lists the clock network first, from the port.
        let launch = result
            .paths
            .iter()
            .find(|path| path.endpoint == "dout" && path.analysis == Analysis::Min)
            .expect("the early path to dout");
        let pins = launch
            .points
            .iter()
            .map(|point| point.pin.as_str())
            .collect::<Vec<_>>();
        assert_eq!(&pins[..5], ["clk", "ckbuf/A", "ckbuf/Z", "ff1/CK", "ff1/Q"]);
        let [port, _, buffer, pin, _] = [
            &launch.points[0],
            &launch.points[1],
            &launch.points[2],
            &launch.points[3],
            &launch.points[4],
        ];
        assert_eq!(
            port.transition,
            Transition::Rise,
            "the early path launches on the rising edge"
        );
        near(port.arrival, 1.6, "clk arrival");
        near(port.delay, 1.6, "clk delay");
        near(port.slew, 11.0, "clk slew");
        near(buffer.arrival, 22.5, "ckbuf/Z arrival");
        near(buffer.slew, 15.2, "ckbuf/Z slew");
        near(pin.arrival, 22.5, "ff1/CK arrival");
        Ok(())
    })
}

/// The wire capacitance of a SPEF file loads the driving cell. The
/// comparison is under the Elmore wire model of `chronos::sta`, the default.
#[test]
fn the_wire_capacitance_of_a_spef_file_loads_the_driving_cell() -> R<()> {
    checked("spef", |_, detail, netlist| {
        // a: BUF at 2.0 + 3.0 = 5.0 fF: 0.6 * 5.0 and 10 + 0.5 * 5.0.
        for analysis in [Analysis::Min, Analysis::Max] {
            near_at(
                detail,
                netlist,
                "a",
                analysis,
                Transition::Rise,
                (23.0, 12.5),
            );
            near_at(
                detail,
                netlist,
                "a",
                analysis,
                Transition::Fall,
                (23.0, 12.5),
            );
            // The wire delays u1/A by 0.01 ohm * 5.0 fF.
            let load = at(detail, netlist, "u1/A", analysis, Transition::Rise);
            near(load.0, 23.00005, "u1/A arrival");
        }
        Ok(())
    })
}
