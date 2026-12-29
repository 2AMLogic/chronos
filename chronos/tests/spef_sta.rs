//! Extracted parasitics through the public SPEF reader and analysis APIs:
//! the load and the Elmore wire delay an annotated net gives, on data and on
//! clock nets, the two-moment wire model and the thresholds it converts
//! slews between, the pi model of a net's driving-point admittance and the
//! effective-capacitance wire model that reads a driver's tables through it,
//! how the names of a SPEF file are matched to the netlist, and every way an
//! annotation is refused.
//!
//! The cells are those of `fixtures/chronos_test_stdcells.lib`, whose tables
//! are linear: with `s` the input transition in ps and `c` the load in fF, an
//! `INV` falls after `15 + 0.30 s + 0.6 c` and rises after
//! `20 + 0.40 s + 0.8 c`, a `BUF` switches after `14 + 0.30 s + 0.6 c`, and
//! every output transition is `10 + 0.20 s + 0.5 c`. An `INV/A`, a `BUF/A`
//! and a `DFF/D` pin hold 2.0 fF and a `DFF/CK` pin 1.5 fF. With resistances
//! in kilohms and capacitances in femtofarads, a product is a time in ps.

use std::collections::BTreeMap;

use chronos::liberty::{parse as parse_library, Library, SlewThresholds, Table, Variable};
use chronos::netlist::{link, parse as parse_design, Netlist};
use chronos::sdc::{self, RiseFall};
use chronos::spef::{self, PiModel, Spef, TreeError};
use chronos::sta::{
    analyze, analyze_with_options, analyze_with_spef, Analysis, AnalysisOptions, AnnotationError,
    Clock, ClockPropagation, InputConstraint, InputReference, Latency, MinMax, OutputConstraint,
    Path, PathPoint, StaError, TimingConstraints, TimingResult, Transition, WireDelay, WireModel,
};

const TOL: f64 = 1e-9;

fn stdcells() -> Library {
    let lib = include_str!("../../fixtures/chronos_test_stdcells.lib");
    Library::from_ast(&parse_library(lib).unwrap()).unwrap()
}

fn design<'lib>(source: &str, library: &'lib Library) -> Netlist<'lib> {
    link(&parse_design(source).unwrap().modules[0], library).unwrap()
}

/// A SPEF header in ps, fF and kilohms, with `/`, `:` and `[ ]`.
const HEADER: &str = "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"top\"\n*DIVIDER /\n*DELIMITER :\n*BUS_DELIMITER [ ]\n*T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 KOHM\n*L_UNIT 1 HENRY\n";

fn parasitics(nets: &str) -> Spef {
    spef::parse(&format!("{HEADER}{nets}")).unwrap()
}

#[test]
fn a_disabled_driver_still_supplies_the_extracted_slew_to_its_receiver() {
    let mut library = stdcells();
    let nand = library
        .cells
        .iter_mut()
        .find(|cell| cell.name == "NAND2")
        .unwrap();
    let input = nand.pins.iter_mut().find(|pin| pin.name == "A").unwrap();
    input.rise_capacitance = Some(3.0);
    input.fall_capacitance = Some(1.0);
    let netlist = design(
        "module top(input d, input x, output y);
         wire n, m; BUF u(.A(d), .Z(n)); NAND2 g(.A(n), .B(x), .ZN(m));
         BUF outbuf(.A(m), .Z(y)); endmodule",
        &library,
    );
    let spef = parasitics(
        "*D_NET n 2\n*CONN\n*I u:Z O\n*I g:A I\n*CAP\n1 g:A 2\n*RES\n1 u:Z g:A 25\n*END\n",
    );
    let timed = |wire_model, commands: &str| {
        let sdc = format!(
            "create_clock -name v -period 45
             set_input_delay 1 -clock v [get_ports x]
             set_input_transition 1 [get_ports x]
             set_output_delay 1 -clock v [get_ports y]
             {commands}"
        );
        let constraints =
            TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library).unwrap()).unwrap();
        let options = AnalysisOptions {
            wire_model,
            ..Default::default()
        };
        analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap()
    };
    for model in [
        WireModel::TwoMoment,
        WireModel::TwoMomentRamp,
        WireModel::EffectiveCapacitanceRampWire,
    ] {
        let control = timed(model, "");
        let disable = "set_disable_timing [get_pins u/Z]";
        let cut = timed(model, disable);
        let slew =
            |result: &TimingResult, pin| result.slews.iter().find(|s| s.pin == pin).unwrap().slew;
        assert!(slew(&control, "g/A") > slew(&control, "u/Z"));
        let setup = path(&control, "y", Analysis::Max);
        assert_eq!(setup.startpoint, "x");
        if model == WireModel::TwoMoment {
            assert!(setup.slack < 0.0, "{setup:?}");
            // Even when the driver has the latest timed arrival, only its
            // electrical transition may cross the disabled net edge.
            let delay = "set_input_delay 200 -clock v [get_ports d]
                         set_input_transition 0 [get_ports d]";
            let active = timed(model, delay);
            assert_eq!(path(&active, "y", Analysis::Max).startpoint, "d");
            let wire = &active.annotations.wires[0];
            // The 25 kilohm line sees 5 fF rising and 3 fF falling at g/A.
            near(wire.rise.max.unwrap(), 125.0 * 2.0_f64.ln());
            near(wire.fall.max.unwrap(), 75.0 * 2.0_f64.ln());
            // The rise sets the worst 10–90 % slew, including across the cut edge.
            near(
                slew(&cut, "g/A"),
                slew(&cut, "u/Z").hypot(125.0 * 9.0_f64.ln()),
            );
            assert_eq!(
                timed(model, &format!("{delay}\n{disable}")).paths,
                cut.paths
            );
        }
        near(slew(&cut, "g/A"), slew(&control, "g/A"));
        assert_eq!(cut.paths, control.paths);
        assert!(cut.annotations.wires.is_empty());
    }
}

/// Two inverters in a row: `a -> u1 -> n -> u2 -> b`.
const CHAIN: &str = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";

/// Every input port arrives at 10 ps with a 10 ps transition; every output
/// port is checked against the ideal virtual clock `vclk` of 200 ps with
/// 5 ps of external delay and drives 3 fF.
fn combinational(inputs: &[&str], outputs: &[&str]) -> TimingConstraints {
    let input = InputConstraint {
        arrival_min: 10.0,
        arrival_max: 10.0,
        transition_rise: 10.0,
        transition_fall: 10.0,
        driving_cell: Default::default(),
        reference: InputReference::Unclocked,
    };
    let output = OutputConstraint {
        clock: "vclk".to_owned(),
        delay_min: 5.0,
        delay_max: 5.0,
        pin_load: 3.0,
    };
    TimingConstraints {
        clocks: [(
            "vclk".to_owned(),
            Clock {
                period: 200.0,
                waveform: vec![0.0, 100.0],
                propagation: ClockPropagation::Ideal,
                sources: Vec::new(),
                ..Default::default()
            },
        )]
        .into(),
        inputs: inputs
            .iter()
            .map(|&name| (name.to_owned(), input.clone()))
            .collect(),
        outputs: outputs
            .iter()
            .map(|&name| (name.to_owned(), output.clone()))
            .collect(),
        wire_caps: BTreeMap::new(),
        clock_groups: Vec::new(),
        interclock_uncertainty: Default::default(),
        exceptions: Vec::new(),
        derate: Default::default(),
        disabled: Vec::new(),
        case_values: Vec::new(),
        clock_gating: Default::default(),
        drive_limits: Default::default(),
    }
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

#[track_caller]
fn point<'t>(path: &'t Path, pin: &str) -> &'t PathPoint {
    path.points
        .iter()
        .find(|point| point.pin == pin)
        .unwrap_or_else(|| panic!("no point {pin} on the path to {}", path.endpoint))
}

#[track_caller]
fn refused(netlist: &Netlist<'_>, constraints: &TimingConstraints, spef: &Spef) -> AnnotationError {
    match analyze_with_spef(netlist, constraints, spef) {
        Err(StaError::Annotation(error)) => error,
        other => panic!("expected an annotation error, got {other:?}"),
    }
}

/// The delay of a wire that states one for both edges and both analyses.
fn one_delay(wire: &WireDelay) -> f64 {
    let delay = wire.rise.max.expect("a stated delay");
    let all = MinMax {
        min: Some(delay),
        max: Some(delay),
    };
    assert_eq!((wire.rise, wire.fall), (all, all));
    delay
}

#[test]
fn a_receiver_pin_capacitance_enters_the_wire_delay() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    // One 4 kilohm resistor from u1/ZN to u2/A, with 3 fF of wire at the far
    // end and 1 fF at the driver. u2/A itself holds 2 fF.
    let spef = parasitics(
        "*D_NET n 4\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n2 u1:ZN 1\n*RES\n1 u1:ZN u2:A 4\n*END\n",
    );
    let constraints = combinational(&["a"], &["b"]);
    let wired = analyze_with_spef(&netlist, &constraints, &spef).unwrap();

    // The same 4 fF of wire as one lump, with no resistance.
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("n".to_owned(), 4.0);
    let lumped = analyze(&netlist, &lumped).unwrap();

    for analysis in [Analysis::Min, Analysis::Max] {
        let wired = path(&wired, "b", analysis);
        let lumped = path(&lumped, "b", analysis);
        let driver = point(wired, "u1/ZN");
        let receiver = point(wired, "u2/A");
        // R * (Cp + C at the node) = 4 * (2 + 3) = 20 ps: 12 ps without the pin.
        near(receiver.delay, 20.0);
        near(receiver.arrival, driver.arrival + 20.0);
        // The driver is loaded by the 4 fF of wire and the 2 fF of the pin.
        assert_eq!((driver.cap, driver.fanout), (Some(6.0), Some(1)));
        // The wire leaves the slew as it is.
        assert_eq!(receiver.slew, driver.slew);
        // The load is that of the lump, so the cells are as fast: only the
        // wire delay is new, here and at everything downstream.
        near(driver.arrival, point(lumped, "u1/ZN").arrival);
        near(driver.delay, point(lumped, "u1/ZN").delay);
        near(point(lumped, "u2/A").delay, 0.0);
        near(wired.arrival, lumped.arrival + 20.0);
        near(wired.required, lumped.required);
        // A later arrival takes from a setup slack and adds to a hold slack.
        let later = match analysis {
            Analysis::Min => 20.0,
            Analysis::Max => -20.0,
        };
        near(wired.slack, lumped.slack + later);
    }
}

#[test]
fn a_branched_net_delays_each_receiver_by_its_own_elmore_delay() {
    let library = stdcells();
    // u1 drives the output port b, which also feeds u2.
    let netlist = design(
        "module top (a, b, c);\n  input a;\n  output b, c;\n  INV u1 (.A(a), .ZN(b));\n  INV u2 (.A(b), .ZN(c));\nendmodule\n",
        &library,
    );
    // u1/ZN -1- b:1 -2- u2/A, and b:1 -3- the port b. A 2 fF coupling
    // capacitor ties b:1 to a node of another net, written partner first.
    let spef = parasitics(
        "*D_NET b 3.5\n*CONN\n*I u1:ZN O\n*I u2:A I\n*P b O\n*CAP\n1 b:1 1\n2 other:5 b:1 2\n3 u2:A 0.5\n*RES\n1 u1:ZN b:1 1\n2 b:1 u2:A 2\n3 b:1 b 3\n*END\n",
    );
    let mut constraints = combinational(&["a"], &["b", "c"]);
    // A net without a SPEF block keeps its lump.
    constraints.wire_caps.insert("c".to_owned(), 4.0);
    let timing = analyze_with_spef(&netlist, &constraints, &spef).unwrap();

    for analysis in [Analysis::Min, Analysis::Max] {
        // Below u2/A: 0.5 + 2 fF. Below the port: its 3 fF pin load. Below
        // b:1: 1 + 2 fF and both branches, 8.5 fF, which is the whole net.
        let to_b = path(&timing, "b", analysis);
        let driver = point(to_b, "u1/ZN");
        assert_eq!((driver.cap, driver.fanout), (Some(8.5), Some(2)));
        let port = point(to_b, "b");
        near(port.delay, 1.0 * 8.5 + 3.0 * 3.0);
        near(port.arrival, driver.arrival + 17.5);

        let to_c = path(&timing, "c", analysis);
        let receiver = point(to_c, "u2/A");
        near(receiver.delay, 1.0 * 8.5 + 2.0 * 2.5);
        near(receiver.arrival, point(to_c, "u1/ZN").arrival + 13.5);
        // c has no SPEF block: 4 fF of wire and the 3 fF pin load, no delay.
        let last = point(to_c, "u2/ZN");
        assert_eq!((last.cap, last.fanout), (Some(7.0), Some(1)));
        near(point(to_c, "c").delay, 0.0);
        near(point(to_c, "c").arrival, last.arrival);
    }
}

/// A buffer clocks two flip-flops over the net `ck`: `ff1` takes `din`, and
/// `ff2` takes what `ff1` launches and drives `dout`.
const PIPELINE: &str = "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  wire ck, q;\n  BUF ckbuf (.A(clk), .Z(ck));\n  DFF ff1 (.CK(ck), .D(din), .Q(q));\n  DFF ff2 (.CK(ck), .D(q), .Q(dout));\nendmodule\n";

