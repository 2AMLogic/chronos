//! Extracted parasitics through the public SPEF reader and analysis APIs:
//! the load and the Elmore wire delay an annotated net gives, on data and on
//! clock nets, how the names of a SPEF file are matched to the netlist, and
//! every way an annotation is refused.
//!
//! The cells are those of `fixtures/chronos_test_stdcells.lib`, whose tables
//! are linear: with `s` the input transition in ps and `c` the load in fF, an
//! `INV` falls after `15 + 0.30 s + 0.6 c` and rises after
//! `20 + 0.40 s + 0.8 c`, a `BUF` switches after `14 + 0.30 s + 0.6 c`, and
//! every output transition is `10 + 0.20 s + 0.5 c`. An `INV/A`, a `BUF/A`
//! and a `DFF/D` pin hold 2.0 fF and a `DFF/CK` pin 1.5 fF. With resistances
//! in kilohms and capacitances in femtofarads, a product is a time in ps.

use std::collections::BTreeMap;

use chronos::graph::{build, TimingGraph};
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_design, Netlist};
use chronos::sdc;
use chronos::spef::{self, Spef, TreeError};
use chronos::sta::{
    analyze, analyze_with_spef, Analysis, AnnotationError, Clock, ClockPropagation,
    InputConstraint, OutputConstraint, Path, PathPoint, StaError, TimingConstraints, TimingResult,
};

const TOL: f64 = 1e-9;

fn stdcells() -> Library {
    let lib = include_str!("../../fixtures/chronos_test_stdcells.lib");
    Library::from_ast(&parse_library(lib).unwrap()).unwrap()
}

fn design<'lib>(source: &str, library: &'lib Library) -> (Netlist<'lib>, TimingGraph<'lib>) {
    let netlist = link(&parse_design(source).unwrap().modules[0], library).unwrap();
    let graph = build(&netlist).unwrap();
    (netlist, graph)
}

/// A SPEF header in ps, fF and kilohms, with `/`, `:` and `[ ]`.
const HEADER: &str = "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"top\"\n*DIVIDER /\n*DELIMITER :\n*BUS_DELIMITER [ ]\n*T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 KOHM\n*L_UNIT 1 HENRY\n";

