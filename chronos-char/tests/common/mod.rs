//! Shared by the sequential tests: link a two-flip-flop pipeline against a
//! characterized library and read its checks back with `chronos::sta`, and
//! time a flip-flop with an asynchronous reset pin the same way. Each test
//! binary compiles the module and calls the helpers it needs.

use chronos::liberty::{Library, Table, TimingType};
use chronos::sta::{self, Adjustment, Analysis, Transition};
use chronos::{netlist, sdc};

/// The value of a 2D constraint table at a clock slew and a data slew.
pub fn constraint(table: &Option<Table>, clock_slew: f64, data_slew: f64) -> f64 {
    match table {
        Some(Table::Two { table, .. }) => table.eval(clock_slew, data_slew),
        _ => panic!("missing 2D constraint table"),
    }
}

/// Time `cell` as a two-stage pipeline `din -> ff1 -> ff2 -> dout` on one
/// ideal clock, and check that every setup and hold value `chronos::sta`
/// reports is the one in the library at the slews of its data and clock.
#[allow(dead_code)]
pub fn pipeline(lib: &Library, cell: &str, rising: bool) {
    let source = format!(
        "module pipe (clk, din, dout);
         input clk, din;
         output dout;
         wire q1;
         {cell} ff1 (.CK(clk), .D(din), .Q(q1));
         {cell} ff2 (.CK(clk), .D(q1), .Q(dout));
         endmodule"
    );
    let design = netlist::parse(&source).unwrap();
    let netlist = netlist::link(&design.modules[0], lib).unwrap();
    let constraints = sdc::parse(
        "create_clock -name clk -period 1000 [get_ports clk]
         set_input_transition 20 [get_ports clk]
         set_input_delay 0 -clock clk [get_ports din]
         set_input_transition 10 [get_ports din]
         set_load -pin_load 4 [get_ports dout]
         set_output_delay 0 -clock clk [get_ports dout]",
        &netlist,
        lib,
    )
    .unwrap();
    let timing = sta::TimingConstraints::try_from(&constraints).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    let pins = lib.cell(cell).expect("the cell");
    let data = pins.pin("D").expect("the data pin");
    let (setup, hold) = if rising {
        (TimingType::SetupRising, TimingType::HoldRising)
    } else {
        (TimingType::SetupFalling, TimingType::HoldFalling)
    };
    for (analysis, kind, is_setup) in [
        (sta::Analysis::Max, setup, true),
        (sta::Analysis::Min, hold, false),
    ] {
        let check = data
            .timing
            .iter()
            .find(|arc| arc.timing_type == Some(kind))
            .expect("the check");
        // ff1 launches the data through its clock-to-output arc and ff2
        // captures it; din is captured by ff1 directly.
        for (endpoint, launch) in [("ff2/D", "ff1"), ("ff1/D", "din")] {
            let path = result
                .paths
                .iter()
                .find(|p| {
                    p.endpoint == endpoint && p.analysis == analysis && p.startpoint == launch
                })
                .unwrap_or_else(|| {
                    panic!(
                        "no {analysis:?} path from {launch} to {endpoint}: {:?}",
                        result
                            .paths
                            .iter()
                            .filter(|p| p.analysis == analysis)
                            .map(|p| (&p.startpoint, &p.endpoint))
                            .collect::<Vec<_>>()
                    )
                });
            let data_edge = path.points.last().unwrap().transition;
            let data_slew = path.points.last().unwrap().slew;
            let clock_slew = path.capture_points.last().unwrap().slew;
            let table = match data_edge {
                Transition::Rise => &check.rise_constraint,
                Transition::Fall => &check.fall_constraint,
            };
            let expected = constraint(table, clock_slew, data_slew);
            let value = path
                .adjustments
                .iter()
                .find_map(|a| match a {
                    sta::Adjustment::Setup(v) if is_setup => Some(*v),
                    sta::Adjustment::Hold(v) if !is_setup => Some(*v),
                    _ => None,
                })
                .expect("the check's adjustment");
            assert!(
                (value - expected).abs() < 1e-9,
                "{cell} {kind:?} at {endpoint}: {value} vs {expected} ps"
            );
        }
        // Both flip-flops timed their clock-to-output arc.
        for instance in ["ff1", "ff2"] {
            let annotated = result
                .annotations
                .cells
                .iter()
                .find(|c| netlist.instances[c.instance].name == instance)
                .expect("annotated instance");
            assert!(annotated.arcs.iter().any(|arc| arc.rise.max.is_some()));
            assert!(annotated.arcs.iter().any(|arc| arc.fall.max.is_some()));
        }
    }
}

