//! Clock gating checks through `chronos::sta`, against the oracle: the
//! designs of the harness's own under `tests/data/opensta/clock_gating/`,
//! compared with what OpenSTA 3.1.0 printed for them. The numbers asserted
//! below are derived by hand in the `README.md` next to the designs. The
//! live test skips when `sta` is absent.

mod common;

use common::live_oracle;
use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, AnalysisOptions, TimingResult};
use chronos_harness::opensta::{parse_report, StaRun};
use chronos_harness::report::{Analysis, CheckKind, PathReport, TimingReport, Transition};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps.
const TOLERANCE: f64 = 1e-4;

/// A checked enable pin, with the slack of its setup and of its hold check.
type Enable = (&'static str, f64, f64);

/// Each design, with the enable pins that are checked.
const DESIGNS: [(&str, &[Enable]); 4] = [
    (
        "gates",
        &[("g_and/B", -42.0, -12.0), ("g_or/B", -14.0, -8.0)],
    ),
    ("latch_and", &[("g/B", -11.0, -1.0)]),
    ("icg", &[("g/EN", -50.0, -17.0)]),
    ("shared_source", &[("gate/B", 16.0, -18.0)]),
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/clock_gating")
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data_dir().join(name))?)
}

fn analyze(design: &str) -> R<TimingReport> {
    analyze_text(
        design,
        &read("clock_gating.lib")?,
        &read(&format!("{design}.v"))?,
        &read(&format!("{design}.sdc"))?,
    )
}

fn analyze_text(design: &str, liberty: &str, verilog: &str, sdc: &str) -> R<TimingReport> {
    Ok(analyze_with(design, liberty, verilog, sdc, &AnalysisOptions::default())?.0)
}

fn analyze_with(
    design: &str,
    liberty: &str,
    verilog: &str,
    sdc: &str,
    options: &AnalysisOptions,
) -> R<(TimingReport, TimingResult)> {
    let library = Library::from_ast(&parse_library(liberty)?)?;
    let modules = parse(verilog)?;
    let netlist = link(modules.module(design).ok_or("no module")?, &library)?;
    let constraints = sta::TimingConstraints::try_from(&sdc::parse(sdc, &netlist, &library)?)?;
    let result = sta::analyze_with_options(&netlist, &constraints, None, options)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((report, result))
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < TOLERANCE,
        "{actual} is not {expected}"
    );
}

fn path<'a>(
    report: &'a TimingReport,
    endpoint: &str,
    analysis: Analysis,
) -> Option<&'a PathReport> {
    report
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
}

/// The enable pins a report states a gating check at.
fn checked(report: &TimingReport) -> Vec<&str> {
    let mut pins: Vec<&str> = report
        .paths
        .iter()
        .filter(|path| {
            matches!(
                path.check,
                Some(CheckKind::GatingSetup | CheckKind::GatingHold)
            )
        })
        .map(|path| path.endpoint.as_str())
        .collect();
    pins.dedup();
    pins
}

/// Compare each enable and capture edge, accounting for the one launch
/// that OpenSTA pairs a cycle later.
fn compare(design: &str, enables: &[Enable], oracle: &TimingReport) -> R<()> {
    let report = analyze(design)?;
    assert_eq!(
        checked(&report),
        enables.iter().map(|enable| enable.0).collect::<Vec<_>>(),
        "{design}"
    );
    for &(pin, setup, hold) in enables {
        for (analysis, slack, kind) in [
            (Analysis::Max, setup, CheckKind::GatingSetup),
            (Analysis::Min, hold, CheckKind::GatingHold),
        ] {
            let ours = path(&report, pin, analysis).ok_or("no path in chronos")?;
            let theirs = path(oracle, pin, analysis).ok_or("no path in the oracle")?;
            assert_eq!(ours.check, Some(kind), "{design} {pin}");
            near(ours.slack_ps, slack);
            // The launch at 0 ps is inside the low level ending at 10 ps.
            // Chronos checks the enable at 9 ps. OpenSTA waits until 109 ps.
            let shift = match (design, pin, analysis) {
                ("gates", "g_or/B", Analysis::Min) => 100.0,
                _ => 0.0,
            };
            near(ours.slack_ps + shift, theirs.slack_ps);
            near(ours.arrival_ps + shift, theirs.arrival_ps);
            near(ours.required_ps, theirs.required_ps);
            assert_eq!(ours.clock, theirs.clock);
            let edge = |path: &PathReport| {
                let at = path.capture_points.last().expect("a capture clock path");
                let reference = path.capture_reference.expect("a capture edge");
                (at.pin.clone(), at.transition, reference.edge_ps)
            };
            let (ours, theirs) = (edge(ours), edge(theirs));
            assert_eq!((&ours.0, ours.1), (&theirs.0, theirs.1), "{design} {pin}");
            near(ours.2, theirs.2);
        }
    }
    Ok(())
}

#[test]
fn compare_gating_checks_with_captured_reports() -> R<()> {
    for (design, enables) in DESIGNS {
        compare(
            design,
            enables,
            &parse_report(&read(&format!("{design}.txt"))?)?,
        )?;
    }
    Ok(())
}

/// The data-only copy of the AND and the gate with a tied enable are checked
/// by neither tool.
#[test]
fn a_data_only_gate_and_a_constant_enable_are_not_checked() -> R<()> {
    let report = analyze("gates")?;
    let oracle = parse_report(&read("gates.txt")?)?;
    for pin in ["g_data/B", "g_tied/B"] {
        for analysis in [Analysis::Min, Analysis::Max] {
            assert!(path(&report, pin, analysis).is_none(), "{pin}");
            assert!(path(&oracle, pin, analysis).is_none(), "{pin}");
        }
    }
    Ok(())
}

#[track_caller]
fn check_slacks(report: &TimingReport, pin: &str, setup: f64, hold: f64) {
    for (analysis, kind, slack) in [
        (Analysis::Max, CheckKind::GatingSetup, setup),
        (Analysis::Min, CheckKind::GatingHold, hold),
    ] {
        let path = path(report, pin, analysis).unwrap_or_else(|| panic!("no {kind} at {pin}"));
        assert_eq!(path.check, Some(kind));
        near(path.slack_ps, slack);
    }
}

