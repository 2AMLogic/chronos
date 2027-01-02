//! SDF written from an analysis through the public APIs: what each file
//! states, and every case the writer defines.
//!
//! The cells of the fixtures are those of `fixtures/chronos_test_stdcells.lib`,
//! whose tables are linear: with `s` the input transition in ps and `c` the
//! load in fF, an `INV` rises after `20 + 0.40 s + 0.8 c` and falls after
//! `15 + 0.30 s + 0.6 c`, a `BUF` switches after `14 + 0.30 s + 0.6 c`, a
//! `MUX2` select arc rises after `22 + 0.40 s + 0.7 c` and falls after
//! `20 + 0.35 s + 0.6 c`, and every output transition is `10 + 0.20 s + 0.5 c`.
//! A `DFF` launches `Q` from `CK` after `25 + 0.30 s + 0.6 c` to a rising and
//! `22 + 0.30 s + 0.6 c` to a falling edge, needs `8 + 0.25 d` ps of setup
//! and `3 + 0.10 d` ps of hold before a rising data edge and `6 + 0.20 d` ps
//! and `2 + 0.10 d` ps before a falling one, for a data transition `d`. A
//! `DFFRN` is the same flop with a reset pin that needs
//! `9 + 0.20 r + 0.05 c` ps of recovery before its rising edge and
//! `4 + 0.10 r + 0.05 c` ps of removal after its falling one, for a reset
//! transition `r` and a clock transition `c`. Its `clear` arc from `RN` to
//! `Q` drives the falling edge alone, `16 + 0.30 r + 0.6 c` ps after the
//! falling edge of `RN`.

use std::collections::BTreeMap;

use chronos::liberty::{parse as parse_library, Library, TimingType};
use chronos::netlist::{link, parse as parse_design, NetId, Netlist, Terminal};
use chronos::sdc::{self, RiseFall};
use chronos::sdf::{self, SdfError};
use chronos::spef;
use chronos::sta::{
    analyze, analyze_with_spef, Adjustment, Analysis, Annotations, ArcDelays, CellAnnotations,
    CheckValues, Clock, ClockPropagation, InputConstraint, InputReference, Latency, MinMax,
    OutputConstraint, Path, TimingConstraints, TimingResult, Transition, WireDelay,
};

const TOL: f64 = 1e-9;

const UNITS: &str = "time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\ncurrent_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";";
const TEMPLATE: &str =
    "lu_table_template (t) {\nvariable_1 : input_net_transition;\nindex_1 ( \"5.0, 50.0\" );\n}";

/// The `chronos_test_stdcells.lib` of the fixtures.
fn stdcells() -> Library {
    let lib = include_str!("../../fixtures/chronos_test_stdcells.lib");
    Library::from_ast(&parse_library(lib).unwrap()).unwrap()
}

/// A library of `cells` over `t`, a template whose axis is the input
/// transition from 5 to 50 ps.
fn library(cells: &str) -> Library {
    let src = format!("library (synthetic) {{\n{UNITS}\n{TEMPLATE}\n{cells}}}\n");
    Library::from_ast(&parse_library(&src).unwrap()).unwrap()
}

/// The linked netlist of the one module of `source`.
fn design<'lib>(source: &str, library: &'lib Library) -> Netlist<'lib> {
    link(&parse_design(source).unwrap().modules[0], library).unwrap()
}

/// A fixture of `../fixtures`: its netlist and constraints.
fn fixture<'lib>(library: &'lib Library, name: &str) -> (Netlist<'lib>, TimingConstraints) {
    let (verilog, sdc) = match name {
        "inv_chain" => (
            include_str!("../../fixtures/inv_chain/inv_chain.v"),
            include_str!("../../fixtures/inv_chain/inv_chain.sdc"),
        ),
        "comb_mux_adder" => (
            include_str!("../../fixtures/comb_mux_adder/comb_mux_adder.v"),
            include_str!("../../fixtures/comb_mux_adder/comb_mux_adder.sdc"),
        ),
        "reg_to_reg" => (
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc"),
        ),
        "async_reset" => (
            include_str!("../../fixtures/async_reset/async_reset.v"),
            include_str!("../../fixtures/async_reset/async_reset.sdc"),
        ),
        _ => panic!("no fixture {name}"),
    };
    let netlist = link(&parse_design(verilog).unwrap().modules[0], library).unwrap();
    let parsed = sdc::parse(sdc, &netlist, library).unwrap();
    let constraints = TimingConstraints::try_from(&parsed).unwrap();
    (netlist, constraints)
}

fn input(arrival: f64, transition: f64) -> InputConstraint {
    InputConstraint {
        transition_rise: transition,
        transition_fall: transition,
        driving_cell: Default::default(),
        reference: InputReference::Unclocked {
            min: arrival,
            max: arrival,
        },
    }
}

/// The constraints of a combinational block: a virtual clock `vclk` of
/// 100 ps, `inputs` arriving at 10 ps with a 10 ps transition, and `outputs`
/// checked against the clock with 5 ps of external delay, driving 3 fF.
fn combinational(inputs: &[&str], outputs: &[&str]) -> TimingConstraints {
    TimingConstraints {
        clock_groups: Vec::new(),
        interclock_uncertainty: Default::default(),
        exceptions: Vec::new(),
        derate: Default::default(),
        disabled: Vec::new(),
        case_values: Vec::new(),
        clock_gating: Default::default(),
        drive_limits: Default::default(),
        min_pulse_widths: Default::default(),
        clocks: [(
            "vclk".to_owned(),
            Clock {
                period: 100.0,
                waveform: vec![0.0, 50.0],
                propagation: ClockPropagation::Ideal,
                sources: Vec::new(),
                ..Default::default()
            },
        )]
        .into(),
        inputs: inputs
            .iter()
            .map(|&name| (name.to_owned(), input(10.0, 10.0)))
            .collect(),
        outputs: outputs
            .iter()
            .map(|&name| {
                (
                    name.to_owned(),
                    OutputConstraint::new("vclk", 5.0, 5.0, 3.0),
                )
            })
            .collect(),
        wire_caps: BTreeMap::new(),
    }
}

/// The SDF the analysis of `constraints` states for the design.
fn file_of(netlist: &Netlist<'_>, constraints: &TimingConstraints) -> String {
    let timing = analyze(netlist, constraints).unwrap();
    sdf::write(netlist, &timing.annotations).unwrap()
}

/// The header every file starts with: no date, and picoseconds.
fn header(design: &str) -> String {
    format!(
        "(DELAYFILE\n (SDFVERSION \"3.0\")\n (DESIGN \"{design}\")\n (DIVIDER /)\n (TIMESCALE 1ps)\n"
    )
}

/// The whole file for `design` with `cells`.
fn sdf_file(design: &str, cells: &str) -> String {
    format!("{}{cells})\n", header(design))
}

/// The module's own `CELL`, without an instance, with `sections`.
fn top(sections: &str) -> String {
    format!(" (CELL\n  (CELLTYPE \"top\")\n  (INSTANCE)\n{sections} )\n")
}

