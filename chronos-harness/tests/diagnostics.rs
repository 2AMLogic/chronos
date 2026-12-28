//! `chronos::diagnostics` and its JSON schema: the histogram and its bins,
//! the unconstrained endpoints, and that the parts of every breakdown add up
//! to its arrival, required time and slack. Stage delays and slacks are also
//! compared with reports OpenSTA 3.1.0 printed, captured under
//! `tests/data/opensta/`.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chronos::diagnostics::{
    diagnostics, Capture, CheckKind, Diagnostics, DiagnosticsError, DiagnosticsOptions,
    PathBreakdown, Stage, StageKind, MAX_BIN_EDGES, MAX_WORST_PATHS, SUM_TOLERANCE_PS,
};
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist};
use chronos::sdc;
use chronos::spef;
use chronos::sta::{self, Analysis, AnalysisOptions, TimingConstraints, TimingResult};
use chronos_harness::design;
use chronos_harness::diagnostics::{DiagnosticsReport, SCHEMA_VERSION};
use chronos_harness::fixtures;
use chronos_harness::opensta::parse_report;
use chronos_harness::report::{Analysis as ReportAnalysis, PathReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps.
const ORACLE_TOLERANCE: f64 = 1e-4;

fn all_paths() -> DiagnosticsOptions {
    DiagnosticsOptions {
        bin_edges_ps: vec![-50.0, 0.0, 50.0],
        worst_paths: MAX_WORST_PATHS,
    }
}

fn harness_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta")
        .join(path)
}