#[test]
fn clock_gating_and_pulse_width_limits_are_both_checked() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let verilog = read("gates.v")?;
    let sdc = read("gates.sdc")?;
    for limits in [
        "min_pulse_width_high : 1; min_pulse_width_low : 1;",
        r#"timing () {
            timing_type : min_pulse_width;
            related_pin : "A";
            rise_constraint ( scalar ) { values ( "1" ); }
            fall_constraint ( scalar ) { values ( "1" ); }
        }"#,
    ] {
        let liberty = liberty.replacen(
            "capacitance : 1.0; }",
            &format!("capacitance : 1.0; {limits} }}"),
            1,
        );
        let report = analyze_text("gates", &liberty, &verilog, &sdc)?;
        let limits = report
            .clock_limits
            .as_ref()
            .ok_or("no pulse-width results")?;
        let rows: Vec<_> = limits
            .checks
            .iter()
            .filter(|row| row.pin == "g_and/A")
            .collect();
        assert_eq!(rows.len(), 2);
        for (row, (kind, width)) in rows
            .into_iter()
            .zip([("high_pulse", 40.0), ("low_pulse", 60.0)])
        {
            assert_eq!(row.kind, kind);
            near(row.required_ps, 1.0);
            near(row.actual_ps, width);
        }
        check_slacks(&report, "g_and/B", -42.0, -12.0);
    }
    Ok(())
}

#[test]
fn a_forwarded_ideal_clock_is_a_clock_consumer_even_with_an_output_delay() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let verilog = read("gates.v")?;
    let sdc = read("gates.sdc")?;
    let sdc = format!(
        "{sdc}\ncreate_generated_clock -name forwarded -source [get_ports clk] -divide_by 1 [get_ports data]"
    );
    for sdc in [sdc.replace("q_tied data", "q_tied"), sdc] {
        let report = analyze_text("gates", &liberty, &verilog, &sdc)?;
        check_slacks(&report, "g_data/B", -42.0, -12.0);
        for analysis in [Analysis::Max, Analysis::Min] {
            let capture = path(&report, "g_data/B", analysis).map(|path| path.clock.as_str());
            assert_eq!(capture, Some("clk"));
        }
    }
    Ok(())
}

