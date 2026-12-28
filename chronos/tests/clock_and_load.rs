//! Two rules of `chronos::sta` that a block on an open PDK depends on, each
//! isolated on a hand-written library under `fixtures/sta/`, whose tables are
//! linear: the transition an ideal clock has at the clock pins, and the pin
//! capacitance each edge of a net is loaded with. The harness compares the
//! same fixtures with OpenSTA 3.1.0
//! (`chronos-harness/tests/clock_and_load_sta.rs`), which gives the slacks
//! asserted here.

use std::fmt::Write as _;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_design};
use chronos::sdc;
use chronos::spef;
use chronos::sta::{analyze, analyze_with_spef, Analysis, TimingConstraints, TimingResult};

const CLOCK_LIB: &str = include_str!("fixtures/sta/ideal_clock.lib");
const CLOCK_V: &str = include_str!("fixtures/sta/ideal_clock.v");
const CLOCK_SDC: &str = include_str!("fixtures/sta/ideal_clock.sdc");
const CLOCK_TRANSITION_SDC: &str = include_str!("fixtures/sta/ideal_clock.transition.sdc");
const LOAD_LIB: &str = include_str!("fixtures/sta/edge_load.lib");
const LOAD_V: &str = include_str!("fixtures/sta/edge_load.v");
const LOAD_SDC: &str = include_str!("fixtures/sta/edge_load.sdc");

fn time(liberty: &str, verilog: &str, commands: &str, parasitics: Option<&str>) -> TimingResult {
    let library = Library::from_ast(&parse_library(liberty).unwrap()).unwrap();
    let design = parse_design(verilog).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let constraints = sdc::parse(commands, &netlist, &library).unwrap();
    let constraints = TimingConstraints::try_from(&constraints).unwrap();
    match parasitics {
        Some(text) => {
            let spef = spef::parse(text).unwrap();
            analyze_with_spef(&netlist, &constraints, &spef).unwrap()
        }
        None => analyze(&netlist, &constraints).unwrap(),
    }
}

