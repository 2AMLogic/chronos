//! `set_case_analysis`: what the SDC reader takes and refuses, and what the
//! values do to the timing graph. The timing itself is compared with OpenSTA
//! in `chronos-harness/tests/case_analysis_sta.rs`.

use chronos::graph::{build, build_with_case, GraphOptions};
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist};
use chronos::sdc;
use chronos::sta::{analyze, TimingConstraints};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn library() -> R<Library> {
    let text = include_str!("../../fixtures/chronos_test_stdcells.lib");
    Ok(Library::from_ast(&parse_library(text)?)?)
}

const MUXED: &str = "module top (input a, input s, output y);
  MUX2 m (.A(a), .B(a), .S(s), .Z(y));
endmodule";

fn with_netlist<T>(verilog: &str, run: impl FnOnce(&Netlist<'_>, &Library) -> R<T>) -> R<T> {
    let library = library()?;
    let design = parse(verilog)?;
    let netlist = link(&design.modules[0], &library)?;
    run(&netlist, &library)
}

/// The value each terminal of the graph is fixed to, those with none left out.
fn values(verilog: &str, commands: &str) -> R<Vec<(String, bool)>> {
    with_netlist(verilog, |netlist, library| {
        let constraints = sdc::parse(commands, netlist, library)?;
        let graph = build_with_case(
            netlist,
            &GraphOptions::default(),
            &[],
            &constraints.case_values,
        )?;
        Ok(graph
            .vertices
            .iter()
            .filter_map(|vertex| Some((netlist.name(vertex.terminal), vertex.constant?)))
            .collect())
    })
}

#[test]
fn each_spelling_of_a_value_is_read_and_the_last_one_holds() -> R<()> {
    for (commands, value) in [
        ("set_case_analysis 0 [get_ports s]", false),
        ("set_case_analysis zero [get_ports s]", false),
        ("set_case_analysis 1 [get_ports s]", true),
        ("set_case_analysis one [get_pins m/S]", true),
        (
            "set_case_analysis 1 [get_ports s]\nset_case_analysis 0 [get_ports s]",
            false,
        ),
    ] {
        let found = values(MUXED, commands)?;
        assert!(found.iter().all(|(_, found)| *found == value), "{commands}");
        assert!(found.iter().any(|(pin, _)| pin == "m.S"), "{commands}");
    }
    Ok(())
}

#[test]
fn what_the_command_does_not_take_is_an_error_at_it() -> R<()> {
    for (commands, at) in [
        ("set_case_analysis rise [get_ports s]", "rise"),
        ("set_case_analysis rising [get_ports s]", "rising"),
        ("set_case_analysis fall [get_ports s]", "fall"),
        ("set_case_analysis falling [get_ports s]", "falling"),
        ("set_case_analysis 2 [get_ports s]", "2"),
        ("set_case_analysis ONE [get_ports s]", "ONE"),
        ("set_case_analysis -quiet 1 [get_ports s]", "-quiet"),
        ("set_case_analysis 1 -quiet [get_ports s]", "-quiet"),
        ("set_case_analysis 1 [get_ports s] -quiet", "-quiet"),
        ("set_case_analysis 1 s", "s"),
        ("set_case_analysis 1 [get_ports z]", "z"),
        ("set_case_analysis 1 [get_pins m/Q]", "m/Q"),
        ("set_case_analysis 1 [get_cells m]", "[get_cells m]"),
        ("set_case_analysis [get_ports s]", "[get_ports s]"),
        (
            "set_case_analysis 1 [get_ports s] [get_ports a]",
            "[get_ports a]",
        ),
    ] {
        with_netlist(MUXED, |netlist, library| {
            let error = sdc::parse(commands, netlist, library).expect_err(commands);
            let found = &commands[error.span.start.offset..error.span.end.offset];
            assert_eq!(found, at, "{commands}: {error}");
            Ok(())
        })?;
    }
    for commands in ["set_case_analysis", "set_case_analysis 1"] {
        with_netlist(MUXED, |netlist, library| {
            sdc::parse(commands, netlist, library).expect_err(commands);
            Ok(())
        })?;
    }
    Ok(())
}

/// Both data inputs of the multiplexer are one net, so its output does not
/// depend on the select, and a function is decided as a whole.
#[test]
fn an_output_is_evaluated_over_the_whole_of_its_function() -> R<()> {
    let found = values(MUXED, "set_case_analysis 1 [get_ports a]")?;
    assert!(found.contains(&("y".to_owned(), true)), "{found:?}");
    Ok(())
}

#[test]
fn netlist_constants_propagate_without_any_command() -> R<()> {
    let verilog = "module top (input a, output y);
      wire n;
      NAND2 g (.A(a), .B(1'b0), .ZN(n));
      INV i (.A(n), .ZN(y));
    endmodule";
    assert_eq!(
        values(verilog, "")?,
        [
            ("y", false),
            ("g.B", false),
            ("g.ZN", true),
            ("i.A", true),
            ("i.ZN", false)
        ]
        .map(|(name, value)| (name.to_owned(), value))
    );
    // An `x` states no value.
    let unknown = verilog.replace("1'b0", "1'bx");
    assert!(values(&unknown, "")?.is_empty());
    Ok(())
}

#[test]
fn a_select_held_constant_cuts_a_loop() -> R<()> {
    let verilog = "module top (input a, input s, output y);
      wire back;
      MUX2 m (.A(a), .B(back), .S(s), .Z(y));
      BUF b (.A(y), .Z(back));
    endmodule";
    with_netlist(verilog, |netlist, library| {
        build(netlist).expect_err("the design is a loop");
        let sdc = "create_clock -name v -period 100
          set_case_analysis 0 [get_ports s]
          set_input_delay 0 -clock v [get_ports a]
          set_input_transition 10 [get_ports a]
          set_output_delay 0 -clock v [get_ports y]";
        let constraints = TimingConstraints::try_from(&sdc::parse(sdc, netlist, library)?)?;
        let result = analyze(netlist, &constraints)?;
        assert!(result.paths.iter().all(|path| path.startpoint == "a"));
        assert!(!result.paths.is_empty());
        Ok(())
    })
}

#[test]
fn a_clock_held_constant_makes_no_check() -> R<()> {
    let verilog = "module top (input ck, input d, output q);
      DFF f (.CK(ck), .D(d), .Q(q));
    endmodule";
    for commands in [
        "set_case_analysis 0 [get_ports ck]",
        "set_case_analysis 1 [get_pins f/CK]",
    ] {
        with_netlist(verilog, |netlist, library| {
            let sdc = format!(
                "create_clock -name c -period 100 [get_ports ck]
                 set_input_delay 0 -clock c [get_ports d]
                 set_input_transition 10 [get_ports {{ck d}}]
                 set_output_delay 0 -clock c [get_ports q]
                 {commands}"
            );
            let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, netlist, library)?)?;
            let result = analyze(netlist, &constraints)?;
            assert!(result.paths.is_empty(), "{commands}: {:?}", result.paths);
            Ok(())
        })?;
    }
    Ok(())
}