#[test]
fn a_gate_without_an_output_function_is_unchecked_until_its_level_is_set() -> R<()> {
    let liberty = read("clock_gating.lib")?.replacen(r#"function : "A&B";"#, "", 1);
    let verilog = read("gates.v")?;
    let sdc = read("gates.sdc")?;
    let report = analyze_text("gates", &liberty, &verilog, &sdc)?;
    for analysis in [Analysis::Max, Analysis::Min] {
        assert!(path(&report, "g_and/B", analysis).is_none());
    }
    assert_eq!(report.unchecked_clock_gates.len(), 1);
    assert_eq!(report.unchecked_clock_gates[0].enable, "g_and/B");
    assert_eq!(report.unchecked_clock_gates[0].clock, "g_and/A");

    let sdc = format!("{sdc}\nset_clock_gating_check -setup 4 -high [get_cells g_and]");
    let report = analyze_text("gates", &liberty, &verilog, &sdc)?;
    assert!(report.unchecked_clock_gates.is_empty());
    check_slacks(&report, "g_and/B", -42.0, -12.0);
    Ok(())
}

#[test]
fn all_clock_outputs_contribute_regardless_of_their_liberty_order() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let (and_cell, _) = liberty.split_once("  cell ( OR2 )").ok_or("no OR2 cell")?;
    let (_, and_output) = and_cell
        .split_once("    pin ( Z )")
        .ok_or("no AND2/Z pin")?;
    let (and_output, _) = and_output
        .rsplit_once("\n  }")
        .ok_or("no end of AND2 cell")?;
    let and_output = format!("    pin ( Z ){and_output}\n");
    let or_output = and_output
        .replace("pin ( Z )", "pin ( Y )")
        .replace("A&B", "A|B");
    let verilog = read("gates.v")?
        .replace(".Z(gand) );", ".Z(gand), .Y(gor) );")
        .lines()
        .filter(|line| !line.contains("OR2  g_or"))
        .collect::<Vec<_>>()
        .join("\n");
    let sdc = read("gates.sdc")?;
    let (sdc, _) = sdc
        .split_once("set_clock_gating_check -fall")
        .ok_or("no pin margin")?;
    let except_setup = format!("{sdc}\nset_false_path -setup -rise_to [get_clocks clk]");
    let except_rise = format!("{sdc}\nset_false_path -rise_to [get_clocks clk]");
    for outputs in [
        format!("{and_output}{or_output}"),
        format!("{or_output}{and_output}"),
    ] {
        let liberty = liberty.replacen(&and_output, &outputs, 1);
        let report = analyze_text("gates", &liberty, &verilog, sdc)?;
        // The AND wins setup. The OR wins hold, with the enable at -55 ps
        // required to hold through the rise at 10 ps plus the 7 ps margin.
        check_slacks(&report, "g_and/B", -42.0, -72.0);
        // Cutting only setup leaves the OR's hold check on the same rise.
        let report = analyze_text("gates", &liberty, &verilog, &except_setup)?;
        check_slacks(&report, "g_and/B", -2.0, -72.0);
        // Suppress the rise so the OR wins setup and the AND wins hold.
        let report = analyze_text("gates", &liberty, &verilog, &except_rise)?;
        check_slacks(&report, "g_and/B", -2.0, -12.0);
    }

    let unknown_output = or_output.replace(r#"function : "A|B";"#, "");
    let mixed = liberty.replacen(&and_output, &format!("{and_output}{unknown_output}"), 1);
    let report = analyze_text("gates", &mixed, &verilog, sdc)?;
    check_slacks(&report, "g_and/B", -42.0, -12.0);
    assert_eq!(report.unchecked_clock_gates.len(), 1);
    assert_eq!(report.unchecked_clock_gates[0].enable, "g_and/B");

    // If only the OR clocks a register, it supplies both reference edges.
    let liberty = liberty.replacen(&and_output, &format!("{and_output}{or_output}"), 1);
    let verilog = verilog.replace(".CK(gand)", ".CK(gor)");
    let report = analyze_text("gates", &liberty, &verilog, sdc)?;
    check_slacks(&report, "g_and/B", -2.0, -72.0);
    Ok(())
}

/// The enable is launched by the edge that opens the gate, or by the one that
/// closes it, and has to hold past the closing edge of that same level. The
/// 3 ps its launch shares with the clock of the gate come back once, and hide
/// neither violation.
#[test]
fn a_launch_while_the_gate_is_open_holds_to_the_end_of_that_level() -> R<()> {
    let rise = read("shared_source.sdc")?;
    let fall = rise.replace(
        "set_input_delay 2 -clock g ",
        "set_input_delay 2 -clock g -clock_fall ",
    );
    assert_ne!(rise, fall);
    for (sdc, clock_reconvergence, hold, setup) in [
        (&rise, true, [6.0, 24.0, -18.0], [9.0, 25.0, 16.0]),
        (&rise, false, [6.0, 27.0, -21.0], [9.0, 22.0, 13.0]),
        (&fall, true, [16.0, 24.0, -8.0], [19.0, 25.0, 6.0]),
        (&fall, false, [16.0, 27.0, -11.0], [19.0, 22.0, 3.0]),
    ] {
        check_shared_source(sdc, clock_reconvergence, hold, setup)?;
    }
    Ok(())
}

/// The arrival, the required time and the slack of the hold and of the setup
/// check of `shared_source` under `sdc`. The port and the pin of the enable
/// state the slack of the path.
#[track_caller]
fn check_shared_source(
    sdc: &str,
    clock_reconvergence: bool,
    hold: [f64; 3],
    setup: [f64; 3],
) -> R<()> {
    check_enable(
        &read("shared_source.v")?,
        sdc,
        clock_reconvergence,
        (Some(CheckKind::GatingHold), hold),
        (Some(CheckKind::GatingSetup), setup),
    )
}

/// The same for the gate of `verilog`, with the kind of each check: `None`
/// where a path delay bound is timed in its place, without a capture clock.
#[track_caller]
fn check_enable(
    verilog: &str,
    sdc: &str,
    clock_reconvergence: bool,
    hold: (Option<CheckKind>, [f64; 3]),
    setup: (Option<CheckKind>, [f64; 3]),
) -> R<()> {
    let options = AnalysisOptions {
        clock_reconvergence,
        ..AnalysisOptions::default()
    };
    let (report, result) = analyze_with(
        "shared_source",
        &read("clock_gating.lib")?,
        verilog,
        sdc,
        &options,
    )?;
    for (analysis, under, (kind, times)) in [
        (Analysis::Min, sta::Analysis::Min, hold),
        (Analysis::Max, sta::Analysis::Max, setup),
    ] {
        let path = path(&report, "gate/B", analysis).ok_or("no path to the enable")?;
        assert_eq!(path.check, kind);
        assert_eq!(path.clock.is_empty(), kind.is_none());
        assert_eq!(path.capture_points.is_empty(), kind.is_none());
        near(path.arrival_ps, times[0]);
        near(path.required_ps, times[1]);
        near(path.slack_ps, times[2]);
        for pin in ["en", "gate/B"] {
            let at = result
                .slacks
                .iter()
                .find(|at| at.pin == pin && at.analysis == under)
                .ok_or("no slack at the pin")?;
            near(at.slack, times[2]);
        }
    }
    Ok(())
}

/// A clock that is high for its whole period has both edges at one point of
/// it, as one that is never high has. The first holds its enable for the
/// period, the second for no time. Every number is OpenSTA 3.1.0's.
#[test]
fn a_clock_high_for_its_whole_period_holds_its_enable_for_the_period() -> R<()> {
    let sdc = |how: &str, launch: &str| -> R<String> {
        let mut sdc = read("shared_source.sdc")?;
        for (from, to) in [
            ("-period 20 ", "-period 40 "),
            ("-divide_by 1", how),
            ("-hold 10", "-hold 1"),
            ("set_input_delay 2 -clock g", launch),
        ] {
            assert_eq!(sdc.matches(from).count(), 1, "{from}");
            sdc = sdc.replace(from, to);
        }
        Ok(sdc)
    };
    let full = "-multiply_by 2 -duty_cycle 100";
    let never = "-multiply_by 2 -duty_cycle 100 -invert";
    let most = "-multiply_by 2 -duty_cycle 99";
    let rise = "set_input_delay 2 -clock g";
    let fall = "set_input_delay 2 -clock g -clock_fall";
    let (setup, uncredited) = ([9.0, 25.0, 16.0], [9.0, 22.0, 13.0]);
    for launch in [rise, fall] {
        let full = sdc(full, launch)?;
        check_shared_source(&full, true, [6.0, 25.0, -19.0], setup)?;
        check_shared_source(&full, false, [6.0, 28.0, -22.0], uncredited)?;
        let never = sdc(never, launch)?;
        check_shared_source(&never, true, [6.0, 5.0, 1.0], setup)?;
        check_shared_source(&never, false, [6.0, 8.0, -2.0], uncredited)?;
    }
    let most = sdc(most, rise)?;
    check_shared_source(&most, true, [6.0, 24.8, -18.8], setup)?;
    check_shared_source(&most, false, [6.0, 27.8, -21.8], uncredited)?;
    Ok(())
}

/// `text` with each of `edits` made in the one place it applies to.
#[track_caller]
fn edited(text: &str, edits: &[(&str, &str)]) -> String {
    edits.iter().fold(text.to_owned(), |text, (from, to)| {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text.replace(from, to)
    })
}

const MAX_ENABLE: &str = "set_max_delay 18 -from [get_ports en]\n";
const MIN_ENABLE: &str = "set_min_delay 18 -from [get_ports en]\n";
const ENABLE: &str = "set_input_delay 2 -clock g [get_ports en]";

fn late_enable() -> R<String> {
    Ok(edited(
        &read("shared_source.sdc")?,
        &[(
            ENABLE,
            "set_input_delay 14 -clock g -clock_fall [get_ports en]",
        )],
    ))
}

/// A path delay bound takes the place of the check inferred at an enable: no
/// latency, credit, uncertainty or margin of the gate's clock moves it, and
/// the check of the other analysis stays. The bound decides which input delay
/// is the worst. Every number is OpenSTA 3.1.0's.
#[test]
fn a_path_delay_bound_replaces_the_inferred_check() -> R<()> {
    const VIRTUAL: &str = "create_clock -name v -period 20\n";
    let verilog = read("shared_source.v")?;
    let base = late_enable()?;
    let competing =
        format!("{VIRTUAL}set_input_delay -max 19 -clock v -add_delay [get_ports en]\n");
    let max = (None, [21.0, 18.0, -3.0]);
    let min = (None, [18.0, 18.0, 0.0]);
    for clock_reconvergence in [true, false] {
        // What the ordinary checks require without the credit, and with it.
        let credit = if clock_reconvergence { 3.0 } else { 0.0 };
        let hold = |margin: f64| {
            let required = 27.0 - credit + margin;
            (
                Some(CheckKind::GatingHold),
                [28.0, required, 28.0 - required],
            )
        };
        let setup = (
            Some(CheckKind::GatingSetup),
            [31.0, 22.0 + credit, credit - 9.0],
        );
        for (more, hold, setup) in [
            (MAX_ENABLE.to_owned(), hold(0.0), max),
            (MIN_ENABLE.to_owned(), min, setup),
            (format!("{MAX_ENABLE}{MIN_ENABLE}"), min, max),
            (format!("{MAX_ENABLE}{competing}"), hold(0.0), max),
            (
                format!("{MAX_ENABLE}set_clock_uncertainty 2 [get_clocks g]\n"),
                hold(2.0),
                max,
            ),
        ] {
            let sdc = format!("{base}\n{more}");
            check_enable(&verilog, &sdc, clock_reconvergence, hold, setup)?;
        }
    }

    // With no capture clock, the groups of the clocks leave nothing out.
    let sdc = edited(
        &read("shared_source.sdc")?,
        &[(
            ENABLE,
            &format!("{VIRTUAL}set_input_delay 19 -clock v [get_ports en]"),
        )],
    );
    let sdc =
        format!("{sdc}\n{MAX_ENABLE}set_clock_groups -asynchronous -group {{g m}} -group v\n");
    let report = analyze_text("shared_source", &read("clock_gating.lib")?, &verilog, &sdc)?;
    let bounded = path(&report, "gate/B", Analysis::Max).ok_or("no bounded path")?;
    assert_eq!(bounded.check, None);
    near(bounded.slack_ps, -1.0);
    assert!(path(&report, "gate/B", Analysis::Min).is_none());
    Ok(())
}

/// A standalone bound has no capture clock or check on the path, but
/// competes with all other paths to the same gate in the corner summary.
#[test]
fn merged_gate_slacks_include_standalone_bounds() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let library = Library::from_ast(&parse_library(&liberty)?)?;
    // The buffer takes 2 ps instead of 3 ps at the fast corner. The
    // min bound is worse there and the max bound is worse at typical.
    let fast = liberty.replace(r#"values ( "3.0" )"#, r#"values ( "2.0" )"#);
    let fast = Library::from_ast(&parse_library(&fast)?)?;
    let verilog = read("shared_source.v")?;
    let modules = parse(&verilog)?;
    let module = modules.module("shared_source").ok_or("no module")?;
    let netlist = link(module, &library)?;
    let corners = [
        sta::Corner::new("typical", &library),
        sta::Corner::new("fast", &fast),
    ];
    let base = late_enable()?;
    // The fall still has a setup check with +3 ps slack. The bound
    // on the rise gives -3 ps and must win.
    let mixed = "set_max_delay 18 -rise_from [get_ports en]\n\
                 set_input_delay -max -fall 5 -clock g -clock_fall [get_ports en]";
    for (extra, hold, setup) in [
        (MAX_ENABLE, 4.0, (-3.0, "typical")),
        (MIN_ENABLE, -1.0, (-6.0, "fast")),
        (
            &format!("{MAX_ENABLE}{MIN_ENABLE}"),
            -1.0,
            (-3.0, "typical"),
        ),
        (mixed, 4.0, (-3.0, "typical")),
    ] {
        let sdc = sdc::parse(&format!("{base}\n{extra}\n"), &netlist, &library)?;
        let constraints = sta::TimingConstraints::try_from(&sdc)?;
        let result = sta::analyze_corners(module, &constraints, &corners)?;
        for (analysis, kind, (slack, corner)) in [
            (
                sta::Analysis::Min,
                sta::CheckKind::GatingHold,
                (hold, "fast"),
            ),
            (sta::Analysis::Max, sta::CheckKind::GatingSetup, setup),
        ] {
            let row = result
                .merged
                .get("gate/B", kind, analysis)
                .unwrap_or_else(|| panic!("missing {kind} under {extra}"));
            near(row.slack, slack);
            assert_eq!(row.corner, corner);
        }
    }
    Ok(())
}

#[test]
fn a_false_path_to_a_clock_spares_the_clockless_gate_bound() -> R<()> {
    let verilog = read("shared_source.v")?;
    let base = late_enable()?;
    let liberty = read("clock_gating.lib")?;
    for (bound, flag, analysis, slack) in [
        (MAX_ENABLE, "-setup", Analysis::Max, -3.0),
        (MIN_ENABLE, "-hold", Analysis::Min, 0.0),
    ] {
        let cut = format!("set_false_path {flag} -from [get_ports en]");
        let sdc = format!("{base}\n{bound}{cut} -to [get_clocks g]\n");
        let report = analyze_text("shared_source", &liberty, &verilog, &sdc)?;
        let bounded = path(&report, "gate/B", analysis).ok_or("missing bound")?;
        assert_eq!(bounded.check, None);
        near(bounded.slack_ps, slack);
        // Cutting the data path removes even the bound. Cutting just the
        // capture clock removes the ordinary check when there is no bound.
        for sdc in [
            format!("{base}\n{bound}{cut}\n"),
            format!("{base}\n{cut} -to [get_clocks g]\n"),
        ] {
            let report = analyze_text("shared_source", &liberty, &verilog, &sdc)?;
            assert!(path(&report, "gate/B", analysis).is_none());
        }
    }
    Ok(())
}

/// A check the library states keeps its clock, its credit and its margin
/// under a path delay bound, at a register and at an integrated gate. Every
/// number is OpenSTA 3.1.0's.
#[test]
fn a_path_delay_bound_keeps_the_checks_of_the_library() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let verilog = read("shared_source.v")?;
    let integrated = edited(
        &verilog,
        &[(
            "AND2 gate ( .A(cb), .B(en), .Z(gclk) )",
            "ICG gate ( .CK(cb), .EN(en), .GCLK(gclk) )",
        )],
    );
    let sdc = read("shared_source.sdc")?;
    let late = late_enable()?;
    for (verilog, sdc, port, pin, hold, setup) in [
        (
            &verilog,
            &sdc,
            "d",
            "cap/D",
            [14.0, 26.0, -12.0],
            [17.0, 23.0, 6.0],
        ),
        (
            &integrated,
            &late,
            "en",
            "gate/EN",
            [18.0, 39.0, -21.0],
            [21.0, 13.0, -8.0],
        ),
    ] {
        let sdc = format!(
            "{sdc}\nset_max_delay 18 -from [get_ports {port}]\n\
             set_min_delay 18 -from [get_ports {port}]\n"
        );
        let report = analyze_text("shared_source", &liberty, verilog, &sdc)?;
        for (analysis, times) in [(Analysis::Min, hold), (Analysis::Max, setup)] {
            let path = path(&report, pin, analysis).ok_or("no library check")?;
            assert_eq!(path.clock, "g");
            near(path.arrival_ps, times[0]);
            near(path.required_ps, times[1]);
            near(path.slack_ps, times[2]);
        }
    }
    Ok(())
}