/// Time one `cell` whose clock captures on a rising edge when `rising` and
/// a falling one otherwise, with its asynchronous reset pin `pin` on the
/// input port `rst`, on one ideal clock. Check that `chronos::sta` reports
/// a recovery check under `Max` and a removal check under `Min` at that
/// pin, each with the one adjustment of its kind, equal to the value the
/// check's table of the release edge `release` holds at the slews of the
/// release and of the clock.
#[allow(dead_code)]
pub fn reset_checks(lib: &Library, cell: &str, pin: &str, rising: bool, release: Transition) {
    let source = format!(
        "module top (clk, rst, din, dout);
         input clk, rst, din;
         output dout;
         {cell} ff1 (.CK(clk), .D(din), .{pin}(rst), .Q(dout));
         endmodule"
    );
    let design = netlist::parse(&source).unwrap();
    let netlist = netlist::link(&design.modules[0], lib).unwrap();
    let constraints = sdc::parse(
        "create_clock -name clk -period 1000 [get_ports clk]
         set_input_transition 20 [get_ports clk]
         set_input_transition 10 [get_ports rst]
         set_input_delay 0 -clock clk [get_ports rst]
         set_input_delay 0 -clock clk [get_ports din]
         set_input_transition 10 [get_ports din]
         set_load -pin_load 4 [get_ports dout]
         set_output_delay 0 -clock clk [get_ports dout]",
        &netlist,
        lib,
    )
    .unwrap();
    let timing = sta::TimingConstraints::try_from(&constraints).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    let reset = lib
        .cell(cell)
        .expect("the cell")
        .pin(pin)
        .expect("the reset pin");
    let kinds = if rising {
        (TimingType::RecoveryRising, TimingType::RemovalRising)
    } else {
        (TimingType::RecoveryFalling, TimingType::RemovalFalling)
    };
    for (analysis, kind, adjustment) in [
        (Analysis::Max, kinds.0, Adjustment::Recovery(0.0)),
        (Analysis::Min, kinds.1, Adjustment::Removal(0.0)),
    ] {
        let check = reset
            .timing
            .iter()
            .find(|arc| arc.timing_type == Some(kind))
            .unwrap_or_else(|| panic!("the {kind:?} check of {cell}/{pin}"));
        assert_eq!(check.related_pin.as_deref(), Some("CK"));
        let endpoint = format!("ff1/{pin}");
        let path = result
            .paths
            .iter()
            .find(|p| p.endpoint == endpoint && p.analysis == analysis && p.startpoint == "rst")
            .unwrap_or_else(|| {
                panic!(
                    "no {analysis:?} path from rst to {endpoint}: {:?}",
                    result
                        .paths
                        .iter()
                        .map(|p| (&p.startpoint, &p.endpoint, p.analysis))
                        .collect::<Vec<_>>()
                )
            });
        assert_eq!(path.points.last().unwrap().transition, release);
        let release_slew = path.points.last().unwrap().slew;
        let clock_slew = path.capture_points.last().unwrap().slew;
        let table = match release {
            Transition::Rise => &check.rise_constraint,
            Transition::Fall => &check.fall_constraint,
        };
        let expected = constraint(table, clock_slew, release_slew);
        let [found] = path.adjustments.as_slice() else {
            panic!("one adjustment, not {}", path.adjustments.len())
        };
        assert_eq!(
            std::mem::discriminant(found),
            std::mem::discriminant(&adjustment),
            "{cell}/{pin} {kind:?}"
        );
        let value = match found {
            Adjustment::Recovery(v) | Adjustment::Removal(v) => *v,
            _ => unreachable!(),
        };
        assert!(
            (value - expected).abs() < 1e-9,
            "{cell}/{pin} {kind:?} at slews {clock_slew}/{release_slew}: {value} vs {expected} ps"
        );
    }
}
