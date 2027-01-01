//! SDC conversion through the public reader and analysis APIs.

use chronos::liberty::{parse as parse_library, Library, Table};
use chronos::netlist::{link, parse as parse_design, NetId};
use chronos::pnr_guidance::{guidance, GuidanceOptions};
use chronos::sdc;
use chronos::sta::{
    analyze, analyze_detailed, analyze_linked_corners, analyze_with_options, Adjustment, Analysis,
    AnalysisOptions, Clock, ClockPropagation, Corner, InputConstraint, InputReference,
    OutputConstraint, SdcConversionError as Error, StaError, TimingConstraints, TimingResult,
    Transition,
};

const DESIGN: &str = "module top(input a, input clk, output b);
    wire n; INV u1(.A(a), .ZN(n)); INV u2(.A(n), .ZN(b)); endmodule";

fn stdcells() -> Library {
    let lib = include_str!("../../fixtures/chronos_test_stdcells.lib");
    Library::from_ast(&parse_library(lib).unwrap()).unwrap()
}

fn convert(commands: &str) -> Result<TimingConstraints, Error> {
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let source = format!("create_clock -name v -period 100\n{commands}");
    let constraints = sdc::parse(&source, &netlist, &library).unwrap();
    TimingConstraints::try_from(&constraints)
}

#[test]
fn clock_sources_start_at_zero_and_unconstrained_ports_stay_absent() {
    let c = convert(
        "create_clock -name real -period 100 -waveform {0 40} [get_ports clk]
        set_propagated_clock [get_clocks real]
        set_input_transition -rise 2 [get_ports clk]
        set_input_transition -fall 3 [get_ports clk]
        set_load -wire_load 4 [get_ports b]",
    )
    .unwrap();
    assert_eq!(c.inputs.len(), 1);
    assert_eq!(
        c.inputs["clk"],
        InputConstraint {
            transition_rise: 2.0,
            transition_fall: 3.0,
            driving_cell: Default::default(),
            reference: InputReference::Unclocked { min: 0.0, max: 0.0 }
        }
    );
    assert_eq!(c.clocks["real"].sources, ["clk"]);
    assert_eq!(c.clocks["real"].waveform, [0.0, 40.0]);
    assert_eq!(c.clocks["real"].propagation, ClockPropagation::Propagated);
    assert_eq!(c.clocks["v"].propagation, ClockPropagation::Ideal);
    assert!(c.outputs.is_empty());
    assert_eq!(c.wire_caps["b"], 4.0);
}

#[test]
fn equal_clock_waveforms_allow_distinct_names_and_explicit_zero_bounds() {
    let c = convert(
        "create_clock -name capture -period 100
        create_clock -name unused -period 17
        set_input_delay -min -2 -clock v [get_ports a]
        set_input_delay -max 0 -clock v [get_ports a]
        set_input_transition 0 [get_ports a]
        set_output_delay -3 -clock capture [get_ports b]",
    )
    .unwrap();
    let a = &c.inputs["a"];
    assert_eq!(a.reference, InputReference::clock("v", -2.0, 0.0));
    assert_eq!(c.outputs["b"].pin_load, 0.0);
    assert_eq!(c.outputs["b"].delays[0].values.rise.min, Some(-3.0));
    assert!(c.wire_caps.is_empty());
}

#[test]
fn partial_constraints_name_the_missing_bound() {
    for (commands, port, quantity, bound) in [
        ("set_input_delay -max 0 -clock v [get_ports a]", "a", "set_input_transition -rise", Analysis::Min),
        ("set_input_delay 0 -clock v [get_ports a]", "a", "set_input_transition -rise", Analysis::Min),
        ("set_input_delay 0 -clock v [get_ports a]\nset_input_transition -rise 2 [get_ports a]\nset_input_transition -min -fall 4 [get_ports a]", "a", "set_input_transition -fall", Analysis::Max),
        ("create_clock -period 10 [get_ports clk]", "clk", "set_input_transition -rise", Analysis::Min),
        ("create_clock -period 10 [get_ports clk]\nset_input_delay -min 0 -clock clk [get_ports clk]", "clk", "set_input_transition -rise", Analysis::Min),
    ] {
        assert_eq!(convert(commands), Err(Error::MissingBound { port: port.into(), quantity, bound }), "{commands}");
    }
}

#[test]
fn an_input_transition_or_driving_cell_alone_needs_an_input_delay() {
    for command in [
        "set_input_transition 0 [get_ports a]",
        "set_driving_cell -lib_cell BUF -pin Z [get_ports a]",
    ] {
        assert_eq!(
            convert(command),
            Err(Error::MissingInputDelay { port: "a".into() })
        );
    }
}

#[test]
fn the_slew_on_an_edge_must_agree_across_analyses() {
    for (edge, quantity) in [
        ("rise", "set_input_transition -rise"),
        ("fall", "set_input_transition -fall"),
    ] {
        let commands = format!(
            "set_input_delay 0 -clock v [get_ports a]
            set_input_transition 2 [get_ports a]
            set_input_transition -{edge} -max 3 [get_ports a]"
        );
        assert_eq!(
            convert(&commands),
            Err(Error::DifferentTransitions {
                port: "a".into(),
                quantity
            })
        );
    }
}

#[test]
fn pin_load_requires_a_timed_output_even_if_the_load_is_zero() {
    for net in ["a", "b", "n"] {
        assert_eq!(
            convert(&format!("set_load -pin_load 0 [get_nets {net}]")),
            Err(Error::PinLoadWithoutOutputDelay { net: net.into() })
        );
    }
}

#[test]
fn analysis_checks_the_output_pin_load_from_sdc() {
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let run = |load: i32| {
        let source = format!(
            "create_clock -name vclk -period 200
            set_input_delay 10 -clock vclk [get_ports a]
            set_input_transition 10 [get_ports a]
            set_output_delay 5 -clock vclk [get_ports b]
            set_load -pin_load {load} [get_ports b]"
        );
        let parsed = sdc::parse(&source, &netlist, &library).unwrap();
        let constraints = TimingConstraints::try_from(&parsed).unwrap();
        analyze(&netlist, &constraints)
    };

    assert_eq!(
        run(-40),
        Err(StaError::NegativeCapacitance {
            what: "pin load at \"b\"".into(),
            value: -40.0
        })
    );
    run(0).unwrap();
    let result = run(3).unwrap();
    let max = result
        .paths
        .iter()
        .find(|p| p.analysis == Analysis::Max)
        .unwrap();
    let zn = max
        .points
        .iter()
        .find(|point| point.pin == "u2/ZN")
        .unwrap();
    assert_eq!(zn.cap, Some(3.0));
    assert!((zn.delay - 27.6).abs() < 1e-9);
    assert!((zn.slew - 14.1).abs() < 1e-9);
}

#[test]
fn io_delays_need_a_clock_and_count_from_its_rising_edge() {
    for (port, command) in [("a", "set_input_delay"), ("b", "set_output_delay")] {
        assert_eq!(
            convert(&format!("{command} 1 [get_ports {port}]")),
            Err(Error::MissingClock {
                port: port.into(),
                command
            })
        );
        // A clock whose rising edge is not at zero is accepted: the
        // analysis keeps the edge where the waveform puts it.
        let transition = if command == "set_input_delay" {
            "set_input_transition 1 [get_ports a]\n"
        } else {
            ""
        };
        let commands = format!(
            "create_clock -name shifted -period 100 -waveform {{5 55}}
            {transition}{command} 1 -clock shifted [get_ports {port}]"
        );
        let c = convert(&commands).unwrap();
        assert_eq!(c.clocks["shifted"].waveform, [5.0, 55.0]);
        if command == "set_input_delay" {
            assert_eq!(
                c.inputs["a"].reference,
                InputReference::clock("shifted", 1.0, 1.0)
            );
        } else {
            assert_eq!(c.outputs["b"].delays[0].clock, "shifted");
        }
    }
}

#[test]
fn replacement_on_a_new_clock_drops_the_previous_reference() {
    let c = convert(
        "create_clock -name other -period 100
        set_output_delay 2 -clock v [get_ports b]
        set_output_delay -max 3 -clock other [get_ports b]",
    )
    .unwrap();
    let [delay] = c.outputs["b"].delays.as_slice() else {
        panic!("expected only other")
    };
    assert_eq!(delay.clock, "other");
    assert_eq!(
        (delay.values.rise.min, delay.values.rise.max),
        (None, Some(3.0))
    );
}

#[test]
fn an_input_delay_may_name_a_clock_of_another_period_than_the_capture() {
    // `v` has a period of 100 ps and `cap`, which captures the output, one
    // of 50 ps: the delay keeps its reference, and the analysis pairs the
    // edges of the two clocks over their common period of 100 ps. The launch
    // edge at 0 is captured 50 ps later, at the first edge of `cap` after
    // it, instead of 100 ps later; for hold it is checked against the edge
    // at 0, as against the one at 0 before.
    let commands = |capture: i32| {
        format!(
            "create_clock -name cap -period {capture}\nset_output_delay 1 -clock cap [get_ports b]\nset_input_delay 1 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]"
        )
    };
    let c = convert(&commands(50)).unwrap();
    assert_eq!(
        c.inputs["a"].reference,
        InputReference::clock("v", 1.0, 1.0)
    );
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let baseline = analyze(&netlist, &convert(&commands(100)).unwrap()).unwrap();
    let result = analyze(&netlist, &c).unwrap();
    against_baseline(&baseline, &result, none, |path| match path.analysis {
        Analysis::Max => -50.0,
        Analysis::Min => 0.0,
    });
}

#[test]
fn an_output_delay_may_name_a_clock_of_another_period_than_the_launch() {
    // The output is captured by `cap`, of 70 ps, and launched by `c` on the
    // register, of 100 ps: over the common period of 700 ps the launch edge
    // at 200 is 10 ps before the capture edge at 210, the closest pair,
    // where the launch edge at 0 was 100 ps before the capture edge at 100.
    // The report puts the path on that launch edge, 200 ps later, against
    // the capture edge at 210, 110 ps later than the one at 100. For hold
    // the capture edge at 0 is checked against the launch edge at 0, as
    // before.
    let clocks = |capture: i32| {
        format!(
            "create_clock -name c -period 100 [get_ports clk1]
            create_clock -name cap -period {capture}
            set_input_transition 20 [get_ports clk1]
            set_input_transition 20 [get_ports din]
            set_input_delay 50 -clock c [get_ports din]
            set_output_delay 10 -clock cap [get_ports dout]"
        )
    };
    let one = "module top(input clk1, input din, output dout);
    DFF ff(.CK(clk1), .D(din), .Q(dout)); endmodule";
    let baseline = time_design(one, &clocks(100));
    let result = time_design(one, &clocks(70));
    fn moved_arrival(path: &chronos::sta::Path) -> f64 {
        match (path.endpoint.as_str(), path.analysis) {
            ("dout", Analysis::Max) => 200.0,
            _ => 0.0,
        }
    }
    fn moved_required(path: &chronos::sta::Path) -> f64 {
        match (path.endpoint.as_str(), path.analysis) {
            ("dout", Analysis::Max) => 110.0,
            _ => 0.0,
        }
    }
    // `ff/D` is launched and captured by `c`, and stays where it was.
    against_baseline(&baseline, &result, moved_arrival, moved_required);
}

#[test]
fn input_delay_may_use_a_clock_of_the_same_period_and_another_waveform() {
    let commands = "create_clock -name cap -period 100 -waveform {0 30} [get_ports clk]\nset_input_transition 1 [get_ports clk]\nset_input_delay 1 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]";
    let c = convert(commands).unwrap();
    assert_eq!(
        c.inputs["a"].reference,
        InputReference::clock("v", 1.0, 1.0)
    );
}

#[test]
fn a_clock_source_must_be_an_input() {
    assert_eq!(
        convert("create_clock -name c -period 10 [get_ports b]"),
        Err(Error::InvalidClockSource {
            clock: "c".into(),
            port: "b".into()
        })
    );
}

/// Two clocks on one port are two modes of it; without `-add` the later
/// replaces the earlier on the port it shares with it.
#[test]
fn clocks_share_a_port_only_with_add() {
    let both = convert(
        "set_input_transition 1 [get_ports {clk a}]\n\
         set_input_delay 0 -clock v [get_ports a]\n\
         create_clock -name a -period 10 [get_ports clk]\n\
         create_clock -name b -period 20 -add [get_ports clk]",
    )
    .unwrap();
    assert_eq!(both.clocks["a"].sources, ["clk"]);
    assert_eq!(both.clocks["b"].sources, ["clk"]);
    // Beside the virtual clock `v` every conversion here starts with.
    assert_eq!(both.clocks.len(), 3);

    let replaced = convert(
        "set_input_transition 1 [get_ports {clk a}]\n\
         set_input_delay 0 -clock v [get_ports a]\n\
         create_clock -name a -period 10 [get_ports {clk a}]\n\
         create_clock -name b -period 20 [get_ports clk]",
    )
    .unwrap();
    assert_eq!(replaced.clocks["a"].sources, ["a"]);
    assert_eq!(replaced.clocks["b"].sources, ["clk"]);

    // A clock left with no port goes, and the delays naming it with it.
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let source = "create_clock -name v -period 100\n\
        set_input_transition 1 [get_ports {clk a}]\n\
        create_clock -name a -period 10 [get_ports clk]\n\
        set_input_delay 5 -clock a [get_ports a]\n\
        set_output_delay 5 -clock a [get_ports b]\n\
        create_clock -name b -period 20 [get_ports clk]";
    let sdc = sdc::parse(source, &netlist, &library).unwrap();
    assert_eq!(sdc.clocks.len(), 2);
    for port in ["a", "b"] {
        let port = netlist
            .nets
            .iter()
            .position(|bit| bit.name == port)
            .unwrap();
        let port = sdc.port(NetId(port)).unwrap();
        assert!(port.input_delay.is_empty() && port.output_delay.is_empty());
    }
    assert_eq!(
        TimingConstraints::try_from(&sdc),
        Err(Error::MissingInputDelay { port: "a".into() })
    );
}

#[test]
fn replacing_a_clock_never_widens_an_exception() {
    let time = |exception: &str| {
        time_design(
            DESIGN,
            &format!(
                "create_clock -name a -period 100 [get_ports clk]\n\
                 create_clock -name v -period 100\n\
                 create_clock -name c -period 100\n\
                 {exception}\n\
                 create_clock -name b -period 100 [get_ports clk]\n\
                 set_input_transition 1 [get_ports {{a clk}}]\n\
                 set_input_delay 0 -clock v [get_ports a]\n\
                 set_output_delay 5 -clock v [get_ports b]"
            ),
        )
    };
    let baseline = time("");
    assert_eq!(baseline.paths.len(), 2);
    for exception in [
        "set_false_path -from [get_clocks a] -to [get_clocks v]",
        "set_false_path -from [get_clocks v] -to [get_clocks a]",
        "set_multicycle_path 3 -setup -from [get_clocks a] -to [get_clocks v]",
        "set_max_delay 10 -from [get_clocks a] -through [get_nets n]",
        "set_min_delay 10 -through [get_nets n] -to [get_clocks a]",
    ] {
        let timed = time(exception);
        assert_eq!(timed.paths, baseline.paths, "{exception}");
        assert!(timed.unmatched.is_empty(), "{exception}");
    }
    // A selector with a surviving clock must still restrict the exception.
    for (original, remaining) in [
        (
            "-from [get_clocks {a c}] -to [get_clocks v]",
            "-from [get_clocks c] -to [get_clocks v]",
        ),
        (
            "-from [get_clocks v] -to [get_clocks {a v}]",
            "-from [get_clocks v] -to [get_clocks v]",
        ),
    ] {
        let timed = time(&format!("set_false_path {original}"));
        let expected = time(&format!("set_false_path {remaining}"));
        assert_eq!(timed.paths, expected.paths, "{original}");
        assert_eq!(timed.unmatched, expected.unmatched, "{original}");
    }
}

#[test]
fn conversion_checks_clock_references_after_edits_to_the_model() {
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let mut parsed = sdc::parse(
        "create_clock -name v -period 100\nset_output_delay 0 -clock v [get_ports b]",
        &netlist,
        &library,
    )
    .unwrap();
    parsed.clocks.push(sdc::Clock::new("v", 50.0));
    assert_eq!(
        TimingConstraints::try_from(&parsed),
        Err(Error::DuplicateClock { clock: "v".into() })
    );
    parsed.clocks.clear();
    assert_eq!(
        TimingConstraints::try_from(&parsed),
        Err(Error::UnknownClock {
            port: "b".into(),
            clock: "v".into()
        })
    );
}