/// The slack of each endpoint under the latest and the earliest analysis.
#[track_caller]
fn slacks(result: &TimingResult, expected: &[(&str, f64, f64)]) {
    let mut wrong = String::new();
    for &(endpoint, max, min) in expected {
        for (analysis, slack) in [(Analysis::Max, max), (Analysis::Min, min)] {
            let path = result
                .paths
                .iter()
                .find(|p| p.endpoint == endpoint && p.analysis == analysis)
                .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"));
            if (path.slack - slack).abs() >= 1e-9 {
                writeln!(
                    wrong,
                    "{endpoint} {analysis}: {} is not {slack}",
                    path.slack
                )
                .unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn an_ideal_clock_takes_no_transition_from_its_source_port() {
    // The port states 40 ps, and every CK pin still sees 0 ps: ff1 launches
    // after 25 + 0.6 * 2 = 26.2 ps rising and 23.2 ps falling with an 11 ps
    // transition, and ff2 after 27.4 and 24.4 ps into 4 fF.
    let result = time(CLOCK_LIB, CLOCK_V, CLOCK_SDC, None);
    slacks(
        &result,
        &[
            ("ff1/D", 60.0, 26.0),
            ("ff1/RN", 59.0, 25.0),
            ("ff2/D", 63.6, 19.1),
            ("ff2/RN", 59.0, 25.0),
            ("q", 62.6, 34.4),
        ],
    );
    for slew in result.slews.iter().filter(|pin| pin.pin.ends_with("/CK")) {
        assert_eq!(slew.slew, 0.0, "{}", slew.pin);
    }
}

#[test]
fn set_clock_transition_states_the_transition_of_an_ideal_clock() {
    // 20 ps at CK adds 6 ps to each clock-to-output delay and 4 ps to the
    // transition of q1, 2 ps to the setup time and 1 ps to the hold,
    // recovery and removal times.
    let result = time(CLOCK_LIB, CLOCK_V, CLOCK_TRANSITION_SDC, None);
    slacks(
        &result,
        &[
            ("ff1/D", 58.0, 25.0),
            ("ff1/RN", 58.0, 24.0),
            ("ff2/D", 54.8, 23.7),
            ("ff2/RN", 58.0, 24.0),
            ("q", 56.6, 40.4),
        ],
    );
}

#[test]
fn set_clock_transition_keeps_its_analyses_and_edges_apart() {
    // Only the late analysis of the rising edge, which clocks both flops,
    // is told of 20 ps: the early slacks stay those of a 0 ps transition.
    let commands = format!("{CLOCK_SDC}set_clock_transition -max -rise 20 [get_clocks ck]\n");
    let result = time(CLOCK_LIB, CLOCK_V, &commands, None);
    let max = |endpoint: &str| {
        result
            .paths
            .iter()
            .find(|p| p.endpoint == endpoint && p.analysis == Analysis::Max)
            .unwrap()
            .slack
    };
    assert!((max("q") - 56.6).abs() < 1e-9, "{}", max("q"));
}

#[test]
fn a_propagated_clock_takes_the_transition_of_its_source_port() {
    // The ports of the network are what time it: set_clock_transition does
    // not reach a propagated clock.
    let propagated = "set_propagated_clock [get_clocks ck]\n";
    let port = time(
        CLOCK_LIB,
        CLOCK_V,
        &format!("{CLOCK_SDC}{propagated}"),
        None,
    );
    let stated = time(
        CLOCK_LIB,
        CLOCK_V,
        &format!("{CLOCK_TRANSITION_SDC}{propagated}"),
        None,
    );
    assert_eq!(port.paths, stated.paths);
    // 40 ps at CK: 26.2 + 0.3 * 40 = 38.2 ps to the rising edge of q1.
    let ck = port.slews.iter().find(|pin| pin.pin == "ff1/CK").unwrap();
    assert_eq!(ck.slew, 40.0);
}

#[test]
fn each_edge_of_a_net_is_loaded_with_the_capacitance_of_that_edge() {
    // n falls into 2 fF after 15 + 3 + 1.2 = 19.2 ps with a 13 ps
    // transition, and rises into 4 fF after 20 + 4 + 3.2 = 27.2 ps with
    // 14 ps. u2 then drives the 3 fF of b: 27.6 ps rising, 21 ps falling.
    let result = time(LOAD_LIB, LOAD_V, LOAD_SDC, None);
    slacks(&result, &[("b", 95.0 - 58.2, 56.8 + 5.0)]);
    let latest = result
        .paths
        .iter()
        .find(|p| p.analysis == Analysis::Max)
        .unwrap();
    let at_n = latest.points.iter().find(|p| p.pin == "u1/ZN").unwrap();
    assert_eq!(at_n.cap, Some(4.0));
    // The net itself states the nominal load.
    let n = result.loads.iter().find(|net| net.name == "n").unwrap();
    assert_eq!(n.cap_ff, 3.0);
}

#[test]
fn a_wire_is_delayed_by_the_pin_capacitance_of_the_edge() {
    // 1 kilohm in front of the pin: 4 ps to its rising edge and 2 ps to its
    // falling one, on the delays of the lumped loads above.
    let spef = "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"edge_load\"\n*DIVIDER /\n*DELIMITER :\n\
                *BUS_DELIMITER [ ]\n*T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 KOHM\n*L_UNIT 1 HENRY\n\
                *D_NET n 0\n*CONN\n*I u1:ZN O\n*I u2:A I\n*RES\n1 u1:ZN u2:A 1\n*END\n";
    let result = time(LOAD_LIB, LOAD_V, LOAD_SDC, Some(spef));
    slacks(&result, &[("b", 95.0 - 62.2, 58.8 + 5.0)]);
    let wire = &result.annotations.wires[0];
    assert_eq!((wire.rise.max, wire.fall.max), (Some(4.0), Some(2.0)));
}
