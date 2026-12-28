//! SDC conversion through the public reader and analysis APIs.

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_design};
use chronos::sdc;
use chronos::sta::{
    analyze, Adjustment, Analysis, ClockPropagation, InputConstraint, InputReference,
    SdcConversionError as Error, StaError, TimingConstraints, TimingResult, Transition,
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
            arrival_min: 0.0,
            arrival_max: 0.0,
            transition_rise: 2.0,
            transition_fall: 3.0,
            reference: InputReference::Unclocked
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
    assert_eq!((a.arrival_min, a.arrival_max), (-2.0, 0.0));
    assert_eq!(c.outputs["b"].pin_load, 0.0);
    assert_eq!(c.outputs["b"].delay_min, -3.0);
    assert!(c.wire_caps.is_empty());
}

#[test]
fn partial_constraints_name_the_missing_bound() {
    for (commands, port, quantity, bound) in [
        ("set_input_delay -max 0 -clock v [get_ports a]", "a", "set_input_delay", Analysis::Min),
        ("set_input_transition 0 [get_ports a]", "a", "set_input_delay", Analysis::Min),
        ("set_input_delay 0 -clock v [get_ports a]", "a", "set_input_transition -rise", Analysis::Min),
        ("set_input_delay 0 -clock v [get_ports a]\nset_input_transition -rise 2 [get_ports a]\nset_input_transition -min -fall 4 [get_ports a]", "a", "set_input_transition -fall", Analysis::Max),
        ("set_output_delay -min 0 -clock v [get_ports b]", "b", "set_output_delay", Analysis::Max),
        ("create_clock -period 10 [get_ports clk]", "clk", "set_input_transition -rise", Analysis::Min),
        ("create_clock -period 10 [get_ports clk]\nset_input_delay -min 0 -clock clk [get_ports clk]", "clk", "set_input_delay", Analysis::Max),
    ] {
        assert_eq!(convert(commands), Err(Error::MissingBound { port: port.into(), quantity, bound }), "{commands}");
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
            assert_eq!(c.inputs["a"].reference, InputReference::clock("shifted"));
        } else {
            assert_eq!(c.outputs["b"].clock, "shifted");
        }
    }
}

#[test]
fn output_min_and_max_must_share_the_same_clock() {
    let err = convert(
        "create_clock -name other -period 100
        set_output_delay 2 -clock v [get_ports b]
        set_output_delay -max 3 -clock other [get_ports b]",
    )
    .unwrap_err();
    assert_eq!(
        err,
        Error::DifferentOutputClocks {
            port: "b".into(),
            min: "v".into(),
            max: "other".into()
        }
    );
}

#[test]
fn input_delay_cannot_lose_a_different_launch_period() {
    let commands = "create_clock -name cap -period 50\nset_output_delay 1 -clock cap [get_ports b]\nset_input_delay 1 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]";
    assert_eq!(
        convert(commands),
        Err(Error::IncompatibleClocks {
            port: "a".into(),
            launch: "v".into(),
            capture: "cap".into()
        })
    );
}

#[test]
fn input_delay_may_use_a_clock_of_the_same_period_and_another_waveform() {
    let commands = "create_clock -name cap -period 100 -waveform {0 30} [get_ports clk]\nset_input_transition 1 [get_ports clk]\nset_input_delay 1 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]";
    let c = convert(commands).unwrap();
    assert_eq!(c.inputs["a"].reference, InputReference::clock("v"));
}

#[test]
fn clock_sources_must_be_distinct_inputs() {
    assert_eq!(
        convert("create_clock -name c -period 10 [get_ports b]"),
        Err(Error::InvalidClockSource {
            clock: "c".into(),
            port: "b".into()
        })
    );
    assert_eq!(convert("create_clock -period 10 [get_ports clk]\ncreate_clock -name c -period 20 [get_ports clk]"),
        Err(Error::SharedClockSource { clock: "c".into(), port: "clk".into() }));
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
    let library = stdcells();
    let design = parse_design(verilog).unwrap();
    let netlist = link(&design.modules[0], &library).unwrap();
    let constraints = sdc::parse(sdc, &netlist, &library).unwrap();
    analyze(
        &netlist,
        &TimingConstraints::try_from(&constraints).unwrap(),
    )
    .unwrap()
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
        .replace("set_propagated_clock [get_clocks clk]", "")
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
        .replace("set_propagated_clock [get_clocks clk]", "")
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
fn input_delays_select_the_launch_clock_of_each_analysis() {
    let result = time_design(
        INVERTER,
        "create_clock -name A -period 100
         create_clock -name B -period 100
         set_input_transition 0 [get_ports a]
         set_input_delay -min 0 -clock A [get_ports a]
         set_input_delay -max 0 -clock B [get_ports a]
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
    assert_eq!(c.inputs["a"].reference, InputReference::clock("v"));
    // The source port of a clock is launched by no clock of a delay.
    let c = convert(
        "create_clock -name real -period 100 [get_ports clk]\nset_input_transition 1 [get_ports clk]",
    )
    .unwrap();
    assert_eq!(c.inputs["clk"].reference, InputReference::Unclocked);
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
