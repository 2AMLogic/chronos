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
use chronos::sta;
use chronos_harness::opensta::{parse_report, StaRun};
use chronos_harness::report::{Analysis, CheckKind, PathReport, TimingReport, Transition};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps.
const TOLERANCE: f64 = 1e-4;

/// A checked enable pin, with the slack of its setup and of its hold check.
type Enable = (&'static str, f64, f64);

/// Each design, with the enable pins that are checked.
const DESIGNS: [(&str, &[Enable]); 3] = [
    (
        "gates",
        &[("g_and/B", -42.0, -12.0), ("g_or/B", -14.0, 92.0)],
    ),
    ("latch_and", &[("g/B", -11.0, -1.0)]),
    ("icg", &[("g/EN", -50.0, -17.0)]),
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
    let library = Library::from_ast(&parse_library(liberty)?)?;
    let modules = parse(verilog)?;
    let netlist = link(modules.module(design).ok_or("no module")?, &library)?;
    let constraints = sta::TimingConstraints::try_from(&sdc::parse(sdc, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    Ok(TimingReport::from_sta(
        &netlist.module,
        &constraints,
        &result,
    ))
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

/// The enable pin, the clock edge, the arrival, the required time and the
/// slack of the targeted checks agree with the oracle's.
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
            near(ours.slack_ps, theirs.slack_ps);
            near(ours.arrival_ps, theirs.arrival_ps);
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
fn the_gating_checks_agree_with_the_captured_reports() -> R<()> {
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
fn only_a_removed_clock_loses_its_gating_settings() -> R<()> {
    let library = Library::from_ast(&parse_library(&read("clock_gating.lib")?)?)?;
    let verilog = read("gates.v")?;
    let modules = parse(&verilog)?;
    let netlist = link(modules.module("gates").ok_or("no module")?, &library)?;
    let constraints = |text: &str| sdc::parse(text, &netlist, &library);
    let others = "create_clock -name other -period 100
        set_clock_gating_check -setup 1
        set_clock_gating_check -hold 2 [get_clocks other]
        set_clock_gating_check -setup 3 -high [get_cells g_and]
        set_clock_gating_check -hold 4 [get_pins g_or/B]";
    let initial = format!(
        "{others}
         create_clock -name a -period 200 [get_ports {{clk d}}]
         set_clock_gating_check -rise -setup 30 -hold 7 [get_clocks a]
         set_clock_gating_check -fall -setup 40 -hold 8 [get_clocks a]"
    );
    let all = constraints(&initial)?.clock_gating;
    let scope = sdc::ClockGatingScope::Clock("a".into());
    assert!(all.get(&scope).is_some());
    for command in [
        "create_clock -name b -period 60 [get_ports clk]",
        "create_clock -name b -period 60 -add [get_ports {clk d}]",
        "create_clock -name a -period 100 [get_ports clk]",
    ] {
        let kept = constraints(&format!("{initial}\n{command}"))?;
        assert_eq!(kept.clock_gating, all, "{command}");
    }

    let replaced = constraints(&format!(
        "{initial}\ncreate_clock -name b -period 60 [get_ports {{clk d}}]"
    ))?;
    assert!(replaced.clock("a").is_none());
    assert!(replaced.clock_gating.get(&scope).is_none());
    assert_eq!(replaced.clock_gating, constraints(others)?.clock_gating);
    Ok(())
}

#[test]
fn a_reused_clock_name_starts_without_the_old_gating_margins() -> R<()> {
    let liberty = read("clock_gating.lib")?;
    let verilog = read("gates.v")?;
    let analyze = |text: &str| analyze_text("gates", &liberty, &verilog, text);
    let reuse = read("reuse.sdc")?;
    let control = reuse.replace("set_clock_gating_check -setup 30 [get_clocks a]", "");
    let hold = reuse.replace("-setup 30", "-hold 7");
    for text in [&control, &reuse, &hold] {
        let report = analyze(text)?;
        check_slacks(&report, "g_and/B", 80.0, 70.0);
        check_slacks(&report, "g_or/B", 30.0, 20.0);
    }

    // Without b, the second definition of a keeps the 30 ps setup margin.
    let redefined = analyze(&reuse.replace("create_clock -name b -period 60 [get_ports clk]", ""))?;
    check_slacks(&redefined, "g_and/B", 50.0, 70.0);
    check_slacks(&redefined, "g_or/B", 0.0, 20.0);
    Ok(())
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
    for outputs in [
        format!("{and_output}{or_output}"),
        format!("{or_output}{and_output}"),
    ] {
        let liberty = liberty.replacen(&and_output, &outputs, 1);
        let report = analyze_text("gates", &liberty, &verilog, sdc)?;
        check_slacks(&report, "g_and/B", -42.0, -12.0);
        // Suppress the AND's setup edge so the OR wins setup and the AND
        // still wins hold.
        let report = analyze_text("gates", &liberty, &verilog, &except_setup)?;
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
    check_slacks(&report, "g_and/B", -2.0, 28.0);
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