/// `ck` as two wires from the buffer: 1 kilohm and 1 fF to `ff1/CK`, and
/// 2 kilohms and 2 fF to `ff2/CK`. With the 1.5 fF of each clock pin, the
/// edge reaches `ff1/CK` after 1 * 2.5 = 2.5 ps and `ff2/CK` after
/// 2 * 3.5 = 7 ps.
const CLOCK_NET: &str = "*D_NET ck 3\n*CONN\n*I ckbuf:Z O\n*I ff1:CK I\n*I ff2:CK I\n*CAP\n1 ff1:CK 1\n2 ff2:CK 2\n*RES\n1 ckbuf:Z ff1:CK 1\n2 ckbuf:Z ff2:CK 2\n*END\n";

/// `clk` of 100 ps on the port `clk`, launched with a 20 ps transition;
/// `din` at 40 ps with a 20 ps transition; `dout` against `clk` with 5 ps of
/// external delay and 3 fF.
fn sequential(propagation: ClockPropagation) -> TimingConstraints {
    let edge = |arrival| InputConstraint {
        arrival_min: arrival,
        arrival_max: arrival,
        transition_rise: 20.0,
        transition_fall: 20.0,
        driving_cell: Default::default(),
        reference: InputReference::Unclocked,
    };
    TimingConstraints {
        clocks: [(
            "clk".to_owned(),
            Clock {
                period: 100.0,
                waveform: vec![0.0, 50.0],
                propagation,
                sources: vec!["clk".to_owned()],
                // The transition at the clock pins of an ideal network.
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
            ("clk".to_owned(), edge(0.0)),
            ("din".to_owned(), edge(40.0)),
        ]
        .into(),
        outputs: [(
            "dout".to_owned(),
            OutputConstraint {
                clock: "clk".to_owned(),
                delay_min: 5.0,
                delay_max: 5.0,
                pin_load: 3.0,
            },
        )]
        .into(),
        wire_caps: BTreeMap::new(),
        clock_groups: Vec::new(),
        interclock_uncertainty: Default::default(),
        exceptions: Vec::new(),
        derate: Default::default(),
        disabled: Vec::new(),
        case_values: Vec::new(),
        clock_gating: Default::default(),
        drive_limits: Default::default(),
    }
}

#[test]
fn a_propagated_clock_net_delays_the_launch_and_the_capture() {
    let library = stdcells();
    let netlist = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Propagated);
    let wired = analyze_with_spef(&netlist, &constraints, &parasitics(CLOCK_NET)).unwrap();

    // The same 3 fF of clock wire as one lump: the same load on the buffer,
    // so the same cell delays and slews, and no wire delay.
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("ck".to_owned(), 3.0);
    let lumped = analyze(&netlist, &lumped).unwrap();

    // ff1 launches 2.5 ps later, and ff2 captures 7 ps later.
    let setup = path(&wired, "ff2/D", Analysis::Max);
    let lumped_setup = path(&lumped, "ff2/D", Analysis::Max);
    near(point(setup, "ff1/CK").delay, 2.5);
    near(
        point(setup, "ff1/CK").arrival,
        point(setup, "ckbuf/Z").arrival + 2.5,
    );
    near(setup.arrival, lumped_setup.arrival + 2.5);
    let captured = setup.capture_points.last().unwrap();
    assert_eq!(captured.pin, "ff2/CK");
    near(captured.delay, 7.0);
    near(setup.capture, lumped_setup.capture + 7.0);
    near(setup.required, lumped_setup.required + 7.0);
    near(setup.slack, lumped_setup.slack + 7.0 - 2.5);

    let hold = path(&wired, "ff2/D", Analysis::Min);
    let lumped_hold = path(&lumped, "ff2/D", Analysis::Min);
    near(hold.arrival, lumped_hold.arrival + 2.5);
    near(hold.required, lumped_hold.required + 7.0);
    near(hold.slack, lumped_hold.slack + 2.5 - 7.0);

    for analysis in [Analysis::Min, Analysis::Max] {
        // ff1 captures din on its own clock edge, 2.5 ps later.
        let to_ff1 = path(&wired, "ff1/D", analysis);
        let lumped_to_ff1 = path(&lumped, "ff1/D", analysis);
        near(to_ff1.arrival, lumped_to_ff1.arrival);
        near(to_ff1.required, lumped_to_ff1.required + 2.5);
        // ff2 launches dout 7 ps later, against a clock edge at the port.
        let to_dout = path(&wired, "dout", analysis);
        let lumped_to_dout = path(&lumped, "dout", analysis);
        near(to_dout.arrival, lumped_to_dout.arrival + 7.0);
        near(to_dout.required, lumped_to_dout.required);
    }
}

#[test]
fn an_ideal_clock_ignores_the_wire_delay_of_its_network() {
    let library = stdcells();
    let netlist = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Ideal);
    let wired = analyze_with_spef(&netlist, &constraints, &parasitics(CLOCK_NET)).unwrap();

    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("ck".to_owned(), 3.0);
    let lumped = analyze(&netlist, &lumped).unwrap();

    // Every pin of the clock network sees the edge as the waveform states
    // it, so the wire changes no path, and the load it puts on the buffer
    // is the lumped one. A back-annotation still states the wire.
    assert_eq!(wired.paths, lumped.paths);
    assert_eq!(wired.annotations.cells, lumped.annotations.cells);
    let delays: Vec<f64> = wired.annotations.wires.iter().map(one_delay).collect();
    assert_eq!(delays, [2.5, 7.0]);
    assert!(lumped.annotations.wires.is_empty());
    let setup = path(&wired, "ff2/D", Analysis::Max);
    near(point(setup, "ff1/CK").arrival, 0.0);
    near(point(setup, "ff1/CK").delay, 0.0);
    near(setup.capture, 100.0);
}

#[test]
fn an_ideal_clock_still_sees_the_wire_delay_of_the_data_it_launches() {
    let library = stdcells();
    let netlist = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Ideal);
    // q: 2 kilohms from ff1/Q to ff2/D, whose pin holds 2 fF.
    let spef =
        parasitics("*D_NET q 0\n*CONN\n*I ff1:Q O\n*I ff2:D I\n*RES\n1 ff1:Q ff2:D 2\n*END\n");
    let wired = analyze_with_spef(&netlist, &constraints, &spef).unwrap();
    let lumped = analyze(&netlist, &constraints).unwrap();
    for analysis in [Analysis::Min, Analysis::Max] {
        let wired = path(&wired, "ff2/D", analysis);
        near(point(wired, "ff2/D").delay, 4.0);
        near(
            wired.arrival,
            path(&lumped, "ff2/D", analysis).arrival + 4.0,
        );
    }
}

#[test]
fn names_are_matched_through_the_delimiters_of_the_header() {
    let library = stdcells();
    // A bus bit between an instance with an escaped, hierarchical-looking
    // name and a plain one.
    let netlist = design(
        "module top (a, b);\n  input a;\n  output b;\n  wire [1:0] d;\n  INV \\blk/u1 (.A(a), .ZN(d[1]));\n  INV u2 (.A(d[1]), .ZN(b));\nendmodule\n",
        &library,
    );
    let constraints = combinational(&["a"], &["b"]);
    let net = "*D_NET d[1] 1\n*CONN\n*I blk/u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 1\n*RES\n1 blk/u1:ZN u2:A 1\n*END\n";
    let plain = analyze_with_spef(&netlist, &constraints, &parasitics(net)).unwrap();
    // 1 kilohm into 1 fF of wire and the 2 fF of u2/A.
    near(point(path(&plain, "b", Analysis::Max), "u2/A").delay, 3.0);

    // In the flat netlist, an escaped slash in a resistor endpoint still
    // names the same instance as the unescaped slash in its connection.
    let mixed = net.replace("1 blk/u1:ZN u2:A", r"1 blk\/u1:ZN u2:A");
    assert_eq!(
        analyze_with_spef(&netlist, &constraints, &parasitics(&mixed)).unwrap(),
        plain
    );

    // The same net behind a name map, with the divider escaped.
    let mapped = format!(
        "{HEADER}*NAME_MAP\n*7 d[1]\n*8 blk\\/u1\n{}",
        net.replace("d[1]", "*7").replace("blk/u1", "*8")
    );
    let mapped = spef::parse(&mapped).unwrap();
    assert_eq!(mapped.nets[0].name, "d[1]");
    assert_eq!(
        analyze_with_spef(&netlist, &constraints, &mapped).unwrap(),
        plain
    );

    // The same net under other delimiters: `.` before a pin, `<` and `>`
    // around a bus bit.
    let other = format!(
        "{}{}",
        HEADER
            .replace("*DELIMITER :", "*DELIMITER .")
            .replace("*BUS_DELIMITER [ ]", "*BUS_DELIMITER < >"),
        net.replace("d[1]", "d<1>").replace(':', ".")
    );
    assert_eq!(
        analyze_with_spef(&netlist, &constraints, &spef::parse(&other).unwrap()).unwrap(),
        plain
    );

    // An escaped bracket is a character of a name, not a bus bit: the design
    // has no scalar net spelled `d[1]`.
    let escaped = parasitics(&net.replace("d[1]", "d\\[1\\]"));
    assert_eq!(
        refused(&netlist, &constraints, &escaped),
        AnnotationError::UnknownNet {
            net: "d\\[1\\]".to_owned()
        }
    );
}

/// The net `n` of [`CHAIN`] with the connections `conn`, 1 fF at `u2:A` and
/// one resistor between its two pins.
fn chain_net(conn: &str) -> String {
    format!("*D_NET n 1\n*CONN\n{conn}*CAP\n1 u2:A 1\n*RES\n1 u1:ZN u2:A 1\n*END\n")
}

const CHAIN_CONN: &str = "*I u1:ZN O\n*I u2:A I\n";

#[test]
fn equivalent_node_spellings_give_the_same_wire_delay() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    // Half the 2 fF coupling and the 2 fF pin are behind the 1 kilohm resistor.
    for (receiver, coupling, resistor) in [
        ("u2:A", "u1:ZN u2:A", "u1:ZN u2:A"),
        ("u2:A", r"u1:ZN u\2:A", "u1:ZN u2:A"),
        ("u2:A", r"u\2:A u1:ZN", "u1:ZN u2:A"),
        (r"u\2:A", "u1:ZN u2:A", "u1:ZN u2:A"),
        ("u2:A", "u1:ZN u2:A", r"u\1:ZN u\2:A"),
    ] {
        let net = format!("*D_NET n 2\n*CONN\n*I u1:ZN O\n*I {receiver} I\n*CAP\n1 {coupling} 2\n*RES\n1 {resistor} 1\n*END\n");
        let timing = analyze_with_spef(&netlist, &constraints, &parasitics(&net)).unwrap();
        near(point(path(&timing, "b", Analysis::Max), "u2/A").delay, 3.0);
    }

    // Grounded capacitance and internal resistor nodes use the same names.
    let net = parasitics(&format!("*D_NET n 1\n*CONN\n{CHAIN_CONN}*CAP\n1 u\\2:A 1\n*RES\n1 u1:ZN n:1 0\n2 \\n:1 u2:A 1\n*END\n"));
    let timing = analyze_with_spef(&netlist, &constraints, &net).unwrap();
    near(point(path(&timing, "b", Analysis::Max), "u2/A").delay, 3.0);
}

#[test]
fn escaped_delimiters_keep_distinct_rc_nodes() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    // A capacitor to a different node puts its full 2 fF on the receiver.
    for (internal, external) in [(r"n\:1", "n:1"), (r"n\[1\]:2", "n[1]:2")] {
        let net = format!("*D_NET n 2\n*CONN\n{CHAIN_CONN}*CAP\n1 {external} u2:A 2\n*RES\n1 u1:ZN {internal} 0\n2 {internal} u2:A 1\n*END\n");
        let timing = analyze_with_spef(&netlist, &constraints, &parasitics(&net)).unwrap();
        near(point(path(&timing, "b", Analysis::Max), "u2/A").delay, 4.0);
    }
}

#[test]
fn a_net_or_a_pin_the_design_lacks_is_refused() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);

    let unknown = parasitics(&chain_net(CHAIN_CONN).replace("*D_NET n ", "*D_NET nope "));
    assert_eq!(
        refused(&netlist, &constraints, &unknown),
        AnnotationError::UnknownNet {
            net: "nope".to_owned()
        }
    );

    for pin in [
        // No such instance, no such pin of the cell, no pin at all.
        "*I u9:A I",
        "*I u2:Q I",
        "*I u2 I",
        // No such port, and a net that is not a port.
        "*P nope I",
        "*P n O",
    ] {
        let spef = parasitics(&chain_net(&format!("{CHAIN_CONN}{pin}\n")));
        let name = pin.split(' ').nth(1).unwrap();
        assert_eq!(
            refused(&netlist, &constraints, &spef),
            AnnotationError::UnknownPin {
                net: "n".to_owned(),
                pin: name.to_owned()
            },
            "{pin}"
        );
    }
}