/// A `CELL` of `celltype` for `instance`, with `sections`.
fn cell(instance: &str, celltype: &str, sections: &str) -> String {
    format!(" (CELL\n  (CELLTYPE \"{celltype}\")\n  (INSTANCE {instance})\n{sections} )\n")
}

/// A `DELAY` section of `ABSOLUTE` entries, each a line without its indent.
fn delay(entries: &[&str]) -> String {
    let mut text = String::from("  (DELAY\n   (ABSOLUTE\n");
    for entry in entries {
        text.push_str(&format!("    {entry}\n"));
    }
    text.push_str("   )\n  )\n");
    text
}

/// A `TIMINGCHECK` section of entries, each a line without its indent.
fn timingcheck(entries: &[&str]) -> String {
    let mut text = String::from("  (TIMINGCHECK\n");
    for entry in entries {
        text.push_str(&format!("    {entry}\n"));
    }
    text.push_str("  )\n");
    text
}

/// The same value at both ends of a triple.
fn both(value: f64) -> String {
    format!("({value:.6}::{value:.6})")
}

/// The min end and the max end of a triple.
fn ends(min: f64, max: f64) -> String {
    format!("({min:.6}::{max:.6})")
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < TOL,
        "{actual} is not {expected}"
    );
}

#[track_caller]
fn path<'t>(timing: &'t TimingResult, endpoint: &str, analysis: Analysis) -> &'t Path {
    timing
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

/// The annotations of the instance called `name`, as the netlist spells it.
#[track_caller]
fn annotations<'a>(netlist: &Netlist<'_>, of: &'a Annotations, name: &str) -> &'a CellAnnotations {
    of.cells
        .iter()
        .find(|cell| netlist.instances[cell.instance].name == name)
        .unwrap_or_else(|| panic!("no annotations for {name}"))
}

/// The arcs of `cell` from the pin `from` to the pin `to`.
#[track_caller]
fn arc<'a>(
    netlist: &Netlist<'_>,
    cell: &'a CellAnnotations,
    from: &str,
    to: &str,
) -> &'a ArcDelays {
    let pin = |index: usize| {
        netlist.instances[cell.instance].pins[index]
            .pin
            .name
            .as_str()
    };
    cell.arcs
        .iter()
        .find(|arc| pin(arc.from) == from && pin(arc.to) == to)
        .unwrap_or_else(|| panic!("no arc from {from} to {to}"))
}

/// The check of `cell` on `pin` against the clock `related`.
#[track_caller]
fn check<'a>(
    netlist: &Netlist<'_>,
    cell: &'a CellAnnotations,
    pin_name: &str,
    related: &str,
    timing_type: TimingType,
) -> &'a CheckValues {
    let pin = |index: usize| {
        netlist.instances[cell.instance].pins[index]
            .pin
            .name
            .as_str()
    };
    cell.checks
        .iter()
        .find(|check| {
            pin(check.pin) == pin_name
                && pin(check.related) == related
                && check.timing_type == timing_type
        })
        .unwrap_or_else(|| panic!("no {timing_type:?} check on {pin_name}"))
}

/// The analysis a path of `analysis` reads its capture clock under.
fn other(analysis: Analysis) -> Analysis {
    match analysis {
        Analysis::Min => Analysis::Max,
        Analysis::Max => Analysis::Min,
    }
}

/// Checks that every arc on every path of `timing` states, in the
/// annotations under the analysis that timed it, the delay the path reports.
fn arcs_on_paths_agree(netlist: &Netlist<'_>, timing: &TimingResult) {
    for path in &timing.paths {
        let sides = [
            (&path.points, path.analysis),
            (&path.capture_points, other(path.analysis)),
        ];
        for (points, analysis) in sides {
            for pair in points.windows(2) {
                let (from, to) = (&pair[0], &pair[1]);
                let (Some((instance, from_pin)), Some((other, to_pin))) =
                    (from.pin.rsplit_once('/'), to.pin.rsplit_once('/'))
                else {
                    continue;
                };
                if instance != other {
                    continue;
                }
                let arc = arc(
                    netlist,
                    annotations(netlist, &timing.annotations, instance),
                    from_pin,
                    to_pin,
                );
                let ends = match to.transition {
                    Transition::Rise => arc.rise,
                    Transition::Fall => arc.fall,
                };
                let stated = match analysis {
                    Analysis::Min => ends.min,
                    Analysis::Max => ends.max,
                }
                .unwrap_or_else(|| panic!("no {analysis} delay at {}", to.pin));
                near(stated, to.delay);
            }
        }
    }
}

#[test]
fn the_inverter_chain_states_each_arc_under_both_analyses() {
    let library = stdcells();
    let (netlist, constraints) = fixture(&library, "inv_chain");
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // The one path of the chain has the same transitions under both analyses.
    let arc = |rise, fall| delay(&[&format!("(IOPATH A ZN {} {})", both(rise), both(fall))]);
    assert_eq!(
        file,
        sdf_file(
            "inv_chain",
            &format!(
                "{}{}{}{}",
                cell("u1", "INV", &arc(32.8, 24.6)),
                cell("u2", "INV", &arc(31.6, 23.7)),
                cell("u3", "INV", &arc(31.36, 23.52)),
                cell("u4", "INV", &arc(37.712, 28.284)),
            )
        )
    );
    arcs_on_paths_agree(&netlist, &timing);
}