#[test]
fn a_bound_alone_times_only_its_analysis_and_matching_path() {
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    for (command, analysis, value) in [
        ("set_min_delay", Analysis::Min, 0.0),
        ("set_max_delay", Analysis::Max, 10.0),
    ] {
        let source = format!("{command} {value} -from [get_ports a] -to [get_ports b]");
        let parsed = sdc::parse(&source, &netlist, &library).unwrap();
        let timing = TimingConstraints::try_from(&parsed).unwrap();
        assert_eq!(timing.exceptions, parsed.exceptions);
        let result = analyze(&netlist, &timing).unwrap();
        assert!(result.unmatched.is_empty());
        assert_eq!(result.paths.len(), 1);
        let path = &result.paths[0];
        assert_eq!(path.analysis, analysis);
        assert!(path.clock.is_empty());
        assert_eq!(path.startpoint, "a");
        assert_eq!(path.endpoint, "b");
        assert_eq!(path.required, value);
    }
}

fn time_design(verilog: &str, sdc: &str) -> TimingResult {
    time_design_with(verilog, sdc, &AnalysisOptions::default())
}

fn time_design_with(verilog: &str, sdc: &str, options: &AnalysisOptions) -> TimingResult {
    analyze_design(&stdcells(), verilog, sdc, options).unwrap()
}

fn analyze_design(
    library: &Library,
    verilog: &str,
    sdc: &str,
    options: &AnalysisOptions,
) -> Result<TimingResult, StaError> {
    let design = parse_design(verilog).unwrap();
    let netlist = link(&design.modules[0], library).unwrap();
    let constraints = sdc::parse(sdc, &netlist, library).unwrap();
    analyze_with_options(
        &netlist,
        &TimingConstraints::try_from(&constraints).unwrap(),
        None,
        options,
    )
}

#[track_caller]
fn slack<'a>(
    result: &'a TimingResult,
    endpoint: &str,
    analysis: Analysis,
    expected: f64,
) -> &'a chronos::sta::Path {
    let path = result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("missing {analysis} path to {endpoint}"));
    assert!(
        (path.slack - expected).abs() < 1e-9,
        "{analysis} slack at {endpoint}: expected {expected}, got {}",
        path.slack
    );
    path
}

#[test]
fn an_ideal_clock_inverter_adds_no_latency_to_either_side_of_a_bound() {
    let verilog = include_str!("../../fixtures/reg_to_reg/reg_to_reg.v");
    // OpenSTA 3.1.0 gives the same slack with set_clock_transition 20.
    let sdc = include_str!("../../fixtures/reg_to_reg/exceptions/delay_register.sdc")
        .replace(
            "set_propagated_clock [get_clocks clk]",
            "set_clock_transition 20 [get_clocks clk]",
        )
        .replace("-waveform {0 50}", "-waveform {0 37}");
    for (buffer, inverter, launch_inverted) in [
        (
            "BUF ckbuf1 ( .A(clk),  .Z(clk1) );",
            "INV ckbuf1 ( .A(clk),  .ZN(clk1) );",
            true,
        ),
        (
            "BUF ckbuf2 ( .A(clk),  .Z(clk2) );",
            "INV ckbuf2 ( .A(clk),  .ZN(clk2) );",
            false,
        ),
    ] {
        assert!(verilog.contains(buffer));
        let commands = if launch_inverted {
            sdc.replace("-from [get_pins ff1/CK]", "-fall_from [get_clocks clk]")
        } else {
            sdc.replace("-to [get_pins ff2/D]", "-fall_to [get_clocks clk]")
        };
        let result = time_design(&verilog.replace(buffer, inverter), &commands);
        assert!(result.unmatched.is_empty());
        for (analysis, bound, expected) in [
            (Analysis::Max, 60.0, -33.445),
            (Analysis::Min, 30.0, 43.606),
        ] {
            let path = slack(&result, "ff2/D", analysis, expected);
            assert_eq!(path.capture, 0.0);
            let (points, pin, time) = if launch_inverted {
                (&path.points, "ff1/CK", 0.0)
            } else {
                (&path.capture_points, "ff2/CK", bound)
            };
            assert_eq!(points[0].transition, Transition::Fall);
            assert_eq!(points[0].arrival, time);
            let clock_pin = points.iter().find(|point| point.pin == pin).unwrap();
            assert_eq!(clock_pin.transition, Transition::Rise);
            assert_eq!(clock_pin.arrival, time);
            assert_eq!(clock_pin.slew, 20.0);
        }
    }
}

#[test]
fn opposite_clock_edges_select_the_capture_cycle_before_multicycle_shifts() {
    let verilog = include_str!("../../fixtures/reg_to_reg/reg_to_reg.v").replace(
        "BUF ckbuf2 ( .A(clk),  .Z(clk2) );",
        "INV ckbuf2 ( .A(clk),  .ZN(clk2) );",
    );
    let sdc = include_str!("../../fixtures/reg_to_reg/exceptions/delay_register.sdc")
        .split_once("set_max_delay")
        .unwrap()
        .0
        .replace(
            "set_propagated_clock [get_clocks clk]",
            "set_clock_transition 20 [get_clocks clk]",
        )
        .replace(
            "-period 100 -waveform {0 50}",
            "-period 80 -waveform {0 40}",
        );
    let selector = "-from [get_pins ff1/CK] -to [get_pins ff2/D]";
    // OpenSTA 3.1.0 with a 20 ps ideal clock transition gives these edge
    // times. The setup data delay plus the library check is 93.445 ps.
    for (extra, setup_edge, hold_launch, hold_edge, hold_slack) in [
        (String::new(), 40.0, 80.0, 40.0, 113.606),
        (
            format!("set_min_delay 30 {selector}"),
            40.0,
            0.0,
            30.0,
            43.606,
        ),
        (
            format!("set_multicycle_path -setup 2 {selector}"),
            120.0,
            80.0,
            120.0,
            33.606,
        ),
    ] {
        let result = time_design(&verilog, &format!("{sdc}\n{extra}"));
        let setup = slack(&result, "ff2/D", Analysis::Max, setup_edge - 93.445);
        assert_eq!(setup.capture, setup_edge);
        assert_eq!(setup.capture_points[0].arrival, setup_edge);
        let hold = slack(&result, "ff2/D", Analysis::Min, hold_slack);
        assert_eq!(hold.points[0].arrival, hold_launch);
        assert_eq!(hold.capture_points[0].arrival, hold_edge);
    }

    // Inverting launch as well puts both active edges at 40 ps. Setup
    // must now wait for the next falling source edge, even without bounds.
    let both = verilog.replace(
        "BUF ckbuf1 ( .A(clk),  .Z(clk1) );",
        "INV ckbuf1 ( .A(clk),  .ZN(clk1) );",
    );
    let result = time_design(&both, &sdc);
    let setup = slack(&result, "ff2/D", Analysis::Max, -13.445);
    assert_eq!(setup.points[0].arrival, 40.0);
    assert_eq!(setup.capture_points[0].arrival, 120.0);
}

const INVERTER: &str = "module top (input a, output y); INV u (.A(a), .ZN(y)); endmodule";

#[test]
fn uncertainty_on_a_cut_crossing_does_not_use_the_arrival_budget() {
    let design = "module top (input a, output y); BUF u (.A(a), .Z(y)); endmodule";
    let sdc = "create_clock -name A -period 100 -waveform {40 75}
               create_clock -name B -period 100 -waveform {0 40}
               create_clock -name C -period 100
               set_clock_groups -asynchronous -group {A B} -group C
               set_input_transition 10 [get_ports a]
               set_input_delay 1 -clock A [get_ports a]
               set_input_delay 2 -add_delay -clock B -clock_fall [get_ports a]
               set_output_delay 0 -clock A [get_ports y]";
    let options = AnalysisOptions {
        max_arrivals_per_vertex: 2,
        ..Default::default()
    };
    let baseline = time_design_with(design, sdc, &options);
    slack(&baseline, "y", Analysis::Min, 18.0);
    slack(&baseline, "y", Analysis::Max, 81.0);

    // A's rise and B's fall launch at the same phase. Their only different
    // margin is for a crossing that the clock groups cut.
    let with_margin = time_design_with(
        design,
        &format!("{sdc}\nset_clock_uncertainty -rise_from {{A B}} -to C 8"),
        &options,
    );
    assert_eq!(with_margin.paths, baseline.paths);
}

#[test]
fn rust_constraints_can_set_the_margin_for_a_waveform_edge_pair() {
    let library = stdcells();
    let design = parse_design(INVERTER).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let mut constraints = TimingConstraints::default();
    constraints
        .clocks
        .extend(["launch", "capture"].map(|name| (name.to_owned(), Clock::default())));
    let mut delay = sdc::IoDelay::both("launch".to_owned(), 0.0, 0.0);
    delay.clock_edge = sdc::Edge::Fall;
    constraints.inputs.insert(
        "a".to_owned(),
        InputConstraint {
            transition_rise: 10.0,
            transition_fall: 10.0,
            driving_cell: Default::default(),
            reference: InputReference::Clocked(vec![delay]),
        },
    );
    constraints.outputs.insert(
        "y".to_owned(),
        OutputConstraint::new("capture", 0.0, 0.0, 0.0),
    );
    let baseline = analyze(&netlist, &constraints).unwrap();

    let margin = constraints
        .interclock_uncertainty
        .entry(("launch".to_owned(), "capture".to_owned()))
        .or_default();
    margin.set(Some(sdc::Edge::Rise), None, Some(sdc::Bound::Max), 99.0);
    margin.set(
        Some(sdc::Edge::Fall),
        Some(sdc::Edge::Rise),
        Some(sdc::Bound::Max),
        21.0,
    );
    let with_margin = analyze(&netlist, &constraints).unwrap();
    assert_eq!(baseline.paths.len(), 2);
    for path in &baseline.paths {
        let margin = match path.analysis {
            Analysis::Max => 21.0,
            Analysis::Min => 0.0,
        };
        slack(&with_margin, "y", path.analysis, path.slack - margin);
    }
}

#[test]
fn input_delays_select_the_launch_clock_of_each_analysis() {
    let result = time_design(
        INVERTER,
        "create_clock -name A -period 100
         create_clock -name B -period 100
         set_input_transition 0 [get_ports a]
         set_input_delay -min 0 -clock A [get_ports a]
         set_input_delay -add_delay -max 0 -clock B [get_ports a]
         set_output_delay 0 -clock A [get_ports y]
         set_max_delay 1 -from [get_clocks B] -to [get_ports y]
         set_min_delay 30 -from [get_clocks A] -to [get_ports y]",
    );
    let max = slack(&result, "y", Analysis::Max, -19.0);
    assert_eq!(max.adjustments[0], Adjustment::MaxDelay(1.0));
    let min = slack(&result, "y", Analysis::Min, -15.0);
    assert_eq!(min.adjustments[0], Adjustment::MinDelay(30.0));
    assert!(result.unmatched.is_empty());
}

#[test]
fn equal_phase_input_delays_report_the_winning_launch_reference() {
    let result = time_design(
        "module top (input a, output y); assign y = a; endmodule",
        "create_clock -name A -period 100
         create_clock -name B -period 100
         set_clock_latency -source 10 [get_clocks A]
         set_input_transition 10 [get_ports a]
         set_input_delay 5 -clock A [get_ports a]
         set_input_delay 20 -clock B -add_delay [get_ports a]
         set_output_delay 0 -clock A [get_ports y]",
    );
    // A launches at 10 + 5 ps and B at 0 + 20 ps. The wire adds no delay.
    for (analysis, expected_slack, latency, delay) in [
        (Analysis::Min, 5.0, 10.0, 5.0),
        (Analysis::Max, 90.0, 0.0, 20.0),
    ] {
        let path = slack(&result, "y", analysis, expected_slack);
        let launch = path.launch_reference.unwrap();
        assert_eq!(
            (launch.edge, launch.latency, launch.input_delay),
            (0.0, latency, delay)
        );
        assert_eq!(
            path.arrival,
            launch.edge + launch.latency + launch.input_delay
        );
    }
}

#[test]
fn a_transition_only_start_uses_its_slew_only_on_bounded_paths() {
    let result = time_design(
        INVERTER,
        "create_clock -name v -period 100
         set_output_delay 5 -clock v [get_ports y]
         set_input_transition 10 [get_ports a]
         set_max_delay 1 -from [get_ports a] -to [get_ports y]",
    );
    let max = slack(&result, "y", Analysis::Max, -28.0);
    assert_eq!(max.points[0].slew, 10.0);
    assert_eq!(result.paths.len(), 1);
    assert!(result.unmatched.is_empty());
}

#[test]
fn delay_bounds_match_only_checked_edges_in_their_analysis() {
    let result = time_design(
        include_str!("../../fixtures/async_reset/async_reset.v"),
        &format!(
            "{}
             set_max_delay 1 -fall_to [get_pins ff1/RN]
             set_min_delay 1 -rise_to [get_pins ff1/RN]
             set_max_delay 2 -rise_to [get_pins ff1/RN]
             set_max_delay 3 -rise_to [get_pins ff1/RN]",
            include_str!("../../fixtures/async_reset/async_reset.sdc"),
        ),
    );
    // RN has rising recovery and falling removal. The superseded 2 ps
    // recovery bound still matches the checked rising edge.
    assert_eq!(
        result
            .unmatched
            .iter()
            .map(|e| e.command.as_str())
            .collect::<Vec<_>>(),
        [
            "set_max_delay -fall_to [get_pins ff1/RN] 1",
            "set_min_delay -rise_to [get_pins ff1/RN] 1"
        ],
    );
    let recovery = result
        .paths
        .iter()
        .find(|p| p.endpoint == "ff1/RN" && p.analysis == Analysis::Max)
        .unwrap();
    assert_eq!(recovery.adjustments[0], Adjustment::MaxDelay(3.0));
}

#[test]
fn an_unrelated_clock_does_not_change_a_port_to_port_bound() {
    let verilog = "module top (input a, input ck, output y);
        INV u (.A(a), .ZN(y));
        endmodule";
    let bound = "set_max_delay 1 -from [get_ports a] -to [get_ports y]";
    for clock in [
        "",
        "create_clock -name unrelated -period 100",
        "create_clock -name unrelated -period 100 [get_ports ck]\n
         set_input_transition 10 [get_ports ck]",
    ] {
        let result = time_design(verilog, &format!("{clock}\n{bound}"));
        let path = slack(&result, "y", Analysis::Max, -19.0);
        assert_eq!(result.paths.len(), 1);
        assert!(path.clock.is_empty());
        assert!(result.unmatched.is_empty());
    }
}

#[test]
fn a_default_input_start_requires_a_bound_even_at_a_clocked_output() {
    let result = time_design(
        "module top (input a, output y);
         INV u (.A(a), .ZN(y));
         endmodule",
        "create_clock -name v -period 100
         set_output_delay 5 -clock v [get_ports y]
         set_max_delay 30 -from [get_ports a] -to [get_ports y]",
    );
    slack(&result, "y", Analysis::Max, 5.0);
    assert_eq!(result.paths.len(), 1);
    assert!(result.unmatched.is_empty());
}

const RECONVERGENT_CLOCKS: &str = "module top (input clka, input clkb, input s, input d, output q);
    wire buffered, ck;
    BUF clkbuf (.A(clka), .Z(buffered));
    MUX2 mux (.A(buffered), .B(clkb), .S(s), .Z(ck));
    DFF f (.CK(ck), .D(d), .Q(q));
    endmodule";

const CLOCK_A: &str = "create_clock -name A -period 100 [get_ports clka]
    set_propagated_clock [get_clocks A]
    set_input_transition 10 [get_ports {clka clkb d}]
    set_input_delay 50 -clock A [get_ports d]";