/// An inverter before an AND makes the gate close on the rise of the
/// waveform. The level its enable holds through is the same whether or not
/// the inverted clock has a name of its own. The numbers are OpenSTA 3.1.0's
/// for the named clock.
#[test]
fn an_inverted_clock_holds_through_the_level_at_the_gate() -> R<()> {
    const FALL: &str = "set_input_delay 2 -clock g -clock_fall [get_ports en]";
    const NAMED: &str = "
create_generated_clock -name h -source [get_pins cbuf/Z] -master_clock g -combinational -invert [get_pins uinv/Z]
set_propagated_clock [get_clocks h]
";
    let verilog = edited(
        &read("shared_source.v")?,
        &[(
            "AND2 gate ( .A(cb),",
            "wire cbn;\n  INV uinv ( .A(cb), .Z(cbn) );\n  AND2 gate ( .A(cbn),",
        )],
    );
    let sdc = edited(
        &read("shared_source.sdc")?,
        &[(
            "set_input_delay 10 -clock g [get_ports d]",
            "set_input_delay 5 -clock g [get_ports d]",
        )],
    );
    let duty = |how: &str| {
        edited(
            &sdc,
            &[
                ("-period 20 ", "-period 40 "),
                ("-divide_by 1", how),
                ("-hold 10", "-hold 1"),
            ],
        )
    };
    let thirty = duty("-multiply_by 2 -duty_cycle 30");
    // The gate never opens, and never closes.
    let never = duty("-multiply_by 2 -duty_cycle 100");
    let full = duty("-multiply_by 2 -duty_cycle 100 -invert");
    for (sdc, launch, hold, setup) in [
        (&sdc, FALL, [16.0, 35.0, -19.0], [19.0, 36.0, 17.0]),
        (&sdc, ENABLE, [6.0, 15.0, -9.0], [9.0, 16.0, 7.0]),
        (&thirty, FALL, [12.0, 26.0, -14.0], [15.0, 32.0, 17.0]),
        (&thirty, ENABLE, [6.0, 6.0, 0.0], [9.0, 12.0, 3.0]),
        (&never, FALL, [6.0, 6.0, 0.0], [9.0, 26.0, 17.0]),
        (&never, ENABLE, [6.0, 6.0, 0.0], [9.0, 26.0, 17.0]),
        (&full, FALL, [6.0, 26.0, -20.0], [9.0, 26.0, 17.0]),
        (&full, ENABLE, [6.0, 26.0, -20.0], [9.0, 26.0, 17.0]),
    ] {
        let sdc = edited(sdc, &[(ENABLE, launch)]);
        for sdc in [format!("{sdc}{NAMED}"), sdc] {
            let [arrival, required, slack] = hold;
            let [late, needed, left] = setup;
            check_enable(
                &verilog,
                &sdc,
                true,
                (Some(CheckKind::GatingHold), hold),
                (Some(CheckKind::GatingSetup), setup),
            )?;
            // The 3 ps of the source latency are all the credit there is.
            check_enable(
                &verilog,
                &sdc,
                false,
                (
                    Some(CheckKind::GatingHold),
                    [arrival, required + 3.0, slack - 3.0],
                ),
                (
                    Some(CheckKind::GatingSetup),
                    [late, needed - 3.0, left - 3.0],
                ),
            )?;
        }
    }
    Ok(())
}

