//! The `clear` and `preset` arcs through `chronos::sta`, against the oracle:
//! the design of the harness's own under `tests/data/opensta/clear_preset/`,
//! a flip-flop with a clear arc feeding one with a preset arc, compared with
//! what OpenSTA 3.1.0 printed for it with its `sta_preset_clear_arcs_enabled`
//! set, and with what it printed by default, when it searches no such arc.
//! `chronos::sta` times the arcs unless `AnalysisOptions::clear_preset_arcs`
//! is off, so the two captures stand for the two settings of the option.
//! The numbers asserted below are derived by hand in the `README.md` next to
//! the design. The live tests skip when `sta` is absent.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{
    self, Analysis, AnalysisOptions, Path as StaPath, TimingConstraints, TimingResult,
};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{self, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/clear_preset")
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data_dir().join(name))?)
}

/// The analysis of the design with the arcs timed as `clear_preset_arcs`
/// says, the constraints it was analyzed under, and the report made of it.
fn analyze(clear_preset_arcs: bool) -> R<(TimingConstraints, TimingResult, TimingReport)> {
    let liberty = read("clear_preset.lib")?;
    let library = Library::from_ast(&parse_library(&liberty)?)?;
    let verilog = read("clear_preset.v")?;
    let design = parse(&verilog)?;
    let netlist = link(
        design
            .module("clear_preset")
            .ok_or("no module clear_preset")?,
        &library,
    )?;
    let sdc = read("clear_preset.sdc")?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let options = AnalysisOptions {
        clear_preset_arcs,
        ..AnalysisOptions::default()
    };
    let result = sta::analyze_with_options(&netlist, &constraints, None, &options)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((constraints, result, report))
}

/// The run of the oracle on the design, searching the arcs when `search` says.
fn oracle_run(search: bool) -> StaRun {
    StaRun::new("clear_preset")
        .liberty(data_dir().join("clear_preset.lib"))
        .verilog(data_dir().join("clear_preset.v"))
        .sdc(data_dir().join("clear_preset.sdc"))
        .preset_clear_arcs(search)
}

/// Checks the analysis of the design against an oracle report of it: both
/// reports validated, then every clock, endpoint and path compared within
/// [`TOLERANCE`].
fn differential(search: bool, oracle: &TimingReport) -> R<()> {
    let (_, _, native) = analyze(search)?;
    native
        .validate()
        .unwrap_or_else(|e| panic!("chronos::sta: {e}"));
    oracle
        .validate()
        .unwrap_or_else(|e| panic!("the oracle: {e}"));
    let differences = compare(&native, oracle, TOLERANCE);
    assert!(
        differences.is_empty(),
        "chronos::sta against the oracle, in that order: {differences}"
    );
    Ok(())
}

fn captured(name: &str) -> R<TimingReport> {
    Ok(parse_report(&read(name)?)?)
}

/// What [`near`] accepts: a number, or a pair or a triple of them.
trait Near: std::fmt::Debug {
    fn far_from(&self, other: &Self) -> Option<String>;
}

impl Near for f64 {
    fn far_from(&self, other: &Self) -> Option<String> {
        ((self - other).abs() >= 1e-9).then(|| format!("{self} is not {other}"))
    }
}

impl Near for (f64, f64) {
    fn far_from(&self, other: &Self) -> Option<String> {
        self.0
            .far_from(&other.0)
            .or_else(|| self.1.far_from(&other.1))
    }
}

impl Near for (f64, f64, f64) {
    fn far_from(&self, other: &Self) -> Option<String> {
        self.0
            .far_from(&other.0)
            .or_else(|| self.1.far_from(&other.1))
            .or_else(|| self.2.far_from(&other.2))
    }
}

#[track_caller]
fn near<T: Near>(actual: T, expected: T) {
    let far = actual.far_from(&expected);
    assert!(far.is_none(), "{}", far.unwrap_or_default());
}

#[track_caller]
fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> &'a StaPath {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

/// The pins along `path`, from its startpoint to its endpoint.
fn route(path: &StaPath) -> Vec<&str> {
    path.points.iter().map(|point| point.pin.as_str()).collect()
}