#[test]
fn a_capture_clock_bound_can_make_the_later_clock_more_critical() {
    let sdc = format!(
        "{CLOCK_A}
        create_clock -name B -period 100 [get_ports clkb]
        set_propagated_clock [get_clocks B]
        set_max_delay 1 -from [get_ports d] -to [get_clocks A]"
    );
    let result = time_design(RECONVERGENT_CLOCKS, &sdc);
    // OpenSTA 3.1.0 also reports the ordinary setup to B at +61.55 ps.
    // The worst check to this endpoint is the bound on A.
    let setup = slack(&result, "f/D", Analysis::Max, -18.35);
    assert_eq!(setup.clock, "A");
    assert_eq!(setup.capture_points[0].pin, "clka");
    assert_eq!(setup.adjustments[0], Adjustment::MaxDelay(1.0));
    let hold = slack(&result, "f/D", Analysis::Min, 4.85);
    assert_eq!(hold.clock, "A");
    assert!(result.unmatched.is_empty());

    let result = time_design(
        RECONVERGENT_CLOCKS,
        &format!("{sdc}\nset_min_delay 40 -from [get_ports d] -to [get_clocks B]"),
    );
    let hold = slack(&result, "f/D", Analysis::Min, -16.05);
    assert_eq!(hold.clock, "B");
    assert_eq!(hold.capture_points[0].pin, "clkb");
    assert_eq!(hold.adjustments[0], Adjustment::MinDelay(40.0));
    assert!(result.unmatched.is_empty());
}

#[test]
fn a_data_arrival_cannot_hide_a_clock_at_a_capture_pin() {
    let result = time_design(
        RECONVERGENT_CLOCKS,
        &format!(
            "{CLOCK_A}
            set_input_delay 0 -clock A [get_ports clkb]
            set_false_path -from [get_ports clkb] -to [get_ports q]"
        ),
    );
    for (analysis, expected) in [(Analysis::Max, 80.65), (Analysis::Min, 4.85)] {
        let path = slack(&result, "f/D", analysis, expected);
        assert_eq!(path.clock, "A");
        assert_eq!(path.capture_points[0].pin, "clka");
    }
}

const NAND: &str = "module top (input a, input b, output y);
    NAND2 u (.A(a), .B(b), .ZN(y));
    endmodule";

#[test]
fn a_later_unqualified_bound_preserves_an_edge_qualified_bound() {
    let result = time_design(
        NAND,
        "set_max_delay 1 -rise_to [get_ports y]
         set_max_delay 100 -to [get_ports y]",
    );
    let path = slack(&result, "y", Analysis::Max, -11.0);
    assert_eq!(path.points.last().unwrap().transition, Transition::Rise);
    assert_eq!(path.adjustments[0], Adjustment::MaxDelay(1.0));
}

#[test]
fn a_later_bound_replaces_one_with_reordered_collection_members() {
    let result = time_design(
        NAND,
        "set_max_delay 1 -from [get_ports {a b}] -to [get_ports y]
         set_max_delay 100 -from [get_ports {b a}] -to [get_ports y]",
    );
    let path = slack(&result, "y", Analysis::Max, 88.0);
    assert_eq!(path.adjustments[0], Adjustment::MaxDelay(100.0));
}

#[test]
fn delay_bounds_with_reordered_through_stages_are_distinct() {
    let result = time_design(
        "module top (input a, output y);
         wire n;
         BUF u1 (.A(a), .Z(n));
         BUF u2 (.A(n), .Z(y));
         endmodule",
        "set_max_delay 1 -through [get_cells {u1 u2}] -through [get_pins u2/A]
         set_max_delay 100 -through [get_pins u2/A] -through [get_cells {u2 u1}]",
    );
    assert!(result.unmatched.is_empty());
    slack(&result, "y", Analysis::Max, -31.5);
}

#[test]
fn false_paths_and_multicycle_paths_are_carried_into_the_analysis() {
    let base = "set_input_delay 0 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]\nset_output_delay 5 -clock v [get_ports b]";
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let timing = |commands: &str| -> TimingResult {
        let constraints = convert(&format!("{base}\n{commands}")).unwrap();
        analyze(&netlist, &constraints).unwrap()
    };

    let false_path =
        timing("set_false_path -from [get_ports a] -through [get_nets n] -to [get_ports b]");
    assert!(false_path.unmatched.is_empty());
    assert!(false_path.paths.is_empty(), "the only paths to b are false");

    // A multicycle of 2 captures b two periods after the launch edge, and
    // moves the hold check one period after it.
    for command in [
        "set_multicycle_path 2 -from [get_ports a] -to [get_ports b]",
        "set_multicycle_path -setup 2 -from [get_ports a] -to [get_ports b]",
    ] {
        let timing = timing(command);
        assert!(timing.unmatched.is_empty(), "{command}");
        assert_eq!(timing.paths.len(), 2, "{command}");
        let max = timing
            .paths
            .iter()
            .find(|p| p.analysis == Analysis::Max)
            .unwrap();
        let min = timing
            .paths
            .iter()
            .find(|p| p.analysis == Analysis::Min)
            .unwrap();
        assert_eq!(max.required, 195.0, "{command}");
        assert_eq!(min.required, 95.0, "{command}");
    }
}

#[test]
fn an_input_port_keeps_the_clock_its_arrival_counts_from() {
    let c =
        convert("set_input_delay 0 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]")
            .unwrap();
    assert_eq!(
        c.inputs["a"].reference,
        InputReference::clock("v", 0.0, 0.0)
    );
    // The source port of a clock is launched by no clock of a delay.
    let c = convert(
        "create_clock -name real -period 100 [get_ports clk]\nset_input_transition 1 [get_ports clk]",
    )
    .unwrap();
    assert_eq!(
        c.inputs["clk"].reference,
        InputReference::Unclocked { min: 0.0, max: 0.0 }
    );
}

#[test]
fn equivalent_units_give_identical_paths() -> Result<(), Box<dyn std::error::Error>> {
    // Two inverters with a load-dependent arc. The library tables and pin
    // capacitance as well as the SDC numbers are written in each unit system.
    let run = |time, cap, scale: f64| -> Result<_, Box<dyn std::error::Error>> {
        let [two, ten, twenty, hundred] = [2.0, 10.0, 20.0, 100.0].map(|v| v / scale);
        let src = format!(
            r#"library (u) {{
            time_unit : "{time}"; capacitive_load_unit (1, {cap});
            voltage_unit : "1V"; current_unit : "1mA";
            pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
            lu_table_template (load) {{
                variable_1 : total_output_net_capacitance; index_1 ("0, {ten}");
            }}
            cell (INV) {{
                pin (A) {{ direction : input; capacitance : {two}; }}
                pin (ZN) {{ direction : output; timing () {{
                    related_pin : "A"; timing_sense : negative_unate;
                    cell_rise (load) {{ values ("{ten}, {twenty}"); }}
                    cell_fall (load) {{ values ("{ten}, {twenty}"); }}
                    rise_transition (load) {{ values ("{ten}, {twenty}"); }}
                    fall_transition (load) {{ values ("{ten}, {twenty}"); }}
                }} }}
            }}
        }}"#
        );
        let lib = Library::from_ast(&parse_library(&src)?)?;
        let design = parse_design(DESIGN)?;
        let netlist = link(&design.modules[0], &lib)?;
        let source = format!(
            "create_clock -name v -period {hundred}
            set_input_transition {two} [get_ports a]
            set_input_delay {ten} -clock v [get_ports a]
            set_output_delay {twenty} -clock v [get_ports b]
            set_load {two} [get_nets n]
            set_load -pin_load {ten} [get_ports b]"
        );
        let timing = TimingConstraints::try_from(&sdc::parse(&source, &netlist, &lib)?)?;
        Ok(analyze(&netlist, &timing)?)
    };
    let ps = run("1ps", "ff", 1.0)?;
    assert_eq!(ps.paths.len(), 2);
    // The 4 fF and 10 fF loads give arc delays of 14 ps and 20 ps.
    assert_eq!(ps.paths[1].arrival, 44.0);
    assert_eq!(run("1ns", "pf", 1000.0)?, ps);
    Ok(())
}

const FLOP_TO_PORT: &str = "module top (input ck, input d, output q);
    DFF ff (.CK(ck), .D(d), .Q(q));
    endmodule";

#[test]
fn a_port_selector_does_not_match_the_pins_on_its_net() {
    let base = "create_clock -name clk -period 20 [get_ports ck]
        set_input_transition 0 [get_ports ck]
        set_output_delay 0 -clock clk [get_ports q]";
    for (selector, expected) in [
        ("-from [get_ports ck] -to [get_ports q]", -5.0),
        ("-from [get_pins ff/CK] -to [get_ports q]", 75.0),
    ] {
        let result = time_design(
            FLOP_TO_PORT,
            &format!("{base}\nset_max_delay 100 {selector}"),
        );
        slack(&result, "q", Analysis::Max, expected);
    }

    let two = "module top (input ck, input d, output q, output r);
        DFF ff (.CK(ck), .D(d), .Q(q));
        DFF next (.CK(ck), .D(q), .Q(r));
        endmodule";
    for selector in ["-to [get_ports q]", "-through [get_ports q]"] {
        let result = time_design(two, &format!("{base}\nset_max_delay 100 {selector}"));
        slack(&result, "next/D", Analysis::Max, -16.95);
    }
}

#[test]
fn a_clock_port_launches_bounded_data_with_the_arc_delays() {
    let verilog = "module top (input a, output y); INV u (.A(a), .ZN(y)); endmodule";
    for propagated in ["", "set_propagated_clock [get_clocks clk]"] {
        for selector in [
            "-to [get_ports y]",
            "-from [get_ports a] -to [get_ports y]",
            "-from [get_clocks clk] -to [get_ports y]",
            "-through [get_pins u/A] -to [get_ports y]",
        ] {
            let result = time_design(
                verilog,
                &format!(
                    "create_clock -name clk -period 100 [get_ports a]
                     set_input_transition 10 [get_ports a]
                     {propagated}
                     set_max_delay 1 {selector}"
                ),
            );
            let path = slack(&result, "y", Analysis::Max, -23.0);
            assert_eq!(path.adjustments[0], Adjustment::MaxDelay(1.0));
            assert!(result.unmatched.is_empty());
        }
    }
}

#[test]
fn a_later_bound_replaces_only_the_members_it_shares() {
    let verilog = "module top (input a, input b, output y, output z);
        INV u (.A(a), .ZN(y));
        INV v (.A(b), .ZN(z));
        endmodule";
    for selector in ["-from", "-to"] {
        let (both, one) = if selector == "-from" {
            ("[get_ports {a b}]", "[get_ports a]")
        } else {
            ("[get_ports {y z}]", "[get_ports y]")
        };
        let result = time_design(
            verilog,
            &format!(
                "set_input_transition 10 [get_ports {{a b}}]
                 set_max_delay 1 {selector} {both}
                 set_max_delay 100 {selector} {one}"
            ),
        );
        slack(&result, "y", Analysis::Max, 76.0);
        slack(&result, "z", Analysis::Max, -23.0);
        assert!(result.unmatched.is_empty(), "{:?}", result.unmatched);
    }
}

#[test]
fn a_clockless_register_starts_at_an_undriven_clock_pin() {
    let result = time_design(
        "module top (input d, output q); wire c;
         DFF ff (.CK(c), .D(d), .Q(q));
         endmodule",
        "set_max_delay 1 -from [get_pins ff/CK] -to [get_ports q]",
    );
    let path = slack(&result, "q", Analysis::Max, -24.0);
    assert_eq!(path.points[0].pin, "ff/CK");
    assert!(result.unmatched.is_empty());
}