#[test]
fn connections_that_differ_from_the_netlist_are_refused() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);

    // A pin and a port of the design that the netlist ties to other nets.
    for (pin, name) in [("*I u1:A I", "u1:A"), ("*P a I", "a")] {
        let spef = parasitics(&chain_net(&format!("{CHAIN_CONN}{pin}\n")));
        assert_eq!(
            refused(&netlist, &constraints, &spef),
            AnnotationError::ForeignPin {
                net: "n".to_owned(),
                pin: name.to_owned()
            }
        );
    }

    // One pin under two spellings.
    let twice = parasitics(&chain_net(&format!("{CHAIN_CONN}*I u\\2:A I\n")));
    assert_eq!(
        refused(&netlist, &constraints, &twice),
        AnnotationError::DuplicatePin {
            net: "n".to_owned(),
            pin: "u\\2:A".to_owned()
        }
    );

    // A load, and then the driver, that the block leaves out.
    for (conn, pin) in [("*I u1:ZN O\n", "u2.A"), ("*I u2:A I\n", "u1.ZN")] {
        let spef = parasitics(&chain_net(conn));
        assert_eq!(
            refused(&netlist, &constraints, &spef),
            AnnotationError::MissingPin {
                net: "n".to_owned(),
                pin: pin.to_owned()
            }
        );
    }

    // One net bit under two spellings.
    let both = parasitics(&format!(
        "{}{}",
        chain_net(CHAIN_CONN),
        chain_net(CHAIN_CONN).replace("*D_NET n ", "*D_NET \\n ")
    ));
    assert_eq!(
        refused(&netlist, &constraints, &both),
        AnnotationError::DuplicateNet {
            net: "\\n".to_owned()
        }
    );
}

#[test]
fn a_net_that_is_not_a_resistive_tree_is_refused() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let net =
        |records: &str| parasitics(&format!("*D_NET n 1\n*CONN\n{CHAIN_CONN}{records}*END\n"));

    // Two resistors in parallel.
    let looped = net("*RES\n1 u1:ZN u2:A 1\n2 u2:A u1:ZN 1\n");
    assert!(matches!(
        refused(&netlist, &constraints, &looped),
        AnnotationError::NotATree { net, error: TreeError::Cycle { .. } } if net == "n"
    ));

    // Capacitance alone: nothing leads from the driver to the receiver.
    let capacitive = net("*CAP\n1 u2:A 1\n");
    assert_eq!(
        refused(&netlist, &constraints, &capacitive),
        AnnotationError::NotATree {
            net: "n".to_owned(),
            error: TreeError::Disconnected {
                node: "u2:A".to_owned()
            }
        }
    );

    // A node that hangs off nothing.
    let floating = net("*CAP\n1 n:9 1\n*RES\n1 u1:ZN u2:A 1\n");
    assert_eq!(
        refused(&netlist, &constraints, &floating),
        AnnotationError::NotATree {
            net: "n".to_owned(),
            error: TreeError::Disconnected {
                node: "n:9".to_owned()
            }
        }
    );

    // A coupling capacitor between two nodes of other nets.
    let stray = net("*CAP\n1 x:1 y:1 1\n*RES\n1 u1:ZN u2:A 1\n");
    assert!(matches!(
        refused(&netlist, &constraints, &stray),
        AnnotationError::NotATree {
            error: TreeError::NoLocalCouplingTerminal { .. },
            ..
        }
    ));

    // The error names itself and what is wrong with the network.
    let error = StaError::from(refused(&netlist, &constraints, &capacitive));
    assert_eq!(
        error.to_string(),
        "SPEF net \"n\" is not a resistive tree: u2:A is disconnected from the driver"
    );
}

#[test]
fn an_undriven_net_must_still_be_a_tree() {
    let library = stdcells();
    let netlist = design(&CHAIN.replace("wire n;", "wire n, spare;"), &library);
    let constraints = combinational(&["a"], &["b"]);
    let spare = |extra: &str| {
        parasitics(&format!(
            "*D_NET spare 0\n*RES\n1 spare:1 spare:2 1\n{extra}*END\n"
        ))
    };
    assert_eq!(
        analyze_with_spef(&netlist, &constraints, &spare("")).unwrap(),
        analyze(&netlist, &constraints).unwrap()
    );
    assert!(matches!(
        refused(&netlist, &constraints, &spare("2 spare:1 spare:2 1\n")),
        AnnotationError::NotATree { net, error: TreeError::Cycle { .. } } if net == "spare"
    ));
    assert!(matches!(
        refused(&netlist, &constraints, &spare("2 spare:3 spare:4 1\n")),
        AnnotationError::NotATree { net, error: TreeError::Disconnected { .. } } if net == "spare"
    ));
}

#[test]
fn a_pin_capacitance_that_is_negative_or_not_finite_is_refused() {
    let library = stdcells();
    // u1 drives the output port b over 3 kilohms, and u2 over 2 kilohms.
    let source = "module top (a, b, c);\n  input a;\n  output b, c;\n  INV u1 (.A(a), .ZN(b));\n  INV u2 (.A(b), .ZN(c));\nendmodule\n";
    let netlist = design(source, &library);
    let spef = parasitics(
        "*D_NET b 1\n*CONN\n*I u1:ZN O\n*I u2:A I\n*P b O\n*CAP\n1 b 1\n*RES\n1 u1:ZN u2:A 2\n2 u1:ZN b 3\n*END\n",
    );
    // The pin load of the port as the SDC reader and the conversion give it.
    let constrained = |pin_load: &str| {
        let commands = format!(
            "create_clock -name vclk -period 200\n\
             set_input_delay 10 -clock vclk [get_ports a]\n\
             set_input_transition 10 [get_ports a]\n\
             set_output_delay 5 -clock vclk [get_ports {{b c}}]\n\
             set_load -pin_load {pin_load} [get_ports b]\n"
        );
        TimingConstraints::try_from(&sdc::parse(&commands, &netlist, &library).unwrap()).unwrap()
    };
    let timing = analyze_with_spef(&netlist, &constrained("3"), &spef).unwrap();
    near(
        point(path(&timing, "b", Analysis::Max), "b").delay,
        3.0 * (1.0 + 3.0),
    );
    // 3 * (1 - 3) ps would have the port switch 6 ps before its driver.
    let error = refused(&netlist, &constrained("-3"), &spef);
    assert_eq!(
        error,
        AnnotationError::NotATree {
            net: "b".to_owned(),
            error: TreeError::InvalidExtraCap {
                node: "b".to_owned()
            }
        }
    );
    // The message names the capacitance at fault, not the tree.
    assert_eq!(
        StaError::from(error).to_string(),
        "SPEF net \"b\" cannot be annotated: the pin capacitance or pin load at b is negative or not finite"
    );

    // The capacitance of a library pin, named as the block spells its node.
    for capacitance in [-2.0, f64::NAN, f64::INFINITY] {
        let mut library = stdcells();
        let inv = library.cells.iter_mut().find(|cell| cell.name == "INV");
        let pin = inv.unwrap().pins.iter_mut().find(|pin| pin.name == "A");
        let pin = pin.unwrap();
        // The load of each edge, and the nominal one.
        pin.capacitance = Some(capacitance);
        pin.rise_capacitance = Some(capacitance);
        pin.fall_capacitance = Some(capacitance);
        let netlist = design(CHAIN, &library);
        let constraints = combinational(&["a"], &["b"]);
        let spef = parasitics(&chain_net("*I u1:ZN O\n*I u\\2:A I\n"));
        assert_eq!(
            refused(&netlist, &constraints, &spef),
            AnnotationError::NotATree {
                net: "n".to_owned(),
                error: TreeError::InvalidExtraCap {
                    node: "u\\2:A".to_owned()
                }
            },
            "{capacitance}"
        );
    }
}

#[test]
fn a_net_with_parasitics_and_a_wire_load_is_refused() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let mut constraints = combinational(&["a"], &["b"]);
    constraints.wire_caps.insert("n".to_owned(), 4.0);
    let spef = parasitics(&chain_net(CHAIN_CONN));
    assert_eq!(
        refused(&netlist, &constraints, &spef),
        AnnotationError::WireLoad {
            net: "n".to_owned()
        }
    );

    // A wire load on another net stands, and so does the pin load of a port.
    constraints.wire_caps.clear();
    constraints.wire_caps.insert("b".to_owned(), 4.0);
    let timing = analyze_with_spef(&netlist, &constraints, &spef).unwrap();
    let last = point(path(&timing, "b", Analysis::Max), "u2/ZN");
    assert_eq!(last.cap, Some(7.0));

    // The 4 fF of wire on lumped net b cannot mask its negative pin load.
    constraints.outputs.get_mut("b").unwrap().pin_load = -1.0;
    assert_eq!(
        analyze_with_spef(&netlist, &constraints, &spef),
        Err(StaError::NegativeCapacitance {
            what: "pin load at \"b\"".into(),
            value: -1.0
        })
    );
}

#[test]
fn a_file_without_nets_changes_nothing() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let mut constraints = combinational(&["a"], &["b"]);
    constraints.wire_caps.insert("n".to_owned(), 4.0);
    assert_eq!(
        analyze_with_spef(&netlist, &constraints, &parasitics("")).unwrap(),
        analyze(&netlist, &constraints).unwrap()
    );
}

#[test]
fn no_name_or_value_of_a_spef_panics() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let parsed = parasitics(&chain_net(CHAIN_CONN));
    // The reader refuses most of these, so they are put into its result.
    let names = [
        "",
        "\\",
        "n\\",
        "[",
        "]",
        "n[",
        "n[]",
        "n[x]",
        "n[-]",
        "n[1",
        "n[99999999999999999999999999]",
        ":",
        "::",
        "u2:",
        ":A",
        "u2:A:",
        "/",
        "é",
        "n[1]é",
    ];
    for name in names {
        // As the name of the net: no net of the design is spelled like it.
        let mut spef = parsed.clone();
        spef.nets[0].name = name.to_owned();
        assert_eq!(
            refused(&netlist, &constraints, &spef),
            AnnotationError::UnknownNet {
                net: name.to_owned()
            },
            "net {name:?}"
        );
        // As a connection of either kind: no port or pin is spelled like it.
        for kind in [
            spef::ConnectionKind::Port,
            spef::ConnectionKind::InstancePin,
        ] {
            let mut spef = parsed.clone();
            let mut extra = spef.nets[0].connections[1].clone();
            extra.node = name.to_owned();
            extra.kind = kind;
            spef.nets[0].connections.push(extra);
            assert_eq!(
                refused(&netlist, &constraints, &spef),
                AnnotationError::UnknownPin {
                    net: "n".to_owned(),
                    pin: name.to_owned()
                },
                "connection {name:?}"
            );
        }
    }
    // A header whose delimiters are all one character.
    let mut same = parsed.clone();
    same.header.divider = ':';
    same.header.bus_delimiter = (':', Some(':'));
    assert!(analyze_with_spef(&netlist, &constraints, &same).is_ok());

    // Values no file can state.
    for value in [f64::NAN, f64::INFINITY, -1.0, f64::MAX] {
        let mut spef = parsed.clone();
        spef.nets[0].resistors[0].ohms = value;
        spef.nets[0].capacitors[0].cap_ff = f64::MAX;
        let result = analyze_with_spef(&netlist, &constraints, &spef);
        if value.is_nan() || value == f64::INFINITY || value == f64::MAX {
            assert!(
                matches!(
                    result,
                    Err(StaError::Annotation(AnnotationError::NotATree {
                        error: TreeError::DelayOverflow { .. },
                        ..
                    }))
                ),
                "{value}: {result:?}"
            );
        }
    }
}

/// The fixture library with its five slew attributes, the lines from
/// `slew_lower_threshold_pct_rise` to `slew_derate_from_library`, replaced
/// by `slew`.
fn stdcells_with_slew(slew: &str) -> Library {
    let source = include_str!("../../fixtures/chronos_test_stdcells.lib");
    let mut text = String::with_capacity(source.len());
    let mut replaced = false;
    for line in source.lines() {
        if line.trim_start().starts_with("slew_") {
            if !replaced {
                text.push_str(slew);
                replaced = true;
            }
            continue;
        }
        text.push_str(line);
        text.push('\n');
    }
    assert!(replaced, "the fixture library states its slews");
    Library::from_ast(&parse_library(&text).unwrap()).unwrap()
}

/// Transitions measured between 10 % and 90 % of the swing on a rising edge
/// and between 90 % and 10 % on a falling one: the defaults of the format.
const TEN_NINETY: &str = "  slew_lower_threshold_pct_rise : 10.0;\n  slew_upper_threshold_pct_rise : 90.0;\n  slew_lower_threshold_pct_fall : 90.0;\n  slew_upper_threshold_pct_fall : 10.0;\n  slew_derate_from_library : 1.0;\n";

/// Transitions measured between 20 % and 80 % on both edges, as the fixture
/// library states them.
const TWENTY_EIGHTY: &str = "  slew_lower_threshold_pct_rise : 20.0;\n  slew_upper_threshold_pct_rise : 80.0;\n  slew_lower_threshold_pct_fall : 20.0;\n  slew_upper_threshold_pct_fall : 80.0;\n  slew_derate_from_library : 1.0;\n";

/// Transitions measured between 30 % and 70 % on both edges.
const THIRTY_SEVENTY: &str = "  slew_lower_threshold_pct_rise : 30.0;\n  slew_upper_threshold_pct_rise : 70.0;\n  slew_lower_threshold_pct_fall : 30.0;\n  slew_upper_threshold_pct_fall : 70.0;\n  slew_derate_from_library : 1.0;\n";

const LN_2: f64 = std::f64::consts::LN_2;
const LN_9: f64 = 2.197_224_577_336_219_6;