#[test]
fn a_pipeline_states_its_clock_arcs_and_its_checks() {
    let library = stdcells();
    let (netlist, constraints) = fixture(&library, "reg_to_reg");
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // A buffer switches alike on either edge, so both ends of both of its
    // delays agree; the inverter and the flops do not. Every slew is the same
    // under both analyses along a pipeline, so min equals max throughout.
    let buffer = |name, value: f64| {
        cell(
            name,
            "BUF",
            &delay(&[&format!("(IOPATH A Z {} {})", both(value), both(value))]),
        )
    };
    let flop = |name, rise, fall, setup_rise, setup_fall, hold_rise, hold_fall| {
        cell(
            name,
            "DFF",
            &format!(
                "{}{}",
                delay(&[&format!("(IOPATH CK Q {} {})", both(rise), both(fall))]),
                timingcheck(&[
                    &format!("(SETUP (posedge D) (posedge CK) {})", both(setup_rise)),
                    &format!("(SETUP (negedge D) (posedge CK) {})", both(setup_fall)),
                    &format!("(HOLD (posedge D) (posedge CK) {})", both(hold_rise)),
                    &format!("(HOLD (negedge D) (posedge CK) {})", both(hold_fall)),
                ]),
            ),
        )
    };
    assert_eq!(
        file,
        sdf_file(
            "reg_to_reg",
            &format!(
                "{}{}{}{}{}{}",
                buffer("ckbuf1", 22.7),
                buffer("ckbuf2", 26.3),
                flop("ff1", 32.275, 29.275, 13.0, 10.0, 5.0, 4.0),
                cell(
                    "u1",
                    "INV",
                    &delay(&[&format!("(IOPATH A ZN {} {})", both(29.3), both(21.975))])
                ),
                buffer("ubuf", 21.515),
                flop("ff2", 37.975, 34.975, 11.8775, 9.102, 4.551, 3.551),
            ),
        )
    );

    // The setup time of a reported path is the max end of the check on its
    // data edge, and the hold time of a reported path the min end.
    for (endpoint, analysis, name, edge, timing_type, expected) in [
        (
            "ff1/D",
            Analysis::Max,
            "ff1",
            Transition::Rise,
            TimingType::SetupRising,
            13.0,
        ),
        (
            "ff1/D",
            Analysis::Min,
            "ff1",
            Transition::Rise,
            TimingType::HoldRising,
            5.0,
        ),
        (
            "ff2/D",
            Analysis::Max,
            "ff2",
            Transition::Rise,
            TimingType::SetupRising,
            11.8775,
        ),
        (
            "ff2/D",
            Analysis::Min,
            "ff2",
            Transition::Fall,
            TimingType::HoldRising,
            3.551,
        ),
    ] {
        let path = path(&timing, endpoint, analysis);
        let [adjustment] = path.adjustments.as_slice() else {
            panic!("one adjustment")
        };
        let cell = annotations(&netlist, &timing.annotations, name);
        let check = check(&netlist, cell, "D", "CK", timing_type);
        let ends = match edge {
            Transition::Rise => check.rise,
            Transition::Fall => check.fall,
        };
        let (stated, reported) = match (adjustment, analysis) {
            (Adjustment::Setup(value), Analysis::Max) => (ends.max, value),
            (Adjustment::Hold(value), Analysis::Min) => (ends.min, value),
            _ => panic!("a {analysis} path is not adjusted by {adjustment:?}"),
        };
        near(stated.unwrap(), *reported);
        near(stated.unwrap(), expected);
    }
    arcs_on_paths_agree(&netlist, &timing);
}

/// Two multiplexers in a row, the second one selected by the first, with a
/// select arc whose rising and falling output transitions differ: its rising
/// output is faster than its falling one whatever arrives at the select.
const MUXES: &str = "module top (a, sel, z);\n  input a, sel;\n  output z;\n  wire m;\n  MUX u1 (.A(a), .S(sel), .Z(m));\n  MUX u2 (.A(a), .S(m), .Z(z));\nendmodule\n";