#[test]
fn a_constant_clock_pin_launches_no_bounded_path() {
    for verilog in [
        "module top (input d, output q);
         DFF ff (.CK(1'b0), .D(d), .Q(q));
         endmodule",
        "module top (input d, output q); wire c; assign c = 1'b0;
         DFF ff (.CK(c), .D(d), .Q(q));
         endmodule",
    ] {
        let result = time_design(
            verilog,
            "set_max_delay 1 -from [get_pins ff/CK] -to [get_ports q]",
        );
        assert!(result.slacks.is_empty(), "{:?}", result.slacks);
    }
}

#[test]
fn a_net_selector_matches_its_wire_under_every_name() {
    let verilog = "module top (input a, output y);
        wire n, middle, sink;
        INV u (.A(a), .ZN(n));
        assign middle = n;
        assign sink = middle;
        INV v (.A(sink), .ZN(y));
        endmodule";
    for name in ["n", "middle", "sink"] {
        let result = time_design(
            verilog,
            &format!(
                "create_clock -name clk -period 100
                set_input_delay 0 -clock clk [get_ports a]
                set_input_transition 0 [get_ports a]
                set_output_delay 0 -clock clk [get_ports y]
                set_false_path -through [get_nets {name}]"
            ),
        );
        assert!(result.slacks.is_empty(), "{name}: {:?}", result.slacks);
        assert!(result.unmatched.is_empty(), "{name}");
    }
    // A port that ends a path stays its own endpoint.
    let result = time_design(
        "module top (input a, output y, output z); assign y = a, z = a; endmodule",
        "create_clock -name clk -period 100
        set_input_delay 0 -clock clk [get_ports a]
        set_input_transition 0 [get_ports a]
        set_output_delay 0 -clock clk [get_ports y]
        set_output_delay 0 -clock clk [get_ports z]
        set_false_path -to [get_ports y]",
    );
    assert_eq!(endpoints(&result), ["z"]);
}

#[test]
fn replacing_one_pair_leaves_the_other_pairs_of_two_collections() {
    let verilog = "module top (input a, input b, output y, output z);
        NAND2 u (.A(a), .B(b), .ZN(y));
        NAND2 v (.A(a), .B(b), .ZN(z));
        endmodule";
    let result = time_design(
        verilog,
        "set_input_transition 10 [get_ports {a b}]
         set_max_delay 100 -from [get_ports {a b}] -to [get_ports {y z}]
         set_max_delay 1 -from [get_ports a] -to [get_ports y]",
    );
    for (endpoint, bound) in [("y", 1.0), ("z", 100.0)] {
        let path = result
            .paths
            .iter()
            .find(|path| path.endpoint == endpoint && path.analysis == Analysis::Max)
            .unwrap();
        assert_eq!(path.adjustments[0], Adjustment::MaxDelay(bound));
    }
    assert!(result.unmatched.is_empty());
}

/// The constraints of `reg_to_reg` with an ideal clock, and the commands
/// that follow: the fixture's own, without `set_propagated_clock`.
fn reg_to_reg(commands: &str) -> TimingResult {
    let sdc = include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc")
        .replace("set_propagated_clock [get_clocks clk]\n", "")
        .replace("# reg_to_reg.sdc", "# reg_to_reg.sdc, ideal clock");
    let sdc = format!("{sdc}\nset_clock_transition 20 [get_clocks clk]\n{commands}\n");
    time_design(include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"), &sdc)
}

/// The constraints of `async_reset`, propagated, and the commands that
/// follow.
fn async_reset(commands: &str) -> TimingResult {
    let sdc = include_str!("../../fixtures/async_reset/async_reset.sdc");
    let sdc = format!("{sdc}\n{commands}\n");
    time_design(
        include_str!("../../fixtures/async_reset/async_reset.v"),
        &sdc,
    )
}

/// `baseline` and `constrained` agree on every path but by `moved`: each
/// path keeps its pins, its clock and its analysis, its arrival moves by
/// `arrival` and its required time by `required`, so that its slack moves by
/// `required - arrival` under `Max` and by `arrival - required` under `Min`.
#[track_caller]
fn against_baseline(
    baseline: &TimingResult,
    constrained: &TimingResult,
    arrival: fn(&chronos::sta::Path) -> f64,
    required: fn(&chronos::sta::Path) -> f64,
) {
    assert_eq!(constrained.paths.len(), baseline.paths.len());
    for (before, after) in baseline.paths.iter().zip(&constrained.paths) {
        assert_eq!(
            (
                after.endpoint.as_str(),
                after.analysis,
                &after.clock,
                &after.startpoint
            ),
            (
                before.endpoint.as_str(),
                before.analysis,
                &before.clock,
                &before.startpoint
            )
        );
        let pins = |path: &chronos::sta::Path| {
            path.points
                .iter()
                .chain(&path.capture_points)
                .map(|point| (point.pin.clone(), point.transition))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            pins(after),
            pins(before),
            "{} {}",
            after.endpoint,
            after.analysis
        );
        let (moved_arrival, moved_required) = (arrival(after), required(after));
        assert!(
            (after.arrival - before.arrival - moved_arrival).abs() < 1e-9,
            "{} {}: arrival moved {} but {moved_arrival} was expected",
            after.endpoint,
            after.analysis,
            after.arrival - before.arrival
        );
        assert!(
            (after.required - before.required - moved_required).abs() < 1e-9,
            "{} {}: required time moved {} but {moved_required} was expected",
            after.endpoint,
            after.analysis,
            after.required - before.required
        );
        let slack = match after.analysis {
            Analysis::Min => moved_arrival - moved_required,
            Analysis::Max => moved_required - moved_arrival,
        };
        assert!(
            (after.slack - before.slack - slack).abs() < 1e-9,
            "{} {}: slack moved {} but {slack} was expected",
            after.endpoint,
            after.analysis,
            after.slack - before.slack
        );
    }
}

fn none(_: &chronos::sta::Path) -> f64 {
    0.0
}

#[test]
fn a_setup_uncertainty_lowers_the_required_time_of_the_late_checks_alone() {
    let baseline = reg_to_reg("");
    let constrained = reg_to_reg("set_clock_uncertainty -setup 5 [get_clocks clk]");
    against_baseline(&baseline, &constrained, none, |path| match path.analysis {
        Analysis::Max => -5.0,
        Analysis::Min => 0.0,
    });
    for path in constrained
        .paths
        .iter()
        .filter(|path| path.analysis == Analysis::Max)
    {
        assert_eq!(
            path.adjustments[0],
            Adjustment::SetupUncertainty(5.0),
            "{}",
            path.endpoint
        );
        assert_eq!(path.adjustments[0].signed(), -5.0);
        assert_eq!(path.adjustments.len(), 2);
    }
    for path in constrained
        .paths
        .iter()
        .filter(|path| path.analysis == Analysis::Min)
    {
        assert_eq!(path.adjustments.len(), 1, "{}", path.endpoint);
    }
    // Every check still meets, so the negative slack totals stay at zero.
    assert_eq!(
        constrained.worst_negative_slack(),
        baseline.worst_negative_slack()
    );
    // The slack at each pin moves with its analysis: the latest path through
    // a pin loses 5 ps under Max and keeps its slack under Min.
    for (before, after) in baseline.slacks.iter().zip(&constrained.slacks) {
        let moved = if after.analysis == Analysis::Max {
            -5.0
        } else {
            0.0
        };
        assert!(
            (after.slack - before.slack - moved).abs() < 1e-9,
            "{} {}: slack moved {} but {moved} was expected",
            after.pin,
            after.analysis,
            after.slack - before.slack
        );
    }
}

#[test]
fn a_hold_uncertainty_raises_the_required_time_of_the_early_checks_alone() {
    let baseline = reg_to_reg("");
    let constrained = reg_to_reg("set_clock_uncertainty -hold 7 [get_clocks clk]");
    against_baseline(&baseline, &constrained, none, |path| match path.analysis {
        Analysis::Min => 7.0,
        Analysis::Max => 0.0,
    });
    for path in constrained
        .paths
        .iter()
        .filter(|path| path.analysis == Analysis::Min)
    {
        assert_eq!(
            path.adjustments[0],
            Adjustment::HoldUncertainty(7.0),
            "{}",
            path.endpoint
        );
        assert_eq!(path.adjustments[0].signed(), 7.0);
    }
    // A command naming neither check is both.
    let both = reg_to_reg("set_clock_uncertainty 2 [get_clocks clk]");
    against_baseline(&baseline, &both, none, |path| match path.analysis {
        Analysis::Min => 2.0,
        Analysis::Max => -2.0,
    });
    // A later command replaces the earlier one on the check it names.
    let later = reg_to_reg(
        "set_clock_uncertainty 2 [get_clocks clk]\nset_clock_uncertainty -hold 9 [get_clocks clk]",
    );
    against_baseline(&baseline, &later, none, |path| match path.analysis {
        Analysis::Min => 9.0,
        Analysis::Max => -2.0,
    });
}

#[test]
fn recovery_pays_the_setup_uncertainty_and_removal_the_hold_uncertainty() {
    let baseline = async_reset("");
    let setup = async_reset("set_clock_uncertainty -setup 5 [get_clocks clk]");
    against_baseline(&baseline, &setup, none, |path| match path.analysis {
        Analysis::Max => -5.0,
        Analysis::Min => 0.0,
    });
    let recovery = slack(&setup, "ff1/RN", Analysis::Max, -2.7125 - 5.0);
    assert_eq!(recovery.adjustments[0], Adjustment::SetupUncertainty(5.0));
    let hold = async_reset("set_clock_uncertainty -hold 7 [get_clocks clk]");
    against_baseline(&baseline, &hold, none, |path| match path.analysis {
        Analysis::Min => 7.0,
        Analysis::Max => 0.0,
    });
    let removal = slack(&hold, "ff1/RN", Analysis::Min, -1.7125 - 7.0);
    assert_eq!(removal.adjustments[0], Adjustment::HoldUncertainty(7.0));
    slack(&hold, "dout", Analysis::Min, 76.775 - 7.0);
}

#[test]
fn recovery_and_removal_inherit_only_the_omitted_port_margin() {
    let baseline = async_reset("");
    let clock = "set_clock_uncertainty 5 [get_clocks clk]";
    let setup = async_reset(&format!(
        "{clock}\nset_clock_uncertainty -setup 9 [get_ports clk]"
    ));
    against_baseline(&baseline, &setup, none, |path| match path.analysis {
        Analysis::Max if path.endpoint == "dout" => -5.0,
        Analysis::Max => -9.0,
        Analysis::Min => 5.0,
    });
    slack(&setup, "ff1/RN", Analysis::Min, -1.7125 - 5.0);

    // An explicit zero wins even when the clock command comes last.
    let hold = async_reset(&format!(
        "set_clock_uncertainty -hold 0 [get_ports clk]\n{clock}"
    ));
    against_baseline(&baseline, &hold, none, |path| match path.analysis {
        Analysis::Max => -5.0,
        Analysis::Min if path.endpoint == "dout" => 5.0,
        Analysis::Min => 0.0,
    });
    slack(&hold, "ff1/RN", Analysis::Max, -2.7125 - 5.0);
    slack(&hold, "ff1/RN", Analysis::Min, -1.7125);
}

const TWO_CLOCKS: &str = "module top(input clk1, input clk2, input din, output dout);
    wire q; DFF ff1(.CK(clk1), .D(din), .Q(q)); DFF ff2(.CK(clk2), .D(q), .Q(dout)); endmodule";

#[test]
fn captures_follow_their_source_port_when_one_clock_has_two_sources() {
    let constraints = "create_clock -name clk -period 100 [get_ports {clk1 clk2}]
        set_input_transition 20 [all_inputs]
        set_input_delay 50 -clock clk [get_ports din]
        set_output_delay 10 -clock clk [get_ports dout]";
    let baseline = time_design(TWO_CLOCKS, constraints);
    let setup = "set_clock_uncertainty -setup 13 [get_ports clk1]";
    let hold = "set_clock_uncertainty -hold 7 [get_ports clk2]";
    for commands in [format!("{setup}\n{hold}"), format!("{hold}\n{setup}")] {
        let result = time_design(TWO_CLOCKS, &format!("{constraints}\n{commands}"));
        against_baseline(&baseline, &result, none, |path| {
            match (path.endpoint.as_str(), path.analysis) {
                ("ff1/D", Analysis::Max) => -13.0,
                ("ff2/D", Analysis::Min) => 7.0,
                _ => 0.0,
            }
        });
    }
}

#[test]
fn a_check_between_registers_of_two_periods_pairs_the_closest_edges() {
    let clocks = |capture: i32| {
        format!(
            "create_clock -name c1 -period 100 [get_ports clk1]
            create_clock -name c2 -period {capture} [get_ports clk2]
            set_input_transition 20 [get_ports clk1]
            set_input_transition 20 [get_ports clk2]
            set_input_transition 20 [get_ports din]
            set_input_delay 50 -clock c1 [get_ports din]
            set_output_delay 10 -clock c1 [get_ports dout]"
        )
    };
    let baseline = time_design(TWO_CLOCKS, &clocks(100));
    let result = time_design(TWO_CLOCKS, &clocks(50));
    // ff2/D is launched by c1 at 0 and captured by c2, now of 50 ps: the
    // first capture edge after the launch is at 50, not at 100, and the
    // hold pair, the launch at 0 against the capture at 0, is the same.
    // dout is launched by c2 and captured by c1: the closest launch edge is
    // the one at 50, 50 ps before the capture edge at 100, where the launch
    // at 0 was 100 ps before it, and the report puts the path on it. ff1/D
    // is launched and captured by c1.
    against_baseline(
        &baseline,
        &result,
        |path| match (path.endpoint.as_str(), path.analysis) {
            ("dout", Analysis::Max) => 50.0,
            _ => 0.0,
        },
        |path| match (path.endpoint.as_str(), path.analysis) {
            ("ff2/D", Analysis::Max) => -50.0,
            _ => 0.0,
        },
    );
}

#[test]
fn derated_paths_between_two_periods_keep_the_paired_clock_edges() {
    let design = include_str!("../../fixtures/reg_to_reg/reg_to_reg.v")
        .replace("clk, din", "clk, capture, din")
        .replace("ckbuf2 ( .A(clk)", "ckbuf2 ( .A(capture)");
    let sdc = include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc").replace(
        "-period 100 -waveform {0 50}",
        "-period 60 -waveform {0 30}",
    );
    let timing = time_design(
        &design,
        &format!(
            "{sdc}
            create_clock -name capture -period 100 -waveform {{25 75}} [get_ports capture]
            set_propagated_clock [get_clocks capture]
            set_input_transition 20 [get_ports capture]
            set_timing_derate -early -clock -cell_delay 0.9
            set_timing_derate -late -clock -cell_delay 1.1
            set_timing_derate -early -data -cell_delay 0.8
            set_timing_derate -late -data -cell_delay 1.2"
        ),
    );

    // Over the 300 ps common period, the closest setup pair is 120 to 125 ps
    // and the closest hold pair is 225 ps capture to 240 ps launch. The cell
    // delays scale on each side of the check and the paired edges stay put.
    let setup = slack(&timing, "ff2/D", Analysis::Max, -104.2855);
    let hold = slack(&timing, "ff2/D", Analysis::Min, 63.561);
    for (path, launch, capture, clock, data, capture_clock) in [
        (setup, 120.0, 125.0, 1.1, 1.2, 0.9),
        (hold, 240.0, 225.0, 0.9, 0.8, 1.1),
    ] {
        assert_eq!(path.launch_reference.unwrap().edge, launch);
        assert_eq!(path.capture_reference.unwrap().edge, capture);
        let factors: Vec<_> = path
            .points
            .iter()
            .chain(&path.capture_points)
            .filter_map(|point| point.derate.map(|factor| (point.pin.as_str(), factor)))
            .collect();
        assert_eq!(
            factors,
            [
                ("ckbuf1/Z", clock),
                ("ff1/Q", data),
                ("u1/ZN", data),
                ("ubuf/Z", data),
                ("ckbuf2/Z", capture_clock),
            ]
        );
    }
}

#[test]
fn a_zero_port_margin_overrides_the_clock_on_register_checks() {
    let result = propagated(
        "set_clock_uncertainty 5 [get_clocks clk]\nset_clock_uncertainty 0 [get_ports clk]",
    );
    against_baseline(&propagated(""), &result, none, |path| {
        match (path.endpoint.as_str(), path.analysis) {
            ("dout", Analysis::Min) => 5.0,
            ("dout", Analysis::Max) => -5.0,
            _ => 0.0,
        }
    });
    slack(&result, "ff2/D", Analysis::Max, 11.6325);
}

#[test]
fn an_uncertainty_on_a_port_reaches_the_checks_its_clock_captures_alone() {
    let sdc = "create_clock -name c1 -period 100 [get_ports clk1]
        create_clock -name c2 -period 100 [get_ports clk2]
        set_clock_transition 20 [get_clocks {c1 c2}]
        set_input_transition 20 [get_ports clk1]
        set_input_transition 20 [get_ports clk2]
        set_input_transition 20 [get_ports din]
        set_input_delay 50 -clock c1 [get_ports din]
        set_output_delay 10 -clock c2 [get_ports dout]
        set_output_delay -min 20 -clock c2 [get_ports dout]";
    let baseline = time_design(TWO_CLOCKS, sdc);
    let port = time_design(
        TWO_CLOCKS,
        &format!(
            "{sdc}\nset_clock_uncertainty -setup 5 [get_ports clk1]\nset_clock_uncertainty -hold 7 [get_ports clk2]"
        ),
    );
    // The setup check of ff1/D is captured by c1, the clock of port clk1,
    // and pays its 5 ps; the hold check of ff2/D is captured by c2 and pays
    // its 7 ps. The other two checks, captured by the other clock, and both
    // analyses of dout, which reference c2 without a port uncertainty of its
    // own reaching them, are the controls.
    against_baseline(&baseline, &port, none, |path| {
        match (path.endpoint.as_str(), path.analysis) {
            ("ff1/D", Analysis::Max) => -5.0,
            ("ff2/D", Analysis::Min) => 7.0,
            _ => 0.0,
        }
    });
    assert_eq!(
        slack(&port, "ff1/D", Analysis::Max, 37.0 - 5.0).adjustments[0],
        Adjustment::SetupUncertainty(5.0)
    );
    assert_eq!(
        slack(&port, "ff2/D", Analysis::Min, 25.7 - 7.0).adjustments[0],
        Adjustment::HoldUncertainty(7.0)
    );
    slack(&port, "ff1/D", Analysis::Min, 45.0);
    slack(&port, "ff2/D", Analysis::Max, 56.05);

    // The port overrides setup alone. Hold still comes from the clock,
    // as do both margins for the output delay.
    let both = time_design(
        TWO_CLOCKS,
        &format!(
            "{sdc}\nset_clock_uncertainty -setup 5 [get_clocks c2]\nset_clock_uncertainty -hold 7 [get_clocks c2]\nset_clock_uncertainty -setup 9 [get_ports clk2]"
        ),
    );
    against_baseline(&baseline, &both, none, |path| {
        match (path.endpoint.as_str(), path.analysis) {
            ("ff2/D", Analysis::Max) => -9.0,
            ("ff2/D", Analysis::Min) => 7.0,
            ("dout", Analysis::Max) => -5.0,
            ("dout", Analysis::Min) => 7.0,
            _ => 0.0,
        }
    });
    assert_eq!(
        slack(&both, "ff2/D", Analysis::Max, 56.05 - 9.0).adjustments[0],
        Adjustment::SetupUncertainty(9.0)
    );
    assert_eq!(
        slack(&both, "ff2/D", Analysis::Min, 25.7 - 7.0).adjustments[0],
        Adjustment::HoldUncertainty(7.0)
    );
    slack(&both, "dout", Analysis::Max, 59.0 - 5.0);
    slack(&both, "dout", Analysis::Min, 48.0 - 7.0);
}

/// The constraints of `reg_to_reg`, propagated, and the commands that follow.
fn propagated(commands: &str) -> TimingResult {
    propagated_with(commands, &AnalysisOptions::default())
}

/// [`propagated`] under `options`.
fn propagated_with(commands: &str, options: &AnalysisOptions) -> TimingResult {
    let sdc = include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc");
    time_design_with(
        include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
        &format!("{sdc}\n{commands}\n"),
        options,
    )
}

#[track_caller]
fn near_pair(found: [f64; 2], expected: [f64; 2]) {
    for (found, expected) in found.iter().zip(expected) {
        assert!((found - expected).abs() < 1e-9, "{found} is not {expected}");
    }
}

#[track_caller]
fn near_triple(found: [f64; 3], expected: [f64; 3]) {
    for (found, expected) in found.iter().zip(expected) {
        assert!((found - expected).abs() < 1e-9, "{found} is not {expected}");
    }
}

#[track_caller]
fn at_pin(path: &chronos::sta::Path, capture: bool, pin: &str) -> f64 {
    let points = if capture {
        &path.capture_points
    } else {
        &path.points
    };
    points
        .iter()
        .find(|point| point.pin == pin)
        .unwrap_or_else(|| panic!("no pin {pin} on the path to {}", path.endpoint))
        .arrival
}

#[test]
fn a_source_latency_moves_every_reference_of_the_clock_by_the_same_amount() {
    let baseline = propagated("");
    let latency = propagated("set_clock_latency -source 8 [get_clocks clk]");
    against_baseline(&baseline, &latency, |_| 8.0, |_| 8.0);
    // The launch network starts at the source port 8 ps late, and the
    // capture network as well; the input delay and the output delay count
    // from the clock as it reaches them.
    let to_d = slack(&latency, "ff2/D", Analysis::Max, 11.6325);
    near_pair(
        [at_pin(to_d, false, "clk"), at_pin(to_d, false, "ff1/CK")],
        [8.0, 30.7],
    );
    near_pair(
        [at_pin(to_d, true, "clk"), at_pin(to_d, true, "ff2/CK")],
        [108.0, 134.3],
    );
    let input = slack(&latency, "ff1/D", Analysis::Max, 59.7);
    near_pair(
        [at_pin(input, false, "din"), at_pin(input, true, "clk")],
        [58.0, 108.0],
    );
    let out = slack(&latency, "dout", Analysis::Min, 81.275);
    near_triple(
        [out.arrival, out.capture, out.required],
        [69.275, 8.0, -12.0],
    );
    let out = slack(&latency, "dout", Analysis::Max, 25.725);
    near_pair([out.capture, out.required], [108.0, 98.0]);

    // A port stands for the clock defined on it.
    let by_port = propagated("set_clock_latency -source 8 [get_ports clk]");
    assert_eq!(by_port.paths, latency.paths);
}

#[test]
fn source_latency_can_select_both_operating_condition_and_arrival() {
    for (flags, setup, hold) in [
        ("-source -min -early", 97.0, 5.0),
        ("-late -max -source", 87.0, 15.0),
        ("-early -source", 97.0, 5.0),
        ("-source -late", 87.0, 15.0),
    ] {
        let timing = reg_to_reg(&format!("set_clock_latency {flags} 10 [get_clocks clk]"));
        for (analysis, required) in [(Analysis::Max, setup), (Analysis::Min, hold)] {
            let path = timing
                .paths
                .iter()
                .find(|p| p.endpoint == "ff1/D" && p.analysis == analysis)
                .unwrap();
            assert_eq!(path.required, required, "{flags}, {analysis}");
        }
    }
}

#[test]
fn a_reversed_source_latency_uses_the_magnitude_of_the_shared_spread() {
    let timing = propagated("set_clock_latency -source -early 20 [get_clocks clk]");
    // Launch and capture gain 20 ps of slack from the reversed ordering.
    // OpenSTA 3.1.0 also credits their 20 ps shared source spread.
    let setup = slack(&timing, "ff2/D", Analysis::Max, 11.6325 + 40.0);
    assert_eq!(
        setup.adjustments,
        [
            Adjustment::SetupReconvergence(20.0),
            Adjustment::Setup(11.8775)
        ]
    );
    let hold = slack(&timing, "ff2/D", Analysis::Min, 68.614 + 40.0);
    assert_eq!(
        hold.adjustments,
        [Adjustment::HoldReconvergence(20.0), Adjustment::Hold(3.551)]
    );
}

#[test]
fn a_clock_waveform_at_a_data_pin_uses_clock_derates_and_its_shared_clock_path() {
    let design = "module top (input clk, output q);
        wire branch, ck, d;
        BUF shared (.A(clk), .Z(branch));
        BUF launch (.A(branch), .Z(d));
        BUF capture (.A(branch), .Z(ck));
        DFF ff (.CK(ck), .D(d), .Q(q));
        endmodule";
    let sdc = "create_clock -name clk -period 30 -waveform {0 15} [get_ports clk]
        set_propagated_clock [get_clocks clk]
        set_input_transition 20 [get_ports clk]";
    slack(&time_design(design, sdc), "ff/D", Analysis::Max, 5.86);
    let derated = format!("{sdc}\nset_timing_derate -late -clock -cell_delay 1.5");

    // OpenSTA 3.1.0, with sta_crpr_enabled off and on. The worst setup
    // launches on the falling edge of clk, the worst hold on its rising edge.
    for (credit, setup_slack, hold_slack) in [(false, -15.34, -25.17), (true, -4.14, -13.97)] {
        let timing = time_design_with(
            design,
            &derated,
            &AnalysisOptions {
                clock_reconvergence: credit,
                ..Default::default()
            },
        );
        let setup = slack(&timing, "ff/D", Analysis::Max, setup_slack);
        let hold = slack(&timing, "ff/D", Analysis::Min, hold_slack);
        near_pair([setup.arrival, hold.arrival], [78.60, 42.40]);
        for path in [setup, hold] {
            assert_eq!(path.startpoint, "clk");
            for (points, late) in [
                (&path.points, path.analysis == Analysis::Max),
                (&path.capture_points, path.analysis == Analysis::Min),
            ] {
                for point in points {
                    let scaled = late && point.pin.ends_with("/Z");
                    assert_eq!(point.derate, scaled.then_some(1.5), "{}", point.pin);
                }
            }
            let shared = path.adjustments.iter().find_map(|a| match a {
                Adjustment::SetupReconvergence(v) | Adjustment::HoldReconvergence(v) => Some(*v),
                _ => None,
            });
            assert_eq!(shared.is_some(), credit);
            if let Some(value) = shared {
                assert!((value - 11.2).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn the_shared_buffer_earns_its_spread_when_the_late_delay_is_smaller() {
    let design =
        include_str!("../../fixtures/reg_to_reg/reg_to_reg.v").replace(".CK(clk2)", ".CK(clk1)");
    let cells = include_str!("../../fixtures/chronos_test_stdcells.lib");
    // Replace both delay tables of BUF with -10 ps and retain its slew tables.
    let negative = cells.replace(r#""16.1, 27.5", "29.6, 41.0""#, r#""-10, -10", "-10, -10""#);
    for (lib, early, late, arrivals, setup_ps, hold_ps, credit) in [
        (cells, 1.0, 0.95, [22.42, 123.60], 10.097, 74.8524, 1.18),
        (
            negative.as_str(),
            0.9,
            1.1,
            [-11.0, 91.0],
            43.261,
            44.9684,
            2.0,
        ),
    ] {
        let library = Library::from_ast(&parse_library(lib).unwrap()).unwrap();
        let sdc = format!("{}\nset_timing_derate -early -clock -cell_delay {early}\nset_timing_derate -late -clock -cell_delay {late}",
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc"));
        let timing = analyze_design(&library, &design, &sdc, &AnalysisOptions::default()).unwrap();
        let setup = slack(&timing, "ff2/D", Analysis::Max, setup_ps);
        let hold = slack(&timing, "ff2/D", Analysis::Min, hold_ps);
        near_pair(
            [
                at_pin(setup, false, "ckbuf1/Z"),
                at_pin(setup, true, "ckbuf1/Z"),
            ],
            arrivals,
        );
        assert!(
            matches!(setup.adjustments[0], Adjustment::SetupReconvergence(v) if (v - credit).abs() < 1e-9)
        );
        assert!(
            matches!(hold.adjustments[0], Adjustment::HoldReconvergence(v) if (v - credit).abs() < 1e-9)
        );
    }
}

#[test]
fn derate_overflow_is_a_timing_error_for_a_stage_and_for_a_sum_of_finite_stages() {
    let library = stdcells();
    let design = include_str!("../../fixtures/reg_to_reg/reg_to_reg.v");
    for (factor, quantity) in [("1e308", "scaled delay"), ("3e306", "arrival")] {
        let sdc = format!(
            "{}\nset_timing_derate -late -data -cell_delay {factor}",
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc")
        );
        let result = analyze_design(&library, design, &sdc, &AnalysisOptions::default());
        assert!(matches!(result, Err(StaError::NonFinite { what }) if what.starts_with(quantity)));
    }
}

#[test]
fn a_finite_derated_arrival_must_give_a_finite_slack() {
    let design = "module top (input a, output z); BUF u (.A(a), .Z(z)); endmodule";
    let sdc = "create_clock -name v -period 100
        set_input_transition 20 [get_ports a]
        set_input_delay 0 -clock v [get_ports a]
        set_load -pin_load 2 [get_ports z]
        set_output_delay 1.2e308 -clock v [get_ports z]
        set_timing_derate -late -data -cell_delay 4e306";
    // 21.2 * 4e306 still fits. Subtracting it from the setup requirement overflows.
    let result = analyze_design(&stdcells(), design, sdc, &AnalysisOptions::default());
    assert!(matches!(result, Err(StaError::NonFinite { what }) if what == "endpoint slack"));
}

#[test]
fn early_and_late_source_latencies_reach_the_launch_and_the_capture_apart() {
    let baseline = propagated("");
    let early_late =
        "set_clock_latency -source -min 6 [get_clocks clk]\nset_clock_latency -source -max 9 [get_clocks clk]";
    // The late analysis launches 9 ps late and captures 6 ps late; the early
    // analysis the other way round. Without the credit nothing is given
    // back, and every path pays the difference of 3 ps.
    let uncredited = propagated_with(
        early_late,
        &AnalysisOptions {
            clock_reconvergence: false,
            ..AnalysisOptions::default()
        },
    );
    against_baseline(
        &baseline,
        &uncredited,
        |path| match path.analysis {
            Analysis::Max => 9.0,
            Analysis::Min => 6.0,
        },
        |path| match path.analysis {
            Analysis::Max => 6.0,
            Analysis::Min => 9.0,
        },
    );
    let to_d = slack(&uncredited, "ff2/D", Analysis::Max, 11.6325 - 3.0);
    near_pair(
        [at_pin(to_d, false, "clk"), at_pin(to_d, true, "clk")],
        [9.0, 106.0],
    );
    let to_d = slack(&uncredited, "ff2/D", Analysis::Min, 68.614 - 3.0);
    near_pair(
        [at_pin(to_d, false, "clk"), at_pin(to_d, true, "clk")],
        [6.0, 9.0],
    );
    slack(&uncredited, "dout", Analysis::Max, 25.725 - 3.0);
    slack(&uncredited, "dout", Analysis::Min, 81.275 - 3.0);

    // With the credit the check between the two registers gets the 3 ps
    // difference of the source port back, as a term of its own before its
    // check: its slack is that of the baseline again. The input and the
    // output path have a clock network on one side alone and keep paying it.
    let latency = propagated(early_late);
    let to_d = slack(&latency, "ff2/D", Analysis::Max, 11.6325);
    assert_eq!(
        to_d.adjustments,
        [
            Adjustment::SetupReconvergence(3.0),
            Adjustment::Setup(11.8775)
        ]
    );
    near_pair(
        [at_pin(to_d, false, "clk"), at_pin(to_d, true, "clk")],
        [9.0, 106.0],
    );
    let to_d = slack(&latency, "ff2/D", Analysis::Min, 68.614);
    assert_eq!(
        to_d.adjustments,
        [Adjustment::HoldReconvergence(3.0), Adjustment::Hold(3.551)]
    );
    slack(&latency, "ff1/D", Analysis::Max, 59.7 - 3.0);
    slack(&latency, "ff1/D", Analysis::Min, 22.3 - 3.0);
    slack(&latency, "dout", Analysis::Max, 25.725 - 3.0);
    slack(&latency, "dout", Analysis::Min, 81.275 - 3.0);

    // The latency qualifies the edge of the clock's source: every register
    // and every I/O delay of the design counts from the rising edge, so the
    // falling edge states a latency that nothing here pays.
    let rise = propagated("set_clock_latency -source -rise 7 [get_clocks clk]");
    let both = propagated(
        "set_clock_latency -source -rise 7 [get_clocks clk]\nset_clock_latency -source -fall 4 [get_clocks clk]",
    );
    assert_eq!(both.paths, rise.paths);
    let to_d = slack(&rise, "ff2/D", Analysis::Max, 11.6325);
    assert!((at_pin(to_d, false, "ff1/CK") - 29.7).abs() < 1e-9);
    let swapped = propagated(
        "set_clock_latency -source -fall 7 [get_clocks clk]\nset_clock_latency -source -rise 4 [get_clocks clk]",
    );
    assert!(
        (at_pin(
            slack(&swapped, "ff2/D", Analysis::Max, 11.6325),
            false,
            "ff1/CK"
        ) - 26.7)
            .abs()
            < 1e-9
    );
}

#[test]
fn an_ideal_clock_pays_its_network_latency_where_a_propagated_one_times_it() {
    let baseline = reg_to_reg("");
    let network = reg_to_reg("set_clock_latency 3 [get_clocks clk]");
    // The ideal network is crossed without delay until the register's clock
    // pin, which carries the network latency; the source port does not move.
    against_baseline(&baseline, &network, |_| 3.0, |_| 3.0);
    // The baseline of the ideal clock: the latest path to ff2/D arrives
    // 81.56 ps after the edge and needs 11.885 ps of setup.
    let to_d = slack(&network, "ff2/D", Analysis::Max, 100.0 - 11.885 - 81.56);
    near_pair(
        [at_pin(to_d, false, "clk"), at_pin(to_d, false, "ff1/CK")],
        [0.0, 3.0],
    );
    assert_eq!(
        to_d.points
            .iter()
            .find(|point| point.pin == "ff1/CK")
            .unwrap()
            .delay,
        3.0
    );
    assert_eq!(at_pin(to_d, true, "ff2/CK"), 103.0);
    assert_eq!(
        at_pin(slack(&network, "ff1/D", Analysis::Max, 37.0), false, "din"),
        53.0
    );
    let out = slack(&network, "dout", Analysis::Max, 90.0 - 38.2);
    near_pair([out.arrival, out.capture], [41.2, 103.0]);

    // The source latency is counted once: it moves the port, and the
    // network latency is added at the register's clock pin.
    let both = reg_to_reg(
        "set_clock_latency -source 8 [get_clocks clk]\nset_clock_latency 3 [get_clocks clk]",
    );
    let to_d = slack(&both, "ff2/D", Analysis::Max, 100.0 - 11.885 - 81.56);
    near_pair(
        [at_pin(to_d, false, "clk"), at_pin(to_d, false, "ff1/CK")],
        [8.0, 11.0],
    );
    assert_eq!(at_pin(to_d, true, "ff2/CK"), 111.0);
    assert_eq!(
        slack(&both, "dout", Analysis::Max, 90.0 - 38.2).capture,
        111.0
    );

    // Once the clock is propagated its network is timed, and the ideal
    // network latency takes no part: only the source latency is left, as if
    // it had been stated alone.
    let superseded = propagated(
        "set_clock_latency 3 [get_clocks clk]\nset_clock_latency -source 8 [get_clocks clk]",
    );
    let source_alone = propagated("set_clock_latency -source 8 [get_clocks clk]");
    assert_eq!(superseded.paths, source_alone.paths);
    let to_d = slack(&superseded, "ff2/D", Analysis::Max, 11.6325);
    assert!((at_pin(to_d, false, "ff1/CK") - 30.7).abs() < 1e-9);
    assert_eq!(
        slack(&superseded, "dout", Analysis::Max, 25.725).capture,
        108.0
    );
}

#[test]
fn ideal_network_latency_is_paid_once_past_a_checked_gate() {
    // A NAND2 that checks its enable B against its clock input A and passes
    // the clock on to a flip-flop.
    let check = |kind: &str, rise: &str, fall: &str| {
        format!(
            "timing () {{ related_pin : \"A\"; timing_type : {kind};
            rise_constraint ( constraint_2x2 ) {{ index_1 ( \"5.0, 50.0\" );
            index_2 ( \"5.0, 50.0\" ); values ( {rise} ); }}
            fall_constraint ( constraint_2x2 ) {{ index_1 ( \"5.0, 50.0\" );
            index_2 ( \"5.0, 50.0\" ); values ( {fall} ); }} }}\n"
        )
    };
    let lib = include_str!("../../fixtures/chronos_test_stdcells.lib");
    let (before, nand) = lib.split_once("cell ( NAND2 )").unwrap();
    let (head, tail) = nand.split_once("pin ( B ) {").unwrap();
    let lib = format!(
        "{before}cell ( NAND2 ){head}pin ( B ) {{\n{}{}{tail}",
        check(
            "setup_rising",
            "\"9.25, 20.5\", \"9.25, 20.5\"",
            "\"7, 16\", \"7, 16\""
        ),
        check(
            "hold_rising",
            "\"3.5, 8\", \"3.5, 8\"",
            "\"2.5, 7\", \"2.5, 7\""
        ),
    );
    let library = Library::from_ast(&parse_library(&lib).unwrap()).unwrap();
    let design = parse_design(
        "module top(input clk, input en, input d, output q); wire g;
        NAND2 gate(.A(clk), .B(en), .ZN(g)); DFF ff(.CK(g), .D(d), .Q(q)); endmodule",
    )
    .unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let run = |latency: &str| {
        let source = format!(
            "create_clock -name clk -period 100 [get_ports clk]
            create_clock -name v -period 100
            set_input_transition 20 [get_ports {{clk en d}}]
            set_input_delay 42 -clock clk [get_ports d]
            set_input_delay 0 -clock v [get_ports en]
            {latency}"
        );
        let parsed = sdc::parse(&source, &netlist, &library).unwrap();
        analyze(&netlist, &TimingConstraints::try_from(&parsed).unwrap()).unwrap()
    };
    let plain = run("");
    let late = run("set_clock_latency 10 [get_clocks clk]");
    let find = |result: &TimingResult, endpoint: &str, analysis| {
        result
            .paths
            .iter()
            .find(|path| path.endpoint == endpoint && path.analysis == analysis)
            .cloned()
            .unwrap_or_else(|| panic!("missing {analysis} path to {endpoint}"))
    };
    for analysis in [Analysis::Max, Analysis::Min] {
        // Both sides of the register's check count from the clock.
        let before = find(&plain, "ff/D", analysis);
        let after = find(&late, "ff/D", analysis);
        assert!((after.slack - before.slack).abs() < 1e-9, "{analysis}");
        for pin in ["gate/A", "gate/ZN", "ff/CK"] {
            let at = |path: &chronos::sta::Path| {
                path.capture_points
                    .iter()
                    .find(|point| point.pin == pin)
                    .unwrap()
                    .arrival
            };
            assert!((at(&after) - at(&before) - 10.0).abs() < 1e-9, "{pin}");
        }
        let paid: f64 = after.capture_points.iter().map(|p| p.clock_latency).sum();
        assert_eq!(paid, 10.0, "{analysis}");
        // The gate's own check captures on the delayed clock, while its
        // data counts from a virtual clock without latency.
        let before = find(&plain, "gate/B", analysis);
        let after = find(&late, "gate/B", analysis);
        let moved = match analysis {
            Analysis::Max => 10.0,
            Analysis::Min => -10.0,
        };
        assert!(
            (after.slack - before.slack - moved).abs() < 1e-9,
            "{analysis}"
        );
    }
    assert!((find(&late, "ff/D", Analysis::Max).slack + 5.0).abs() < 1e-9);
}

/// The delays and slacks here are OpenSTA 3.1.0's for the same design and
/// constraints: the buffer takes 20 ps.
#[test]
fn an_input_delay_at_a_clock_source_launches_data_beside_the_clock() {
    let verilog = "module top (input clk, output z); BUF b (.A(clk), .Z(z)); endmodule";
    let time = |input_delay: &str| {
        time_design(
            verilog,
            &format!(
                "create_clock -name c -period 100 [get_ports clk]
                 create_clock -name v -period 100
                 set_input_transition 20 [get_ports clk]
                 {input_delay}
                 set_output_delay 10 -clock v [get_ports z]
                 set_output_delay -min -25 -clock v [get_ports z]
                 set_clock_latency -source 8 [get_clocks c]"
            ),
        )
    };
    // Each case: the input delay, then the arrival, the slack and the launch
    // latency of the early and of the late path. The clock's own launches
    // arrive at 28 ps and, by its falling edge, at 78 ps.
    for (input_delay, early, late) in [
        ("", [28.0, 3.0, 8.0], [78.0, 12.0, 8.0]),
        // The input launch wins the early analysis.
        (
            "set_input_delay 0 -clock v [get_ports clk]",
            [20.0, -5.0, 0.0],
            [78.0, 12.0, 8.0],
        ),
        // The input launch wins the late analysis, and the clock's waveform
        // stays where it was.
        (
            "set_input_delay 60 -clock v [get_ports clk]",
            [28.0, 3.0, 8.0],
            [80.0, 10.0, 0.0],
        ),
        // A delay counting from the clock of the port launches nothing more.
        (
            "set_input_delay 60 -clock c [get_ports clk]",
            [28.0, 3.0, 8.0],
            [78.0, 12.0, 8.0],
        ),
    ] {
        let result = time(input_delay);
        for (analysis, expected) in [(Analysis::Min, early), (Analysis::Max, late)] {
            let path = slack(&result, "z", analysis, expected[1]);
            let launch = path.launch_reference.expect("a launch reference");
            near_triple([path.arrival, path.slack, launch.latency], expected);
        }
    }
}

/// What `set_disable_timing` leaves of `design` under `command`: the arrivals
/// that reach each named pin, early and late.
fn disabled(
    design: &str,
    command: &str,
) -> Result<chronos::sta::TimingDetail, Box<dyn std::error::Error>> {
    let library = stdcells();
    let design = parse_design(design)?;
    let netlist = link(&design.modules[0], &library)?;
    let source = format!(
        "create_clock -name clk -period 100 [get_ports clk]
         set_input_transition 20 [all_inputs]
         set_input_delay 1 -clock clk [get_ports d]
         set_output_delay 1 -clock clk [all_outputs]
         {command}"
    );
    let constraints = TimingConstraints::try_from(&sdc::parse(&source, &netlist, &library)?)?;
    let options = AnalysisOptions::default();
    Ok(analyze_detailed(&netlist, &constraints, None, &options)?)
}

#[test]
fn a_disabled_arc_carries_no_arrival_and_its_neighbours_do() {
    // The pins of the two gates, by the order of their vertices.
    let design = "module top(input clk, input d, output y, output z);
        NAND2 u1(.A(d), .B(d), .ZN(y)); NAND2 u2(.A(d), .B(d), .ZN(z)); endmodule";
    let reached = |command: &str| {
        let detail = disabled(design, command).unwrap();
        let ends: Vec<_> = detail
            .result
            .paths
            .iter()
            .map(|path| {
                let through = path.points[path.points.len() - 3].pin.clone();
                (path.endpoint.clone(), path.analysis, through)
            })
            .collect();
        ends
    };
    let all = reached("");
    assert_eq!(all.len(), 4);
    let cut = reached("set_disable_timing -from A -to ZN [get_cells u1]");
    // `y` keeps both analyses, through `B` alone; `z` is untouched.
    assert_eq!(cut.len(), 4);
    assert!(cut
        .iter()
        .all(|(end, _, through)| end != "y" || through == "u1/B"));
    let whole = reached("set_disable_timing [get_cells u1]");
    assert!(whole.iter().all(|(end, _, _)| end == "z"));
    assert_eq!(whole.len(), 2);
}

#[test]
fn a_targeted_check_is_gone_and_the_others_stay() {
    let design = "module top(input clk, input d, output q);
        wire n; DFF ff1(.CK(clk), .D(d), .Q(n)); DFF ff2(.CK(clk), .D(n), .Q(q)); endmodule";
    let checked = |command: &str| {
        let detail = disabled(design, command).unwrap();
        let mut ends: Vec<_> = detail
            .result
            .paths
            .iter()
            .map(|path| path.endpoint.clone())
            .filter(|end| end.ends_with("/D"))
            .collect();
        ends.sort();
        ends
    };
    assert_eq!(checked(""), ["ff1/D", "ff1/D", "ff2/D", "ff2/D"]);
    assert_eq!(
        checked("set_disable_timing -from CK -to D [get_cells ff2]"),
        ["ff1/D", "ff1/D"]
    );
    // The instance form keeps the checks of the cell it names.
    assert_eq!(
        checked("set_disable_timing [get_cells ff2]"),
        ["ff1/D", "ff1/D", "ff2/D", "ff2/D"]
    );
}

#[test]
fn every_form_cuts_a_combinational_loop() {
    let design = "module top(input clk, input d, output y);
        wire n1, n2; NAND2 u1(.A(d), .B(n2), .ZN(n1)); NAND2 u2(.A(n1), .B(d), .ZN(n2));
        BUF u3(.A(n2), .Z(y)); endmodule";
    let looped = disabled(design, "").unwrap_err();
    assert_eq!(
        looped.to_string(),
        "loop in the timing graph -> u1.B -> u1.ZN -> u2.A -> u2.ZN -> u1.B"
    );
    for command in [
        "set_disable_timing [get_cells u1]",
        "set_disable_timing -from B -to ZN [get_cells u1]",
        "set_disable_timing [get_pins u1/B]",
        "set_disable_timing [get_pins u1/ZN]",
    ] {
        let detail = disabled(design, command).unwrap();
        assert!(!detail.result.paths.is_empty(), "{command}");
    }
}

/// The endpoints `result` has a path to, each once, in order.
fn endpoints(result: &TimingResult) -> Vec<&str> {
    let mut names: Vec<&str> = result
        .paths
        .iter()
        .map(|path| path.endpoint.as_str())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn a_constant_ties_a_pin_to_no_arrival() {
    // The data pin of each flop is tied to a constant: its setup and hold
    // checks stay on the pin, but no arrival reaches it, so it has no path,
    // no slack and no slew. The clock reaches both flops, so nothing is
    // refused; the reset pin of the first, which is reached, is timed as
    // before, and the reset pin of the second, tied low like its data pin,
    // is not. An `x` digit changes nothing.
    let verilog = "module top (input wire ck, input wire rst_n, output wire q, output wire r);
        DFFRN ff (.CK(ck), .D(1'h1), .Q(q), .RN(rst_n));
        DFFRN ff2 (.CK(ck), .D(1'bx), .Q(r), .RN(1'h0));
        endmodule";
    let result = time_design(
        verilog,
        "create_clock -name clk -period 20 [get_ports ck]
        set_input_transition 0 [get_ports ck]
        set_input_transition 0 [get_ports rst_n]
        set_input_delay 0 -clock clk [get_ports rst_n]
        set_output_delay 0 -clock clk [get_ports q]
        set_output_delay 0 -clock clk [get_ports r]",
    );
    assert_eq!(
        endpoints(&result),
        ["ff/RN", "q", "r"],
        "ff/D, ff2/D and ff2/RN are reached by nothing"
    );
    assert!(result
        .slacks
        .iter()
        .all(|slack| !slack.pin.contains("/D") && slack.pin != "ff2/RN"));
    for pin in ["ff/D", "ff2/D", "ff2/RN"] {
        assert!(result.slews.iter().all(|slew| slew.pin != pin), "{pin}");
    }
    // The same analysis with the data pins on nets gives both pins their
    // checks: the constant is what takes them out of the result.
    let wired = time_design(
        "module top (input wire ck, input wire d, output wire q);
        DFF ff (.CK(ck), .D(d), .Q(q));
        endmodule",
        "create_clock -name clk -period 20 [get_ports ck]
        set_input_transition 0 [get_ports ck]
        set_input_transition 0 [get_ports d]
        set_input_delay 0 -clock clk [get_ports d]
        set_output_delay 0 -clock clk [get_ports q]",
    );
    assert_eq!(endpoints(&wired), ["ff/D", "q"]);
}

#[test]
fn a_tied_input_contributes_no_transition_to_a_data_path() {
    for (declaration, b) in [("", "1'b1"), ("wire k; assign k = 1'b1;", "k")] {
        let result = time_design(
            &format!(
                "module top(input a, output y);
                 wire n;
                 {declaration}
                 NAND2 g(.A(a), .B({b}), .ZN(n));
                 INV i(.A(n), .ZN(y));
                 endmodule"
            ),
            "create_clock -name v -period 100
             set_input_delay 0 -clock v [get_ports a]
             set_input_transition 50 [get_ports a]
             set_output_delay 0 -clock v [get_ports y]
             set_min_delay 48 -from [get_ports a] -to [get_ports y]",
        );
        // At 50 ps input slew and 2 fF load, A -> ZN gives 21 ps.
        let path = slack(&result, "y", Analysis::Min, 1.5);
        let gate = path.points.iter().find(|p| p.pin == "g/ZN").unwrap();
        assert_eq!(gate.slew, 21.0, "{b}");
        assert_eq!(path.arrival, 49.5, "{b}");
    }
}

#[test]
fn a_tied_input_creates_no_data_demand_on_an_ideal_clock() {
    for (declaration, b) in [
        ("", "1'b1"),
        ("wire q; DFF ff(.CK(1'b0), .D(1'b1), .Q(q));", "q"),
    ] {
        let result = time_design(
            &format!(
                "module top(input clk, output y);
                 {declaration}
                 NAND2 g(.A(clk), .B({b}), .ZN(y));
                 endmodule"
            ),
            "create_clock -name ck -period 100 [get_ports clk]
             set_input_transition 5 [get_ports clk]
             set_clock_transition 5 [get_clocks ck]
             set_max_delay 10 -through [get_pins g/B] -to [get_ports y]",
        );
        // Only the ideal clock waveform reaches the output.
        assert!(result.paths.is_empty(), "{b}");
        let output = result.slews.iter().find(|s| s.pin == "y").unwrap();
        assert_eq!(output.slew, 5.0, "{b}");
    }
}

#[test]
fn a_clock_pin_tied_to_a_constant_has_no_capture_clock() {
    // No clock reaches the clock pin of the flop, so the checks on its data
    // pin have no edge to capture on: the analysis names both pins.
    let library = stdcells();
    let design = parse_design(
        "module top (input wire d, output wire q); DFF ff (.CK(1'h0), .D(d), .Q(q)); endmodule",
    )
    .unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let constraints = sdc::parse(
        "create_clock -name v -period 10
        set_input_delay 0 -clock v [get_ports d]
        set_input_transition 0 [get_ports d]
        set_output_delay 0 -clock v [get_ports q]",
        &netlist,
        &library,
    )
    .unwrap();
    let error = analyze(
        &netlist,
        &TimingConstraints::try_from(&constraints).unwrap(),
    )
    .unwrap_err();
    assert_eq!(
        error,
        StaError::NoCaptureClock {
            pin: "ff.D".to_owned(),
            clock_pin: "ff.CK".to_owned(),
        }
    );
}

#[test]
fn aliased_ports_are_timed_and_each_output_takes_its_own_delay() {
    // `assign b = a;` between an input and an output port: the path from a
    // to b is timed with no cell between, and b is its own endpoint.
    let result = time_design(
        "module alias_top (input wire a, output wire b);
        assign b = a;
        endmodule",
        "create_clock -name clk -period 100
        set_input_delay 10 -clock clk [get_ports a]
        set_input_transition 5 [get_ports a]
        set_output_delay 5 -clock clk [get_ports b]
        set_load -pin_load 2 [get_ports b]",
    );
    // The output delay comes off the capture edge, 100 ps for the latest
    // path and the launch edge itself for the earliest.
    for (analysis, expected) in [(Analysis::Max, 85.0), (Analysis::Min, 15.0)] {
        let path = slack(&result, "b", analysis, expected);
        assert_eq!((path.startpoint.as_str(), path.arrival), ("a", 10.0));
        assert_eq!(path.points.len(), 2, "a to b, with no pin between");
    }
    // The pin load of b is the load of the wire, under either name.
    for name in ["a", "b"] {
        let load = result.loads.iter().find(|load| load.name == name).unwrap();
        assert_eq!((load.cap_ff, load.fanout), (2.0, 1), "{name}");
    }

    // Two outputs aliased to one driver: each is its own endpoint, with its
    // own output delay, and the driver's arc is read at the pin load of
    // both: the inverter drives 1 + 3 fF, so it takes 20 + 0.40 * 5 +
    // 0.8 * 4 = 25.2 ps, and the rising edge reaches each output at 35.2 ps.
    let result = time_design(
        "module top (input wire a, output wire y1, output wire y2);
        wire n;
        INV u (.A(a), .ZN(n));
        assign y1 = n, y2 = n;
        endmodule",
        "create_clock -name clk -period 100
        set_input_delay 10 -clock clk [get_ports a]
        set_input_transition 5 [get_ports a]
        set_output_delay 5 -clock clk [get_ports y1]
        set_output_delay 15 -clock clk [get_ports y2]
        set_load -pin_load 1 [get_ports y1]
        set_load -pin_load 3 [get_ports y2]",
    );
    let y1 = slack(&result, "y1", Analysis::Max, 95.0 - 35.2);
    let y2 = slack(&result, "y2", Analysis::Max, 85.0 - 35.2);
    assert_eq!(y1.points[3].pin, "y1");
    assert_eq!(y2.points[3].pin, "y2");
    assert_eq!((y1.points[3].arrival, y2.points[3].arrival), (35.2, 35.2));
    for name in ["n", "y1", "y2"] {
        let load = result.loads.iter().find(|load| load.name == name).unwrap();
        assert_eq!(
            (load.cap_ff, load.fanout),
            (4.0, 2),
            "{name}: one wire, the pin loads of both outputs"
        );
    }
    let zn = &y1.points[2];
    assert_eq!(
        (zn.pin.as_str(), zn.cap, zn.fanout),
        ("u/ZN", Some(4.0), Some(2))
    );
    // Without the second output the inverter drives 1 fF and is faster.
    let alone = time_design(
        "module top (input wire a, output wire y1);
        wire n;
        INV u (.A(a), .ZN(n));
        assign y1 = n;
        endmodule",
        "create_clock -name clk -period 100
        set_input_delay 10 -clock clk [get_ports a]
        set_input_transition 5 [get_ports a]
        set_output_delay 5 -clock clk [get_ports y1]
        set_load -pin_load 1 [get_ports y1]",
    );
    let y1 = slack(&alone, "y1", Analysis::Max, 95.0 - 32.8);
    assert_eq!(y1.points[2].cap, Some(1.0));
}

const ALIASED_CHAIN: &str = "module top (input a, output y);
    wire n, middle, sink;
    INV u1 (.A(a), .ZN(n));
    INV u2 (.A(sink), .ZN(y));
    assign middle = n, sink = middle;
    endmodule";

const ALIASED_CHAIN_SDC: &str = "create_clock -name v -period 100
    set_input_delay 0 -clock v [get_ports a]
    set_input_transition 5 [get_ports a]
    set_output_delay 0 -clock v [get_ports y]";

#[test]
fn a_later_delay_bound_replaces_an_earlier_bound_on_an_alias() {
    let result = time_design(
        ALIASED_CHAIN,
        &format!(
            "{ALIASED_CHAIN_SDC}
            set_max_delay 1 -through [get_nets {{n middle}}]
            set_max_delay 100 -through [get_nets sink]
            set_min_delay 100 -through [get_nets sink]
            set_min_delay 1 -through [get_nets middle]"
        ),
    );
    assert!(result.unmatched.is_empty());
    let max = slack(&result, "y", Analysis::Max, 57.5);
    assert_eq!(max.adjustments[0], Adjustment::MaxDelay(100.0));
    let min = result
        .paths
        .iter()
        .find(|p| p.analysis == Analysis::Min)
        .unwrap();
    assert_eq!(min.adjustments[0], Adjustment::MinDelay(1.0));
}

#[test]
fn delay_bound_replacement_keeps_aliased_output_ports_distinct() {
    let result = time_design(
        "module top (input a, output y, output z);
        BUF u (.A(a), .Z(y));
        assign z = y;
        endmodule",
        "set_max_delay 1 -to [get_nets y]
        set_max_delay 100 -to [get_nets z]",
    );
    assert!(result.unmatched.is_empty());
    let bound = |endpoint| {
        &result
            .paths
            .iter()
            .find(|p| p.endpoint == endpoint)
            .unwrap()
            .adjustments[0]
    };
    assert_eq!(bound("y"), &Adjustment::MaxDelay(1.0));
    assert_eq!(bound("z"), &Adjustment::MaxDelay(100.0));
}

#[test]
fn wire_loads_replace_each_other_across_aliases() {
    let library = stdcells();
    let design = parse_design(ALIASED_CHAIN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    for commands in [
        "set_load -wire_load 6 [get_nets {n middle sink}]",
        "set_load -wire_load 4 [get_nets n]\nset_load -wire_load 6 [get_nets middle]",
        "set_load -wire_load 4 [get_nets sink]\nset_load -wire_load 6 [get_nets n]",
    ] {
        let source = format!("{ALIASED_CHAIN_SDC}\n{commands}");
        let sdc = sdc::parse(&source, &netlist, &library).unwrap();
        let constraints = TimingConstraints::try_from(&sdc).unwrap();
        let result = analyze(&netlist, &constraints).unwrap();
        for name in ["n", "middle", "sink"] {
            let load = result.loads.iter().find(|load| load.name == name).unwrap();
            assert_eq!((load.cap_ff, load.fanout), (8.0, 1), "{commands}: {name}");
        }
        assert_eq!(constraints.wire_caps.len(), 1, "{commands}");
    }
}

#[test]
fn direct_wire_loads_on_aliases_must_agree() {
    let library = stdcells();
    let design = parse_design(ALIASED_CHAIN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let mut constraints = TimingConstraints {
        wire_caps: [("n".into(), 6.0), ("sink".into(), 6.0)].into(),
        ..TimingConstraints::default()
    };
    let timing = analyze(&netlist, &constraints).unwrap();
    let load = timing.loads.iter().find(|load| load.name == "n").unwrap();
    assert_eq!(load.cap_ff, 8.0);

    constraints.wire_caps.insert("sink".into(), 10.0);
    assert_eq!(
        analyze(&netlist, &constraints),
        Err(StaError::ConflictingWireLoads {
            wire: "n".into(),
            first: 6.0,
            second: 10.0,
        })
    );
}

#[test]
fn guidance_reports_the_physical_sinks_of_every_alias() {
    let library = stdcells();
    let design = parse_design(ALIASED_CHAIN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let sdc = sdc::parse(ALIASED_CHAIN_SDC, &netlist, &library).unwrap();
    let constraints = TimingConstraints::try_from(&sdc).unwrap();
    let timing = analyze(&netlist, &constraints).unwrap();
    let guidance = guidance(
        &netlist,
        &library,
        &constraints,
        &timing,
        &GuidanceOptions::default(),
    )
    .unwrap();
    for name in ["n", "middle", "sink"] {
        let net = guidance
            .nets
            .iter()
            .find(|net| net.net_name == name)
            .unwrap();
        assert_eq!((net.sink_count, net.total_load_ff), (1, 2.0), "{name}");
        assert_eq!(net.worst_sink_slew_ps, Some(12.0), "{name}");
        assert_eq!(net.max_slew_limit_ps, Some(100.0), "{name}");
        assert_eq!(net.slew_slack_ps, Some(88.0), "{name}");
    }
}

#[test]
fn aliased_sinks_contribute_slew_and_limit_independently() {
    let library = stdcells();
    let design = parse_design(
        "module top(input a, output unlimited, output unmeasured, output paired);
         assign unlimited = a;
         assign unmeasured = a;
         assign paired = a;
         endmodule",
    )
    .unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let sdc = sdc::parse(
        "set_max_transition 10 [get_ports unmeasured]
         set_max_transition 60 [get_ports paired]
         set_max_delay 25 -to [get_ports paired]
         set_min_delay 5 -to [get_ports unlimited]",
        &netlist,
        &library,
    )
    .unwrap();
    let constraints = TimingConstraints::try_from(&sdc).unwrap();
    let mut timing = analyze(&netlist, &constraints).unwrap();
    // Supply sparse readings so each extremum has a different contributor.
    timing.slews = [("unlimited", 80.0), ("paired", 20.0)]
        .map(|(name, slew)| chronos::sta::PinSlew {
            pin: name.into(),
            slew,
        })
        .into();
    timing.slacks.retain(|s| match s.analysis {
        Analysis::Max => s.pin == "a",
        Analysis::Min => s.pin == "unlimited",
    });
    let report = guidance(
        &netlist,
        &library,
        &constraints,
        &timing,
        &GuidanceOptions::default(),
    )
    .unwrap();
    assert_eq!(report.nets.len(), 4);
    for net in report.nets {
        assert_eq!(net.worst_sink_slew_ps, Some(80.0));
        assert_eq!(net.max_slew_limit_ps, Some(10.0));
        assert_eq!(net.slew_slack_ps, Some(40.0));
        assert_eq!(net.worst_setup_slack_ps, Some(25.0));
        assert_eq!(net.worst_hold_slack_ps, Some(-5.0));
    }
}

#[test]
fn an_undriven_alias_and_a_tied_net_start_no_arrival() {
    // A net an assignment ties to a constant, and its aliases, are reached
    // by nothing: the inverter behind them has no path, and the output it
    // drives is absent from the result. The other output is timed.
    let result = time_design(
        "module top (input wire a, output wire y, output wire z);
        wire k, l, n;
        assign k = 1'h0, l = k;
        INV u (.A(l), .ZN(y));
        INV v (.A(a), .ZN(n));
        assign z = n;
        endmodule",
        "create_clock -name clk -period 100
        set_input_delay 10 -clock clk [get_ports a]
        set_input_transition 5 [get_ports a]
        set_output_delay 5 -clock clk [get_ports y]
        set_output_delay 5 -clock clk [get_ports z]
        set_input_transition 0 [get_ports a]",
    );
    assert_eq!(endpoints(&result), ["z"], "y is reached by nothing");
    assert!(
        result
            .slacks
            .iter()
            .all(|slack| !slack.pin.starts_with("u/")),
        "{:?}",
        result.slacks
    );
    // A port bit nothing connects is a start point with nothing behind it.
    let result = time_design(
        "module top (input wire [1:0] a, output wire y);
        INV u (.A(a[0]), .ZN(y));
        endmodule",
        "create_clock -name clk -period 100
        set_input_delay 10 -clock clk [all_inputs]
        set_input_transition 5 [all_inputs]
        set_output_delay 5 -clock clk [get_ports y]
        set_input_transition 0 [get_ports {a[1]}]
        set_load -pin_load 1 [get_ports y]",
    );
    let y = slack(&result, "y", Analysis::Max, 95.0 - 32.8);
    assert_eq!(y.startpoint, "a[0]");
    assert_eq!(y.points[0].pin, "a[0]");
}

#[test]
fn a_timing_derate_scales_the_delays_before_the_worst_path_is_selected() {
    use chronos::sta::PathPoint;
    let verilog = include_str!("../../fixtures/false_reconverge/false_reconverge.v");
    // Without its exception, the input path through un1 is the latest
    // arrival at n3, 78.35 ps against 68.35 ps for the register path
    // (fixtures/false_reconverge/README.md), which pays the 21.8 ps of the
    // clock buffer before its 46.48 ps of data.
    let sdc = include_str!("../../fixtures/false_reconverge/false_reconverge.sdc")
        .lines()
        .filter(|line| !line.starts_with("set_false_path"))
        .collect::<Vec<_>>()
        .join("\n");
    let library = stdcells();
    let design = parse_design(verilog).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let constraints = sdc::parse(&sdc, &netlist, &library).unwrap();
    let nominal = analyze(
        &netlist,
        &TimingConstraints::try_from(&constraints).unwrap(),
    )
    .unwrap();
    fn worst(result: &TimingResult) -> &chronos::sta::Path {
        result
            .paths
            .iter()
            .find(|path| path.endpoint == "ff2/D" && path.analysis == Analysis::Max)
            .expect("the setup path to ff2/D")
    }
    fn point<'a>(path: &'a chronos::sta::Path, pin: &str) -> &'a PathPoint {
        path.points
            .iter()
            .find(|point| point.pin == pin)
            .unwrap_or_else(|| panic!("no {pin} on the path"))
    }
    assert_eq!(worst(&nominal).startpoint, "in2");
    assert!((worst(&nominal).arrival - 78.35).abs() < 1e-9);

    // A late clock factor of 1.5 moves the register path to 21.8 * 1.5 +
    // 46.48 = 79.18 ps, past the input path, which pays no clock stage: the
    // worst path is found among the derated delays, and is the register
    // path, timed with the scaled clock and unscaled data stages. The clock
    // reconvergence credit is off here, as both registers share ckbuf.
    let constraints = sdc::parse(
        &format!("{sdc}\nset_timing_derate -late -clock -cell_delay 1.5"),
        &netlist,
        &library,
    )
    .unwrap();
    let uncredited = AnalysisOptions {
        clock_reconvergence: false,
        ..AnalysisOptions::default()
    };
    let derated = analyze_with_options(
        &netlist,
        &TimingConstraints::try_from(&constraints).unwrap(),
        None,
        &uncredited,
    )
    .unwrap();
    let derated_worst = worst(&derated);
    assert_eq!(derated_worst.startpoint, "ff1");
    assert!(
        (derated_worst.arrival - 79.18).abs() < 1e-9,
        "{}",
        derated_worst.arrival
    );
    let clock = point(derated_worst, "ckbuf/Z");
    assert_eq!((clock.delay, clock.derate), (32.7, Some(1.5)));
    for pin in ["ff1/Q", "un2/ZN"] {
        assert_eq!(
            point(derated_worst, pin).derate,
            None,
            "{pin}: the data stages keep their delays"
        );
    }
    assert!((point(derated_worst, "ff1/CK").arrival - 32.7).abs() < 1e-9);

    // With the credit, on by default, the register path is given the 10.9 ps
    // the derate parts the two arrivals at ckbuf/Z by back, and the input
    // path is the worst again, with the 34.29 ps of slack OpenSTA 3.1.0
    // states for it.
    let credited = analyze(
        &netlist,
        &TimingConstraints::try_from(&constraints).unwrap(),
    )
    .unwrap();
    assert_eq!(worst(&credited).startpoint, "in2");
    assert!((worst(&credited).slack - 34.29).abs() < 1e-9);

    // A factor that is not positive is refused, naming what it scales.
    let mut invalid = TimingConstraints::try_from(&constraints).unwrap();
    invalid.derate.late.clock.cell = 0.0;
    assert!(matches!(
        analyze(&netlist, &invalid),
        Err(StaError::InvalidDerate { ref what, value: 0.0 }) if what == "max clock cell delay derate"
    ));
    let mut invalid = TimingConstraints::try_from(&constraints).unwrap();
    invalid.derate.early.data.net = -1.0;
    assert!(matches!(
        analyze(&netlist, &invalid),
        Err(StaError::InvalidDerate { ref what, value: -1.0 }) if what == "min data net delay derate"
    ));
    let mut invalid = TimingConstraints::try_from(&constraints).unwrap();
    invalid.derate.instances.entry(0).or_default().late.check = Some(0.0);
    assert!(matches!(
        analyze(&netlist, &invalid),
        Err(StaError::InvalidDerate { ref what, value: 0.0 }) if what == "max derate of instance #0"
    ));
}

#[test]
fn only_a_cut_that_removes_a_clock_edge_hides_a_missing_capture_clock() {
    let library = stdcells();
    let analyzed = |a: &str, command: &str| {
        let verilog = format!(
            "module top(input clk, input e, input d, output q);
             wire n; NAND2 g(.A({a}), .B(e), .ZN(n)); DFF ff(.CK(n), .D(d), .Q(q));
             endmodule"
        );
        let design = parse_design(&verilog).unwrap();
        let netlist = link(&design.modules[0], &library).unwrap();
        let source = format!(
            "create_clock -name ck -period 100 [get_ports clk]
             set_input_delay 1 -clock ck [get_ports {{e d}}]
             set_output_delay 1 -clock ck [get_ports q]
             set_input_transition 1 [all_inputs]
             {command}"
        );
        let constraints = sdc::parse(&source, &netlist, &library).unwrap();
        analyze(
            &netlist,
            &TimingConstraints::try_from(&constraints).unwrap(),
        )
    };
    let cut = "set_disable_timing -from A -to ZN [get_cells g]";
    // A constant never delivered a clock, so the cut did not take it away.
    for command in ["", cut] {
        assert!(
            matches!(
                analyzed("1'b1", command),
                Err(StaError::NoCaptureClock { .. })
            ),
            "{command}"
        );
    }
    assert!(analyzed("clk", cut).unwrap().paths.is_empty());
}

#[test]
fn a_register_cut_off_from_its_clock_launches_under_a_bound_alone() {
    let launched = |commands: &str| {
        let result = time_design(
            "module top(input clk, input e, input d, output q);
             wire n; NAND2 g(.A(clk), .B(e), .ZN(n)); DFF ff(.CK(n), .D(d), .Q(q));
             endmodule",
            &format!(
                "create_clock -name ck -period 100 -waveform {{0 40}} [get_ports clk]
                 create_clock -name out -period 200
                 set_propagated_clock [get_clocks ck]
                 set_input_delay 1 -clock ck [get_ports {{e d}}]
                 set_output_delay 1 -clock out [get_ports q]
                 set_input_transition 1 [all_inputs]
                 {commands}"
            ),
        );
        result
            .paths
            .into_iter()
            .filter(|path| path.endpoint == "q")
            .collect::<Vec<_>>()
    };
    // The NAND inverts the clock, so the register launches on the source's
    // falling edge. The closest setup pair launches at 140 ps and captures at 200 ps.
    let clocked = launched("");
    let late = clocked
        .iter()
        .find(|path| path.analysis == Analysis::Max)
        .unwrap();
    assert_eq!(late.launch_reference.unwrap().edge, 140.0);
    assert_eq!(late.capture_reference.unwrap().edge, 200.0);

    let cut = "set_disable_timing -from A -to ZN [get_cells g]";
    assert!(launched(cut).is_empty());
    // A bound elsewhere changes nothing; one on the launch times it.
    assert!(launched(&format!(
        "{cut}\nset_max_delay 10 -from [get_ports d] -to [get_ports q]"
    ))
    .is_empty());
    let bounded = launched(&format!(
        "{cut}\nset_max_delay 10 -from [get_pins ff/CK] -to [get_ports q]"
    ));
    let [path] = bounded.as_slice() else {
        panic!("expected one bounded path to q, got {bounded:?}");
    };
    assert_eq!(path.analysis, Analysis::Max);
    assert_eq!(
        path.adjustments,
        [Adjustment::MaxDelay(10.0), Adjustment::OutputDelay(1.0)]
    );
}

#[test]
fn a_disconnected_cut_loop_leaves_the_other_transitions_alone() {
    let timed = |extra: &str, command: &str| {
        let result = time_design(
            &format!(
                "module top(input a, input b, output w);
                 wire n, m; BUF u1(.A(a), .Z(n)); BUF u4(.A(n), .Z(m));
                 NAND2 u5(.A(m), .B(b), .ZN(w));
                 {extra}
                 endmodule"
            ),
            &format!(
                "create_clock -name v -period 100
                 set_input_delay 1 -clock v [get_ports {{a b}}]
                 set_output_delay 1 -clock v [get_ports w]
                 set_input_transition 50 [get_ports a]
                 set_input_transition 1 [get_ports b]
                 set_disable_timing [get_pins u1/Z]
                 {command}"
            ),
        );
        let path = result
            .paths
            .iter()
            .find(|p| p.endpoint == "w" && p.analysis == Analysis::Max)
            .unwrap();
        let slew = result.slews.iter().find(|s| s.pin == "u4/A").unwrap().slew;
        (path.arrival, path.slack, slew)
    };
    let alone = timed("", "");
    assert!(alone.2 > 0.0);
    assert_eq!(
        timed(
            "wire x, y; NAND2 l1(.A(y), .B(y), .ZN(x)); NAND2 l2(.A(x), .B(x), .ZN(y));",
            "set_disable_timing [get_pins l1/ZN]"
        ),
        alone
    );
}

#[test]
fn a_disabled_input_port_creates_no_data_demand_on_an_ideal_clock() {
    let result = time_design(
        "module top(input clk, input d, output y); NAND2 g(.A(clk), .B(d), .ZN(y)); endmodule",
        "create_clock -name ck -period 100 [get_ports clk]
         set_input_transition 50 [get_ports clk]
         set_clock_transition 5 [get_clocks ck]
         set_max_delay 10 -through [get_pins g/B] -to [get_ports y]
         set_disable_timing [get_ports d]",
    );
    assert!(result.paths.is_empty());
    let output = result.slews.iter().find(|s| s.pin == "y").unwrap();
    assert_eq!(output.slew, 5.0);
}

#[test]
fn a_disabled_output_pin_still_supplies_physical_slew_beside_an_ideal_clock() {
    for (buffer_input, direct_input, buffer_slew, output_slew) in
        [("d", "clk", 11.0, 12.2), ("clk", "d", 12.0, 12.4)]
    {
        let design = format!(
            "module top(input clk, input d, output y);
             wire b; BUF u(.A({buffer_input}), .Z(b));
             NAND2 g(.A({direct_input}), .B(b), .ZN(y)); endmodule"
        );
        for command in ["", "set_disable_timing [get_pins u/Z]"] {
            let result = time_design(
                &design,
                &format!(
                    "create_clock -name ck -period 100 [get_ports clk]
                     set_input_transition 5 [get_ports clk]
                     {command}"
                ),
            );
            assert!(result.paths.is_empty());
            for (pin, expected) in [
                ("g/B", buffer_slew),
                ("g/ZN", output_slew),
                ("y", output_slew),
            ] {
                let slew = result.slews.iter().find(|s| s.pin == pin).unwrap().slew;
                assert!(
                    (slew - expected).abs() < 1e-9,
                    "{buffer_input} drives u, {command}: {pin} has {slew} ps"
                );
            }
        }
    }
}

#[track_caller]
fn near(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{what}: expected {expected}, got {actual}"
    );
}

#[test]
fn a_driving_cell_takes_the_place_of_the_transition_whatever_the_order() {
    let driver = "set_driving_cell -lib_cell BUF -pin Z [get_ports a]";
    let input = |commands: &str| convert(commands).unwrap().inputs["a"].clone();
    let base = input(&format!(
        "set_input_delay 0 -clock v [get_ports a]\n{driver}"
    ));
    assert!(base.driving_cell.is_set());
    assert_eq!((base.transition_rise, base.transition_fall), (0.0, 0.0));
    // The transition stated before or after is kept and not read: bounds
    // that differ are no error where the cell drives both analyses.
    for stated in [
        format!("{driver}\nset_input_transition -rise -max 3 [get_ports a]"),
        format!("set_input_transition -rise -max 3 [get_ports a]\n{driver}"),
        format!("{driver}\nset_input_transition 7 [get_ports a]"),
    ] {
        let found = input(&format!(
            "set_input_delay 0 -clock v [get_ports a]\n{stated}"
        ));
        assert_eq!(found.driving_cell, base.driving_cell, "{stated}");
    }
    assert_eq!(input(&format!("set_input_delay 0 -clock v [get_ports a]\n{driver}\nset_input_transition 7 [get_ports a]")).transition_rise, 7.0);
    // The cell drives the early analysis alone: the late one reads the late
    // transition, and the bounds that differ are no error.
    let found = input(
        "set_input_delay 0 -clock v [get_ports a]
        set_driving_cell -lib_cell BUF -pin Z -min [get_ports a]
        set_input_transition -rise 2 [get_ports a]
        set_input_transition -rise -max 3 [get_ports a]
        set_input_transition -fall 0 [get_ports a]",
    );
    assert_eq!(found.transition_rise, 3.0);
    let found = input(
        "set_input_delay 0 -clock v [get_ports a]
        set_driving_cell -lib_cell BUF -pin Z -max [get_ports a]
        set_input_transition -rise 2 [get_ports a]
        set_input_transition -rise -max 3 [get_ports a]
        set_input_transition -fall 0 [get_ports a]",
    );
    assert_eq!(found.transition_rise, 2.0);
    // The early bound alone is stated where the cell drives the late one.
    let found = input(
        "set_input_delay 0 -clock v [get_ports a]
        set_driving_cell -lib_cell BUF -pin Z -max [get_ports a]
        set_input_transition -min 4 [get_ports a]",
    );
    assert_eq!((found.transition_rise, found.transition_fall), (4.0, 4.0));
    // The cell drives one edge alone: the other needs its transition.
    convert(&format!(
        "set_input_delay 0 -clock v [get_ports a]\n{driver}\nset_driving_cell -lib_cell INV -pin ZN -rise [get_ports a]"
    ))
    .unwrap();
    assert_eq!(
        convert(
            "set_input_delay 0 -clock v [get_ports a]\nset_driving_cell -lib_cell BUF -pin Z -rise [get_ports a]",
        ),
        Err(Error::MissingBound {
            port: "a".into(),
            quantity: "set_input_transition -fall",
            bound: Analysis::Min,
        })
    );
    // A clock source port keeps its driving cell beside its waveform.
    let c = convert(
        "create_clock -name real -period 100 [get_ports clk]
        set_propagated_clock [get_clocks real]
        set_driving_cell -lib_cell INV -pin ZN [get_ports clk]",
    )
    .unwrap();
    assert!(c.inputs["clk"].driving_cell.is_set());
    assert_eq!(
        c.inputs["clk"].reference,
        InputReference::Unclocked { min: 0.0, max: 0.0 }
    );
}

#[test]
fn the_analysis_reads_the_driving_cell_at_the_load_of_the_port() {
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let source = "
        create_clock -name vclk -period 200
        set_input_delay 10 -clock vclk [get_ports a]
        set_output_delay 5 -clock vclk [get_ports b]
        set_load -pin_load 3 [get_ports b]
        set_driving_cell -lib_cell BUF -pin Z [get_ports a]
    ";
    let parsed = sdc::parse(source, &netlist, &library).unwrap();
    let constraints = TimingConstraints::try_from(&parsed).unwrap();
    let result = analyze(&netlist, &constraints).unwrap();
    let [min, max] = result.paths.as_slice() else {
        panic!("the early and the late path");
    };
    for path in [min, max] {
        assert_eq!(
            path.points
                .iter()
                .map(|point| point.pin.as_str())
                .collect::<Vec<_>>(),
            ["a", "u1/A", "u1/ZN", "u2/A", "u2/ZN", "b"]
        );
        // a: BUF at the 2.0 fF of INV/A gives 0.6 * 2.0 ps of delay and a
        // transition of 10 + 0.5 * 2.0 ps, both edges.
        let (port, first, last) = (&path.points[0], &path.points[2], &path.points[5]);
        near(port.delay, 1.2, "the delay of the driving cell");
        near(port.arrival, 11.2, "the arrival at a");
        near(port.slew, 11.0, "the transition at a");
        near(first.slew, 13.2, "the transition at u1/ZN");
        near(
            last.slew,
            10.0 + 0.2 * 13.2 + 0.5 * 3.0,
            "the transition at b",
        );
    }
    // The early path takes the falling edge at a, the late one the rising
    // edge, each the worse of the two for the output delay under its
    // analysis: u1 rises in 20 + 0.40 * 11.0 + 0.8 * 2.0 and u2 falls in
    // 15 + 0.30 * 13.2 + 0.6 * 3.0; u1 falls in 15 + 0.30 * 11.0 + 0.6 * 2.0
    // and u2 rises in 20 + 0.40 * 13.2 + 0.8 * 3.0.
    near(min.points[2].arrival, 37.2, "the early arrival at u1/ZN");
    near(max.points[2].arrival, 30.7, "the late arrival at u1/ZN");
    near(min.arrival, 57.96, "the early arrival at b");
    near(max.arrival, 58.38, "the late arrival at b");
    near(max.slack, 200.0 - 5.0 - 58.38, "the late slack at b");
    near(min.slack, 57.96 + 5.0, "the early slack at b");
}

#[test]
fn each_corner_uses_its_own_library_for_the_driving_cell() {
    let typical = stdcells();
    let mut slow = typical.clone();
    // The design instantiates only INV. Change just the external BUF.
    let arc = &mut slow
        .cells
        .iter_mut()
        .find(|cell| cell.name == "BUF")
        .unwrap()
        .pins
        .iter_mut()
        .find(|pin| pin.name == "Z")
        .unwrap()
        .timing[0];
    arc.rise_transition = Some(Table::Scalar(25.0));
    arc.fall_transition = Some(Table::Scalar(25.0));

    let design = parse_design(DESIGN).unwrap();
    let module = &design.modules[0];
    let netlist = link(module, &typical).unwrap();
    let source = "
        create_clock -name vclk -period 200
        set_input_delay 10 -clock vclk [get_ports a]
        set_output_delay 5 -clock vclk [get_ports b]
        set_driving_cell -lib_cell BUF [get_ports a]
    ";
    let parsed = sdc::parse(source, &netlist, &typical).unwrap();
    let constraints = TimingConstraints::try_from(&parsed).unwrap();
    // The first corner also uses a different library from the original link.
    let corners = [Corner::new("slow", &slow), Corner::new("typical", &typical)];
    let result = analyze_linked_corners(&netlist, &constraints, &corners).unwrap();
    assert_eq!(result.corners.len(), corners.len());
    for ((timed, corner), slew) in result.corners.iter().zip(&corners).zip([25.0, 11.0]) {
        let linked = link(module, corner.library).unwrap();
        let standalone =
            analyze_with_options(&linked, &constraints, corner.spef, &corner.options).unwrap();
        assert_eq!(timed.result, standalone, "{}", corner.name);
        assert_eq!(timed.result.paths.len(), 2);
        for path in &timed.result.paths {
            let start = &path.points[0];
            assert_eq!(start.pin, "a");
            near(start.slew, slew, &corner.name);
        }
    }
}

#[test]
fn a_driving_cell_built_in_rust_is_checked_against_the_library() {
    let library = stdcells();
    let design = parse_design(DESIGN).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let source = "create_clock -name vclk -period 200\nset_input_delay 10 -clock vclk [get_ports a]\nset_input_transition 0 [get_ports a]\nset_output_delay 5 -clock vclk [get_ports b]";
    let parsed = sdc::parse(source, &netlist, &library).unwrap();
    let mut constraints = TimingConstraints::try_from(&parsed).unwrap();
    let port = constraints.inputs.get_mut("a").unwrap();
    port.transition_rise = 0.0;
    port.transition_fall = 0.0;
    port.driving_cell = sdc::DrivingCells::default();
    port.driving_cell.set(
        None,
        None,
        sdc::DrivingCell {
            lib_cell: "NOPE".to_owned(),
            pin: "Z".to_owned(),
            from_pin: "A".to_owned(),
            input_transition: sdc::RiseFall {
                rise: 0.0,
                fall: 0.0,
            },
        },
    );
    assert!(matches!(
        analyze(&netlist, &constraints),
        Err(StaError::DrivingCell {
            port,
            problem: sdc::SdcErrorKind::UnknownLibCell { name },
        }) if port == "a" && name == "NOPE"
    ));
}

#[test]
fn an_input_delay_against_the_ports_own_clock_leaves_other_references() {
    // OpenSTA 3.1.0 rejects each command that names A with STA-0441, so B's
    // launch survives: 17 + 220 ps, against A's capture at 109 ps.
    for flags in ["-min -clock_fall", "", "-add_delay"] {
        let result = time_design(
            "module top (input a, output y); assign y = a; endmodule",
            &format!(
                "create_clock -name A -period 100 -waveform {{9 60}} [get_ports a]
                 create_clock -name B -period 100 -waveform {{17 48}}
                 set_input_transition 10 [get_ports a]
                 set_input_delay 220 -clock B -add_delay [get_ports a]
                 set_input_delay 33 {flags} -clock A [get_ports a]
                 set_output_delay 0 -clock A [get_ports y]"
            ),
        );
        let path = slack(&result, "y", Analysis::Max, -128.0);
        let launch = path.launch_reference.unwrap();
        assert_eq!((launch.edge, launch.input_delay), (17.0, 220.0));
    }
}

#[test]
fn a_primary_clock_waveform_outside_the_first_period_keeps_its_phase() {
    let verilog = include_str!("../../fixtures/reg_to_reg/reg_to_reg.v");
    let sdc = include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc");
    // (setup arrival, setup required, hold arrival, hold required) at ff2/D.
    for (waveform, expected) in [
        ("{-10 40}", [92.790, 104.422, 88.465, 19.851]),
        ("{110 140}", [212.790, 224.423, 208.465, 139.851]),
    ] {
        assert!(sdc.contains("{0 50}"));
        let result = time_design(verilog, &sdc.replace("{0 50}", waveform));
        let setup = path_to(&result, "ff2/D", Analysis::Max);
        let hold = path_to(&result, "ff2/D", Analysis::Min);
        let got = [setup.arrival, setup.required, hold.arrival, hold.required];
        for (got, expected) in got.into_iter().zip(expected) {
            assert!(
                (got - expected).abs() < 0.001,
                "{waveform}: expected {expected}, got {got}"
            );
        }
    }
}

fn path_to<'a>(
    result: &'a TimingResult,
    endpoint: &str,
    analysis: Analysis,
) -> &'a chronos::sta::Path {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .unwrap_or_else(|| panic!("missing {analysis} path to {endpoint}"))
}