/// `n` of [`CHAIN`] as one section: 4 kilohms from u1/ZN to u2/A, into 3 fF
/// of wire at the far end, 1 fF at the driver and the 2 fF of the pin.
const SECTION: &str = "*D_NET n 4\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n2 u1:ZN 1\n*RES\n1 u1:ZN u2:A 4\n*END\n";

/// The time constant of [`SECTION`] in ps: 4 kilohms into 3 fF and 2 fF.
const TAU: f64 = 20.0;

/// The transition of u1/ZN in ps: `10 + 0.20 * 10 + 0.5 * 6` for the 10 ps
/// at `a` and the 6 fF on `n`, on both edges.
const DRIVER_SLEW: f64 = 15.0;

/// The analysis of the design with extracted parasitics under the two-moment
/// wire model, at the thresholds of `library`.
fn two_moment(
    library: &Library,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: &Spef,
) -> TimingResult {
    let options = AnalysisOptions {
        wire_model: WireModel::TwoMoment,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    analyze_with_options(netlist, constraints, Some(spef), &options).unwrap()
}

/// Checks that `actual` is within `tolerance` of `expected`, relatively.
#[track_caller]
fn within(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual / expected - 1.0).abs() <= tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}

/// The u2/A point of the latest path to `b` of `timing`.
#[track_caller]
fn receiver(timing: &TimingResult) -> &PathPoint {
    point(path(timing, "b", Analysis::Max), "u2/A")
}

#[test]
fn a_single_section_matches_the_closed_form_at_the_thresholds_of_the_library() {
    let spef = parasitics(SECTION);
    // The time the step response of one section takes from 10 % to 90 % of
    // the swing is ln 9 time constants, from 20 % to 80 % it is ln 4.
    for (slew, step) in [
        (TEN_NINETY, LN_9 * TAU),
        (TWENTY_EIGHTY, 4.0_f64.ln() * TAU),
    ] {
        let library = stdcells_with_slew(slew);
        let netlist = design(CHAIN, &library);
        let timing = two_moment(&library, &netlist, &combinational(&["a"], &["b"]), &spef);
        for analysis in [Analysis::Min, Analysis::Max] {
            let path = path(&timing, "b", analysis);
            let (driver, receiver, cell) = (
                point(path, "u1/ZN"),
                point(path, "u2/A"),
                point(path, "u2/ZN"),
            );
            // The slew at the driver is the table's; the load is the same as
            // under the Elmore model.
            near(driver.slew, DRIVER_SLEW);
            assert_eq!((driver.cap, driver.fanout), (Some(6.0), Some(1)));
            // The edge reaches 50 % ln 2 time constants after the step.
            within(receiver.delay, LN_2 * TAU, 1e-12);
            near(receiver.arrival, driver.arrival + receiver.delay);
            // The closed form: the driver's slew and the step response's, at
            // the thresholds of the library, in quadrature.
            let closed_form = DRIVER_SLEW.hypot(step);
            within(receiver.slew, closed_form, 1e-6);
            // The cell behind reads its tables at that slew, on the edge
            // that turns out to be the later one at b.
            within(cell.slew, 10.0 + 0.20 * closed_form + 0.5 * 3.0, 1e-6);
            let (a, on_slew, on_load) = match cell.transition {
                Transition::Rise => (20.0, 0.40, 0.8),
                Transition::Fall => (15.0, 0.30, 0.6),
            };
            within(cell.delay, a + on_slew * closed_form + on_load * 3.0, 1e-6);
            near(path.arrival, receiver.arrival + cell.delay);
        }
    }
}

#[test]
fn the_slew_of_a_20_80_library_is_put_on_the_thresholds_of_the_wire() {
    let library = stdcells_with_slew(TWENTY_EIGHTY);
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let slew = receiver(&two_moment(
        &library,
        &netlist,
        &constraints,
        &parasitics(SECTION),
    ))
    .slew;

    // The step response adds its own transition between 20 % and 80 %.
    within(slew, DRIVER_SLEW.hypot(4.0_f64.ln() * TAU), 1e-6);
    // Skipping the conversion would combine the 20-80 % slew of the driver
    // with the 10-90 % transition of the step response: half as large again.
    let skipped = DRIVER_SLEW.hypot(LN_9 * TAU);
    assert!(
        (slew / skipped - 1.0).abs() > 0.3,
        "{slew} is too near the unconverted {skipped}"
    );
    // A linear ramp between the same thresholds would give 80/60 of the
    // 10-90 % transition, not ln 4 / ln 9 of it.
    let ramp = DRIVER_SLEW.hypot(LN_9 * TAU * 60.0 / 80.0);
    assert!(
        (slew / ramp - 1.0).abs() > 0.05,
        "{slew} is too near the ramp's {ramp}"
    );
}

#[test]
fn a_stated_derate_leaves_the_slews_of_the_library_as_they_are() {
    // `slew_derate_from_library` is the factor a library normalized its
    // slews with (Liberty User Guide R-2020.09, `slew_derate_from_library`):
    // a transition in its tables is the one measured between its thresholds
    // divided by 0.5, which is that transition over its 10-90 % transition.
    // A table value is thus a 10-90 % transition already, and a wire adds its
    // own 10-90 % transition to it as it is.
    let spef = parasitics(SECTION);
    for (thresholds, step) in [
        (TWENTY_EIGHTY, 4.0_f64.ln() * TAU),
        (THIRTY_SEVENTY, (7.0_f64 / 3.0).ln() * TAU),
    ] {
        let stated = thresholds.replace(
            "slew_derate_from_library : 1.0;",
            "slew_derate_from_library : 0.5;",
        );
        assert_ne!(stated, thresholds);
        let library = stdcells_with_slew(&stated);
        assert_eq!(library.slew_thresholds.derate, 0.5);
        let netlist = design(CHAIN, &library);
        let constraints = combinational(&["a"], &["b"]);
        let slew = receiver(&two_moment(&library, &netlist, &constraints, &spef)).slew;
        within(slew, DRIVER_SLEW.hypot(LN_9 * TAU), 1e-6);
        // Not the reading that takes a table value for the transition between
        // the thresholds, which divides it by 0.5 to reach 10-90 % and
        // multiplies the result back.
        let divided = DRIVER_SLEW.hypot(LN_9 * TAU / 2.0);
        assert!(
            (slew / divided - 1.0).abs() > 0.5,
            "{slew} is too near the divided {divided}"
        );
        // Nor the conversion from the thresholds alone, which the derate
        // spares.
        let model = DRIVER_SLEW.hypot(step);
        assert!(
            (slew / model - 1.0).abs() > 0.1,
            "{slew} is too near the modelled {model}"
        );
    }
}

#[test]
fn the_two_moment_model_leaves_the_options_default_to_the_elmore_model() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let spef = parasitics(SECTION);
    assert_eq!(
        analyze_with_options(
            &netlist,
            &constraints,
            Some(&spef),
            &AnalysisOptions::default()
        )
        .unwrap(),
        analyze_with_spef(&netlist, &constraints, &spef).unwrap()
    );
    assert_eq!(
        analyze_with_options(&netlist, &constraints, None, &AnalysisOptions::default()).unwrap(),
        analyze(&netlist, &constraints).unwrap()
    );
    // A wire without resistance has no step response of its own: its load
    // keeps the slew of its driver exactly.
    let options = AnalysisOptions {
        wire_model: WireModel::TwoMoment,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    let spef = parasitics(
        "*D_NET n 1\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 1\n*RES\n1 u1:ZN u2:A 0\n*END\n",
    );
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("n".to_owned(), 1.0);
    let wired = analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();
    let lumped = analyze(&netlist, &lumped).unwrap();
    assert_eq!(wired.paths, lumped.paths);
    assert_eq!(wired.annotations.cells, lumped.annotations.cells);
    // A back-annotation still states the wire, which delays nothing.
    let delays: Vec<f64> = wired.annotations.wires.iter().map(one_delay).collect();
    assert_eq!(delays, [0.0]);
    // Without parasitics the wire model has nothing to act on.
    assert_eq!(
        analyze_with_options(&netlist, &constraints, None, &options).unwrap(),
        analyze(&netlist, &constraints).unwrap()
    );
}

#[test]
fn a_propagated_clock_slows_down_along_its_wire() {
    let library = stdcells();
    let netlist = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Propagated);
    let wired = two_moment(&library, &netlist, &constraints, &parasitics(CLOCK_NET));
    let setup = path(&wired, "ff2/D", Analysis::Max);
    let at = |pin| point(setup, pin);
    let capture = setup.capture_points.last().unwrap();
    assert_eq!(capture.pin, "ff2/CK");

    // ckbuf/Z switches in 10 + 0.20 * 20 + 0.5 * 6 = 17 ps. The wire to
    // ff1/CK is one section of 1 kilohm into 2.5 fF, the wire to ff2/CK one
    // of 2 kilohms into 3.5 fF.
    const CKBUF: f64 = 14.0 + 0.30 * 20.0 + 0.6 * 6.0;
    let (ck1, ck2) = (
        17.0_f64.hypot(4.0_f64.ln() * 2.5),
        17.0_f64.hypot(4.0_f64.ln() * 7.0),
    );
    near(at("ckbuf/Z").slew, 17.0);
    within(at("ff1/CK").slew, ck1, 1e-9);
    within(capture.slew, ck2, 1e-9);
    within(at("ff1/CK").delay, LN_2 * 2.5, 1e-9);
    within(capture.delay, LN_2 * 7.0, 1e-9);

    // The flops are clocked by the slowed edges: CK -> Q and its output
    // transition read the tables at the slew at the clock pin.
    let q = at("ff1/Q");
    let rise = matches!(q.transition, Transition::Rise);
    within(
        q.delay,
        if rise { 25.0 } else { 22.0 } + 0.30 * ck1 + 0.6 * 2.0,
        1e-9,
    );
    within(q.slew, 10.0 + 0.20 * ck1 + 0.5 * 2.0, 1e-9);
    near(q.arrival, CKBUF + LN_2 * 2.5 + q.delay);
    near(capture.arrival, 100.0 + CKBUF + LN_2 * 7.0);

    // An ideal clock ignores the wire, its effect on the slew included.
    let ideal = sequential(ClockPropagation::Ideal);
    let wired = two_moment(&library, &netlist, &ideal, &parasitics(CLOCK_NET));
    let mut lumped = ideal.clone();
    lumped.wire_caps.insert("ck".to_owned(), 3.0);
    let lumped = analyze(&netlist, &lumped).unwrap();
    assert_eq!(wired.paths, lumped.paths);
    assert_eq!(wired.annotations.cells, lumped.annotations.cells);
    // A back-annotation still states the wire, at its two-moment delay.
    let [first, second] = &wired.annotations.wires[..] else {
        panic!("two wires: {:?}", wired.annotations.wires);
    };
    within(one_delay(first), LN_2 * 2.5, 1e-9);
    within(one_delay(second), LN_2 * 7.0, 1e-9);
}

#[test]
fn a_moment_that_overflows_is_refused_under_the_two_moment_model() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    // 1e100 ohms into 1e100 fF: the first moment is finite, the second is
    // not. The reader states no such number, so it is put into its result.
    let mut spef = parasitics(SECTION);
    spef.nets[0].resistors[0].ohms = 1e100;
    spef.nets[0].capacitors[0].cap_ff = 1e100;
    assert!(analyze_with_spef(&netlist, &constraints, &spef).is_ok());
    let options = AnalysisOptions {
        wire_model: WireModel::TwoMoment,
        ..AnalysisOptions::default()
    };
    assert_eq!(
        analyze_with_options(&netlist, &constraints, Some(&spef), &options),
        Err(StaError::Annotation(AnnotationError::NotATree {
            net: "n".to_owned(),
            error: TreeError::MomentOverflow {
                node: "u2:A".to_owned()
            }
        }))
    );
}

#[test]
fn the_effective_capacitance_model_forms_a_second_moment_for_its_pi_alone() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let options = AnalysisOptions {
        wire_model: WireModel::EffectiveCapacitance,
        ..AnalysisOptions::default()
    };
    let refused = |netlist: &Netlist<'_>, spef: &Spef| match analyze_with_options(
        netlist,
        &constraints,
        Some(spef),
        &options,
    ) {
        Err(StaError::Annotation(error)) => error,
        other => panic!("expected an annotation error, got {other:?}"),
    };
    // The pi model needs the second moment of the same first moments the
    // delays come from, and refuses the net when it is not finite.
    let mut spef = parasitics(SECTION);
    spef.nets[0].resistors[0].ohms = 1e100;
    spef.nets[0].capacitors[0].cap_ff = 1e100;
    assert_eq!(
        refused(&netlist, &spef),
        AnnotationError::NotATree {
            net: "n".to_owned(),
            error: TreeError::MomentOverflow {
                node: "u2:A".to_owned()
            }
        }
    );

    // An undriven net is validated like any other and gives no delays or pi.
    let netlist = design(&CHAIN.replace("wire n;", "wire n, spare;"), &library);
    let spare = |extra: &str| {
        parasitics(&format!(
            "*D_NET spare 0\n*RES\n1 spare:1 spare:2 1\n{extra}*END\n"
        ))
    };
    assert_eq!(
        analyze_with_options(&netlist, &constraints, Some(&spare("")), &options).unwrap(),
        analyze(&netlist, &constraints).unwrap()
    );
    assert!(matches!(
        refused(&netlist, &spare("2 spare:1 spare:2 1\n")),
        AnnotationError::NotATree { net, error: TreeError::Cycle { .. } } if net == "spare"
    ));
    assert!(matches!(
        refused(&netlist, &spare("2 spare:3 spare:4 1\n")),
        AnnotationError::NotATree { net, error: TreeError::Disconnected { .. } } if net == "spare"
    ));
}