/// A multiplexer whose select arc is `non_unate`: its delay is `22 + 0.4 s` ps
/// to a rising and `20 + 0.3 s` ps to a falling output, for a select
/// transition `s`, and its output transition is `10 + 0.2 s` ps rising and
/// `15 + 0.25 s` ps falling. The data arc takes `20 + 0.2 s` ps, on either
/// edge, with a `10 + 0.2 s` ps transition.
const MUX_CELLS: &str = r#"
  cell (MUX) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (S) { direction : input; capacitance : 2.5; }
    pin (Z) {
      direction : output;
      timing () {
        related_pin : "A"; timing_sense : positive_unate;
        cell_rise (t) { values ( "21.0, 30.0" ); }
        cell_fall (t) { values ( "21.0, 30.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
        fall_transition (t) { values ( "11.0, 20.0" ); }
      }
      timing () {
        related_pin : "S"; timing_sense : non_unate;
        cell_rise (t) { values ( "24.0, 42.0" ); }
        cell_fall (t) { values ( "21.5, 35.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
        fall_transition (t) { values ( "16.25, 27.5" ); }
      }
    }
  }
"#;

#[test]
fn a_reset_flop_states_its_recovery_and_removal_checks_and_its_clear_arc() {
    let library = stdcells();
    let (netlist, constraints) = fixture(&library, "async_reset");
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // Each check of the reset pin states the one edge of it whose table the
    // cell gives, 9 + 0.2 * 16 + 0.05 * 16.25 and 4 + 0.1 * 16 + 0.05 * 16.25,
    // and the same under both analyses. The clear arc states its falling
    // delay alone, 16 + 0.3 * 16 + 0.6 * 4, and an empty triple for the
    // rising edge, which no clear arc drives. At ff2 the two arcs leave
    // different slews at D, 15.25 from the clock and 15.2 from the clear arc,
    // so the falling setup and hold checks state an end per analysis.
    assert_eq!(
        file,
        sdf_file(
            "async_reset",
            &format!(
                "{}{}{}{}{}",
                cell(
                    "ckbuf",
                    "BUF",
                    &delay(&[&format!("(IOPATH A Z {} {})", both(22.7), both(22.7))])
                ),
                cell(
                    "ckbuf2",
                    "BUF",
                    &delay(&[&format!("(IOPATH A Z {} {})", both(22.7), both(22.7))])
                ),
                cell(
                    "rnbuf",
                    "BUF",
                    &delay(&[&format!("(IOPATH A Z {} {})", both(22.4), both(22.4))])
                ),
                cell(
                    "ff1",
                    "DFFRN",
                    &format!(
                        "{}{}",
                        delay(&[
                            &format!("(IOPATH CK Q {} {})", both(32.275), both(29.275)),
                            &format!("(IOPATH RN Q () {})", both(23.2)),
                        ]),
                        timingcheck(&[
                            "(SETUP (posedge D) (posedge CK) (13.000000::13.000000))",
                            "(SETUP (negedge D) (posedge CK) (10.000000::10.000000))",
                            "(HOLD (posedge D) (posedge CK) (5.000000::5.000000))",
                            "(HOLD (negedge D) (posedge CK) (4.000000::4.000000))",
                            "(RECOVERY (posedge RN) (posedge CK) (13.012500::13.012500))",
                            "(REMOVAL (negedge RN) (posedge CK) (6.412500::6.412500))",
                        ])
                    )
                ),
                cell(
                    "ff2",
                    "DFF",
                    &format!(
                        "{}{}",
                        delay(&[&format!("(IOPATH CK Q {} {})", both(37.075), both(34.075))]),
                        timingcheck(&[
                            "(SETUP (posedge D) (posedge CK) (11.812500::11.812500))",
                            "(SETUP (negedge D) (posedge CK) (9.040000::9.050000))",
                            "(HOLD (posedge D) (posedge CK) (4.525000::4.525000))",
                            "(HOLD (negedge D) (posedge CK) (3.520000::3.525000))",
                        ])
                    )
                )
            )
        )
    );
    let ff1 = annotations(&netlist, &timing.annotations, "ff1");
    let recovery = check(&netlist, ff1, "RN", "CK", TimingType::RecoveryRising);
    near(recovery.rise.min.unwrap(), 13.0125);
    near(recovery.rise.max.unwrap(), 13.0125);
    // The rising edge alone ends the reset: the falling one states nothing.
    assert_eq!(recovery.fall, MinMax::default());
    let removal = check(&netlist, ff1, "RN", "CK", TimingType::RemovalRising);
    near(removal.fall.min.unwrap(), 6.4125);
    near(removal.fall.max.unwrap(), 6.4125);
    assert_eq!(removal.rise, MinMax::default());
    // The clear arc from RN to Q: its falling delay under each analysis,
    // and nothing for the rising edge, which it does not drive.
    let clear = arc(&netlist, ff1, "RN", "Q");
    assert_eq!(clear.rise, MinMax::default());
    near(clear.fall.min.unwrap(), 23.2);
    near(clear.fall.max.unwrap(), 23.2);
    arcs_on_paths_agree(&netlist, &timing);
}

/// A flip-flop with an asynchronous set: `CK -> Q`, the setup and hold checks
/// of `D` against `CK` over the template `c`, and a `preset` arc from `SN` to
/// `Q` that drives the rising edge alone, `16 + 0.3 * s` ps after a transition
/// `s` at `SN`. Its setup and hold times are those of the `DFF` of the
/// fixtures.
fn set_flop_library() -> Library {
    let cells = "  cell (DFFSN) {\n    pin (CK) { direction : input; capacitance : 1.5; }\n    pin (D) { direction : input; capacitance : 2.0;\n      timing () { related_pin : \"CK\"; timing_type : setup_rising;\n        rise_constraint (c) { values ( \"9.25, 20.5\", \"9.25, 20.5\" ); } fall_constraint (c) { values ( \"7.0, 16.0\", \"7.0, 16.0\" ); } }\n      timing () { related_pin : \"CK\"; timing_type : hold_rising;\n        rise_constraint (c) { values ( \"3.5, 8.0\", \"3.5, 8.0\" ); } fall_constraint (c) { values ( \"2.5, 7.0\", \"2.5, 7.0\" ); } }\n    }\n    pin (SN) { direction : input; capacitance : 2.0; }\n    pin (Q) { direction : output;\n      timing () { related_pin : \"CK\"; timing_type : rising_edge; timing_sense : non_unate;\n        cell_rise (t) { values ( \"22.0, 40.0\" ); } cell_fall (t) { values ( \"16.5, 30.0\" ); }\n        rise_transition (t) { values ( \"11.0, 20.0\" ); } fall_transition (t) { values ( \"11.0, 20.0\" ); } }\n      timing () { related_pin : \"SN\"; timing_type : preset; timing_sense : positive_unate;\n        cell_rise (t) { values ( \"17.5, 31.0\" ); } rise_transition (t) { values ( \"11.0, 20.0\" ); } }\n    }\n  }\n";
    let src = format!(
        "library (synthetic) {{\n{UNITS}\n{TEMPLATE}\n  lu_table_template (c) {{\n    variable_1 : related_pin_transition;\n    variable_2 : constrained_pin_transition;\n    index_1 ( \"5.0, 50.0\" );\n    index_2 ( \"5.0, 50.0\" );\n  }}\n{cells}}}\n"
    );
    Library::from_ast(&parse_library(&src).unwrap()).unwrap()
}

#[test]
fn a_preset_arc_states_its_rising_delay_alone() {
    let library = set_flop_library();
    let netlist = design(
        "module top (clk, sn, din, dout);\n  input clk, sn, din;\n  output dout;\n  wire q;\n  DFFSN ff1 (.CK(clk), .D(din), .SN(sn), .Q(q));\n  DFFSN ff2 (.CK(clk), .D(q), .Q(dout));\nendmodule\n",
        &library,
    );
    let mut constraints = ideal_clock();
    constraints
        .inputs
        .insert("sn".to_owned(), input(10.0, 10.0));
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // The preset arc states its rising delay alone, 16 + 0.3 * 10 = 19 ps,
    // and an empty triple for the falling edge; the clock-to-output arc
    // states both as ever. The constraints of `D` read the slews at D: the
    // 10 ps of din at ff1, and at ff2, for the rising edge, the 12 ps the
    // preset arc leaves under `Min` and the 14 ps of the clock-to-output arc
    // under `Max`; the falling edge comes from the clock-to-output arc alone,
    // at 14 ps.
    assert_eq!(
        file,
        sdf_file(
            "top",
            &format!(
                "{}{}",
                cell(
                    "ff1",
                    "DFFSN",
                    &format!(
                        "{}{}",
                        delay(&[
                            "(IOPATH CK Q (28.000000::28.000000) (21.000000::21.000000))",
                            "(IOPATH SN Q (19.000000::19.000000) ())",
                        ]),
                        timingcheck(&[
                            "(SETUP (posedge D) (posedge CK) (10.500000::10.500000))",
                            "(SETUP (negedge D) (posedge CK) (8.000000::8.000000))",
                            "(HOLD (posedge D) (posedge CK) (4.000000::4.000000))",
                            "(HOLD (negedge D) (posedge CK) (3.000000::3.000000))",
                        ])
                    )
                ),
                cell(
                    "ff2",
                    "DFFSN",
                    &format!(
                        "{}{}",
                        delay(&[&format!("(IOPATH CK Q {} {})", both(28.0), both(21.0))]),
                        timingcheck(&[
                            "(SETUP (posedge D) (posedge CK) (11.000000::11.500000))",
                            "(SETUP (negedge D) (posedge CK) (8.800000::8.800000))",
                            "(HOLD (posedge D) (posedge CK) (4.200000::4.400000))",
                            "(HOLD (negedge D) (posedge CK) (3.400000::3.400000))",
                        ])
                    )
                )
            )
        )
    );
    let ff1 = annotations(&netlist, &timing.annotations, "ff1");
    let preset = arc(&netlist, ff1, "SN", "Q");
    assert_eq!(preset.fall, MinMax::default());
    near(preset.rise.min.unwrap(), 19.0);
    near(preset.rise.max.unwrap(), 19.0);
    arcs_on_paths_agree(&netlist, &timing);
}

#[test]
fn a_non_unate_arc_states_the_delay_of_the_arrival_kept_at_its_pin() {
    let library = library(MUX_CELLS);
    let netlist = design(MUXES, &library);
    let mut constraints = combinational(&["a", "sel"], &["z"]);
    // The select arrives at 20 ps and the data at 10 ps, both in 20 ps.
    constraints
        .inputs
        .insert("sel".to_owned(), input(20.0, 20.0));
    constraints.inputs.insert("a".to_owned(), input(10.0, 20.0));
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // At u1, the select arc gives 22 + 0.4 * 20 = 30 ps to a rising output
    // and 20 + 0.3 * 20 = 26 ps to a falling one, the data arc 24 ps. So
    // under Max the select brings 50 ps to the rising edge of m with a
    // 14 ps transition, and 46 ps to the falling one with a 15 + 0.25 * 20
    // = 20 ps transition.
    //
    // At u2 the select arc reads 22 + 0.4 s at each input edge: 27.6 ps
    // after a rising select, and 27.6 ps under Min or 22 + 0.4 * 20 = 30 ps
    // under Max after a falling one. Under Max the rising select brings
    // 50 + 27.6 = 77.6 ps to the output and the falling select, earlier at
    // its pin but slower, 46 + 30 = 76 ps. The later arrival wins, so the
    // delay stated is 27.6 ps, not the largest delay the arc has, 30 ps.
    // The falling output: 50 + (20 + 0.3 * 14) = 74.2 ps against
    // 46 + (20 + 0.3 * 20) = 72 ps, and 24.2 ps is stated.
    assert_eq!(
        file,
        sdf_file(
            "top",
            &format!(
                "{}{}",
                cell(
                    "u1",
                    "MUX",
                    &delay(&[
                        "(IOPATH A Z (24.000000::24.000000) (24.000000::24.000000))",
                        "(IOPATH S Z (30.000000::30.000000) (26.000000::26.000000))",
                    ])
                ),
                cell(
                    "u2",
                    "MUX",
                    &delay(&[
                        "(IOPATH A Z (24.000000::24.000000) (24.000000::24.000000))",
                        "(IOPATH S Z (27.600000::27.600000) (24.200000::24.200000))",
                    ])
                ),
            )
        )
    );
    // The worst path to z is the one whose delay the file states: through
    // the rising select of u2, 77.6 ps after time zero.
    let max = path(&timing, "z", Analysis::Max);
    near(max.arrival, 77.6);
    let output = max.points.iter().find(|point| point.pin == "u2/Z").unwrap();
    near(output.delay, 27.6);
}

/// A first multiplexer whose data arc rises only, `combinational_rise`, so
/// that its select arc alone brings a falling edge to its output, and whose
/// select arc gives the same delay to either output edge.
const RISE_FIRST: &str = r#"
  cell (M1) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (S) { direction : input; capacitance : 2.5; }
    pin (Z) {
      direction : output;
      timing () {
        related_pin : "A"; timing_sense : positive_unate; timing_type : combinational_rise;
        cell_rise (t) { values ( "24.0, 24.0" ); }
        rise_transition (t) { values ( "14.0, 14.0" ); }
      }
      timing () {
        related_pin : "S"; timing_sense : non_unate;
        cell_rise (t) { values ( "30.0, 30.0" ); }
        cell_fall (t) { values ( "30.0, 30.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
        fall_transition (t) { values ( "16.25, 27.5" ); }
      }
    }
  }
  cell (M2) {
    pin (S) { direction : input; capacitance : 2.5; }
    pin (Z) {
      direction : output;
      timing () {
        related_pin : "S"; timing_sense : non_unate;
        cell_rise (t) { values ( "24.0, 42.0" ); }
        cell_fall (t) { values ( "24.0, 42.0" ); }
        rise_transition (t) { values ( "11.0, 20.0" ); }
        fall_transition (t) { values ( "11.0, 20.0" ); }
      }
    }
  }
"#;

#[test]
fn of_two_input_edges_that_arrive_together_the_rising_one_decides() {
    let library = library(RISE_FIRST);
    let netlist_src = "module top (a, sel, z);\n  input a, sel;\n  output z;\n  wire m;\n  M1 u1 (.A(a), .S(sel), .Z(m));\n  M2 u2 (.S(m), .Z(z));\nendmodule\n";
    let netlist = design(netlist_src, &library);
    let mut constraints = combinational(&["a", "sel"], &["z"]);
    constraints
        .inputs
        .insert("sel".to_owned(), input(20.0, 20.0));
    constraints.inputs.insert("a".to_owned(), input(30.0, 20.0));
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // The select arc of u1 brings 20 + 30 = 50 ps to both output edges of m:
    // through a rising select, with a 14 ps transition, and through a
    // falling one, with a 20 ps transition. The data arc brings 54 ps to the
    // rising edge alone, and leaves the falling edge its 20 ps transition.
    //
    // Under Min the two input edges of the select arc of u2 arrive together
    // at 50 ps. The rising one is visited last and is kept, so 22 + 0.4 * 14
    // = 27.6 ps is stated for the rising output, not the 22 + 0.4 * 20 = 30
    // ps of the falling one. Under Max the rising select arrives at 54 ps
    // and 54 + 27.6 = 81.6 ps beats 50 + 30 = 80 ps: 27.6 ps again. The
    // falling output takes the earliest of 77.6 ps and 80 ps under Min, and
    // the latest of 81.6 ps and 80 ps under Max: 27.6 ps at both ends.
    //
    // The data arc of u1 rises only: its falling delay is left empty.
    assert_eq!(
        file,
        sdf_file(
            "top",
            &format!(
                "{}{}",
                cell(
                    "u1",
                    "M1",
                    &delay(&[
                        "(IOPATH A Z (24.000000::24.000000) ())",
                        "(IOPATH S Z (30.000000::30.000000) (30.000000::30.000000))",
                    ])
                ),
                cell(
                    "u2",
                    "M2",
                    &delay(&[&format!("(IOPATH S Z {} {})", both(27.6), both(27.6))])
                ),
            )
        )
    );
    arcs_on_paths_agree(&netlist, &timing);
}

/// A cell whose select pin has two `timing()` groups, as a conditioned arc
/// would: a fast one and a slow one.
const TWICE: &str = r#"
  cell (SEL) {
    pin (S) { direction : input; capacitance : 2.0; }
    pin (Z) {
      direction : output;
      timing () {
        related_pin : "S"; timing_sense : non_unate;
        cell_rise (t) { values ( "10.0, 10.0" ); }
        cell_fall (t) { values ( "10.0, 10.0" ); }
        rise_transition (t) { values ( "10.0, 10.0" ); }
        fall_transition (t) { values ( "10.0, 10.0" ); }
      }
      timing () {
        related_pin : "S"; timing_sense : non_unate;
        cell_rise (t) { values ( "30.0, 30.0" ); }
        cell_fall (t) { values ( "30.0, 30.0" ); }
        rise_transition (t) { values ( "10.0, 10.0" ); }
        fall_transition (t) { values ( "10.0, 10.0" ); }
      }
    }
  }
"#;

#[test]
fn arcs_between_the_same_two_pins_are_stated_as_one_iopath() {
    let library = library(TWICE);
    let netlist = design(
        "module top (s, z);\n  input s;\n  output z;\n  SEL u (.S(s), .Z(z));\nendmodule\n",
        &library,
    );
    let timing = analyze(&netlist, &combinational(&["s"], &["z"])).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // The earliest arrival comes through the fast group and the latest
    // through the slow one; each analysis states its own.
    assert_eq!(
        file,
        sdf_file(
            "top",
            &cell(
                "u",
                "SEL",
                &delay(&[&format!(
                    "(IOPATH S Z {} {})",
                    ends(10.0, 30.0),
                    ends(10.0, 30.0)
                )])
            )
        )
    );
    let cell = annotations(&netlist, &timing.annotations, "u");
    assert_eq!(cell.arcs.len(), 1);
}

#[test]
fn an_arc_that_no_arrival_reaches_is_left_out() {
    let library = stdcells();
    let netlist = design(
        "module top (a, b, y, w);\n  input a, b;\n  output y, w;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(y));\n  INV u3 (.A(b), .ZN(w));\nendmodule\n",
        &library,
    );
    // Nothing constrains b, so no arrival reaches u3, and its arc is left
    // out with its instance.
    let timing = analyze(&netlist, &combinational(&["a"], &["y", "w"])).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();
    let inverter = |name, rise, fall| {
        cell(
            name,
            "INV",
            &delay(&[&format!("(IOPATH A ZN {} {})", both(rise), both(fall))]),
        )
    };
    assert_eq!(
        file,
        sdf_file(
            "top",
            &format!(
                "{}{}",
                // n loads u1 with the 2 fF of u2/A, which then switches in
                // 10 + 0.2 * 10 + 0.5 * 2 = 13 ps into the 3 fF of y.
                inverter("u1", 25.6, 19.2),
                inverter("u2", 27.6, 20.7),
            ),
        )
    );
    assert_eq!(timing.annotations.cells.len(), 2);

    // With nothing constrained, the file holds its header alone.
    let file = file_of(&netlist, &TimingConstraints::default());
    assert_eq!(file, header("top") + ")\n");
}

/// Two flip-flops on one buffer: `ckbuf` drives `c`, which clocks `ff1` and
/// `ff2`; `ff1` feeds `ff2` and `ff2` drives `dout`.
const IDEAL: &str = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  wire c, q;\n  BUF ckbuf (.A(clk), .Z(c));\n  DFF ff1 (.CK(c), .D(din), .Q(q));\n  DFF ff2 (.CK(c), .D(q), .Q(dout));\nendmodule\n";

/// The constraints of `IDEAL`: an ideal 100 ps clock `clk` with a 20 ps
/// transition, on its port and at the clock pins, `din` at 10 ps with a 10 ps transition, and `dout`
/// driving 3 fF.
fn ideal_clock() -> TimingConstraints {
    TimingConstraints {
        clock_groups: Vec::new(),
        interclock_uncertainty: Default::default(),
        exceptions: Vec::new(),
        derate: Default::default(),
        disabled: Vec::new(),
        case_values: Vec::new(),
        clock_gating: Default::default(),
        drive_limits: Default::default(),
        min_pulse_widths: Default::default(),
        clocks: [(
            "clk".to_owned(),
            Clock {
                period: 100.0,
                waveform: vec![0.0, 50.0],
                propagation: ClockPropagation::Ideal,
                sources: vec!["clk".to_owned()],
                transition: Latency {
                    min: RiseFall {
                        rise: 20.0,
                        fall: 20.0,
                    },
                    max: RiseFall {
                        rise: 20.0,
                        fall: 20.0,
                    },
                },
                ..Default::default()
            },
        )]
        .into(),
        inputs: [
            ("clk".to_owned(), input(0.0, 20.0)),
            ("din".to_owned(), input(10.0, 10.0)),
        ]
        .into(),
        outputs: [(
            "dout".to_owned(),
            OutputConstraint::new("clk", 1.0, 5.0, 3.0),
        )]
        .into(),
        wire_caps: BTreeMap::new(),
    }
}

/// The RC tree of `c`: a 1 kΩ segment from the buffer to a node with 1 fF,
/// then 2 kΩ to `ff1/CK` and 3 kΩ to `ff2/CK`.
fn clock_tree() -> spef::Spef {
    spef::parse(
        "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"top\"\n*DIVIDER /\n*DELIMITER :\n*BUS_DELIMITER [ ]\n\
         *T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 KOHM\n*L_UNIT 1 HENRY\n\
         *D_NET c 1\n*CONN\n*I ckbuf:Z O\n*I ff1:CK I\n*I ff2:CK I\n*CAP\n1 c:1 1\n*RES\n\
         1 ckbuf:Z c:1 1\n2 c:1 ff1:CK 2\n3 c:1 ff2:CK 3\n*END\n",
    )
    .unwrap()
}

#[test]
fn an_ideal_clock_network_states_the_delays_the_analysis_ignores() {
    let library = stdcells();
    let netlist = design(IDEAL, &library);
    let constraints = ideal_clock();
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // Without parasitics the buffer drives the two clock pins, 3 fF: it
    // switches in 14 + 0.3 * 20 + 0.6 * 3 = 21.8 ps at the 20 ps transition
    // of the clock port, the one every pin of the network keeps. The flops
    // launch Q at that same transition: ff1 into the 2 fF of ff2/D, ff2 into
    // the 3 fF of dout. ff1 takes the data at 10 ps and ff2 at the 10 +
    // 0.2 * 20 + 0.5 * 2 = 15 ps of q.
    let flop = |name, rise, fall, setup_rise, setup_fall, hold_rise, hold_fall| {
        cell(
            name,
            "DFF",
            &format!(
                "{}{}",
                delay(&[&format!("(IOPATH CK Q {} {})", both(rise), both(fall))]),
                timingcheck(&[
                    &format!("(SETUP (posedge D) (posedge CK) {})", both(setup_rise)),
                    &format!("(SETUP (negedge D) (posedge CK) {})", both(setup_fall)),
                    &format!("(HOLD (posedge D) (posedge CK) {})", both(hold_rise)),
                    &format!("(HOLD (negedge D) (posedge CK) {})", both(hold_fall)),
                ]),
            ),
        )
    };
    let buffer = |value: f64| {
        cell(
            "ckbuf",
            "BUF",
            &delay(&[&format!("(IOPATH A Z {} {})", both(value), both(value))]),
        )
    };
    let flops = format!(
        "{}{}",
        flop("ff1", 32.2, 29.2, 10.5, 8.0, 4.0, 3.0),
        flop("ff2", 32.8, 29.8, 11.75, 9.0, 4.5, 3.5),
    );
    assert_eq!(file, sdf_file("top", &format!("{}{flops}", buffer(21.8))));

    // The analysis lets the clock through the buffer unchanged.
    let reported = path(&timing, "ff2/D", Analysis::Max);
    near(reported.capture_points[1].delay, 0.0);
    near(reported.capture_points[1].arrival, 100.0);

    // With the tree extracted, the file states its wire delays too, and the
    // buffer's load grows by the 1 fF of its node: 14 + 6 + 0.6 * 4 = 22.4
    // ps. Each clock pin is delayed by every resistance on its way times
    // the capacitance beyond it.
    let parasitics = clock_tree();
    let timing = analyze_with_spef(&netlist, &constraints, &parasitics).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();
    let wires = delay(&[
        &format!("(INTERCONNECT ckbuf/Z ff1/CK {})", both(7.0)),
        &format!("(INTERCONNECT ckbuf/Z ff2/CK {})", both(8.5)),
    ]);
    assert_eq!(
        file,
        sdf_file("top", &format!("{}{}{flops}", top(&wires), buffer(22.4)))
    );
    let wires: Vec<(String, String, f64)> = timing
        .annotations
        .wires
        .iter()
        .map(|wire| {
            (
                netlist.name(wire.driver),
                netlist.name(wire.load),
                wire.rise.max.unwrap(),
            )
        })
        .collect();
    assert_eq!(
        wires,
        [
            ("ckbuf.Z".to_owned(), "ff1.CK".to_owned(), 7.0),
            ("ckbuf.Z".to_owned(), "ff2.CK".to_owned(), 8.5)
        ]
    );
    // The ideal clock still ignores the wires.
    let reported = path(&timing, "ff2/D", Analysis::Max);
    near(reported.capture_points[2].delay, 0.0);
}

#[test]
fn a_check_no_data_edge_reaches_is_left_out() {
    let library = stdcells();
    let (netlist, mut constraints) = fixture(&library, "reg_to_reg");
    // Nothing constrains din, so no arrival reaches ff1/D. The clock still
    // launches ff1, and what it launches still reaches ff2.
    constraints.inputs.remove("din");
    let timing = analyze(&netlist, &constraints).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    assert_eq!(
        file,
        sdf_file(
            "reg_to_reg",
            concat!(
                " (CELL\n  (CELLTYPE \"BUF\")\n  (INSTANCE ckbuf1)\n  (DELAY\n   (ABSOLUTE\n",
                "    (IOPATH A Z (22.700000::22.700000) (22.700000::22.700000))\n   )\n  )\n )\n",
                " (CELL\n  (CELLTYPE \"BUF\")\n  (INSTANCE ckbuf2)\n  (DELAY\n   (ABSOLUTE\n",
                "    (IOPATH A Z (26.300000::26.300000) (26.300000::26.300000))\n   )\n  )\n )\n",
                " (CELL\n  (CELLTYPE \"DFF\")\n  (INSTANCE ff1)\n  (DELAY\n   (ABSOLUTE\n",
                "    (IOPATH CK Q (32.275000::32.275000) (29.275000::29.275000))\n   )\n  )\n )\n",
                " (CELL\n  (CELLTYPE \"INV\")\n  (INSTANCE u1)\n  (DELAY\n   (ABSOLUTE\n",
                "    (IOPATH A ZN (29.300000::29.300000) (21.975000::21.975000))\n   )\n  )\n )\n",
                " (CELL\n  (CELLTYPE \"BUF\")\n  (INSTANCE ubuf)\n  (DELAY\n   (ABSOLUTE\n",
                "    (IOPATH A Z (21.515000::21.515000) (21.515000::21.515000))\n   )\n  )\n )\n",
                " (CELL\n  (CELLTYPE \"DFF\")\n  (INSTANCE ff2)\n  (DELAY\n   (ABSOLUTE\n",
                "    (IOPATH CK Q (37.975000::37.975000) (34.975000::34.975000))\n   )\n  )\n",
                "  (TIMINGCHECK\n",
                "    (SETUP (posedge D) (posedge CK) (11.877500::11.877500))\n",
                "    (SETUP (negedge D) (posedge CK) (9.102000::9.102000))\n",
                "    (HOLD (posedge D) (posedge CK) (4.551000::4.551000))\n",
                "    (HOLD (negedge D) (posedge CK) (3.551000::3.551000))\n",
                "  )\n )\n",
            ),
        )
    );
    assert!(annotations(&netlist, &timing.annotations, "ff1")
        .checks
        .is_empty());
    assert_eq!(
        annotations(&netlist, &timing.annotations, "ff2")
            .checks
            .len(),
        2
    );
}

/// An escaped instance name with the hierarchy divider in it, a bus bit
/// port, an escaped scalar port, and wires extracted around them.
const ESCAPED: &str = "module top (\\in.1 , a, y, \\z[0] );\n  input \\in.1 ;\n  input [1:0] a;\n  output [1:0] y;\n  output \\z[0] ;\n  wire n, n2;\n  INV \\u1/x (.A(\\in.1 ), .ZN(n));\n  INV u2 (.A(a[0]), .ZN(y[1]));\n  INV u3 (.A(n), .ZN(n2));\n  INV u4 (.A(n2), .ZN(\\z[0] ));\nendmodule\n";

/// The wires of `n`, `y[1]` and `\\z[0] `: 1 kΩ from each driver to its load,
/// with 1 fF of wire at u3/A and 1.5 fF at the two ports.
fn escaped_wires() -> spef::Spef {
    spef::parse(
        "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"top\"\n*DIVIDER /\n*DELIMITER :\n*BUS_DELIMITER [ ]\n\
         *T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 KOHM\n*L_UNIT 1 HENRY\n\
         *D_NET n 1\n*CONN\n*I u1\\/x:ZN O\n*I u3:A I\n*CAP\n1 u3:A 1\n*RES\n1 u1\\/x:ZN u3:A 1\n*END\n\
         *D_NET y[1] 1.5\n*CONN\n*I u2:ZN O\n*P y[1] O\n*CAP\n1 y[1] 1.5\n*RES\n1 u2:ZN y[1] 1\n*END\n\
         *D_NET z\\[0\\] 1.5\n*CONN\n*I u4:ZN O\n*P z\\[0\\] O\n*CAP\n1 z\\[0\\] 1.5\n*RES\n1 u4:ZN z\\[0\\] 1\n*END\n",
    )
    .unwrap()
}

#[test]
fn names_are_escaped_by_the_sdf_rules() {
    let library = stdcells();
    let netlist = design(ESCAPED, &library);
    let constraints = combinational(&["\\in.1 ", "a[0]"], &["y[1]", "\\z[0] "]);
    let parasitics = escaped_wires();
    let timing = analyze_with_spef(&netlist, &constraints, &parasitics).unwrap();
    let file = sdf::write(&netlist, &timing.annotations).unwrap();

    // Each wire delays its load by 1 kΩ times the capacitance beyond it:
    // the 2 fF of u3/A and 1 fF of wire at n, and 1.5 fF of wire with the
    // 3 fF pin load of each port. The net bits come in the order of the
    // netlist: the port bits in port order, connected or not, then n, then
    // the bits a connection names.
    let wires = delay(&[
        &format!("(INTERCONNECT u2/ZN y[1] {})", both(4.5)),
        &format!("(INTERCONNECT u4/ZN \"\\\\z[0] \" {})", both(4.5)),
        &format!("(INTERCONNECT \"\\\\u1\\/x /ZN\" u3/A {})", both(3.0)),
    ]);
    // The inverter behind the escaped instance loads n with 3 fF, u2 loads
    // y[1] with 4.5 fF, and u3 and u4 take the transition of the one before.
    let inverter = |instance, rise, fall| {
        cell(
            instance,
            "INV",
            &delay(&[&format!("(IOPATH A ZN {} {})", both(rise), both(fall))]),
        )
    };
    let cells = format!(
        "{}{}{}{}",
        inverter("\"\\\\u1\\/x \"", 26.4, 19.8),
        inverter("u2", 27.6, 20.7),
        inverter("u3", 27.0, 20.25),
        inverter("u4", 29.08, 21.81),
    );
    // In the file the escaped instance is written in its Verilog spelling,
    // `\u1/x `, and the escaped port as `\z[0] `: in double quotes, with
    // the backslash doubled and the divider escaped. The bus bit `y[1]` and
    // the simple names are bare.
    assert_eq!(file, sdf_file("top", &format!("{}{cells}", top(&wires))));
}

#[test]
fn an_entry_that_does_not_fit_the_netlist_is_refused() {
    let library = stdcells();
    let netlist = design(
        "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n",
        &library,
    );
    let empty = Annotations::default();
    assert_eq!(sdf::write(&netlist, &empty), Ok(sdf_file("top", "")));

    let instance = |instance| Annotations {
        cells: vec![CellAnnotations {
            instance,
            arcs: Vec::new(),
            checks: Vec::new(),
        }],
        wires: Vec::new(),
    };
    assert_eq!(
        sdf::write(&netlist, &instance(1)),
        Err(SdfError::Unknown {
            what: "instance 1".to_owned()
        })
    );
    assert_eq!(
        sdf::write(&netlist, &instance(0)),
        Ok(sdf_file("top", "")),
        "an instance that states nothing is written as nothing"
    );

    let arc = |from, to| Annotations {
        cells: vec![CellAnnotations {
            instance: 0,
            arcs: vec![ArcDelays {
                from,
                to,
                rise: MinMax {
                    min: Some(1.0),
                    max: Some(2.0),
                },
                fall: MinMax::default(),
            }],
            checks: Vec::new(),
        }],
        wires: Vec::new(),
    };
    assert_eq!(
        sdf::write(&netlist, &arc(2, 1)),
        Err(SdfError::Unknown {
            what: "pin 2 of instance u1".to_owned()
        })
    );
    assert_eq!(
        sdf::write(&netlist, &arc(0, 5)),
        Err(SdfError::Unknown {
            what: "pin 5 of instance u1".to_owned()
        })
    );
    assert_eq!(
        sdf::write(&netlist, &arc(0, 1)),
        Ok(sdf_file(
            "top",
            &cell(
                "u1",
                "INV",
                &delay(&["(IOPATH A ZN (1.000000::2.000000) ())"])
            )
        ))
    );

    // A recovery or a removal check is an entry of its own, for each data
    // edge that states a value, at the clock edge its type names.
    let check = |timing_type| Annotations {
        cells: vec![CellAnnotations {
            instance: 0,
            arcs: Vec::new(),
            checks: vec![CheckValues {
                pin: 1,
                related: 0,
                timing_type,
                rise: MinMax {
                    min: Some(1.0),
                    max: None,
                },
                fall: MinMax::default(),
            }],
        }],
        wires: Vec::new(),
    };
    for (timing_type, kind, clock) in [
        (TimingType::RecoveryRising, "RECOVERY", "posedge"),
        (TimingType::RecoveryFalling, "RECOVERY", "negedge"),
        (TimingType::RemovalRising, "REMOVAL", "posedge"),
        (TimingType::RemovalFalling, "REMOVAL", "negedge"),
    ] {
        assert_eq!(
            sdf::write(&netlist, &check(timing_type)),
            Ok(sdf_file(
                "top",
                &cell(
                    "u1",
                    "INV",
                    &timingcheck(&[&format!("({kind} (posedge ZN) ({clock} A) (1.000000::))")])
                )
            )),
            "{timing_type:?}"
        );
    }

    // Any other check is refused, naming the one it is.
    assert_eq!(
        sdf::write(&netlist, &check(TimingType::Clear)),
        Err(SdfError::Check {
            instance: "u1".to_owned(),
            pin: "ZN".to_owned(),
            timing_type: TimingType::Clear,
        })
    );

    let wire = |net, driver, load| Annotations {
        cells: Vec::new(),
        wires: vec![WireDelay {
            net,
            driver,
            load,
            rise: MinMax {
                min: Some(1.0),
                max: Some(1.0),
            },
            fall: MinMax {
                min: Some(1.0),
                max: Some(1.0),
            },
        }],
    };
    let (a, b) = (Terminal::Port(NetId(0)), Terminal::Port(NetId(1)));
    assert_eq!(
        sdf::write(&netlist, &wire(NetId(7), a, b)),
        Err(SdfError::Unknown {
            what: "net bit 7".to_owned()
        })
    );
    assert_eq!(
        sdf::write(&netlist, &wire(NetId(0), a, Terminal::Port(NetId(9)))),
        Err(SdfError::Unknown {
            what: "net bit 9".to_owned()
        })
    );
    assert_eq!(
        sdf::write(
            &netlist,
            &wire(
                NetId(0),
                a,
                Terminal::Pin {
                    instance: 3,
                    pin: 0
                }
            )
        ),
        Err(SdfError::Unknown {
            what: "instance 3".to_owned()
        })
    );
    assert_eq!(
        sdf::write(
            &netlist,
            &wire(
                NetId(0),
                a,
                Terminal::Pin {
                    instance: 0,
                    pin: 4
                }
            )
        ),
        Err(SdfError::Unknown {
            what: "pin 4 of instance u1".to_owned()
        })
    );
    assert_eq!(
        sdf::write(
            &netlist,
            &wire(
                NetId(1),
                Terminal::Pin {
                    instance: 0,
                    pin: 1
                },
                b
            )
        ),
        Ok(sdf_file(
            "top",
            &top(&delay(&["(INTERCONNECT u1/ZN b (1.000000::1.000000))"]))
        ))
    );

    // The first entry that does not fit is the one named: a wire after valid
    // ones, its driver before its load, and any wire before any instance.
    let driver = Terminal::Pin {
        instance: 0,
        pin: 1,
    };
    let after_a_valid_wire = |net, from, to| {
        let mut annotations = wire(NetId(1), driver, b);
        annotations.wires.extend(wire(net, from, to).wires);
        annotations.wires.extend(wire(NetId(8), a, b).wires);
        annotations.cells = instance(1).cells;
        sdf::write(&netlist, &annotations)
    };
    let (bad_driver, bad_load) = (Terminal::Port(NetId(5)), Terminal::Port(NetId(9)));
    for (net, from, to, what) in [
        (NetId(7), bad_driver, bad_load, "net bit 7"),
        (NetId(1), bad_driver, bad_load, "net bit 5"),
        (NetId(1), driver, bad_load, "net bit 9"),
        (NetId(1), driver, b, "net bit 8"),
    ] {
        assert_eq!(
            after_a_valid_wire(net, from, to),
            Err(SdfError::Unknown {
                what: what.to_owned()
            })
        );
    }
}

#[test]
fn a_stated_end_is_one_analysis() {
    assert!(!MinMax::default().is_stated());
    assert!(MinMax {
        min: None,
        max: Some(0.0)
    }
    .is_stated());
}

#[test]
fn equal_analyses_give_equal_bytes() {
    let library = stdcells();
    let (netlist, constraints) = fixture(&library, "comb_mux_adder");
    let first = file_of(&netlist, &constraints);
    let second = file_of(&netlist, &constraints);
    assert_eq!(first, second);
    assert!(!first.contains("DATE"));
    // The select arc of the multiplexer is `non_unate`: its two input edges
    // switch in the same 20 ps, so they state one delay per output edge.
    assert!(first.contains("(IOPATH S Z (31.400000::31.400000) (28.200000::28.200000))\n"));
    // Its two arcs from the data pins converge with it on the same output,
    // where the analyses keep different transitions.
    assert!(first.contains("(IOPATH B ZN (18.300000::18.600000) (14.250000::14.500000))\n"));
}