/// The analysis of a corpus fixture under `sdc` and its diagnostics.
fn fixture(name: &str, sdc: &str) -> R<(TimingResult, Diagnostics)> {
    let fixture = fixtures::ALL
        .iter()
        .find(|fixture| fixture.name == name)
        .ok_or("no such fixture")?;
    let library = design::library()?;
    let options = AnalysisOptions {
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    design::with_design(
        fixture,
        &library,
        fixture.dir().join(sdc),
        |netlist, constraints| {
            let result = design::analyze(netlist, fixture, &constraints, &options)?;
            let diagnostics = diagnostics(netlist, &result, &all_paths())?;
            Ok((result, diagnostics))
        },
    )
}

/// What `with` makes of a netlist, its constraints and their analysis.
fn with_analysis<T>(
    liberty: &str,
    verilog: &str,
    top: &str,
    sdc: &str,
    with: impl FnOnce(&Netlist<'_>, &TimingResult) -> R<T>,
) -> R<T> {
    let library = Library::from_ast(&parse_library(liberty)?)?;
    let parsed = parse(verilog)?;
    let netlist = link(parsed.module(top).ok_or("no module")?, &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(sdc, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    with(&netlist, &result)
}

fn latches() -> R<(TimingResult, Diagnostics)> {
    let read = |file: &str| fs::read_to_string(harness_file(&format!("latches/{file}")));
    with_analysis(
        &read("latches.lib")?,
        &read("latches.v")?,
        "latches",
        &read("latches.sdc")?,
        |netlist, result| Ok((result.clone(), diagnostics(netlist, result, &all_paths())?)),
    )
}

#[track_caller]
fn near(actual: f64, expected: f64, tolerance: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: expected {expected}, got {actual}"
    );
}

fn sum(stages: &[Stage]) -> f64 {
    stages.iter().map(Stage::total).sum()
}

/// Every relation the module documentation states.
#[track_caller]
fn adds_up(path: &PathBreakdown, analysis: Analysis) {
    let what = format!("{analysis} path to {}", path.endpoint);
    let total = |r: sta::PathReference| r.edge + r.latency + r.input_delay;
    near(
        path.start_arrival_ps + sum(&path.stages),
        path.arrival_ps,
        SUM_TOLERANCE_PS,
        &format!("{what}: arrival"),
    );
    if let Some(reference) = path.launch_reference {
        near(
            total(reference),
            path.start_arrival_ps,
            SUM_TOLERANCE_PS,
            &format!("{what}: start"),
        );
    }
    let Capture {
        time_ps,
        reference,
        stages,
        ..
    } = &path.capture;
    near(
        reference.map_or(0.0, total) + sum(stages),
        *time_ps,
        SUM_TOLERANCE_PS,
        &format!("{what}: capture"),
    );
    let margins = path.margins;
    let required = time_ps
        + [
            margins.path_delay_ps,
            margins.uncertainty_ps,
            margins.reconvergence_credit_ps,
            margins.check.map(|(_, delay)| delay),
        ]
        .into_iter()
        .flatten()
        .sum::<f64>();
    near(
        required,
        path.required_ps,
        SUM_TOLERANCE_PS,
        &format!("{what}: required"),
    );
    let slack = match analysis {
        Analysis::Max => path.required_ps - path.arrival_ps,
        Analysis::Min => path.arrival_ps - path.required_ps,
    };
    near(slack, path.slack_ps, SUM_TOLERANCE_PS, &what);
    for stage in path.stages.iter().chain(stages) {
        assert_eq!(stage.arc.is_some(), stage.cell.is_some(), "{what}");
        assert_eq!(stage.arc.is_some(), stage.cell_delay_ps.is_some(), "{what}");
        assert_eq!(
            stage.load_pin.is_some(),
            stage.wire_delay_ps.is_some(),
            "{what}"
        );
    }
}

fn check_all(result: &TimingResult, diagnostics: &Diagnostics) {
    for (analysis, of) in [
        (Analysis::Max, &diagnostics.setup),
        (Analysis::Min, &diagnostics.hold),
    ] {
        let count = result
            .paths
            .iter()
            .filter(|p| p.analysis == analysis)
            .count();
        assert_eq!(of.summary.constrained, count);
        assert_eq!(of.summary.histogram.iter().sum::<usize>(), count);
        assert_eq!(of.worst_paths.len(), count);
        for path in &of.worst_paths {
            adds_up(path, analysis);
        }
    }
}

fn find<'a>(paths: &'a [PathBreakdown], endpoint: &str) -> &'a PathBreakdown {
    paths
        .iter()
        .find(|path| path.endpoint == endpoint)
        .unwrap_or_else(|| panic!("no path to {endpoint}"))
}

#[test]
fn every_breakdown_of_every_corpus_case_adds_up() -> R<()> {
    let mut cases = 0;
    for design in fixtures::ALL {
        let mut files = vec![format!("{}.sdc", design.name)];
        for directory in ["clocks", "exceptions"] {
            let Ok(entries) = fs::read_dir(design.dir().join(directory)) else {
                continue;
            };
            for entry in entries {
                let name = entry?.file_name();
                let name = name.to_str().ok_or("a file name")?;
                if name.ends_with(".sdc") {
                    files.push(format!("{directory}/{name}"));
                }
            }
        }
        for file in files {
            let (result, diagnostics) = fixture(design.name, &file)?;
            check_all(&result, &diagnostics);
            cases += 1;
        }
    }
    assert!(cases > fixtures::ALL.len());
    Ok(())
}

#[test]
fn every_derated_breakdown_adds_up_and_agrees_with_the_oracle() -> R<()> {
    let fixture = fixtures::by_name("reg_to_reg").ok_or("no reg_to_reg")?;
    let library = design::library()?;
    let directory = fixture.dir().join("derates");
    let mut cases = 0;
    for entry in fs::read_dir(&directory)? {
        let sdc = entry?.path();
        if sdc.extension().is_none_or(|extension| extension != "sdc") {
            continue;
        }
        let case = sdc.file_stem().and_then(|s| s.to_str()).ok_or("no name")?;
        // The cases named `wire*` read the parasitics beside them.
        let parasitics = if case.starts_with("wire") {
            let text = fs::read_to_string(directory.join("wire.spef"))?;
            Some(spef::parse(&text)?)
        } else {
            None
        };
        let oracle = parse_report(&fs::read_to_string(harness_file(&format!(
            "reg_to_reg.{case}.txt"
        )))?)?;
        design::with_design(fixture, &library, &sdc, |netlist, constraints| {
            let result = sta::analyze_with_options(
                netlist,
                &constraints,
                parasitics.as_ref(),
                &AnalysisOptions::default(),
            )?;
            let of = diagnostics(netlist, &result, &all_paths())?;
            check_all(&result, &of);
            for (of, analysis) in [
                (&of.setup, ReportAnalysis::Max),
                (&of.hold, ReportAnalysis::Min),
            ] {
                for path in &of.worst_paths {
                    let expected = oracle
                        .paths
                        .iter()
                        .find(|p| p.endpoint == path.endpoint && p.analysis == analysis)
                        .ok_or("the oracle has no such path")?;
                    agrees_with(path, expected);
                }
            }
            Ok(())
        })?;
        cases += 1;
    }
    assert!(cases > 0, "no derate case");
    Ok(())
}

/// Compares the data and capture stages and the totals of `path` with the
/// oracle's report of the same endpoint.
#[track_caller]
fn agrees_with(path: &PathBreakdown, oracle: &PathReport) {
    let what = &path.endpoint;
    for (value, expected) in [
        (path.slack_ps, oracle.slack_ps),
        (path.arrival_ps, oracle.arrival_ps),
        (path.required_ps, oracle.required_ps),
    ] {
        near(value, expected, ORACLE_TOLERANCE, what);
    }
    for (stages, points) in [
        (&path.stages, &oracle.points),
        (&path.capture.stages, &oracle.capture_points),
    ] {
        let delay = |pin: &str| {
            points
                .iter()
                .find(|point| point.pin == pin)
                .unwrap_or_else(|| panic!("{what}: the oracle has no {pin}"))
                .delay_ps
        };
        for stage in stages {
            if let Some(cell) = stage.cell_delay_ps {
                near(cell, delay(&stage.pin), ORACLE_TOLERANCE, &stage.pin);
            }
            if let (Some(pin), Some(wire)) = (&stage.load_pin, stage.wire_delay_ps) {
                near(wire, delay(pin), ORACLE_TOLERANCE, pin);
            }
        }
    }
}

#[test]
fn a_register_path_states_uncertainty_credit_and_margin_and_agrees_with_the_oracle() -> R<()> {
    let (_, diagnostics) = fixture("reg_to_reg", "clocks/source_latency_early_late.sdc")?;
    let oracle = parse_report(&fs::read_to_string(harness_file(
        "reg_to_reg.source_latency_early_late.txt",
    ))?)?;
    for (of, analysis) in [
        (&diagnostics.setup, ReportAnalysis::Max),
        (&diagnostics.hold, ReportAnalysis::Min),
    ] {
        for path in &of.worst_paths {
            let expected = oracle
                .paths
                .iter()
                .find(|p| p.endpoint == path.endpoint && p.analysis == analysis)
                .ok_or("the oracle has no such path")?;
            agrees_with(path, expected);
        }
    }

    let setup = find(&diagnostics.setup.worst_paths, "ff2/D");
    assert_eq!(setup.margins.uncertainty_ps, Some(-5.0));
    assert_eq!(setup.margins.reconvergence_credit_ps, Some(4.0));
    assert!(matches!(setup.margins.check, Some((CheckKind::Setup, d)) if d < 0.0));
    assert_eq!(setup.margins.path_delay_ps, None);
    // Launch late, capture early.
    near(
        setup.launch_clock_latency_ps.ok_or("no latency")?,
        12.0 + 22.7,
        ORACLE_TOLERANCE,
        "launch latency",
    );
    near(
        setup.capture.clock_latency_ps.ok_or("no latency")?,
        8.0 + 26.3,
        ORACLE_TOLERANCE,
        "capture latency",
    );
    let kinds: Vec<_> = setup.stages.iter().map(|stage| stage.kind).collect();
    use StageKind::{Clock, Data};
    assert_eq!(kinds, [Clock, Clock, Data, Data, Data]);
    let port = &setup.stages[0];
    assert_eq!(
        (port.pin.as_str(), &port.cell, &port.arc),
        ("clk", &None, &None)
    );
    assert_eq!(port.cell_delay_ps, None);
    let launch = &setup.stages[2];
    assert_eq!(launch.cell.as_deref(), Some("DFF"));
    assert_eq!(
        launch.arc.as_ref().map(|a| a.from_pin.as_str()),
        Some("ff1/CK")
    );
    assert_eq!(launch.load_pin.as_deref(), Some("u1/A"));

    let hold = find(&diagnostics.hold.worst_paths, "ff2/D");
    assert_eq!(hold.margins.uncertainty_ps, Some(7.0));
    assert_eq!(hold.margins.reconvergence_credit_ps, Some(-4.0));
    assert!(matches!(hold.margins.check, Some((CheckKind::Hold, _))));
    Ok(())
}

#[test]
fn spef_wire_delay_is_apart_from_cell_delay() -> R<()> {
    let (result, diagnostics) = fixture("rc_pipeline", "rc_pipeline.sdc")?;
    check_all(&result, &diagnostics);
    let stages = diagnostics
        .setup
        .worst_paths
        .iter()
        .flat_map(|path| &path.stages);
    assert!(stages
        .clone()
        .any(|stage| stage.wire_delay_ps.is_some_and(|wire| wire > 0.0)));
    assert!(stages
        .clone()
        .any(|stage| stage.cell_delay_ps.is_some_and(|cell| cell > 0.0)));
    Ok(())
}

#[test]
fn output_delay_and_max_delay_paths_add_up() -> R<()> {
    let (_, baseline) = fixture("reg_to_reg", "reg_to_reg.sdc")?;
    let output = find(&baseline.setup.worst_paths, "dout");
    adds_up(output, Analysis::Max);
    assert_eq!(output.margins.check, Some((CheckKind::OutputDelay, -10.0)));
    assert!(output.capture.stages.is_empty());

    let (_, bounded) = fixture("reg_to_reg", "exceptions/delay_register.sdc")?;
    let mut count = 0;
    for (of, analysis) in [
        (&bounded.setup, Analysis::Max),
        (&bounded.hold, Analysis::Min),
    ] {
        for path in &of.worst_paths {
            if path.margins.path_delay_ps.is_some() {
                adds_up(path, analysis);
                count += 1;
            }
        }
    }
    assert!(count > 0, "no bounded path");
    Ok(())
}

#[test]
fn a_path_through_a_transparent_latch_adds_up() -> R<()> {
    let (result, diagnostics) = latches()?;
    check_all(&result, &diagnostics);
    assert!(diagnostics
        .setup
        .worst_paths
        .iter()
        .any(|path| !path.borrows.is_empty()));
    Ok(())
}

/// Data that reaches a shut latch waits for it to open, and that wait is not
/// the delay of the arc. The design of the latch oracle with `d` arriving
/// 5 ps before `p1` opens `l1`, and an enable-to-output arc of 5 ps, so that
/// the way through `D` is the earliest.
#[test]
fn a_wait_at_a_shut_latch_is_apart_from_the_arc_delay() -> R<()> {
    let read = |file: &str| fs::read_to_string(harness_file(&format!("latches/{file}")));
    let liberty = read("latches.lib")?;
    let (data_arc, enable_arc) = liberty
        .split_once("timing_type : rising_edge;")
        .ok_or("no enable arc")?;
    let (enable_arc, rest) = enable_arc
        .split_once("rise_transition")
        .ok_or("no transition")?;
    let liberty = format!(
        "{data_arc}timing_type : rising_edge;{}rise_transition{rest}",
        enable_arc
            .replace("1.0, 1.0\"", "5.0, 5.0\"")
            .replace("\"1.0, 1.0", "\"5.0, 5.0")
    );
    let sdc = read("latches.sdc")?.replace("set_input_delay 1 ", "set_input_delay -5 ");
    with_analysis(
        &liberty,
        &read("latches.v")?,
        "latches",
        &sdc,
        |netlist, result| {
            let of = diagnostics(netlist, result, &all_paths())?;
            check_all(result, &of);
            let stage = of
                .hold
                .worst_paths
                .iter()
                .flat_map(|path| &path.stages)
                .find(|stage| stage.latch_wait_ps.is_some())
                .ok_or("nothing waited")?;
            assert_eq!(stage.pin, "l1/Q");
            assert_eq!(stage.latch_wait_ps, Some(5.0));
            assert_eq!(stage.cell_delay_ps, Some(1.0));
            Ok(())
        },
    )?;
    // A derate scales the delay of the arc, and the parts still add up.
    let derated = format!("{sdc}\nset_timing_derate -early -cell_delay 0.5\n");
    with_analysis(
        &liberty,
        &read("latches.v")?,
        "latches",
        &derated,
        |netlist, result| {
            let of = diagnostics(netlist, result, &all_paths())?;
            check_all(result, &of);
            let stage = of
                .hold
                .worst_paths
                .iter()
                .flat_map(|path| &path.stages)
                .find(|stage| stage.pin == "l1/Q" && stage.latch_wait_ps.is_some())
                .ok_or("nothing waited")?;
            assert_eq!(stage.latch_wait_ps, Some(5.0));
            assert_eq!(stage.cell_delay_ps, Some(0.5));
            Ok(())
        },
    )
}

#[test]
fn bins_are_closed_below_and_count_every_endpoint() -> R<()> {
    let library = fs::read_to_string(fixtures::cells())?;
    let read = |file: &str| fs::read_to_string(fixtures::ALL[2].dir().join(file));
    with_analysis(
        &library,
        &read("reg_to_reg.v")?,
        "reg_to_reg",
        &read("reg_to_reg.sdc")?,
        |netlist, result| {
            let mut slacks: Vec<f64> = result
                .paths
                .iter()
                .filter(|path| path.analysis == Analysis::Max)
                .map(|path| path.slack)
                .collect();
            slacks.sort_by(f64::total_cmp);
            let (least, most) = (slacks[0], slacks[slacks.len() - 1]);
            assert!(least < most);
            let histogram = |edges: Vec<f64>| -> R<Vec<usize>> {
                let options = DiagnosticsOptions {
                    bin_edges_ps: edges,
                    worst_paths: 0,
                };
                let of = diagnostics(netlist, result, &options)?;
                assert!(of.setup.worst_paths.is_empty());
                assert_eq!(of.setup.summary.worst_slack_ps, Some(least));
                Ok(of.setup.summary.histogram)
            };
            let at_most = slacks.iter().filter(|&&s| s == most).count();
            let at_least = slacks.iter().filter(|&&s| s == least).count();
            let rest = slacks.len() - at_most - at_least;
            // A slack on an edge is in the bin that starts there.
            assert_eq!(histogram(vec![least, most])?, [0, at_least + rest, at_most]);
            // Outside the edges is in the two open bins.
            assert_eq!(
                histogram(vec![least + 1e-9, most - 1e-9])?,
                [at_least, rest, at_most]
            );
            Ok(())
        },
    )
}

#[test]
fn options_outside_their_limits_are_refused() -> R<()> {
    let library = fs::read_to_string(fixtures::cells())?;
    let read = |file: &str| fs::read_to_string(fixtures::ALL[0].dir().join(file));
    with_analysis(
        &library,
        &read("inv_chain.v")?,
        "inv_chain",
        &read("inv_chain.sdc")?,
        |netlist, result| {
            let run = |bin_edges_ps: Vec<f64>, worst_paths| {
                diagnostics(
                    netlist,
                    result,
                    &DiagnosticsOptions {
                        bin_edges_ps,
                        worst_paths,
                    },
                )
                .map(|_| ())
            };
            let many = |count: usize| (0..count).map(|i| i as f64).collect::<Vec<_>>();
            assert_eq!(run(many(MAX_BIN_EDGES), MAX_WORST_PATHS), Ok(()));
            assert_eq!(
                run(many(MAX_BIN_EDGES + 1), 0),
                Err(DiagnosticsError::TooManyBinEdges {
                    count: MAX_BIN_EDGES + 1
                })
            );
            assert_eq!(
                run(vec![0.0], MAX_WORST_PATHS + 1),
                Err(DiagnosticsError::TooManyPaths {
                    count: MAX_WORST_PATHS + 1
                })
            );
            assert_eq!(run(vec![], 0), Err(DiagnosticsError::NoBinEdges));
            for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                assert_eq!(
                    run(vec![0.0, bad], 0),
                    Err(DiagnosticsError::BinEdgeNotFinite { index: 1 })
                );
            }
            for bad in [vec![0.0, 0.0], vec![1.0, 0.0]] {
                assert_eq!(
                    run(bad, 0),
                    Err(DiagnosticsError::BinEdgesNotIncreasing { index: 1 })
                );
            }
            Ok(())
        },
    )
}