/// `shared_source` with an OR for its gate, and with the same function made
/// of a NAND with both inputs inverted.
fn or_and_nand() -> R<[String; 2]> {
    let verilog = read("shared_source.v")?;
    let or = edited(&verilog, &[("AND2 gate", "OR2 gate")]);
    let nand = edited(
        &verilog,
        &[(
            "AND2 gate ( .A(cb), .B(en),",
            "wire nb, ne;
             INV u1 (.A(cb), .Z(nb));
             INV u2 (.A(en), .Z(ne));
             NAND2 gate ( .A(nb), .B(ne),",
        )],
    );
    Ok([or, nand])
}

/// An OR and a NAND with both inputs inverted must agree. The inverters
/// add 1 ps to each input, whether or not the inverted clock has a name.
#[test]
fn an_or_holds_a_falling_edge_launch_until_the_next_rise() -> R<()> {
    let [or, nand] = or_and_nand()?;
    let sdc = edited(
        &read("shared_source.sdc")?,
        &[(
            ENABLE,
            "set_input_delay 2.5 -rise -clock g -clock_fall [get_ports en]",
        )],
    );
    let named = format!(
        "{sdc}\ncreate_generated_clock -name h -source [get_pins cbuf/Z] \
         -master_clock g -combinational -invert [get_pins u1/Z]\n\
         set_propagated_clock [get_clocks h]\n"
    );
    let cases = [(&or, &sdc, 0.0), (&nand, &sdc, 1.0), (&nand, &named, 1.0)];
    for (design, constraints, delay) in cases {
        for (enabled, credit) in [(true, 3.0), (false, 0.0)] {
            check_enable(
                design,
                constraints,
                enabled,
                (
                    Some(CheckKind::GatingHold),
                    [16.5 + delay, 37.0 + delay - credit, -20.5 + credit],
                ),
                (
                    Some(CheckKind::GatingSetup),
                    [19.5 + delay, 32.0 + delay + credit, 12.5 + credit],
                ),
            )?;
        }
    }
    Ok(())
}

/// A fall at 30 ps of a 20 ps period opens the level the rise at 40 ps
/// closes, as the fall at 10 ps does before the rise at 20 ps: moving the
/// fall by one period changes no hold check at the gate.
#[test]
fn a_fall_past_the_period_still_opens_the_low_level_of_an_or() -> R<()> {
    let [or, nand] = or_and_nand()?;
    let sdc = edited(
        &read("shared_source.sdc")?,
        &[
            ("-divide_by 1", "-edges {1 2 3} -edge_shift {0 20 0}"),
            (
                ENABLE,
                "set_input_delay 2.5 -rise -clock g -clock_fall [get_ports en]",
            ),
        ],
    );
    let named = format!(
        "{sdc}\ncreate_generated_clock -name h -source [get_pins cbuf/Z] \
         -master_clock g -edges {{2 3 4}} -edge_shift {{0 20 0}} [get_pins u1/Z]\n\
         set_propagated_clock [get_clocks h]\n"
    );
    for (design, constraints, delay) in [(&or, &sdc, 0.0), (&nand, &sdc, 1.0), (&nand, &named, 1.0)]
    {
        for (enabled, credit) in [(true, 3.0), (false, 0.0)] {
            check_enable(
                design,
                constraints,
                enabled,
                (
                    Some(CheckKind::GatingHold),
                    [16.5 + delay, 37.0 + delay - credit, -20.5 + credit],
                ),
                (
                    Some(CheckKind::GatingSetup),
                    [19.5 + delay, 32.0 + delay + credit, 12.5 + credit],
                ),
            )?;
        }
    }
    Ok(())
}

/// The hold slack of an ideal gate without margins, which is the launch edge
/// less the capture edge: `cells` are the buffer and the gate of
/// `shared_source`, `clock` the waveform of `c` and what follows from it, and
/// `launch` the clock options of the enable's input delay.
fn hold_slack(cells: [&str; 2], clock: &str, launch: &str) -> R<f64> {
    let verilog = read("shared_source.v")?
        .replace("BUF  cbuf", &format!("{} cbuf", cells[0]))
        .replace("AND2 gate", &format!("{} gate", cells[1]));
    let sdc = format!(
        "create_clock -name c -period 100 -waveform {clock}
         set_input_transition 1 [get_ports {{clk en d}}]
         set_input_delay 0 {launch} [get_ports en]
         set_input_delay 0 -clock c [get_ports d]
         set_output_delay 0 -clock c [get_ports q]
         set_clock_gating_check -setup 0 -hold 0"
    );
    let report = analyze_text("shared_source", &read("clock_gating.lib")?, &verilog, &sdc)?;
    Ok(path(&report, "gate/B", Analysis::Min)
        .ok_or("no hold check")?
        .slack_ps)
}

/// Each slack is the one OpenSTA 3.1.0 printed for the same constraints.
#[test]
fn a_hold_against_the_fall_of_a_waveform_covers_the_high_level_before_it() -> R<()> {
    const AND: [&str; 2] = ["BUF", "AND2"];
    let early = "{0 50} [get_ports clk]";
    let late = "{10 50} [get_ports clk]";
    let second = |wave: &str, period: u32, edges: &str| {
        format!("{wave}\ncreate_clock -name v -period {period} -waveform {edges}")
    };
    let generated = |wave: &str, how: &str| {
        format!(
            "{wave}\ncreate_generated_clock -name g -source [get_ports clk] \
             -master_clock c {how} [get_pins cbuf/Z]"
        )
    };
    let cycles =
        |more: &str| format!("{early}\nset_multicycle_path 2 -setup -to [get_pins gate/B]\n{more}");
    for (cells, clock, launch, slack) in [
        // The level opens, is open, closes, and is shut.
        (AND, early.to_owned(), "-clock c", -50.0),
        (AND, second(early, 100, "{20 70}"), "-clock v", -30.0),
        (AND, early.to_owned(), "-clock c -clock_fall", 0.0),
        (AND, second(early, 100, "{60 80}"), "-clock v", 10.0),
        // Launched before the level opens, so the level before is checked.
        (AND, second(late, 100, "{0 50}"), "-clock v", 50.0),
        // The worst pair of the common period.
        (AND, second(early, 50, "{0 25}"), "-clock v", -50.0),
        (
            AND,
            second(early, 200, "{0 100}"),
            "-clock v -clock_fall",
            -50.0,
        ),
        (
            AND,
            second(early, 150, "{0 75}"),
            "-clock v -clock_fall",
            -25.0,
        ),
        // The waveform of a generated clock, also one that is high at zero.
        (AND, generated(early, "-divide_by 2"), "-clock c", -100.0),
        (
            AND,
            generated(late, "-divide_by 1 -invert"),
            "-clock g",
            -60.0,
        ),
        // High for the whole period, and for longer than it.
        (
            AND,
            "{0 100} [get_ports clk]".to_owned(),
            "-clock c",
            -100.0,
        ),
        (
            AND,
            "{10 110} [get_ports clk]".to_owned(),
            "-clock c -clock_fall",
            -100.0,
        ),
        (
            AND,
            second("{0 130} [get_ports clk]", 100, "{60 110}"),
            "-clock v -clock_fall",
            -120.0,
        ),
        (
            AND,
            generated(late, "-edges {1 2 3} -edge_shift {0 80 0}"),
            "-clock g -clock_fall",
            -100.0,
        ),
        (
            AND,
            generated(late, "-multiply_by 3 -duty_cycle 100"),
            "-clock g",
            -100.0 / 3.0,
        ),
        // Never high.
        (
            AND,
            generated(late, "-multiply_by 3 -duty_cycle 100 -invert"),
            "-clock g",
            0.0,
        ),
        // The clock is inverted on its way to an OR: the same level of `c`.
        (["INV", "OR2"], late.to_owned(), "-clock c", -40.0),
        // A multicycle path counts from the same pair.
        (AND, cycles(""), "-clock c", -150.0),
        (
            AND,
            cycles("set_multicycle_path 1 -hold -to [get_pins gate/B]"),
            "-clock c",
            -50.0,
        ),
    ] {
        let found = hold_slack(cells, &clock, launch)?;
        assert!(
            (found - slack).abs() < TOLERANCE,
            "{cells:?} {clock} {launch}: {found} is not {slack}"
        );
    }
    Ok(())
}

/// The low level runs from the fall through the next rise. The rise
/// itself has no time left to hold, and a launch just before the fall
/// still pairs with the previous rise.
#[test]
fn a_hold_against_the_rise_covers_the_low_level_before_it() -> R<()> {
    let clock = "{0 40} [get_ports clk]";
    for gate in ["OR2", "NOR2"] {
        let hold = |wave: &str, launch| hold_slack(["BUF", gate], wave, launch);
        near(hold(clock, "-clock c")?, 0.0);
        near(hold(clock, "-clock c -clock_fall")?, -60.0);
        for (phase, expected) in [(39, 39.0), (41, -59.0), (99, -1.0)] {
            let wave =
                format!("{clock}\ncreate_clock -name v -period 100 -waveform {{{phase} 110}}");
            near(hold(&wave, "-clock v")?, expected);
        }
        // The fall at 130 ps opens the level the rise at 200 ps closes.
        let past = "{0 130} [get_ports clk]";
        near(hold(past, "-clock c")?, 0.0);
        near(hold(past, "-clock c -clock_fall")?, -70.0);
        near(hold("{0 100} [get_ports clk]", "-clock c")?, 0.0);
        near(hold("{0 0} [get_ports clk]", "-clock c")?, -100.0);
    }
    Ok(())
}

/// The library states the hold of an integrated gate, which is paired as any
/// library check is, here against the fall of the clock as OpenSTA 3.1.0 does.
#[test]
fn an_integrated_gate_keeps_the_usual_pairing_against_the_fall() -> R<()> {
    let liberty = read("clock_gating.lib")?.replace("hold_rising", "hold_falling");
    let sdc = "
create_clock -name clk -period 100 -waveform {10 50} [get_ports clk]
set_input_transition 1 [get_ports {clk en d}]
set_input_delay 1 -clock clk [get_ports {en d}]
set_output_delay 0 -clock clk [get_ports q]
";
    let report = analyze_text("icg", &liberty, &read("icg.v")?, sdc)?;
    let hold = path(&report, "g/EN", Analysis::Min).ok_or("no hold check")?;
    near(hold.arrival_ps, 111.0);
    near(hold.required_ps, 67.0);
    near(hold.slack_ps, 44.0);
    Ok(())
}

/// The kinds are written as `gating_setup` and `gating_hold`, and only there.
#[test]
fn the_report_names_the_gating_checks() -> R<()> {
    let json = analyze("icg")?.to_json()?;
    assert_eq!(json.matches("\"check\": \"gating_setup\"").count(), 1);
    assert_eq!(json.matches("\"check\": \"gating_hold\"").count(), 1);
    assert_eq!(json.matches("\"check\":").count(), 2);
    // The library's tables, not the SDC margins.
    assert!(json.contains("library setup time"));
    assert!(!json.contains("clock gating setup time"));
    Ok(())
}

#[test]
fn the_oracle_still_prints_what_was_captured() -> R<()> {
    let Some(oracle) = live_oracle()? else {
        return Ok(());
    };
    for (design, enables) in DESIGNS {
        let run = StaRun::new(design)
            .liberty(data_dir().join("clock_gating.lib"))
            .verilog(data_dir().join(format!("{design}.v")))
            .sdc(data_dir().join(format!("{design}.sdc")));
        let output = oracle.report(&run)?;
        assert!(output.errors.is_empty(), "{:?}", output.errors);
        compare(design, enables, &output.report)?;
    }
    Ok(())
}

/// One gate of each function, each clocking a flip-flop.
const FUNCTIONS: &str = "
module functions (clk, en, d, qa, qn, qo, qr, qx);
  input clk, en, d;
  output qa, qn, qo, qr, qx;
  wire ga, gn, go, gr, gx;
  AND2 a (.A(clk), .B(en), .Z(ga));
  NAND2 n (.A(clk), .B(en), .Z(gn));
  OR2 o (.A(clk), .B(en), .Z(go));
  NOR2 r (.A(clk), .B(en), .Z(gr));
  XOR2 x (.A(en), .B(clk), .Z(gx));
  DFF fa (.CK(ga), .D(d), .Q(qa));
  DFF fn (.CK(gn), .D(d), .Q(qn));
  DFF fo (.CK(go), .D(d), .Q(qo));
  DFF fr (.CK(gr), .D(d), .Q(qr));
  DFF fx (.CK(gx), .D(d), .Q(qx));
endmodule
";

/// The clock rises at 10 ps and falls at 50 ps.
const BASE: &str = "
create_clock -name clk -period 100 -waveform {10 50} [get_ports clk]
create_clock -name vclk -period 100
set_input_transition 1 [get_ports {clk en d}]
set_input_delay -min 9 -clock vclk [get_ports en]
set_input_delay -max 48 -clock vclk [get_ports en]
set_input_delay 1 -clock vclk [get_ports d]
";

fn functions(sdc_text: &str) -> R<TimingReport> {
    analyze_text(
        "functions",
        &read("clock_gating.lib")?,
        FUNCTIONS,
        &format!("{BASE}{sdc_text}"),
    )
}

/// The required times of the setup and the hold check at `pin`.
#[track_caller]
fn required(sdc_text: &str, pin: &str) -> (f64, f64) {
    let report = functions(sdc_text).expect("an analysis");
    let at = |analysis| {
        path(&report, pin, analysis)
            .unwrap_or_else(|| panic!("no check at {pin}"))
            .required_ps
    };
    (at(Analysis::Max), at(Analysis::Min))
}

#[test]
fn the_function_of_the_gate_chooses_the_clock_edges() {
    // Setup against the rise at 10 and hold against the fall at 50.
    assert_eq!(required("", "a/B"), (10.0, 50.0));
    assert_eq!(required("", "n/B"), (10.0, 50.0));
    // The other way round.
    assert_eq!(required("", "o/B"), (50.0, 10.0));
    assert_eq!(required("", "r/B"), (50.0, 10.0));
}

#[test]
fn an_exclusive_or_is_unchecked_unless_an_override_says_which_level() -> R<()> {
    let report = functions("")?;
    assert!(path(&report, "x/A", Analysis::Max).is_none());
    assert_eq!(report.unchecked_clock_gates.len(), 1);
    assert_eq!(report.unchecked_clock_gates[0].enable, "x/A");
    assert_eq!(report.unchecked_clock_gates[0].clock, "x/B");
    assert!(report.to_json()?.contains("unchecked_clock_gates"));
    for object in ["[get_pins x/A]", "[get_pins x/B]", "[get_cells x]"] {
        let high = format!("set_clock_gating_check -setup 0 -high {object}");
        assert_eq!(required(&high, "x/A"), (10.0, 50.0), "{object}");
        assert!(functions(&high)?.unchecked_clock_gates.is_empty());
        let low = format!("set_clock_gating_check -setup 0 -low {object}");
        assert_eq!(required(&low, "x/A"), (50.0, 10.0), "{object}");
    }
    Ok(())
}

#[test]
fn a_pin_or_instance_override_reverses_the_edges() {
    for object in ["[get_pins a/B]", "[get_pins a/A]", "[get_cells a]"] {
        let low = format!("set_clock_gating_check -hold 0 -low {object}");
        assert_eq!(required(&low, "a/B"), (50.0, 10.0), "{object}");
    }
    let both = "set_clock_gating_check -hold 0 -low [get_cells a]\n\
                set_clock_gating_check -hold 0 -high [get_pins a/B]";
    assert_eq!(required(both, "a/B"), (10.0, 50.0));
}

/// The scopes from the most to the least specific.
const SCOPES: [&str; 5] = [
    "[get_pins a/B]",
    "[get_cells a]",
    "[get_pins a/A]",
    "[get_clocks clk]",
    "",
];

#[test]
fn the_most_specific_scope_wins_in_either_order_and_for_each_check_apart() {
    for (at, near_scope) in SCOPES.iter().enumerate() {
        for far_scope in &SCOPES[at + 1..] {
            let near = format!("set_clock_gating_check -setup 3 {near_scope}\n");
            let far = format!("set_clock_gating_check -setup 5 -hold 7 {far_scope}\n");
            // The near scope omits the hold margin, which the far one gives.
            for text in [format!("{near}{far}"), format!("{far}{near}")] {
                assert_eq!(required(&text, "a/B"), (7.0, 57.0), "{text}");
            }
            // And the setup margin.
            let near = format!("set_clock_gating_check -hold 3 {near_scope}\n");
            for text in [format!("{near}{far}"), format!("{far}{near}")] {
                assert_eq!(required(&text, "a/B"), (5.0, 53.0), "{text}");
            }
        }
    }
}

#[test]
fn the_transition_of_the_enable_chooses_between_rise_and_fall_margins() -> R<()> {
    for (rise, fall, transition) in [(9, 2, Transition::Rise), (2, 9, Transition::Fall)] {
        let text = format!(
            "set_clock_gating_check -rise -setup {rise} -hold {rise}\n\
             set_clock_gating_check -fall -setup {fall} -hold {fall}\n"
        );
        let report = functions(&text)?;
        for (analysis, expected) in [(Analysis::Max, 1.0), (Analysis::Min, 59.0)] {
            let path = path(&report, "a/B", analysis).ok_or("no path")?;
            assert_eq!(path.required_ps, expected);
            assert_eq!(
                path.points.last().ok_or("no points")?.transition,
                transition
            );
        }
    }
    Ok(())
}

#[test]
fn a_constant_or_clocked_enable_is_not_checked() -> R<()> {
    for text in [
        "set_case_analysis 1 [get_ports en]",
        "set_case_analysis 0 [get_ports en]",
        "create_clock -name other -period 100 [get_ports en]",
    ] {
        let report = functions(text)?;
        assert!(checked(&report).is_empty(), "{text}");
        assert!(report.unchecked_clock_gates.is_empty(), "{text}");
    }
    Ok(())
}

#[test]
fn a_malformed_clock_gating_command_is_refused() {
    for text in [
        "set_clock_gating_check",
        "set_clock_gating_check -high [get_cells a]",
        "set_clock_gating_check -setup",
        "set_clock_gating_check -setup x",
        "set_clock_gating_check -setup 1 -setup 2",
        "set_clock_gating_check -setup 1 -high -low [get_cells a]",
        "set_clock_gating_check -setup 1 -high",
        "set_clock_gating_check -setup 1 -low [get_clocks clk]",
        "set_clock_gating_check -setup 1 [get_ports en]",
        "set_clock_gating_check -setup 1 [get_cells a] [get_cells o]",
        "set_clock_gating_check -setup 1 -late",
        "set_clock_gating_check -setup 1 a",
    ] {
        assert!(functions(text).is_err(), "{text}");
    }
}

#[test]
fn a_non_sequential_check_on_a_gate_leaves_its_gating_checks() -> R<()> {
    // Against a clock at `A` the library check is also timed; against the
    // data at `B` it is not. Neither makes the gate sequential. The margin
    // leaves the library check slack, so the paths listed are the gating ones.
    for (pin, related) in [("B", "A"), ("A", "B")] {
        let group = format!(
            r#"timing () {{
            timing_type : non_seq_setup_rising;
            related_pin : "{related}";
            rise_constraint ( scalar ) {{ values ( "-1000" ); }}
            fall_constraint ( scalar ) {{ values ( "-1000" ); }}
        }}"#
        );
        let liberty = read("clock_gating.lib")?;
        let cell = liberty.find("cell ( AND2 )").ok_or("no AND2")?;
        let at = cell
            + liberty[cell..]
                .find(&format!("pin ( {pin} )"))
                .ok_or("no pin")?;
        let body = at + liberty[at..].find('{').ok_or("no body")? + 1;
        let liberty = format!("{}\n{group}\n{}", &liberty[..body], &liberty[body..]);
        let report = analyze_text("gates", &liberty, &read("gates.v")?, &read("gates.sdc")?)?;
        for (analysis, kind, slack) in [
            (Analysis::Max, CheckKind::GatingSetup, -42.0),
            (Analysis::Min, CheckKind::GatingHold, -12.0),
        ] {
            let gating = report
                .paths
                .iter()
                .find(|path| {
                    path.endpoint == "g_and/B"
                        && path.analysis == analysis
                        && path.check == Some(kind)
                })
                .ok_or_else(|| format!("no {kind} with a check on {pin}"))?;
            near(gating.slack_ps, slack);
        }
    }
    Ok(())
}

