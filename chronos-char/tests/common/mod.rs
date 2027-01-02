//! Shared by the sequential tests: link a two-flip-flop pipeline against a
//! characterized library and read its checks back with `chronos::sta`, and
//! time a flip-flop with an asynchronous reset pin the same way, through its
//! recovery and removal checks and through the arcs its assertion drives.
//! Each test binary compiles the module and calls the helpers it needs. The
//! `ngspice` submodule holds the external simulator's availability probe and
//! its runner for hand-written decks, shared by the live targets.

pub mod ngspice;
pub mod power_deck;
#[allow(dead_code)]
pub mod pulse;

use chronos::liberty::{Expr, Library, PowerTable, Table, TimingArc, TimingType, Variable};
use chronos::sta::{self, Adjustment, Analysis, Transition};
use chronos::{netlist, sdc};

/// The value of a 2D constraint table at a clock slew and a data slew.
pub fn constraint(table: &Option<Table>, clock_slew: f64, data_slew: f64) -> f64 {
    match table {
        Some(Table::Two { table, .. }) => table.eval(clock_slew, data_slew),
        _ => panic!("missing 2D constraint table"),
    }
}

/// The two index vectors of a 2D table.
#[allow(dead_code)]
pub fn axes(table: &Option<Table>) -> (Vec<f64>, Vec<f64>) {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    (table.axis1().to_vec(), table.axis2().to_vec())
}

/// The variables that index a 2D table's two axes.
#[allow(dead_code)]
pub fn variables(table: &Option<Table>) -> (Variable, Variable) {
    let Some(Table::Two {
        variable_1,
        variable_2,
        ..
    }) = table
    else {
        panic!("missing 2D table")
    };
    (*variable_1, *variable_2)
}

/// The value of a 2D table at a point on its two axes.
#[allow(dead_code)]
pub fn value(table: &Option<Table>, x: f64, y: f64) -> f64 {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    table.eval(x, y)
}

/// The energy in a power table at an input slew and a load.
#[allow(dead_code)]
pub fn energy(table: &Option<PowerTable>, slew: f64, load: f64) -> f64 {
    table.as_ref().expect("a power table").eval(slew, load)
}

/// The timing arc of the given type on a cell's pin.
#[allow(dead_code)]
pub fn check_on<'a>(lib: &'a Library, cell: &str, pin: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
}