/// Data reaches `ff_in` from an input with a delay; `ff_free` is tied to a
/// constant. `y` has an output delay and `z` none.
const PARTLY: &str = "module partly (clk, a, y, z);
  input clk, a;
  output y, z;
  DFF ff_in (.CK(clk), .D(a), .Q(y));
  DFF ff_free (.CK(clk), .D(1'b0), .Q(z));
endmodule
";

const PARTLY_SDC: &str = "create_clock -name clk -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk a}]
set_input_delay 5 -clock clk [get_ports a]
set_output_delay 5 -clock clk [get_ports y]
";

#[test]
fn unconstrained_endpoints_are_counted_apart() -> R<()> {
    let library = fs::read_to_string(fixtures::cells())?;
    let cut = format!("{PARTLY_SDC}set_false_path -to [get_pins ff_in/D]\n");
    // `z` has no output delay and `ff_free/D` is reached by no timed path;
    // the false path then removes `ff_in/D` as well.
    for (sdc, untimed, timed) in [
        (PARTLY_SDC, vec!["ff_free/D", "z"], vec!["ff_in/D", "y"]),
        (cut.as_str(), vec!["ff_free/D", "ff_in/D", "z"], vec!["y"]),
    ] {
        with_analysis(&library, PARTLY, "partly", sdc, |netlist, result| {
            let of = diagnostics(netlist, result, &all_paths())?;
            for (of, analysis) in [(&of.setup, Analysis::Max), (&of.hold, Analysis::Min)] {
                let names: Vec<&str> = result
                    .untimed
                    .iter()
                    .filter(|endpoint| endpoint.analysis == analysis)
                    .map(|endpoint| endpoint.pin.as_str())
                    .collect();
                assert_eq!(names, untimed, "{analysis}");
                assert_eq!(of.summary.unconstrained, untimed.len());
                assert_eq!(of.summary.constrained, timed.len());
                let mut found: Vec<&str> =
                    of.worst_paths.iter().map(|p| p.endpoint.as_str()).collect();
                found.sort_unstable();
                assert_eq!(found, timed);
            }
            Ok(())
        })?;
    }
    // With nothing constrained there is no worst slack.
    let bare = "create_clock -name clk -period 100 [get_ports clk]
set_input_transition 20 [get_ports {clk a}]
set_input_delay 5 -clock clk [get_ports a]
set_false_path -to [get_pins ff_in/D]
";
    with_analysis(&library, PARTLY, "partly", bare, |netlist, result| {
        let of = diagnostics(netlist, result, &all_paths())?;
        assert_eq!(of.setup.summary.worst_slack_ps, None);
        assert_eq!(of.setup.summary.total_negative_slack_ps, 0.0);
        assert_eq!(of.setup.summary.unconstrained, 4);
        let json = DiagnosticsReport::new("partly", &of).to_json()?;
        assert!(!json.contains("worst_slack_ps"));
        Ok(())
    })
}

/// Endpoints of equal slack come by name.
#[test]
fn equal_slacks_are_ordered_by_endpoint_name() -> R<()> {
    let library = fs::read_to_string(fixtures::cells())?;
    let verilog = "module twins (a, y, b);
  input a;
  output y, b;
  BUF u1 (.A(a), .Z(y));
  BUF u2 (.A(a), .Z(b));
endmodule
";
    let sdc = "create_clock -name v -period 100
set_input_transition 20 [get_ports a]
set_input_delay 0 -clock v [get_ports a]
set_output_delay 0 -clock v [get_ports {y b}]
";
    with_analysis(&library, verilog, "twins", sdc, |netlist, result| {
        let of = diagnostics(netlist, result, &all_paths())?;
        let paths = &of.setup.worst_paths;
        assert_eq!(paths[0].slack_ps, paths[1].slack_ps);
        let names: Vec<&str> = paths.iter().map(|p| p.endpoint.as_str()).collect();
        assert_eq!(names, ["b", "y"]);
        for path in paths {
            adds_up(path, Analysis::Max);
            assert_eq!(path.stages[0].cell, None);
            assert_eq!(path.stages[1].cell.as_deref(), Some("BUF"));
        }
        Ok(())
    })
}

#[test]
fn the_json_is_versioned_ordered_and_repeatable() -> R<()> {
    let json = || -> R<String> {
        let (_, of) = fixture("reg_to_reg", "reg_to_reg.sdc")?;
        Ok(DiagnosticsReport::new("reg_to_reg", &of).to_json()?)
    };
    let first = json()?;
    assert_eq!(first, json()?);
    let report = DiagnosticsReport::from_json(&first)?;
    assert_eq!(report.schema_version, SCHEMA_VERSION);
    let slacks: Vec<f64> = report
        .setup
        .worst_paths
        .iter()
        .map(|p| p.slack_ps)
        .collect();
    assert!(slacks.windows(2).all(|pair| pair[0] <= pair[1]));
    Ok(())
}