#[test]
fn a_gate_driving_only_a_three_state_control_is_not_a_clock_gate() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let end = liberty.rfind('}').ok_or("no library")?;
    let buffer = r#"
  cell (TBUF) {
    pin (A) { direction : input; capacitance : 1.0; }
    pin (EN) { direction : input; capacitance : 1.0; }
    pin (Z) {
      direction : output;
      function : "A";
      three_state : "!EN";
      timing () {
        related_pin : "A";
        cell_rise (scalar) { values ("1"); }
        cell_fall (scalar) { values ("1"); }
        rise_transition (scalar) { values ("1"); }
        fall_transition (scalar) { values ("1"); }
      }
      timing () {
        related_pin : "EN";
        timing_type : three_state_enable;
        cell_rise (scalar) { values ("1"); }
        cell_fall (scalar) { values ("1"); }
        rise_transition (scalar) { values ("1"); }
        fall_transition (scalar) { values ("1"); }
      }
    }
  }
"#;
    let liberty = format!("{}{buffer}{}", &liberty[..end], &liberty[end..]);
    let verilog = "
module control (clk, en, d, q);
  input clk, en, d;
  output q;
  wire g, ck;
  AND2 a (.A(clk), .B(en), .Z(g));
  TBUF t (.A(clk), .EN(g), .Z(ck));
  DFF f (.CK(ck), .D(d), .Q(q));
endmodule
";
    let report = analyze_text("control", &liberty, verilog, BASE)?;
    assert_eq!(checked(&report), Vec::<&str>::new());
    assert!(report.unchecked_clock_gates.is_empty());
    Ok(())
}