/// The ideal 1 ns, 50% duty clock in both test designs has a 20 ps slew.
fn pulse_limits(limits: &sta::ClockLimits, pin: &chronos::liberty::Pin, instances: &[&str]) {
    let pulse = pin
        .timing
        .iter()
        .find(|a| a.timing_type == Some(TimingType::MinPulseWidth))
        .unwrap();
    assert!(limits.unchecked.is_empty());
    assert_eq!(limits.checks.len(), instances.len() * 2);
    for instance in instances {
        let name = format!("{instance}/{}", pin.name);
        for (kind, table) in [
            (sta::LimitKind::HighPulse, &pulse.rise_constraint),
            (sta::LimitKind::LowPulse, &pulse.fall_constraint),
        ] {
            let check = limits
                .checks
                .iter()
                .find(|c| c.pin == name && c.kind == kind)
                .unwrap();
            let expected = table.as_ref().unwrap().eval(20.0, 0.0);
            assert_eq!(check.actual, 500.0);
            assert_eq!(check.required, expected);
            assert_eq!(check.slack, 500.0 - expected);
        }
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
         set_clock_transition 20 [get_clocks clk]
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
    pulse_limits(
        &result.clock_limits,
        pins.pin("CK").unwrap(),
        &["ff1", "ff2"],
    );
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
            assert_eq!(clock_slew, 20.0, "{cell} {kind:?} clock slew at {endpoint}");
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

/// Time one `cell` whose clock or enable `clock` captures or closes it on
/// a rising edge when `rising` and a falling one otherwise, with its data
/// on `data`, its asynchronous reset pin `pin` on the input port `rst` and
/// its `output` on a port, on one ideal clock. Check that `chronos::sta`
/// reports a recovery check under `Max` and a removal check under `Min` at
/// that pin, each with the one adjustment of its kind, equal to the value
/// the check's table of the release edge `release` holds at the slews of
/// the release and of the clock.
#[allow(dead_code, clippy::too_many_arguments)]
pub fn reset_checks(
    lib: &Library,
    cell: &str,
    clock: &str,
    data: &str,
    output: &str,
    pin: &str,
    rising: bool,
    release: Transition,
) {
    let source = format!(
        "module top (clk, rst, din, dout);
         input clk, rst, din;
         output dout;
         {cell} ff1 (.{clock}(clk), .{data}(din), .{pin}(rst), .{output}(dout));
         endmodule"
    );
    let design = netlist::parse(&source).unwrap();
    let netlist = netlist::link(&design.modules[0], lib).unwrap();
    let constraints = sdc::parse(
        "create_clock -name clk -period 1000 [get_ports clk]
         set_input_transition 20 [get_ports clk]
         set_clock_transition 20 [get_clocks clk]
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
        assert_eq!(check.related_pin.as_deref(), Some(clock));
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
        assert_eq!(clock_slew, 20.0, "{cell} {kind:?} clock slew at {endpoint}");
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

/// The value of a 2D delay or transition table at an input slew and a load.
pub fn stage(table: &Option<Table>, slew: f64, load: f64) -> f64 {
    match table {
        Some(Table::Two { table, .. }) => table.eval(slew, load),
        _ => panic!("missing 2D delay table"),
    }
}

/// Time one `cell` whose clock or enable is `clock` and its data `data`,
/// with its asynchronous pin `pin`, which asserts on the `assertion` edge,
/// on the input port `rst` and each of its `outputs` on a port of its own
/// with a 4 fF load. Check, under each analysis, that the path
/// `chronos::sta` reports to each output port starts at `rst`, takes the
/// assertion edge at the pin and the edge its arc drives at the output, and
/// that the delay of the output stage is the value of the arc's table at
/// the transition `slews[0]` of `rst` and the load of the port. The reset
/// arrives 100 ps after the active clock edge at the latest and 100 ps
/// before it at the earliest, so its path is the one reported to each port.
/// The transition at the output is the worst of the arcs that reach it on
/// that edge: the assertion's, read at `slews[0]`, the clock-to-output
/// arc's, read at the transition `slews[1]` of `clk`, and each arc in
/// `rivals`, which names its related pin and the transition at that pin: the
/// largest under `Max` and the smallest under `Min`. The assertion's is the
/// one checked under the analysis where it is that extreme, and another
/// arc's under the other.
#[allow(dead_code, clippy::too_many_arguments)]
pub fn assertion_paths(
    lib: &Library,
    cell: &str,
    clock: &str,
    data: &str,
    pin: &str,
    outputs: &[&str],
    assertion: Transition,
    slews: [f64; 2],
    rivals: &[(&str, f64)],
) {
    let ports: Vec<_> = outputs
        .iter()
        .map(|output| format!("out_{output}"))
        .collect();
    let mut source = format!(
        "module top (clk, rst, din, {});
         input clk, rst, din;
         output {};
         {cell} ff1 (.{clock}(clk), .{data}(din), .{pin}(rst)",
        ports.join(", "),
        ports.join(", ")
    );
    for (output, port) in outputs.iter().zip(&ports) {
        source.push_str(&format!(", .{output}({port})"));
    }
    source.push_str(");\n         endmodule");
    let design = netlist::parse(&source).unwrap();
    let netlist = netlist::link(&design.modules[0], lib).unwrap();
    // The active clock edge is at 0 ps, or at half the period for a
    // falling-edge clock. The reset arrives 100 ps after it at the latest
    // and 100 ps before it at the earliest, so its path, rather than the
    // one the clock launches through the clock-to-output arc, is the one
    // reported to each port under either analysis.
    let clocked = lib
        .cell(cell)
        .expect("the cell")
        .pin(outputs[0])
        .expect("the first output")
        .timing
        .iter()
        .find(|arc| arc.related_pin.as_deref() == Some(clock))
        .unwrap_or_else(|| panic!("the clock-to-output arc of {cell}/{}", outputs[0]));
    let edge_ps = match clocked.timing_type {
        Some(TimingType::RisingEdge) => 0.0,
        Some(TimingType::FallingEdge) => 500.0,
        kind => panic!("the clock-to-output arc of {cell} is {kind:?}"),
    };
    let mut sdc = format!(
        "create_clock -name clk -period 1000 [get_ports clk]
         set_input_transition {clock} [get_ports clk]
         set_clock_transition {clock} [get_clocks clk]
         set_input_transition {reset} [get_ports rst]
         set_input_delay -max {late} -clock clk [get_ports rst]
         set_input_delay -min {early} -clock clk [get_ports rst]
         set_input_delay -max 0 -clock clk [get_ports din]
         set_input_delay -min {data} -clock clk [get_ports din]
         set_input_transition 10 [get_ports din]",
        clock = slews[1],
        reset = slews[0],
        late = edge_ps + 100.0,
        early = edge_ps - 100.0,
        // The data arrives late enough, at the earliest, that a path it
        // drives through a combinational data-to-output arc, as a latch the
        // engine does not read as transparent has, is never the worst one
        // to the port under `Min`.
        data = edge_ps + 300.0
    );
    for port in &ports {
        sdc.push_str(&format!(
            "\n         set_load -pin_load 4 [get_ports {port}]\n         set_output_delay 0 -clock clk [get_ports {port}]"
        ));
    }
    let constraints = sdc::parse(&sdc, &netlist, lib).unwrap();
    let timing = sta::TimingConstraints::try_from(&constraints).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    let pins = lib.cell(cell).expect("the cell");
    for (output, port) in outputs.iter().zip(&ports) {
        let output_pin = pins.pin(output).expect("the output");
        let arc = output_pin
            .timing
            .iter()
            .find(|arc| arc.related_pin.as_deref() == Some(pin))
            .unwrap_or_else(|| panic!("the arc from {pin} of {cell}/{output}"));
        let clocked = output_pin
            .timing
            .iter()
            .find(|arc| arc.related_pin.as_deref() == Some(clock))
            .unwrap_or_else(|| panic!("the clock-to-output arc of {cell}/{output}"));
        let (delay, transition, driven) = match arc.timing_type {
            Some(TimingType::Preset) => (&arc.cell_rise, &arc.rise_transition, Transition::Rise),
            Some(TimingType::Clear) => (&arc.cell_fall, &arc.fall_transition, Transition::Fall),
            kind => panic!("the arc from {pin} of {cell}/{output} is {kind:?}"),
        };
        let captured = if driven == Transition::Rise {
            &clocked.rise_transition
        } else {
            &clocked.fall_transition
        };
        let own = stage(transition, slews[0], 4.0);
        let mut others = vec![stage(captured, slews[1], 4.0)];
        for (related, slew) in rivals {
            let arc = output_pin
                .timing
                .iter()
                .find(|arc| arc.related_pin.as_deref() == Some(*related))
                .unwrap_or_else(|| panic!("the arc from {related} of {cell}/{output}"));
            let table = if driven == Transition::Rise {
                &arc.rise_transition
            } else {
                &arc.fall_transition
            };
            others.push(stage(table, *slew, 4.0));
        }
        let (largest, smallest) = (
            others.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            others.iter().copied().fold(f64::INFINITY, f64::min),
        );
        // The analysis under which the assertion's own is the one at the
        // output: where it is the extreme of the arcs.
        let largest_analysis = if own >= largest {
            Analysis::Max
        } else if own <= smallest {
            Analysis::Min
        } else {
            panic!("the assertion's transition is the worst at {cell}/{output} under one analysis")
        };
        for analysis in [Analysis::Max, Analysis::Min] {
            let path = result
                .paths
                .iter()
                .find(|p| p.endpoint == *port && p.analysis == analysis && p.startpoint == "rst")
                .unwrap_or_else(|| {
                    panic!(
                        "no {analysis:?} path from rst to {port}: {:?}",
                        result
                            .paths
                            .iter()
                            .filter(|p| p.analysis == analysis)
                            .map(|p| (&p.startpoint, &p.endpoint))
                            .collect::<Vec<_>>()
                    )
                });
            let route: Vec<_> = path.points.iter().map(|p| p.pin.as_str()).collect();
            assert_eq!(
                route,
                [
                    "rst",
                    &format!("ff1/{pin}"),
                    &format!("ff1/{output}"),
                    port.as_str()
                ],
                "{cell} {analysis:?}"
            );
            assert_eq!(path.points[1].transition, assertion, "{cell} {analysis:?}");
            assert_eq!(path.points[2].transition, driven, "{cell} {analysis:?}");
            assert_eq!(path.points[3].transition, driven, "{cell} {analysis:?}");
            let expected = stage(delay, slews[0], 4.0);
            assert!(
                (path.points[2].delay - expected).abs() < 1e-9,
                "{cell}/{output} {analysis:?} {driven:?}: {} vs {expected} ps",
                path.points[2].delay
            );
            let expected = match analysis {
                a if a == largest_analysis => own,
                Analysis::Max => largest,
                _ => smallest,
            };
            for point in &path.points[2..] {
                assert!(
                    (point.slew - expected).abs() < 1e-9,
                    "{cell}/{output} {analysis:?} at {}: {} vs {expected} ps",
                    point.pin,
                    point.slew
                );
            }
        }
    }
}

/// Time one `cell`, a latch whose enable is `enable` and its data `data`,
/// with the data on the input port `din`, the enable on the clock port `en`
/// and each of its `outputs` on a port of its own. The data arrives 100 ps
/// into the period, so that the latest path to each output comes through
/// the data and the earliest through the enable. Check that the delay of
/// the latch's output stage on each reported path is the value of the arc
/// it took, at the 10 ps data or 20 ps enable slew and the 4 fF load; that
/// the annotation states both edges of both arcs from the library's tables
/// at those slews and that load; and that every setup and hold value
/// `chronos::sta` reports and annotates at the data pin is the one in the
/// library at the slews of its data and enable.
#[allow(dead_code)]
pub fn latch_stages(lib: &Library, cell: &str, enable: &str, data: &str, outputs: &[&str]) {
    let ports: Vec<_> = (0..outputs.len()).map(|i| format!("out{i}")).collect();
    let mut source = format!(
        "module top (en, din, {});
         input en, din;
         output {};
         {cell} lat (.{enable}(en), .{data}(din)",
        ports.join(", "),
        ports.join(", ")
    );
    for (pin, port) in outputs.iter().zip(&ports) {
        source.push_str(&format!(", .{pin}({port})"));
    }
    source.push_str(");\n         endmodule");
    let design = netlist::parse(&source).unwrap();
    let netlist = netlist::link(&design.modules[0], lib).unwrap();
    let mut sdc = String::from(
        "create_clock -name en -period 1000 [get_ports en]
         set_input_transition 20 [get_ports en]
         set_clock_transition 20 [get_clocks en]
         set_input_delay 100 -clock en [get_ports din]
         set_input_transition 10 [get_ports din]",
    );
    for port in &ports {
        sdc.push_str(&format!(
            "\n         set_load -pin_load 4 [get_ports {port}]\n         set_output_delay 0 -clock en [get_ports {port}]"
        ));
    }
    let constraints = sdc::parse(&sdc, &netlist, lib).unwrap();
    let timing = sta::TimingConstraints::try_from(&constraints).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    let pins = lib.cell(cell).expect("the cell");
    pulse_limits(&result.clock_limits, pins.pin(enable).unwrap(), &["lat"]);
    let (data_slew, enable_slew, load) = (10.0, 20.0, 4.0);
    let annotated = result
        .annotations
        .cells
        .iter()
        .find(|c| netlist.instances[c.instance].name == "lat")
        .expect("the annotated latch");
    let instance = &netlist.instances[annotated.instance];
    let index = |name: &str| {
        instance
            .pins
            .iter()
            .position(|p| p.pin.name == name)
            .unwrap()
    };
    let mut taken = [false; 2];
    for (pin, port) in outputs.iter().zip(&ports) {
        let output = pins.pin(pin).expect("the output");
        let through = output
            .timing
            .iter()
            .find(|arc| arc.related_pin.as_deref() == Some(data))
            .unwrap_or_else(|| panic!("the data arc of {cell}/{pin}"));
        let opened = output
            .timing
            .iter()
            .find(|arc| arc.related_pin.as_deref() == Some(enable))
            .unwrap_or_else(|| panic!("the enable arc of {cell}/{pin}"));
        for analysis in [sta::Analysis::Max, sta::Analysis::Min] {
            let path = result
                .paths
                .iter()
                .find(|p| p.endpoint == *port && p.analysis == analysis)
                .unwrap_or_else(|| panic!("no {analysis:?} path to {port}"));
            // The arc's delay is at the output pin of the latch; the port
            // beyond adds no wire delay. The pin's slew is the worst over
            // the arcs that reach it, so only the delay is the arc's own.
            let stage_pin = path
                .points
                .iter()
                .find(|p| p.pin == format!("lat/{pin}"))
                .unwrap_or_else(|| panic!("the path through lat/{pin}"));
            let (arc, slew, through_data) = match path.startpoint.as_str() {
                "din" => (through, data_slew, true),
                "lat" => (opened, enable_slew, false),
                _ => panic!("a path to {port} from {:?}", path.startpoint),
            };
            taken[usize::from(through_data)] = true;
            let edge = stage_pin.transition;
            let table = if edge == Transition::Rise {
                &arc.cell_rise
            } else {
                &arc.cell_fall
            };
            // A latch shut when the data reaches it holds the data for its
            // opening edge, 500 ps into the period of 1000 ps for one that
            // opens as the enable falls: the delay at its output is that
            // wait and the arc's own.
            let wait = match path.startpoint.as_str() {
                "din" => {
                    let opens_at_fall = matches!(
                        &lib.cell(cell).unwrap().latches[0].enable,
                        Some(Expr::Not(_))
                    );
                    let at_data = path
                        .points
                        .iter()
                        .find(|p| p.pin == format!("lat/{data}"))
                        .map_or(0.0, |p| p.arrival);
                    (f64::from(opens_at_fall) * 500.0 - at_data).max(0.0)
                }
                _ => 0.0,
            };
            let expected = wait + stage(table, slew, load);
            assert!(
                (stage_pin.delay - expected).abs() < 1e-9,
                "{cell}/{pin} {analysis:?} {edge:?} from {}: {} vs {expected} ps",
                path.startpoint,
                stage_pin.delay
            );
        }
        // Both edges of both arcs, as the annotation states them.
        for (arc, from, slew) in [(through, data, data_slew), (opened, enable, enable_slew)] {
            let stated = annotated
                .arcs
                .iter()
                .find(|a| a.from == index(from) && a.to == index(pin))
                .unwrap_or_else(|| panic!("the arc from {from} to {pin}"));
            for (table, stated) in [
                (&arc.cell_rise, &stated.rise),
                (&arc.cell_fall, &stated.fall),
            ] {
                let expected = stage(table, slew, load);
                for found in [stated.min, stated.max] {
                    assert!(
                        (found.unwrap() - expected).abs() < 1e-9,
                        "{cell}/{pin} {from}: {found:?} vs {expected}"
                    );
                }
            }
        }
    }
    assert!(taken.iter().all(|&t| t), "both arcs reported: {taken:?}");
    // The checks at the data pin, launched from din through the port: the
    // value on each reported path, and both data edges as annotated.
    let d = pins.pin(data).expect("the data pin");
    for (analysis, is_setup) in [(sta::Analysis::Max, true), (sta::Analysis::Min, false)] {
        let endpoint = format!("lat/{data}");
        let path = result
            .paths
            .iter()
            .find(|p| p.endpoint == endpoint && p.analysis == analysis && p.startpoint == "din")
            .unwrap_or_else(|| {
                panic!(
                    "no {analysis:?} path from din to {endpoint}: {:?}",
                    result
                        .paths
                        .iter()
                        .filter(|p| p.analysis == analysis)
                        .map(|p| (&p.startpoint, &p.endpoint))
                        .collect::<Vec<_>>()
                )
            });
        let data_edge = path.points.last().unwrap().transition;
        let slews = (
            path.points.last().unwrap().slew,
            path.capture_points.last().unwrap().slew,
        );
        assert_eq!(slews, (data_slew, enable_slew));
        let adjustments: Vec<_> = path
            .adjustments
            .iter()
            .filter_map(|a| match a {
                sta::Adjustment::Setup(v) if is_setup => Some(*v),
                sta::Adjustment::Hold(v) if !is_setup => Some(*v),
                _ => None,
            })
            .collect();
        let [value] = adjustments.as_slice() else {
            panic!(
                "{analysis:?} adjustments at {endpoint}: {:?}",
                path.adjustments
            )
        };
        let checks: Vec<_> = d
            .timing
            .iter()
            .filter(|arc| {
                arc.related_pin.as_deref() == Some(enable)
                    && timed_under(arc.timing_type, analysis) == Some(is_setup)
            })
            .collect();
        let [check] = checks.as_slice() else {
            panic!(
                "one {} check against {enable} on {cell}/{data}",
                if is_setup { "setup" } else { "hold" }
            )
        };
        for edge in [Transition::Rise, Transition::Fall] {
            let table = match edge {
                Transition::Rise => &check.rise_constraint,
                Transition::Fall => &check.fall_constraint,
            };
            let expected = constraint(table, enable_slew, data_slew);
            if edge == data_edge {
                assert!(
                    (*value - expected).abs() < 1e-9,
                    "{cell} {:?} at {endpoint}: {value} vs {expected} ps",
                    check.timing_type
                );
            }
            // The same value for that edge, as annotated.
            let stated = annotated
                .checks
                .iter()
                .find(|c| c.timing_type == check.timing_type.unwrap())
                .unwrap();
            let ends = match edge {
                Transition::Rise => &stated.rise,
                Transition::Fall => &stated.fall,
            };
            let found = if is_setup { ends.max } else { ends.min };
            assert!(
                (found.unwrap() - expected).abs() < 1e-9,
                "{cell} {:?} {edge:?}: {found:?} vs {expected}",
                check.timing_type
            );
        }
    }
}

/// Whether a check of this type is a setup check under `Max` and a hold
/// check under `Min`, or neither.
fn timed_under(kind: Option<TimingType>, analysis: sta::Analysis) -> Option<bool> {
    use TimingType::*;
    match (kind, analysis) {
        (Some(SetupRising | SetupFalling), sta::Analysis::Max) => Some(true),
        (Some(HoldRising | HoldFalling), sta::Analysis::Min) => Some(false),
        _ => None,
    }
}

type OutputTableKey = (String, String, String, bool);
/// Collect the conditional output tables expected from a fixture's truth table.
/// Both stand-ins return 11 fC on assertion and 23 fC on release.
#[derive(Default)]
#[allow(dead_code)]
pub struct ResetTables(std::collections::BTreeMap<OutputTableKey, (f64, usize, usize)>);

#[allow(dead_code)]
impl ResetTables {
    pub fn edge(
        &mut self,
        cell: &chronos::liberty::Cell,
        pin: &str,
        levels: &std::collections::BTreeMap<&str, bool>,
        asserting: bool,
        before: &[bool],
        after: &[bool],
    ) {
        use chronos::liberty::Direction;
        let switching = before.iter().zip(after).filter(|(a, b)| a != b).count();
        let rising = before
            .iter()
            .zip(after)
            .filter(|(a, b)| !**a && **b)
            .count();
        let when = cell
            .pins
            .iter()
            .filter(|p| p.direction == Direction::Input && p.name != pin)
            .map(|p| {
                if levels[p.name.as_str()] {
                    p.name.clone()
                } else {
                    format!("!{}", p.name)
                }
            })
            .collect::<Vec<_>>()
            .join("&");
        let outputs = cell
            .pins
            .iter()
            .filter(|p| p.direction == Direction::Output);
        for ((output, a), b) in outputs.zip(before).zip(after) {
            if a != b {
                self.0.insert(
                    (output.name.clone(), pin.to_owned(), when.clone(), *b),
                    (if asserting { 11.0 } else { 23.0 }, rising, switching),
                );
            }
        }
    }

    pub fn check(mut self, cell: &chronos::liberty::Cell, sweep: &chronos_char::Sweep<'_>) {
        for pin in &cell.pins {
            let mut keys = std::collections::BTreeSet::new();
            for g in &pin.internal_power {
                assert!(
                    keys.insert((&g.related_pin, &g.when)),
                    "{}/{}: duplicate group {g:?}",
                    cell.name,
                    pin.name
                );
                let Some(when) = &g.when else { continue };
                if pin.direction != chronos::liberty::Direction::Output {
                    continue;
                }
                let related = g.related_pin.as_ref().unwrap();
                for (rise, table) in [(true, &g.rise_power), (false, &g.fall_power)] {
                    let Some(table) = table else { continue };
                    let key = (pin.name.clone(), related.clone(), when.clone(), rise);
                    let (charge, rising, switching) = self
                        .0
                        .remove(&key)
                        .unwrap_or_else(|| panic!("{}: unexpected {key:?}", cell.name));
                    for &slew in sweep.slews_ps {
                        for &load in sweep.loads_ff {
                            let volts = sweep.corner.voltage;
                            let share = (charge * volts - rising as f64 * load * volts * volts)
                                / switching as f64;
                            assert!(
                                (share - table.eval(slew, load)).abs() < 1e-9,
                                "{} {key:?} at {slew} ps/{load} fF",
                                cell.name
                            );
                        }
                    }
                }
            }
        }
        assert!(self.0.is_empty(), "{}: missing {:?}", cell.name, self.0);
    }
}