fn parasitics(nets: &str) -> Spef {
    spef::parse(&format!("{HEADER}{nets}")).unwrap()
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
        clock: None,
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
        exceptions: Vec::new(),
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
fn refused(
    netlist: &Netlist<'_>,
    graph: &TimingGraph<'_>,
    constraints: &TimingConstraints,
    spef: &Spef,
) -> AnnotationError {
    match analyze_with_spef(netlist, graph, constraints, spef) {
        Err(StaError::Annotation(error)) => error,
        other => panic!("expected an annotation error, got {other:?}"),
    }
}

#[test]
fn a_receiver_pin_capacitance_enters_the_wire_delay() {
    let library = stdcells();
    let (netlist, graph) = design(CHAIN, &library);
    // One 4 kilohm resistor from u1/ZN to u2/A, with 3 fF of wire at the far
    // end and 1 fF at the driver. u2/A itself holds 2 fF.
    let spef = parasitics(
        "*D_NET n 4\n*CONN\n*I u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 3\n2 u1:ZN 1\n*RES\n1 u1:ZN u2:A 4\n*END\n",
    );
    let constraints = combinational(&["a"], &["b"]);
    let wired = analyze_with_spef(&netlist, &graph, &constraints, &spef).unwrap();

    // The same 4 fF of wire as one lump, with no resistance.
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("n".to_owned(), 4.0);
    let lumped = analyze(&netlist, &graph, &lumped).unwrap();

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
    let (netlist, graph) = design(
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
    let timing = analyze_with_spef(&netlist, &graph, &constraints, &spef).unwrap();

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
        clock: None,
    };
    TimingConstraints {
        clocks: [(
            "clk".to_owned(),
            Clock {
                period: 100.0,
                waveform: vec![0.0, 50.0],
                propagation,
                sources: vec!["clk".to_owned()],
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
        exceptions: Vec::new(),
    }
}

#[test]
fn a_propagated_clock_net_delays_the_launch_and_the_capture() {
    let library = stdcells();
    let (netlist, graph) = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Propagated);
    let wired = analyze_with_spef(&netlist, &graph, &constraints, &parasitics(CLOCK_NET)).unwrap();

    // The same 3 fF of clock wire as one lump: the same load on the buffer,
    // so the same cell delays and slews, and no wire delay.
    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("ck".to_owned(), 3.0);
    let lumped = analyze(&netlist, &graph, &lumped).unwrap();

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
    let (netlist, graph) = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Ideal);
    let wired = analyze_with_spef(&netlist, &graph, &constraints, &parasitics(CLOCK_NET)).unwrap();

    let mut lumped = constraints.clone();
    lumped.wire_caps.insert("ck".to_owned(), 3.0);
    let lumped = analyze(&netlist, &graph, &lumped).unwrap();

    // Every pin of the clock network sees the edge as the waveform states
    // it, so the wire changes no path, and the load it puts on the buffer
    // is the lumped one. A back-annotation still states the wire.
    assert_eq!(wired.paths, lumped.paths);
    assert_eq!(wired.annotations.cells, lumped.annotations.cells);
    let delays: Vec<f64> = wired
        .annotations
        .wires
        .iter()
        .map(|wire| wire.delay)
        .collect();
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
    let (netlist, graph) = design(PIPELINE, &library);
    let constraints = sequential(ClockPropagation::Ideal);
    // q: 2 kilohms from ff1/Q to ff2/D, whose pin holds 2 fF.
    let spef =
        parasitics("*D_NET q 0\n*CONN\n*I ff1:Q O\n*I ff2:D I\n*RES\n1 ff1:Q ff2:D 2\n*END\n");
    let wired = analyze_with_spef(&netlist, &graph, &constraints, &spef).unwrap();
    let lumped = analyze(&netlist, &graph, &constraints).unwrap();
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
    let (netlist, graph) = design(
        "module top (a, b);\n  input a;\n  output b;\n  wire [1:0] d;\n  INV \\blk/u1 (.A(a), .ZN(d[1]));\n  INV u2 (.A(d[1]), .ZN(b));\nendmodule\n",
        &library,
    );
    let constraints = combinational(&["a"], &["b"]);
    let net = "*D_NET d[1] 1\n*CONN\n*I blk/u1:ZN O\n*I u2:A I\n*CAP\n1 u2:A 1\n*RES\n1 blk/u1:ZN u2:A 1\n*END\n";
    let plain = analyze_with_spef(&netlist, &graph, &constraints, &parasitics(net)).unwrap();
    // 1 kilohm into 1 fF of wire and the 2 fF of u2/A.
    near(point(path(&plain, "b", Analysis::Max), "u2/A").delay, 3.0);

    // In the flat netlist, an escaped slash in a resistor endpoint still
    // names the same instance as the unescaped slash in its connection.
    let mixed = net.replace("1 blk/u1:ZN u2:A", r"1 blk\/u1:ZN u2:A");
    assert_eq!(
        analyze_with_spef(&netlist, &graph, &constraints, &parasitics(&mixed)).unwrap(),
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
        analyze_with_spef(&netlist, &graph, &constraints, &mapped).unwrap(),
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
        analyze_with_spef(
            &netlist,
            &graph,
            &constraints,
            &spef::parse(&other).unwrap()
        )
        .unwrap(),
        plain
    );

    // An escaped bracket is a character of a name, not a bus bit: the design
    // has no scalar net spelled `d[1]`.
    let escaped = parasitics(&net.replace("d[1]", "d\\[1\\]"));
    assert_eq!(
        refused(&netlist, &graph, &constraints, &escaped),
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
    let (netlist, graph) = design(CHAIN, &library);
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
        let timing = analyze_with_spef(&netlist, &graph, &constraints, &parasitics(&net)).unwrap();
        near(point(path(&timing, "b", Analysis::Max), "u2/A").delay, 3.0);
    }

    // Grounded capacitance and internal resistor nodes use the same names.
    let net = parasitics(&format!("*D_NET n 1\n*CONN\n{CHAIN_CONN}*CAP\n1 u\\2:A 1\n*RES\n1 u1:ZN n:1 0\n2 \\n:1 u2:A 1\n*END\n"));
    let timing = analyze_with_spef(&netlist, &graph, &constraints, &net).unwrap();
    near(point(path(&timing, "b", Analysis::Max), "u2/A").delay, 3.0);
}

#[test]
fn escaped_delimiters_keep_distinct_rc_nodes() {
    let library = stdcells();
    let (netlist, graph) = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    // A capacitor to a different node puts its full 2 fF on the receiver.
    for (internal, external) in [(r"n\:1", "n:1"), (r"n\[1\]:2", "n[1]:2")] {
        let net = format!("*D_NET n 2\n*CONN\n{CHAIN_CONN}*CAP\n1 {external} u2:A 2\n*RES\n1 u1:ZN {internal} 0\n2 {internal} u2:A 1\n*END\n");
        let timing = analyze_with_spef(&netlist, &graph, &constraints, &parasitics(&net)).unwrap();
        near(point(path(&timing, "b", Analysis::Max), "u2/A").delay, 4.0);
    }
}

#[test]
fn a_net_or_a_pin_the_design_lacks_is_refused() {
    let library = stdcells();
    let (netlist, graph) = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);

    let unknown = parasitics(&chain_net(CHAIN_CONN).replace("*D_NET n ", "*D_NET nope "));
    assert_eq!(
        refused(&netlist, &graph, &constraints, &unknown),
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
            refused(&netlist, &graph, &constraints, &spef),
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
    let (netlist, graph) = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);

    // A pin and a port of the design that the netlist ties to other nets.
    for (pin, name) in [("*I u1:A I", "u1:A"), ("*P a I", "a")] {
        let spef = parasitics(&chain_net(&format!("{CHAIN_CONN}{pin}\n")));
        assert_eq!(
            refused(&netlist, &graph, &constraints, &spef),
            AnnotationError::ForeignPin {
                net: "n".to_owned(),
                pin: name.to_owned()
            }
        );
    }

    // One pin under two spellings.
    let twice = parasitics(&chain_net(&format!("{CHAIN_CONN}*I u\\2:A I\n")));
    assert_eq!(
        refused(&netlist, &graph, &constraints, &twice),
        AnnotationError::DuplicatePin {
            net: "n".to_owned(),
            pin: "u\\2:A".to_owned()
        }
    );

    // A load, and then the driver, that the block leaves out.
    for (conn, pin) in [("*I u1:ZN O\n", "u2.A"), ("*I u2:A I\n", "u1.ZN")] {
        let spef = parasitics(&chain_net(conn));
        assert_eq!(
            refused(&netlist, &graph, &constraints, &spef),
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
        refused(&netlist, &graph, &constraints, &both),
        AnnotationError::DuplicateNet {
            net: "\\n".to_owned()
        }
    );
}

#[test]
fn a_net_that_is_not_a_resistive_tree_is_refused() {
    let library = stdcells();
    let (netlist, graph) = design(CHAIN, &library);
    let constraints = combinational(&["a"], &["b"]);
    let net =
        |records: &str| parasitics(&format!("*D_NET n 1\n*CONN\n{CHAIN_CONN}{records}*END\n"));

    // Two resistors in parallel.
    let looped = net("*RES\n1 u1:ZN u2:A 1\n2 u2:A u1:ZN 1\n");
    assert!(matches!(
        refused(&netlist, &graph, &constraints, &looped),
        AnnotationError::NotATree { net, error: TreeError::Cycle { .. } } if net == "n"
    ));

    // Capacitance alone: nothing leads from the driver to the receiver.
    let capacitive = net("*CAP\n1 u2:A 1\n");
    assert_eq!(
        refused(&netlist, &graph, &constraints, &capacitive),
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
        refused(&netlist, &graph, &constraints, &floating),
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
        refused(&netlist, &graph, &constraints, &stray),
        AnnotationError::NotATree {
            error: TreeError::NoLocalCouplingTerminal { .. },
            ..
        }
    ));

    // The error names itself and what is wrong with the network.
    let error = StaError::from(refused(&netlist, &graph, &constraints, &capacitive));
    assert_eq!(
        error.to_string(),
        "SPEF net \"n\" is not a resistive tree: u2:A is disconnected from the driver"
    );
}

#[test]
fn an_undriven_net_must_still_be_a_tree() {
    let library = stdcells();
    let (netlist, graph) = design(&CHAIN.replace("wire n;", "wire n, spare;"), &library);
    let constraints = combinational(&["a"], &["b"]);
    let spare = |extra: &str| {
        parasitics(&format!(
            "*D_NET spare 0\n*RES\n1 spare:1 spare:2 1\n{extra}*END\n"
        ))
    };
    assert_eq!(
        analyze_with_spef(&netlist, &graph, &constraints, &spare("")).unwrap(),
        analyze(&netlist, &graph, &constraints).unwrap()
    );
    assert!(matches!(
        refused(&netlist, &graph, &constraints, &spare("2 spare:1 spare:2 1\n")),
        AnnotationError::NotATree { net, error: TreeError::Cycle { .. } } if net == "spare"
    ));
    assert!(matches!(
        refused(&netlist, &graph, &constraints, &spare("2 spare:3 spare:4 1\n")),
        AnnotationError::NotATree { net, error: TreeError::Disconnected { .. } } if net == "spare"
    ));
}

#[test]
fn a_pin_capacitance_that_is_negative_or_not_finite_is_refused() {
    let library = stdcells();
    // u1 drives the output port b over 3 kilohms, and u2 over 2 kilohms.
    let source = "module top (a, b, c);\n  input a;\n  output b, c;\n  INV u1 (.A(a), .ZN(b));\n  INV u2 (.A(b), .ZN(c));\nendmodule\n";
    let (netlist, graph) = design(source, &library);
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
    let timing = analyze_with_spef(&netlist, &graph, &constrained("3"), &spef).unwrap();
    near(
        point(path(&timing, "b", Analysis::Max), "b").delay,
        3.0 * (1.0 + 3.0),
    );
    // 3 * (1 - 3) ps would have the port switch 6 ps before its driver.
    let error = refused(&netlist, &graph, &constrained("-3"), &spef);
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
        pin.unwrap().capacitance = Some(capacitance);
        let (netlist, graph) = design(CHAIN, &library);
        let constraints = combinational(&["a"], &["b"]);
        let spef = parasitics(&chain_net("*I u1:ZN O\n*I u\\2:A I\n"));
        assert_eq!(
            refused(&netlist, &graph, &constraints, &spef),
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
    let (netlist, graph) = design(CHAIN, &library);
    let mut constraints = combinational(&["a"], &["b"]);
    constraints.wire_caps.insert("n".to_owned(), 4.0);
    let spef = parasitics(&chain_net(CHAIN_CONN));
    assert_eq!(
        refused(&netlist, &graph, &constraints, &spef),
        AnnotationError::WireLoad {
            net: "n".to_owned()
        }
    );

    // A wire load on another net stands, and so does the pin load of a port.
    constraints.wire_caps.clear();
    constraints.wire_caps.insert("b".to_owned(), 4.0);
    let timing = analyze_with_spef(&netlist, &graph, &constraints, &spef).unwrap();
    let last = point(path(&timing, "b", Analysis::Max), "u2/ZN");
    assert_eq!(last.cap, Some(7.0));

    // The 4 fF of wire on lumped net b cannot mask its negative pin load.
    constraints.outputs.get_mut("b").unwrap().pin_load = -1.0;
    assert_eq!(
        analyze_with_spef(&netlist, &graph, &constraints, &spef),
        Err(StaError::NegativeCapacitance {
            what: "pin load at \"b\"".into(),
            value: -1.0
        })
    );
}

#[test]
fn a_file_without_nets_changes_nothing() {
    let library = stdcells();
    let (netlist, graph) = design(CHAIN, &library);
    let mut constraints = combinational(&["a"], &["b"]);
    constraints.wire_caps.insert("n".to_owned(), 4.0);
    assert_eq!(
        analyze_with_spef(&netlist, &graph, &constraints, &parasitics("")).unwrap(),
        analyze(&netlist, &graph, &constraints).unwrap()
    );
}

#[test]
fn no_name_or_value_of_a_spef_panics() {
    let library = stdcells();
    let (netlist, graph) = design(CHAIN, &library);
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
            refused(&netlist, &graph, &constraints, &spef),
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
                refused(&netlist, &graph, &constraints, &spef),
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
    assert!(analyze_with_spef(&netlist, &graph, &constraints, &same).is_ok());

    // Values no file can state.
    for value in [f64::NAN, f64::INFINITY, -1.0, f64::MAX] {
        let mut spef = parsed.clone();
        spef.nets[0].resistors[0].ohms = value;
        spef.nets[0].capacitors[0].cap_ff = f64::MAX;
        let result = analyze_with_spef(&netlist, &graph, &constraints, &spef);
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
