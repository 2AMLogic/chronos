//! SDC conversion through the public reader and analysis APIs.

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_design};
use chronos::sdc;
use chronos::sta::{
    analyze, Analysis, ClockPropagation, InputConstraint, SdcConversionError as Error, StaError,
    TimingConstraints, TimingResult,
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
            clock: None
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
fn io_delays_need_a_clock_with_its_rising_edge_at_zero() {
    for (port, command) in [("a", "set_input_delay"), ("b", "set_output_delay")] {
        assert_eq!(
            convert(&format!("{command} 1 [get_ports {port}]")),
            Err(Error::MissingClock {
                port: port.into(),
                command
            })
        );
        let commands = format!(
            "create_clock -name shifted -period 100 -waveform {{5 55}}
            {command} 1 -clock shifted [get_ports {port}]"
        );
        assert_eq!(
            convert(&commands),
            Err(Error::ShiftedClock {
                port: port.into(),
                clock: "shifted".into()
            })
        );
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
fn input_delay_cannot_lose_a_different_launch_period_or_waveform() {
    for capture in [
        "create_clock -name cap -period 50\nset_output_delay 1 -clock cap [get_ports b]",
        "create_clock -name cap -period 100 -waveform {0 30} [get_ports clk]\nset_input_transition 1 [get_ports clk]",
    ] {
        let commands = format!("{capture}\nset_input_delay 1 -clock v [get_ports a]\nset_input_transition 1 [get_ports a]");
        assert_eq!(convert(&commands), Err(Error::IncompatibleClocks { port: "a".into(), launch: "v".into(), capture: "cap".into() }));
    }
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
    assert_eq!(c.inputs["a"].clock.as_deref(), Some("v"));
    // The source port of a clock is launched by no clock of a delay.
    let c = convert(
        "create_clock -name real -period 100 [get_ports clk]\nset_input_transition 1 [get_ports clk]",
    )
    .unwrap();
    assert_eq!(c.inputs["clk"].clock, None);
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