#[test]
fn with_the_arcs_timed_the_analysis_matches_the_captured_oracle_report() -> R<()> {
    differential(true, &captured("clear_preset.txt")?)
}

#[test]
fn with_the_arcs_left_out_the_analysis_matches_the_oracle_s_default() -> R<()> {
    differential(false, &captured("clear_preset.arcs_off.txt")?)
}

#[test]
fn the_captured_runs_record_the_setting_they_were_produced_with() -> R<()> {
    let on = read("clear_preset.txt")?;
    assert!(
        on.lines()
            .any(|line| line == "CHRONOS_PRESET_CLEAR_ARCS\t1"),
        "{on}"
    );
    let off = read("clear_preset.arcs_off.txt")?;
    assert!(!off.contains("CHRONOS_PRESET_CLEAR_ARCS"), "{off}");
    // The oracle searches the arcs only when told: its default report holds
    // no path from rn or sn through a register.
    for text in [&on, &off] {
        let report = parse_report(text)?;
        let through_arc = |endpoint: &str, analysis| {
            report
                .paths
                .iter()
                .find(|path| path.endpoint == endpoint && path.analysis == analysis)
                .map(|path| (path.startpoint.as_str(), path.arrival_ps, path.slack_ps))
        };
        let expected: [(&str, report::Analysis, (&str, f64, f64)); 3] = if std::ptr::eq(text, &on) {
            [
                ("q1", report::Analysis::Max, ("rn", 138.0, -48.0)),
                ("ff2/D", report::Analysis::Max, ("rn", 138.0, -23.88)),
                ("q2", report::Analysis::Max, ("sn", 120.4, -30.4)),
            ]
        } else {
            [
                ("q1", report::Analysis::Max, ("ff1", 58.5, 31.5)),
                ("ff2/D", report::Analysis::Max, ("ff1", 58.5, 52.75)),
                ("q2", report::Analysis::Max, ("ff2", 60.9, 29.1)),
            ]
        };
        for (endpoint, analysis, value) in expected {
            assert_eq!(through_arc(endpoint, analysis), Some(value), "{endpoint}");
        }
    }
    Ok(())
}

#[test]
fn the_live_oracle_agrees_under_both_settings() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    eprintln!("running oracle {}", sta.path().display());
    for search in [true, false] {
        let out = sta
            .report(&oracle_run(search))
            .unwrap_or_else(|e| panic!("search {search}: {e}"));
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        differential(search, &out.report)?;
    }
    Ok(())
}