#[test]
fn thresholds_that_are_not_a_pair_of_percentages_are_refused() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let spef = parasitics(SECTION);
    for slew_thresholds in [
        SlewThresholds::default(),
        SlewThresholds {
            lower_rise: 0.0,
            ..SlewThresholds::default()
        },
        SlewThresholds {
            upper_fall: 100.0,
            ..SlewThresholds::default()
        },
        SlewThresholds {
            lower_fall: f64::NAN,
            ..SlewThresholds::default()
        },
        SlewThresholds {
            upper_rise: 10.0,
            ..SlewThresholds::default()
        },
        SlewThresholds {
            derate: 0.0,
            ..SlewThresholds::default()
        },
    ] {
        let options = AnalysisOptions {
            wire_model: WireModel::TwoMoment,
            slew_thresholds,
            ..AnalysisOptions::default()
        };
        let result = analyze_with_options(&netlist, &constraints, Some(&spef), &options);
        if slew_thresholds == SlewThresholds::default() {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert!(
                matches!(result, Err(StaError::SlewThresholds { .. })),
                "{slew_thresholds:?}: {result:?}"
            );
        }
    }
}

/// Recovery and removal cross an annotated wire like any other data edge,
/// under both wire models, and the back-annotation states the delay of the
/// model that was analyzed and the check values at the slew it leaves.
#[test]
fn recovery_and_removal_cross_a_wire_under_either_model() {
    let library = stdcells();
    let netlist = design(
        "module top (clk, rn, din, dout);\n  input clk, rn, din;\n  output dout;\n  wire rn1;\n  BUF rnbuf (.A(rn), .Z(rn1));\n  DFFRN ff1 (.CK(clk), .D(din), .RN(rn1), .Q(dout));\nendmodule\n",
        &library,
    );
    let mut constraints = sequential(ClockPropagation::Propagated);
    constraints
        .inputs
        .insert("rn".to_owned(), constraints.inputs["din"].clone());
    // 1 kilohm to the 1 fF of wire and the 2 fF of the pin: 3 ps.
    let wire = parasitics("*D_NET rn1 1\n*CONN\n*I rnbuf:Z O\n*I ff1:RN I\n*CAP\n1 ff1:RN 1\n*RES\n1 rnbuf:Z ff1:RN 1\n*END\n");
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("rn1".to_owned(), 1.0);
    let lumped = analyze(&netlist, &lumped).unwrap();

    // The buffer's output slew, 10 + 0.2 * 20 + 0.5 * 3, and at the load of
    // one RC section, between 20 % and 80 %, ln 4 * 3 ps in quadrature.
    let driver = 15.5_f64;
    let degraded = driver.hypot(4.0_f64.ln() * 3.0);
    for (wire_model, delay, slew) in [
        (WireModel::Elmore, 3.0, driver),
        (WireModel::TwoMoment, 2.0_f64.ln() * 3.0, degraded),
    ] {
        let options = AnalysisOptions {
            wire_model,
            slew_thresholds: library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        let timing = analyze_with_options(&netlist, &constraints, Some(&wire), &options).unwrap();

        // The recovery time is 9 + 0.2 rn + 0.05 ck and is taken from the
        // required time; the removal time, 4 + 0.1 rn + 0.05 ck, is added.
        for (analysis, per_slew) in [(Analysis::Max, -0.2), (Analysis::Min, 0.1)] {
            let wired = path(&timing, "ff1/RN", analysis);
            let base = path(&lumped, "ff1/RN", analysis);
            near(point(wired, "ff1/RN").delay, delay);
            near(wired.arrival, base.arrival + delay);
            near(wired.required, base.required + per_slew * (slew - driver));
        }

        let [stated] = &timing.annotations.wires[..] else {
            panic!("one wire: {:?}", timing.annotations.wires);
        };
        near(one_delay(stated), delay);
        let file = chronos::sdf::write(&netlist, &timing.annotations).unwrap();
        for value in [delay, 10.0 + 0.2 * slew, 5.0 + 0.1 * slew] {
            let triple = format!("({value:.6}::{value:.6})");
            assert!(file.contains(&triple), "{wire_model:?} {triple}: {file}");
        }
    }
}

fn ramp_model(
    library: &Library,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: &Spef,
) -> TimingResult {
    let options = AnalysisOptions {
        wire_model: WireModel::TwoMomentRamp,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    analyze_with_options(netlist, constraints, Some(spef), &options).unwrap()
}

/// [`SECTION`] behind a NAND gate, whose output slew differs between the
/// edges and between the analyses.
const GATED: &str = "module top (a, c, b);\n  input a, c;\n  output b;\n  wire n;\n  NAND2 u1 (.A(a), .B(c), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";

fn gated_constraints() -> TimingConstraints {
    let mut constraints = combinational(&["a", "c"], &["b"]);
    for (port, rise, fall) in [("a", 10.0, 20.0), ("c", 40.0, 60.0)] {
        let input = constraints.inputs.get_mut(port).unwrap();
        input.transition_rise = rise;
        input.transition_fall = fall;
    }
    constraints
}

#[test]
fn the_ramp_model_states_the_wire_delay_of_each_edge_and_analysis_it_used() {
    let library = stdcells();
    let netlist = design(GATED, &library);
    let spef = parasitics(SECTION);
    let timing = ramp_model(&library, &netlist, &gated_constraints(), &spef);
    let section = spef.nets[0].two_moment_delays_ps(|_| 2.0).unwrap()["u2:A"];

    // u1/ZN has the transition `10 + 0.2 s + 0.5 * 6` for the slew `s` of
    // the input edge: the latest or the earliest of the falling ones for its
    // rising edge, of the rising ones for its falling edge.
    let wire = |driver: f64| section.ramp_response(driver / 0.6, 0.2, 0.8).unwrap();
    let delay = |driver: f64| wire(driver).delay_ps;
    let [stated] = &timing.annotations.wires[..] else {
        panic!("one wire: {:?}", timing.annotations.wires);
    };
    near(stated.rise.min.unwrap(), delay(17.0));
    near(stated.rise.max.unwrap(), delay(25.0));
    near(stated.fall.min.unwrap(), delay(15.0));
    near(stated.fall.max.unwrap(), delay(21.0));
    assert!(delay(15.0) < delay(17.0) && delay(21.0) < delay(25.0));

    // The arrivals used those delays, and the slew at the load is that of the
    // response between the thresholds of the library.
    for path in &timing.paths {
        let at = path.points.iter().position(|p| p.pin == "u2/A").unwrap();
        let (driver, load) = (&path.points[at - 1], &path.points[at]);
        let ends = match load.transition {
            Transition::Rise => stated.rise,
            Transition::Fall => stated.fall,
        };
        let stated = match path.analysis {
            Analysis::Min => ends.min,
            Analysis::Max => ends.max,
        };
        near(load.delay, stated.unwrap());
        near(load.arrival, driver.arrival + load.delay);
        near(load.slew, wire(driver.slew).transition_ps);
    }

    // The file states the two edges of a wire whose delays differ.
    let triple = |ends: MinMax| format!("({:.6}::{:.6})", ends.min.unwrap(), ends.max.unwrap());
    let file = chronos::sdf::write(&netlist, &timing.annotations).unwrap();
    let interconnect = format!(
        "(INTERCONNECT u1/ZN u2/A {} {})",
        triple(stated.rise),
        triple(stated.fall)
    );
    assert!(file.contains(&interconnect), "{interconnect}: {file}");
}

#[test]
fn the_ramp_model_leaves_an_ideal_clock_and_states_its_wires() {
    let library = stdcells();
    let netlist = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Ideal);
    let spef = parasitics(CLOCK_NET);
    let timing = ramp_model(&library, &netlist, &constraints, &spef);
    let setup = path(&timing, "ff2/D", Analysis::Max);
    near(point(setup, "ff1/CK").delay, 0.0);
    near(point(setup, "ff1/CK").slew, 20.0);

    // Behind the 20 ps of the clock's source port, on either edge.
    let loads = spef.nets[0].two_moment_delays_ps(|_| 1.5).unwrap();
    for (wire, load) in timing.annotations.wires.iter().zip(["ff1:CK", "ff2:CK"]) {
        let expected = loads[load].ramp_response(20.0 / 0.6, 0.2, 0.8).unwrap();
        near(one_delay(wire), expected.delay_ps);
    }
    assert_eq!(timing.annotations.wires.len(), 2);
}

#[test]
fn the_ramp_model_states_nothing_of_a_wire_no_arrival_reaches() {
    let library = stdcells();
    let netlist = design(GATED, &library);
    let timing = ramp_model(
        &library,
        &netlist,
        &combinational(&[], &["b"]),
        &parasitics(SECTION),
    );
    assert_eq!(timing.annotations.wires, []);
}

/// `n` of [`CHAIN`] as one pi: 1 fF at the driver, 1 kilohm, and at `u2/A`
/// 3 fF of wire beside the 2 fF of the pin.
const PI: &str = "*D_NET n 4\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u1:ZN 1\n2 u2:A 3\n*RES\n1 u1:ZN u2:A 1\n*END\n";

/// The analysis of the design under [`WireModel::EffectiveCapacitance`], at
/// the thresholds of `library`.
fn effective_capacitance(
    library: &Library,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: &Spef,
) -> TimingResult {
    let options = AnalysisOptions {
        wire_model: WireModel::EffectiveCapacitance,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    analyze_with_options(netlist, constraints, Some(spef), &options).unwrap()
}

fn pi_model(near_ff: f64, ohms: f64, far_ff: f64) -> PiModel {
    PiModel {
        near_ff,
        ohms,
        far_ff,
    }
}

#[test]
fn a_net_is_reduced_to_the_pi_model_of_its_driving_point_admittance() {
    // A tree that is one pi is its own model, to within rounding.
    let pi_is = |pi: &PiModel, near_ff: f64, ohms: f64, far_ff: f64| {
        within(pi.near_ff, near_ff, 1e-12);
        within(pi.ohms, ohms, 1e-12);
        within(pi.far_ff, far_ff, 1e-12);
    };
    let net = &parasitics(PI).nets[0];
    let pi = net.driving_point_pi("u1:ZN", &[("u2:A", 2.0)]).unwrap();
    pi_is(&pi, 1.0, 1000.0, 5.0);
    near(pi.total_ff(), 6.0);
    // Without the pin capacitance the far end holds the wire alone.
    let pi = net.driving_point_pi("u1:ZN", &[]).unwrap();
    pi_is(&pi, 1.0, 1000.0, 3.0);

    // A single section has no capacitance at its root: 4 kilohms into the
    // 3 fF of wire and the 2 fF of the pin.
    let net = &parasitics(
        "*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n*RES\n1 u1:ZN u2:A 4\n*END\n",
    )
    .nets[0];
    let pi = net.driving_point_pi("u1:ZN", &[("u2:A", 2.0)]).unwrap();
    near(pi.near_ff, 0.0);
    within(pi.ohms, 4000.0, 1e-12);
    within(pi.far_ff, 5.0, 1e-12);

    // The clock net of rc_pipeline: the buffer drives 2 fF at the first node,
    // then 1 kilohm to 2.5 fF and 2 kilohms to 3 fF, pin capacitances
    // included. Its admittance has y1 = 7.5, y2 = 52.375 and y3 = 410.96875,
    // so the pi is 0.8252 fF, 1.1756 kilohms and 6.6748 fF: the branching
    // resistance pushes most of the net behind the model's resistance.
    let fixture = spef::parse(include_str!("../../fixtures/rc_pipeline/rc_pipeline.spef")).unwrap();
    let ck = fixture.nets.iter().find(|net| net.name == "ck").unwrap();
    let pi = ck
        .driving_point_pi("ckbuf:Z", &[("ff1:CK", 1.5), ("ff2:CK", 1.5)])
        .unwrap();
    within(pi.near_ff, 0.8251843966, 1e-9);
    within(pi.ohms, 1175.56187, 1e-9);
    within(pi.far_ff, 6.6748156034, 1e-9);
    near(pi.total_ff(), 7.5);

    // Without resistance every capacitance is at the root, and the model has
    // no far end.
    let net = &parasitics("*D_NET n 4\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u1:ZN 1\n2 u2:A 3\n*RES\n1 u1:ZN u2:A 0\n*END\n").nets[0];
    assert_eq!(
        net.driving_point_pi("u1:ZN", &[("u2:A", 2.0)]).unwrap(),
        pi_model(6.0, 0.0, 0.0)
    );

    // The errors of the tree, and a driver that is not a connection.
    let net = &parasitics(PI).nets[0];
    assert_eq!(
        net.driving_point_pi("u1:A", &[("u2:A", 2.0)]),
        Err(TreeError::MissingDriver)
    );
    assert_eq!(
        net.driving_point_pi("u1:ZN", &[("u2:A", -1.0)]),
        Err(TreeError::InvalidExtraCap {
            node: "u2:A".to_owned()
        })
    );
    let mut net = parasitics(PI).nets.remove(0);
    net.resistors[0].ohms = 1e100;
    net.capacitors[1].cap_ff = 1e100;
    assert_eq!(
        net.driving_point_pi("u1:ZN", &[("u2:A", 2.0)]),
        Err(TreeError::MomentOverflow {
            node: "u2:A".to_owned()
        })
    );
}

#[test]
fn the_effective_capacitance_model_reads_a_drivers_tables_at_a_smaller_load() {
    let library = stdcells();
    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let spef = parasitics(PI);
    let shielded = effective_capacitance(&library, &netlist, &constraints, &spef);

    // The same 4 fF of wire as one lump.
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("n".to_owned(), 4.0);
    let lumped = analyze(&netlist, &lumped).unwrap();

    // In this 1 fF / 1 kΩ / 5 fF pi, the rising INV's 0.8 ps/fF
    // slope gives Rd = 0.8 / ln 2 kΩ. Its 20%, 50% and 80% crossings
    // are 0.3008, 2.0267 and 12.3186 ps. For the falling INV with slope
    // 0.6 ps/fF they are 0.2163, 1.0791 and 9.1345 ps.
    for analysis in [Analysis::Min, Analysis::Max] {
        let to_b = path(&shielded, "b", analysis);
        let (driver, receiver, cell) = (
            point(to_b, "u1/ZN"),
            point(to_b, "u2/A"),
            point(to_b, "u2/ZN"),
        );
        let (on_slew, on_load, transition) = match driver.transition {
            Transition::Fall => (0.30, 0.6, 15.0),
            Transition::Rise => (0.40, 0.8, 20.0),
        };
        let (delay_load, slew_load) = match driver.transition {
            Transition::Fall => (1.7984401064, 7.4318650651),
            Transition::Rise => (2.5333349096, 7.5111395724),
        };
        // The delay is the table at the effective capacitance for the delay,
        // and below what the whole net gives.
        within(
            driver.delay,
            transition + on_slew * 10.0 + on_load * delay_load,
            1e-9,
        );
        let whole = transition + on_slew * 10.0 + on_load * 6.0;
        assert!(
            driver.delay < whole,
            "{} is not below {whole}",
            driver.delay
        );
        // The transition is the table at the effective capacitance for the
        // transition.
        within(driver.slew, 10.0 + 0.20 * 10.0 + 0.5 * slew_load, 1e-9);
        // The report still states the whole net, and the wire still delays
        // by its Elmore delay and keeps the slew.
        assert_eq!((driver.cap, driver.fanout), (Some(6.0), Some(1)));
        near(receiver.delay, 1.0 * 5.0);
        near(receiver.arrival, driver.arrival + 5.0);
        assert_eq!(receiver.slew, driver.slew);
        // The cell behind reads its tables at that slew.
        within(cell.slew, 10.0 + 0.20 * driver.slew + 0.5 * 3.0, 1e-9);
        near(to_b.arrival, receiver.arrival + cell.delay);
    }

    // The back-annotation states the delays the sweep gave.
    for arc in &shielded.annotations.cells[0].arcs {
        let stated = |edge: &MinMax| {
            let (min, max) = (edge.min.unwrap(), edge.max.unwrap());
            near(min, max);
            min
        };
        for analysis in [Analysis::Min, Analysis::Max] {
            let driver = point(path(&shielded, "b", analysis), "u1/ZN");
            let edge = match driver.transition {
                Transition::Fall => &arc.fall,
                Transition::Rise => &arc.rise,
            };
            near(stated(edge), driver.delay);
        }
    }
    assert_ne!(shielded.paths, lumped.paths);
}

/// A library whose `INV` delay is `10 + 0.2 s + f(c)` ps with `f` rising by
/// 2 ps per fF of load up to `kink` fF and by 0.2 ps per fF beyond, over a
/// load axis of 1, `kink` and 20 fF; every transition is
/// `5 + 0.1 s + 0.5 c` ps.
fn kinked(kink: f64) -> Library {
    let rise = |load: f64| {
        if load <= kink {
            2.0 * load
        } else {
            2.0 * kink + 0.2 * (load - kink)
        }
    };
    let axis = format!("\"1.0, {kink}, 20.0\"");
    let loads = [1.0, kink, 20.0];
    let table = |kind: &str, base: f64, on_slew: f64, on_load: f64| {
        let row = |slew: f64| {
            loads
                .iter()
                .map(|&load| {
                    let value = if on_load == 0.0 {
                        base + on_slew * slew + rise(load)
                    } else {
                        base + on_slew * slew + on_load * load
                    };
                    format!("{value}")
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "        {kind} ( delay_3x2 ) {{\n          index_1 ( \"5.0, 50.0\" );\n          index_2 ( {axis} );\n          values ( \"{}\", \"{}\" );\n        }}\n",
            row(5.0),
            row(50.0)
        )
    };
    let src = format!(
        "library (kinked) {{\n  time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\n  current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n  lu_table_template ( delay_3x2 ) {{\n    variable_1 : input_net_transition;\n    variable_2 : total_output_net_capacitance;\n    index_1 ( \"5.0, 50.0\" );\n    index_2 ( {axis} );\n  }}\n  cell ( INV ) {{\n    pin ( A ) {{ direction : input; capacitance : 2.0; }}\n    pin ( ZN ) {{\n      direction : output;\n      timing () {{\n        related_pin : \"A\"; timing_sense : negative_unate;\n{}{}{}{}      }}\n    }}\n  }}\n}}\n",
        table("cell_rise", 10.0, 0.2, 0.0),
        table("cell_fall", 10.0, 0.2, 0.0),
        table("rise_transition", 5.0, 0.1, 0.5),
        table("fall_transition", 5.0, 0.1, 0.5),
    );
    Library::from_ast(&parse_library(&src).unwrap()).unwrap()
}

#[test]
fn a_table_whose_slope_jumps_with_the_load_leaves_the_net_at_its_total() {
    let constraints = combinational(&["a"], &["b"]);
    // Into the pi of 1 fF, 1 kilohm and 4 fF a driver of 0.2 ps/fF sees
    // 1.1529 fF and one of 2 ps/fF sees 4.2263 fF.
    let spef = parasitics("*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u1:ZN 1\n2 u2:A 2\n*RES\n1 u1:ZN u2:A 1\n*END\n");

    // With the turn at 3 fF the 0.2 ps/fF a 5 fF load reads sees less than
    // 3 fF, where the slope is 2 ps/fF, which sees more than 3 fF, where it
    // is 0.2 again. The iteration never settles, and the net is timed at its
    // total, as under the Elmore model: 10 + 0.2 * 10 + 2 * 3 + 0.2 * 2 =
    // 18.4 ps.
    let library = kinked(3.0);
    let netlist = design(CHAIN, &library);
    let shielded = effective_capacitance(&library, &netlist, &constraints, &spef);
    let options = AnalysisOptions {
        wire_model: WireModel::Elmore,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    let elmore = analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();
    assert_eq!(shielded.paths, elmore.paths);
    assert_eq!(shielded.annotations, elmore.annotations);
    near(
        point(path(&shielded, "b", Analysis::Max), "u1/ZN").delay,
        18.4,
    );

    // With the turn at 4.5 fF both reads fall below it: the iteration
    // settles where the slope is 2 ps/fF, at 4.2263 fF, and the delay is
    // 12 + 2 * 4.2263 = 20.4525 ps.
    let library = kinked(4.5);
    let netlist = design(CHAIN, &library);
    let shielded = effective_capacitance(&library, &netlist, &constraints, &spef);
    let driver = point(path(&shielded, "b", Analysis::Max), "u1/ZN");
    within(driver.delay, 12.0 + 2.0 * 4.226_274_497, 1e-5);
    assert_ne!(shielded.paths, elmore.paths);
}

#[track_caller]
fn assert_knot_cycle_uses_total_load(
    knots: &[f64],
    resistances: &[f64],
    spef: &str,
    delay_ps: f64,
) {
    use chronos::liberty::{Table, Variable};
    use chronos::nldm::Table1d;

    let mut delays = vec![0.0];
    for (span, rd) in knots.windows(2).zip(resistances) {
        delays.push(delays[delays.len() - 1] + LN_2 * rd * (span[1] - span[0]));
    }
    let table = |values: Vec<f64>| {
        Some(Table::One {
            variable_1: Variable::TotalOutputNetCapacitance,
            table: Table1d::new(knots.to_vec(), values).unwrap(),
        })
    };
    let mut library = stdcells();
    let arc = &mut library.cells[0].pins[1].timing[0];
    arc.cell_rise = table(delays);
    arc.cell_fall = arc.cell_rise.clone();
    arc.rise_transition = table(knots.iter().map(|c| c * 4.0_f64.ln()).collect());
    arc.fall_transition = arc.rise_transition.clone();

    let netlist = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let spef = parasitics(spef);
    let shielded = effective_capacitance(&library, &netlist, &constraints, &spef);
    let options = AnalysisOptions {
        wire_model: WireModel::Elmore,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    let elmore = analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();
    let driver = point(path(&shielded, "b", Analysis::Max), "u1/ZN");
    within(driver.delay, delay_ps, 1e-6);
    within(driver.slew, 5.0 * 4.0_f64.ln(), 1e-9);
    assert_eq!(shielded.paths, elmore.paths);
    assert_eq!(shielded.annotations, elmore.annotations);
}

#[test]
fn close_loads_across_a_table_knot_can_cycle() {
    // From 5 fF the loads run 1.65383151, 1.65383003, 3.71602337 and
    // 1.65383151 fF again. The first two straddle the knot at 1.653831 fF.
    assert_knot_cycle_uses_total_load(
        &[0.0, 1.653831, 3.0, 10.0],
        &[2.0, 0.799999, 0.8],
        "*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u1:ZN 1\n2 u2:A 2\n*RES\n1 u1:ZN u2:A 1\n*END\n",
        4.148_206,
    );
}

#[test]
fn close_resistances_across_table_knots_can_cycle() {
    // The 1 kΩ wire has 3 fF plus the 2 fF receiver at its far end. From
    // 5 fF the loads run 0.3393767011, 0.3393735085, 0.3393671234,
    // 3.8997500048 and 0.3393767011 fF again. The first two read driver
    // resistances that differ by less than one part per million.
    assert_knot_cycle_uses_total_load(
        &[0.0, 0.339370, 0.339375, 3.0, 10.0],
        &[3.0, 1.0499985, 1.0499995, 1.05],
        "*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n*RES\n1 u1:ZN u2:A 1\n*END\n",
        4.097_727,
    );
}

#[test]
fn an_ideal_clock_states_its_cells_at_the_effective_load_and_changes_no_path() {
    let library = stdcells();
    let netlist = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Ideal);
    let shielded = effective_capacitance(&library, &netlist, &constraints, &parasitics(CLOCK_NET));

    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("ck".to_owned(), 3.0);
    let lumped = analyze(&netlist, &lumped).unwrap();
    assert_eq!(shielded.paths, lumped.paths);

    // The buffer of the clock network is not timed, but its arc is stated:
    // into the pi of 0.9469 fF, 1.2043 kilohms and 5.0531 fF a driver of
    // 0.6 ps/fF sees 1.4807 fF, so 20 + 0.6 * 1.4807 = 20.8884 ps, where the
    // lumped analysis states 23.6 ps.
    let buffer = &shielded.annotations.cells[0];
    assert_eq!(buffer.instance, 0);
    let [arc] = &buffer.arcs[..] else {
        panic!("one arc: {:?}", buffer.arcs);
    };
    for delays in [&arc.rise, &arc.fall] {
        near(
            delays.max.unwrap(),
            14.0 + 0.30 * 20.0 + 0.6 * 1.480_665_280_1,
        );
        near(delays.min.unwrap(), delays.max.unwrap());
    }
    let lumped_arc = &lumped.annotations.cells[0].arcs[0];
    near(lumped_arc.rise.max.unwrap(), 23.6);
    assert_ne!(arc.rise, lumped_arc.rise);
    // The wire is stated too, at its Elmore delay.
    let delays: Vec<f64> = shielded.annotations.wires.iter().map(one_delay).collect();
    assert_eq!(delays, [2.5, 7.0]);
}

/// The fixture library with the two axes of every delay and transition table
/// swapped: the load along the first axis and the transition along the
/// second, the template included.
fn swapped_axes() -> Library {
    let mut text = String::new();
    let (mut template, mut table) = (false, false);
    let delay_table = |line: &str| {
        [
            "cell_rise (",
            "cell_fall (",
            "rise_transition (",
            "fall_transition (",
        ]
        .iter()
        .any(|start| line.starts_with(start))
    };
    for line in include_str!("../../fixtures/chronos_test_stdcells.lib").lines() {
        let trimmed = line.trim_start();
        let mut line = line.to_owned();
        if trimmed.starts_with("lu_table_template ( delay_2x2 )") {
            template = true;
        }
        if template {
            line = line
                .replace(
                    "variable_1 : input_net_transition;",
                    "variable_1 : total_output_net_capacitance;",
                )
                .replace(
                    "variable_2 : total_output_net_capacitance;",
                    "variable_2 : input_net_transition;",
                )
                .replace("index_1 ( \"5.0, 50.0\" )", "index_1 ( \"1.0, 20.0\" )")
                .replace("index_2 ( \"1.0, 20.0\" )", "index_2 ( \"5.0, 50.0\" )");
            if trimmed == "}" {
                template = false;
            }
        }
        if delay_table(trimmed) {
            table = true;
        }
        if table {
            line = line
                .replace("index_1 ( \"5.0, 50.0\" )", "index_1 ( \"1.0, 20.0\" )")
                .replace("index_2 ( \"1.0, 20.0\" )", "index_2 ( \"5.0, 50.0\" )");
            if let Some((head, values)) = line.split_once("values ( ") {
                let numbers: Vec<&str> = values
                    .trim_end_matches(" );")
                    .split(&[',', '"', ' '])
                    .filter(|part| !part.is_empty())
                    .collect();
                let [a, b, c, d] = [numbers[0], numbers[1], numbers[2], numbers[3]];
                line = format!("{head}values ( \"{a}, {c}\", \"{b}, {d}\" );");
            }
            if trimmed == "}" {
                table = false;
            }
        }
        text.push_str(&line);
        text.push('\n');
    }
    Library::from_ast(&parse_library(&text).unwrap()).unwrap()
}

#[test]
fn the_slope_of_a_table_is_read_along_its_load_axis_whichever_axis_that_is() {
    let constraints = combinational(&["a"], &["b"]);
    let spef = parasitics(PI);
    let (straight, swapped) = (stdcells(), swapped_axes());
    // The swap is real: the delay table of the inverter has the transition
    // along its first axis in one library and along its second in the other.
    let rise = |library: &Library| {
        library.cells[0].pins[1].timing[0]
            .cell_rise
            .as_ref()
            .unwrap()
            .variable_1()
    };
    assert_eq!(
        rise(&straight),
        Some(chronos::liberty::Variable::InputNetTransition)
    );
    assert_eq!(
        rise(&swapped),
        Some(chronos::liberty::Variable::TotalOutputNetCapacitance)
    );
    let straight = effective_capacitance(&straight, &design(CHAIN, &straight), &constraints, &spef);
    let swapped = effective_capacitance(&swapped, &design(CHAIN, &swapped), &constraints, &spef);
    for analysis in [Analysis::Min, Analysis::Max] {
        let (ours, theirs) = (
            path(&straight, "b", analysis),
            path(&swapped, "b", analysis),
        );
        near(point(ours, "u1/ZN").delay, point(theirs, "u1/ZN").delay);
        near(point(ours, "u1/ZN").slew, point(theirs, "u1/ZN").slew);
        near(ours.arrival, theirs.arrival);
    }
}

/// A 1 kΩ step driver. Into a lumped C its 50% delay is C ln 2 and
/// its 20–80% transition is C ln 4. A second axis repeats the load row.
fn step_driver(load_only: bool) -> Library {
    use chronos::liberty::{Table, Variable};
    use chronos::nldm::{Table1d, Table2d};

    let table = |slope: f64| {
        let loads = vec![0.0, 10.0];
        let row = vec![0.0, 10.0 * slope];
        if load_only {
            Table::One {
                variable_1: Variable::TotalOutputNetCapacitance,
                table: Table1d::new(loads, row).unwrap(),
            }
        } else {
            Table::Two {
                variable_1: Variable::InputNetTransition,
                variable_2: Variable::TotalOutputNetCapacitance,
                table: Table2d::new(vec![5.0, 50.0], loads, row.repeat(2)).unwrap(),
            }
        }
    };
    let mut library = stdcells();
    let arc = &mut library.cells[0].pins[1].timing[0];
    arc.cell_rise = Some(table(std::f64::consts::LN_2));
    arc.cell_fall = arc.cell_rise.clone();
    arc.rise_transition = Some(table(4.0_f64.ln()));
    arc.fall_transition = arc.rise_transition.clone();
    library
}

#[test]
fn liberty_step_driver_reproduces_the_root_threshold_crossings() {
    // The 2 fF pin plus 3 fF of wire are behind 0.8 kΩ, with no near
    // capacitance. The root jumps to 0.8/1.8, then its remaining swing
    // decays as exp(-t / 9 ps) / 1.8. The 20% crossing is immediate.
    let section = parasitics(
        "*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n*RES\n1 u1:ZN u2:A 0.8\n*END\n",
    );
    let lib = step_driver(false);
    let result = effective_capacitance(
        &lib,
        &design(CHAIN, &lib),
        &combinational(&["a"], &["b"]),
        &section,
    );
    let driver = point(path(&result, "b", Analysis::Max), "u1/ZN");
    near(driver.delay, 9.0 * (2.0_f64 / 1.8).ln());
    near(driver.slew, 9.0 * (5.0_f64 / 1.8).ln());
}

#[test]
fn a_load_only_liberty_table_matches_repeated_slew_rows() {
    let analyze = |load_only| {
        let lib = step_driver(load_only);
        effective_capacitance(
            &lib,
            &design(CHAIN, &lib),
            &combinational(&["a"], &["b"]),
            &parasitics(PI),
        )
    };
    let (one, two) = (analyze(true), analyze(false));
    for analysis in [Analysis::Min, Analysis::Max] {
        let a = point(path(&one, "b", analysis), "u1/ZN");
        let b = point(path(&two, "b", analysis), "u1/ZN");
        near(a.delay, b.delay);
        near(a.slew, b.slew);
    }
}

#[test]
fn pi_reduction_preserves_a_finite_resistance_at_extreme_capacitances() {
    // The first two have a 1 ps time constant, but powers of the
    // admittance coefficients overflow or underflow. In the last two even
    // the unscaled third coefficient is outside the f64 range.
    for (cap, kohms) in [
        (1e105, 1e-105),
        (1e-110, 1e110),
        (1e140, 1e-40),
        (1e-100, 1e-50),
    ] {
        let total = 2.0 * cap;
        let spef = parasitics(&format!(
            "*D_NET n {total:e}\n*CONN\n*I u1:ZN O\n*I u2:A I\n\
             *CAP\n1 u1:ZN {cap:e}\n2 u2:A {cap:e}\n\
             *RES\n1 u1:ZN u2:A {kohms:e}\n*END\n"
        ));
        let pi = spef.nets[0].driving_point_pi("u1:ZN", &[]).unwrap();
        within(pi.ohms, kohms * 1000.0, 1e-12);
        within(pi.near_ff, cap, 1e-12);
        within(pi.far_ff, cap, 1e-12);
    }
}

#[test]
fn a_negative_effective_transition_leaves_the_net_at_its_total() {
    // The inverter's transition table starts at 2 fF. Behind 5 kΩ the root
    // of the 1 kΩ step driver jumps to 5/6 of the swing, so it takes no time
    // from 20% to 80%, and the table extrapolated to no load gives -3 ps.
    let mut library = step_driver(true);
    let arc = &mut library.cells[0].pins[1].timing[0];
    arc.rise_transition = Some(table_1d(
        Variable::TotalOutputNetCapacitance,
        [2.0, 8.0],
        [1.0, 13.0],
    ));
    arc.fall_transition = arc.rise_transition.clone();

    let netlist = design(
        &CHAIN.replace("INV u2 (.A(n), .ZN(b))", "BUF u2 (.A(n), .Z(b))"),
        &library,
    );
    let mut constraints = combinational(&["a"], &["b"]);
    constraints.clocks.get_mut("vclk").unwrap().period = 55.0;
    let spef = parasitics(
        "*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n*RES\n1 u1:ZN u2:A 5\n*END\n",
    );
    let shielded = effective_capacitance(&library, &netlist, &constraints, &spef);

    // Both tables are read at the 5 fF of the net: 5 ln 2 ps of delay and
    // 7 ps of transition. The wire adds 25 ps, and the buffer takes
    // 15.8 + 0.3 * 7 ps, past the 50 ps the output requires.
    let to_b = path(&shielded, "b", Analysis::Max);
    let driver = point(to_b, "u1/ZN");
    near(driver.delay, 5.0 * LN_2);
    near(driver.slew, 7.0);
    near(point(to_b, "u2/A").slew, 7.0);
    near(to_b.slack, 50.0 - (10.0 + 5.0 * LN_2 + 25.0 + 17.9));

    let options = AnalysisOptions {
        wire_model: WireModel::Elmore,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    let elmore = analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();
    assert_eq!(shielded.paths, elmore.paths);
    assert_eq!(shielded.annotations, elmore.annotations);
}

fn table_1d(variable: Variable, axis: [f64; 2], values: [f64; 2]) -> Table {
    Table::One {
        variable_1: variable,
        table: chronos::nldm::Table1d::new(axis.into(), values.into()).unwrap(),
    }
}

#[test]
fn delay_and_transition_tables_require_coordinates_available_to_sta() {
    for (name, axis) in [
        ("cell_rise", "variable_2"),
        ("rise_transition", "variable_1"),
    ] {
        let mut library = stdcells();
        let arc = &mut library.cells[1].pins[1].timing[0];
        if name == "cell_rise" {
            arc.cell_rise = Some(Table::Two {
                variable_1: Variable::InputNetTransition,
                variable_2: Variable::NormalizedVoltage,
                table: chronos::nldm::Table2d::new(
                    vec![5.0, 50.0],
                    vec![0.0, 1.0],
                    vec![10.0, 20.0, 10.0, 20.0],
                )
                .unwrap(),
            });
        } else {
            arc.rise_transition = Some(table_1d(
                Variable::NormalizedVoltage,
                [0.0, 1.0],
                [10.0, 20.0],
            ));
        }
        let netlist = design(
            "module top (input a, output b); BUF u (.A(a), .Z(b)); endmodule",
            &library,
        );
        let mut constraints = combinational(&["a"], &["b"]);
        for load in [1.0, 10.0] {
            constraints.outputs.get_mut("b").unwrap().pin_load = load;
            let error = analyze(&netlist, &constraints)
                .expect_err("STA has no voltage fraction for this axis");
            assert_eq!(
                error,
                StaError::DelayVariable {
                    cell: "BUF".into(),
                    pin: "u.Z".into(),
                    related_pin: "A".into(),
                    table: name,
                    axis,
                    variable: Variable::NormalizedVoltage,
                }
            );
        }
    }
}

#[test]
fn a_transition_still_negative_at_total_load_reports_the_arc() {
    let mut library = step_driver(true);
    let inverter = &mut library.cells[0].pins[1].timing[0];
    inverter.rise_transition = Some(table_1d(
        Variable::TotalOutputNetCapacitance,
        [0.0, 10.0],
        [1.0, 1.0 + 10.0 * 4.0_f64.ln()],
    ));
    inverter.fall_transition = inverter.rise_transition.clone();

    // The shielded inverter delivers 1 ps to the middle buffer. Its table
    // extrapolates to -3 ps at that input slew, regardless of output load.
    let mut middle = library.cell("BUF").unwrap().clone();
    middle.name = "MID".into();
    let arc = &mut middle.pins[1].timing[0];
    arc.rise_transition = Some(table_1d(
        Variable::InputNetTransition,
        [5.0, 20.0],
        [1.0, 16.0],
    ));
    arc.fall_transition = arc.rise_transition.clone();
    library.cells.push(middle);

    let netlist = design(
        "module top (a, b);
           input a; output b; wire n, m;
           INV u1 (.A(a), .ZN(n));
           MID u2 (.A(n), .Z(m));
           BUF u3 (.A(m), .Z(b));
         endmodule",
        &library,
    );
    let spef = parasitics(
        "*D_NET n 3\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n*RES\n1 u1:ZN u2:A 5\n*END\n\
         *D_NET m 0.5\n*CONN\n*I u2:Z O\n*I u3:A I\n*CAP\n1 u3:A 0.5\n*RES\n1 u2:Z u3:A 0.2\n*END\n",
    );
    let mut constraints = combinational(&["a"], &["b"]);
    constraints.clocks.get_mut("vclk").unwrap().period = 71.6;
    let options = AnalysisOptions {
        wire_model: WireModel::EffectiveCapacitance,
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    // Elmore delivers a usable transition to the middle buffer.
    let elmore = analyze_with_spef(&netlist, &constraints, &spef).unwrap();
    within(path(&elmore, "b", Analysis::Max).slack, -7.2246, 1e-4);

    let assert_invalid = |constraints: &TimingConstraints| {
        let error = analyze_with_options(&netlist, constraints, Some(&spef), &options).unwrap_err();
        let StaError::InvalidTransition {
            cell,
            pin,
            related_pin,
            value,
            ..
        } = error
        else {
            panic!("unexpected error: {error}");
        };
        assert_eq!(
            (cell.as_str(), related_pin.as_str(), pin.as_str()),
            ("MID", "A", "u2.Z")
        );
        near(value, -3.0);
    };
    assert_invalid(&constraints);
    // The physical slew sweep also runs from roots with no timed arrival.
    constraints.inputs.clear();
    assert_invalid(&constraints);
}

#[test]
fn clock_to_q_annotation_selects_the_clock_by_arrival_at_q() {
    let mut library = stdcells();
    for arc in &mut library.cells[3].pins[3].timing[..2] {
        arc.cell_rise = Some(table_1d(
            Variable::InputNetTransition,
            [5.0, 20.0],
            [10.0, 10.0],
        ));
        arc.rise_transition = Some(table_1d(
            Variable::InputNetTransition,
            [5.0, 20.0],
            [5.0, 20.0],
        ));
    }
    let arc = &mut library.cells[4].pins[2].timing[0];
    arc.cell_rise = Some(Table::Two {
        variable_1: Variable::InputNetTransition,
        variable_2: Variable::TotalOutputNetCapacitance,
        table: chronos::nldm::Table2d::new(
            vec![5.0, 20.0],
            vec![0.0, 5.0],
            vec![5.0, 20.0, 18.0, 20.5],
        )
        .unwrap(),
    });
    arc.cell_fall = arc.cell_rise.clone();
    let netlist = design(
        "module top (input a, input b, input s, input d, output q);
           wire ck;
           MUX2 mux (.A(a), .B(b), .S(s), .Z(ck));
           DFF ff (.CK(ck), .D(d), .Q(q));
         endmodule",
        &library,
    );
    let mut constraints = combinational(&["a", "b", "d"], &["q"]);
    constraints.outputs.get_mut("q").unwrap().pin_load = 2.0;
    for (name, arrival, slew) in [("a", 1.0, 5.0), ("b", 0.0, 20.0)] {
        constraints.clocks.insert(
            name.into(),
            Clock {
                period: 200.0,
                waveform: vec![0.0, 100.0],
                propagation: ClockPropagation::Propagated,
                sources: vec![name.into()],
                ..Default::default()
            },
        );
        let input = constraints.inputs.get_mut(name).unwrap();
        input.arrival_min = arrival;
        input.arrival_max = arrival;
        input.transition_rise = slew;
    }
    let spef =
        parasitics("*D_NET q 3\n*CONN\n*I ff:Q O\n*P q O\n*CAP\n1 q 3\n*RES\n1 ff:Q q 10\n*END\n");
    // At CK, A arrives at 11 ps and B at 10 ps. Shielding reverses
    // their order at Q, where A arrives at 16 ps and B at 28 ps.
    for (model, min, max) in [
        (WireModel::Elmore, 20.5, 20.0),
        (WireModel::EffectiveCapacitance, 5.0, 18.0),
    ] {
        let options = AnalysisOptions {
            wire_model: model,
            ..AnalysisOptions::default()
        };
        let result = analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();
        near(point(path(&result, "q", Analysis::Min), "ff/Q").delay, min);
        near(point(path(&result, "q", Analysis::Max), "ff/Q").delay, max);
        let sdf = chronos::sdf::write(&netlist, &result.annotations).unwrap();
        let triple = format!("({min:.6}::{max:.6})");
        assert!(
            sdf.contains(&format!("(IOPATH CK Q {triple} {triple})")),
            "{sdf}"
        );
    }
}

#[test]
fn a_rising_only_ideal_clock_skips_the_falling_transition() {
    let mut constraints = sequential(ClockPropagation::Ideal);
    constraints.clocks.get_mut("clk").unwrap().waveform = vec![0.0];
    let spef = parasitics(CLOCK_NET);
    let mut library = stdcells();
    // At 20 ps this unused table would extrapolate to -4 ps.
    library.cells[1].pins[1].timing[0].fall_transition = Some(table_1d(
        Variable::InputNetTransition,
        [25.0, 30.0],
        [1.0, 6.0],
    ));
    let netlist = design(PIPELINE, &library);
    for model in [WireModel::Elmore, WireModel::EffectiveCapacitance] {
        let options = AnalysisOptions {
            wire_model: model,
            ..AnalysisOptions::default()
        };
        let result = analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();
        near(path(&result, "ff2/D", Analysis::Max).slack, 56.05);
        let arc = &result.annotations.cells[0].arcs[0];
        assert!(arc.rise.is_stated());
        assert!(!arc.fall.is_stated());
    }

    // The same clock branch must supply both physical slews where it
    // meets data, even though the clock launches only a rise.
    let mixed = design(
        "module top (input clk, input din, output dout);
           wire ck;
           BUF ckbuf (.A(clk), .Z(ck));
           NAND2 gate (.A(ck), .B(din), .ZN(dout));
         endmodule",
        &library,
    );
    let error = analyze(&mixed, &constraints).unwrap_err();
    assert!(matches!(
        error,
        StaError::InvalidTransition {
            edge: Transition::Fall,
            value: -4.0,
            ..
        }
    ));
}

#[test]
fn a_constrained_output_times_only_the_edges_its_clock_launches() {
    let mut constraints = sequential(ClockPropagation::Ideal);
    constraints.inputs.remove("din");
    constraints.clocks.get_mut("clk").unwrap().waveform = vec![0.0];
    let mut library = stdcells();
    let source = "module top (input clk, output dout);
                    BUF ckbuf (.A(clk), .Z(dout));
                  endmodule";

    let invalid_fall = table_1d(Variable::InputNetTransition, [25.0, 30.0], [1.0, 6.0]);
    // With a 20 ps input slew the fall table would return -4 ps.
    for table in [None, Some(invalid_fall)] {
        library.cells[1].pins[1].timing[0].fall_transition = table;
        let netlist = design(source, &library);
        for wire_model in [WireModel::Elmore, WireModel::EffectiveCapacitance] {
            let options = AnalysisOptions {
                wire_model,
                ..AnalysisOptions::default()
            };
            let result = analyze_with_options(&netlist, &constraints, None, &options).unwrap();
            let setup = path(&result, "dout", Analysis::Max);
            near(setup.arrival, 21.8);
            near(setup.slack, 73.2);
            near(point(setup, "ckbuf/Z").slew, 15.5);
            assert_eq!(setup.points.last().unwrap().transition, Transition::Rise);
            let sdf = chronos::sdf::write(&netlist, &result.annotations).unwrap();
            assert!(
                sdf.contains("(IOPATH A Z (21.800000::21.800000) ())"),
                "{sdf}"
            );
        }
    }
}

#[test]
fn a_non_unate_clock_arc_uses_only_its_reachable_input_edge() {
    let mut constraints = sequential(ClockPropagation::Ideal);
    constraints.inputs.remove("din");
    constraints.clocks.get_mut("clk").unwrap().waveform = vec![0.0];
    let mut library = stdcells();
    let mut non_unate = library.cell("BUF").unwrap().clone();
    non_unate.name = "NON_UNATE".into();
    non_unate.pins[1].timing[0].timing_sense = Some(chronos::liberty::TimingSense::NonUnate);
    library.cells.push(non_unate);
    library.cells[1].pins[1].timing[0].fall_transition = Some(table_1d(
        Variable::InputNetTransition,
        [25.0, 30.0],
        [1.0, 6.0],
    ));
    let netlist = design(
        "module top (input clk, output dout);
           wire ck;
           BUF ckbuf (.A(clk), .Z(ck));
           NON_UNATE gate (.A(ck), .Z(dout));
         endmodule",
        &library,
    );

    let result = analyze(&netlist, &constraints).unwrap();
    let setup = path(&result, "dout", Analysis::Max);
    // The first buffer gives 21.2 ps of delay and 15 ps of slew.
    // The non-unate arc gives both edges from that rise, each after 20.3 ps.
    near(setup.arrival, 41.5);
    near(setup.slack, 53.5);
    let buffer = &result.annotations.cells[0].arcs[0];
    let gate = &result.annotations.cells[1].arcs[0];
    assert!(buffer.rise.is_stated());
    assert!(!buffer.fall.is_stated());
    near(gate.rise.max.unwrap(), 20.3);
    near(gate.fall.max.unwrap(), 20.3);
}

#[test]
fn ideal_clock_sdf_delay_is_independent_of_the_transition_table() {
    // The root jumps past both slew thresholds, so the effective loads are
    // zero. The delay is 14 + 0.30 * 20 = 20 ps at the clock port's slew.
    let spef = parasitics(
        "*D_NET ck 2\n*CONN\n*I ckbuf:Z O\n*I ff1:CK I\n*I ff2:CK I\n*CAP\n1 ff1:CK 2\n*RES\n\
         1 ckbuf:Z ff1:CK 5\n2 ff1:CK ff2:CK 0\n*END\n",
    );
    let constraints = sequential(ClockPropagation::Ideal);
    let sdf = |transition: Option<Table>| {
        let mut library = stdcells();
        let buffer = &mut library.cells[1].pins[1].timing[0];
        buffer.rise_transition = transition.clone();
        buffer.fall_transition = transition;
        let netlist = design(PIPELINE, &library);
        let result = effective_capacitance(&library, &netlist, &constraints, &spef);
        let setup = path(&result, "ff2/D", Analysis::Max);
        let clock = setup
            .capture_points
            .iter()
            .find(|p| p.pin == "ckbuf/Z")
            .unwrap();
        near(clock.delay, 0.0);
        near(clock.slew, 20.0);
        chronos::sdf::write(&netlist, &result.annotations).unwrap()
    };
    let missing = sdf(None);
    assert!(missing.contains("(IOPATH A Z (20.000000::20.000000) (20.000000::20.000000))"));
    // At zero load this table would extrapolate to -3 ps if consumed.
    let present = sdf(Some(table_1d(
        Variable::TotalOutputNetCapacitance,
        [2.0, 8.0],
        [1.0, 13.0],
    )));
    assert_eq!(missing, present);
}

#[test]
fn ideal_clock_annotation_checks_the_axes_of_the_tables_it_uses() {
    let mut library = stdcells();
    let voltage = table_1d(Variable::NormalizedVoltage, [0.0, 1.0], [10.0, 20.0]);
    library.cells[1].pins[1].timing[0].rise_transition = Some(voltage.clone());
    let constraints = sequential(ClockPropagation::Ideal);
    let netlist = design(PIPELINE, &library);
    let spef = parasitics(CLOCK_NET);
    let mut lump = spef.clone();
    for resistor in &mut lump.nets[0].resistors {
        resistor.ohms = 0.0;
    }
    let error = |name| StaError::DelayVariable {
        cell: "BUF".into(),
        pin: "ckbuf.Z".into(),
        related_pin: "A".into(),
        table: name,
        axis: "variable_1",
        variable: Variable::NormalizedVoltage,
    };

    // An ideal clock keeps its source slew. Only fitting the buffer to its
    // resistive net requires a lookup in the transition table.
    effective_capacitance(&library, &netlist, &constraints, &spef);
    for wire_model in [
        WireModel::EffectiveCapacitanceRamp,
        WireModel::EffectiveCapacitanceRampWire,
    ] {
        let options = AnalysisOptions {
            wire_model,
            ..Default::default()
        };
        analyze_with_options(&netlist, &constraints, None, &options).unwrap();
        analyze_with_options(&netlist, &constraints, Some(&lump), &options).unwrap();
        assert_eq!(
            analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap_err(),
            error("rise_transition")
        );
    }
    // A scalar delay provides no driver resistance for the fit.
    library.cells[1].pins[1].timing[0].cell_rise = Some(Table::Scalar(10.0));
    let netlist = design(PIPELINE, &library);
    let options = AnalysisOptions {
        wire_model: WireModel::EffectiveCapacitanceRamp,
        ..Default::default()
    };
    analyze_with_options(&netlist, &constraints, Some(&spef), &options).unwrap();

    // Back-annotation reads the delay even on an ideal clock.
    library.cells[1].pins[1].timing[0].cell_rise = Some(voltage);
    let netlist = design(PIPELINE, &library);
    assert_eq!(
        analyze(&netlist, &constraints).unwrap_err(),
        error("cell_rise")
    );
}

#[test]
fn a_non_finite_lumped_transition_reports_the_arc() {
    // The 2 fF receiver is beyond the table. The knots are finite, but
    // extrapolating the rise slew to that load overflows.
    let mut library = stdcells();
    library.cells[0].pins[1].timing[0].rise_transition = Some(table_1d(
        Variable::TotalOutputNetCapacitance,
        [0.0, 1.0],
        [0.0, f64::MAX],
    ));
    let netlist = design(CHAIN, &library);
    let error = analyze(&netlist, &combinational(&["a"], &["b"])).unwrap_err();
    assert_eq!(
        error,
        StaError::InvalidTransition {
            cell: "INV".into(),
            pin: "u1.ZN".into(),
            related_pin: "A".into(),
            edge: Transition::Rise,
            value: f64::INFINITY,
        }
    );
}

#[test]
fn an_alias_keeps_the_annotation_of_its_wire() {
    let library = stdcells();
    let source = include_str!("../../fixtures/rc_pipeline/rc_pipeline.v");
    let aliased = source
        .replace(
            "wire ck, n1;",
            "wire ck, n1, alias_tap;\n  assign alias_tap = tap;",
        )
        .replace(".A(tap)", ".A(alias_tap)");
    assert_ne!(source, aliased);
    let spef = spef::parse(include_str!("../../fixtures/rc_pipeline/rc_pipeline.spef")).unwrap();
    let timed = |source: &str| {
        let netlist = design(source, &library);
        let constraints = sdc::parse(
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.sdc"),
            &netlist,
            &library,
        )
        .unwrap();
        let constraints = TimingConstraints::try_from(&constraints).unwrap();
        analyze_with_spef(&netlist, &constraints, &spef).unwrap()
    };
    let (plain, renamed) = (timed(source), timed(&aliased));
    assert_eq!(plain.slacks, renamed.slacks);

    let netlist = design(&aliased, &library);
    let sdc = format!(
        "{}\nset_load -wire_load 0 [get_nets alias_tap]",
        include_str!("../../fixtures/rc_pipeline/rc_pipeline.sdc")
    );
    let parsed = sdc::parse(&sdc, &netlist, &library).unwrap();
    let constraints = TimingConstraints::try_from(&parsed).unwrap();
    assert_eq!(
        refused(&netlist, &constraints, &spef),
        AnnotationError::WireLoad { net: "tap".into() }
    );
}