#[test]
fn the_clear_arc_drives_the_falling_edge_of_the_output_and_the_preset_arc_the_rising_one() -> R<()>
{
    let (_, timing, _) = analyze(true)?;

    // The falling edge of rn, which arrives at 112.4 ps at ff1/RN at the
    // latest and 27.4 ps at the earliest, clears Q 16 + 0.3 * 16 + 0.6 * 8 =
    // 25.6 ps later: the latest and the earliest arrival at the port q1 and
    // at the data pin of ff2, each loaded with 8 fF by the two.
    let clear = ["rn", "rnbuf/A", "rnbuf/Z", "ff1/RN", "ff1/Q", "q1"];
    for (analysis, at_rn, arrival, required, slack) in [
        (Analysis::Max, 90.0, 138.0, 90.0, -48.0),
        (Analysis::Min, 5.0, 53.0, -20.0, 73.0),
    ] {
        let to_q1 = path(&timing, "q1", analysis);
        assert_eq!(
            (to_q1.startpoint.as_str(), to_q1.clock.as_str()),
            ("rn", "clk")
        );
        assert_eq!(route(to_q1), clear);
        near(to_q1.points[0].arrival, at_rn);
        near(to_q1.points[4].delay, 25.6);
        near(
            (to_q1.arrival, to_q1.required, to_q1.slack),
            (arrival, required, slack),
        );
        assert!(to_q1
            .points
            .iter()
            .all(|point| point.transition == chronos::sta::Transition::Fall));
        let to_d = path(&timing, "ff2/D", analysis);
        assert_eq!(
            route(to_d),
            ["rn", "rnbuf/A", "rnbuf/Z", "ff1/RN", "ff1/Q", "ff2/D"]
        );
        near(to_d.arrival, arrival);
    }
    // The data pin of ff2 sees the worst of the two slews at it under each
    // analysis: 17.4 ps from the clock-to-output arc under max, 17.2 ps from
    // the clear arc under min.
    let setup = path(&timing, "ff2/D", Analysis::Max);
    near(
        (setup.points[4].slew, setup.required, setup.slack),
        (17.4, 114.12, -23.88),
    );
    let hold = path(&timing, "ff2/D", Analysis::Min);
    near(
        (hold.points[4].slew, hold.required, hold.slack),
        (17.2, 27.32, 25.68),
    );

    // The rising edge of sn, at 92.4 ps at ff2/SN at the latest, sets Q
    // 16 + 0.3 * 16 + 0.6 * 12 = 28 ps later, with a 19.4 ps transition
    // under the clock-to-output arc's: the latest arrival at q2, rising.
    let to_q2 = path(&timing, "q2", Analysis::Max);
    assert_eq!(
        (to_q2.startpoint.as_str(), to_q2.clock.as_str()),
        ("sn", "clk")
    );
    assert_eq!(
        route(to_q2),
        ["sn", "snbuf/A", "snbuf/Z", "ff2/SN", "ff2/Q", "q2"]
    );
    assert!(to_q2
        .points
        .iter()
        .all(|point| point.transition == chronos::sta::Transition::Rise));
    near(to_q2.points[4].delay, 28.0);
    near(
        (to_q2.arrival, to_q2.required, to_q2.slack),
        (120.4, 90.0, -30.4),
    );
    // The earliest arrival at q2 is the one ff2 launches from its clock.
    let earliest = path(&timing, "q2", Analysis::Min);
    assert_eq!(earliest.startpoint, "ff2");
    near(
        (earliest.arrival, earliest.required, earliest.slack),
        (57.9, -20.0, 77.9),
    );

    // The pins keep their recovery and removal checks beside the paths that
    // go on through them, and the slacks of the design follow.
    near(timing.worst_negative_slack(), -48.0);
    near(timing.total_negative_slack(), -106.78);
    let slack = |pin: &str, analysis| {
        timing
            .slacks
            .iter()
            .find(|s| s.pin == pin && s.analysis == analysis)
            .map(|s| s.slack)
    };
    // The reset pin is on the paths to q1 and to ff2/D: the lesser is q1's.
    // The set pin is on the path to q2 alone.
    near(slack("ff1/RN", Analysis::Max).unwrap(), -48.0);
    near(slack("ff2/SN", Analysis::Max).unwrap(), -30.4);
    Ok(())
}

#[test]
fn with_the_arcs_left_out_no_path_goes_through_them() -> R<()> {
    let (_, timing, report) = analyze(false)?;

    // Only the two checks of rn fail, as before the arcs were read, and every
    // latest arrival at the outputs and at ff2/D is the one a register
    // launches from its clock: 23.6 + 25 + 0.3 * 17 + 0.6 * 8 = 58.5 ps at q1
    // and ff2/D, behind 12 fF instead of 8 at q2, 60.9 ps.
    near(report.worst_negative_slack_ps, -2.65);
    near(report.total_negative_slack_ps, -4.5);
    for (endpoint, arrival, required, slack) in [
        ("q1", 58.5, 90.0, 31.5),
        ("ff2/D", 58.5, 111.25, 52.75),
        ("q2", 60.9, 90.0, 29.1),
    ] {
        let latest = path(&timing, endpoint, Analysis::Max);
        assert_ne!(latest.startpoint.as_str(), "rn", "{endpoint}");
        assert_ne!(latest.startpoint.as_str(), "sn", "{endpoint}");
        near(latest.arrival, arrival);
        near((latest.required, latest.slack), (required, slack));
    }
    assert!(
        timing
            .paths
            .iter()
            .all(|path| !route(path).contains(&"ff1/RN") || path.endpoint == "ff1/RN"),
        "no path goes on through the reset pin"
    );
    Ok(())
}
