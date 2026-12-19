//! The `chronos::sdc` reader against the SDC files of `fixtures/`, the
//! library they share and the linked netlists they constrain.
//!
//! Every expected number comes from the derivation in the fixture's
//! `README.md`, which was made from the constraint files and not from the
//! reader, and every expected span is located by `span_of`, which counts
//! lines and characters from the start of the source on its own, so none of
//! these tests take the reader's word.

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{parse as parse_library, Library, Pos, Span};
use chronos::netlist::{link, parse as parse_netlist, NetId, Netlist};
use chronos::sdc::{
    parse as parse_sdc, Bound, Clock, Constraints, Delay, Edge, LoadKind, Loads, MinMax, RiseFall,
    SdcErrorKind,
};

type R<T> = Result<T, Box<dyn Error>>;

const FIXTURES: [&str; 3] = ["inv_chain", "comb_mux_adder", "reg_to_reg"];

/// An inverter chain of two cells, for libraries whose numbers are written
/// in other units than the canonical ones.
const CHAIN: &str = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";

fn read(path: impl AsRef<Path>) -> R<String> {
    Ok(fs::read_to_string(path)?)
}

fn fixture(name: &str, extension: &str) -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(name)
        .join(format!("{name}.{extension}"));
    read(path)
}

fn library(src: &str) -> R<Library> {
    Ok(Library::from_ast(&parse_library(src)?)?)
}

fn stdcells() -> R<Library> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/chronos_test_stdcells.lib");
    library(&read(path)?)
}

/// The one module of `src`, linked against `library`.
fn linked<'a>(src: &str, library: &'a Library) -> R<Netlist<'a>> {
    let design = parse_netlist(src)?;
    assert_eq!(design.modules.len(), 1, "{src}");
    Ok(link(&design.modules[0], library)?)
}

/// The netlist of the fixture `name`, linked against the shared library.
fn chain<'a>(name: &str, library: &'a Library) -> R<Netlist<'a>> {
    linked(&fixture(name, "v")?, library)
}

/// The net bit called `name`, which `netlist` must have.
fn net_id(netlist: &Netlist<'_>, name: &str) -> NetId {
    netlist
        .nets
        .iter()
        .position(|bit| bit.name == name)
        .map(NetId)
        .unwrap_or_else(|| panic!("no net bit {name:?}"))
}

/// A delay of `value` relative to `clock`.
fn at(value: f64, clock: Option<&str>) -> Delay {
    Delay {
        value,
        clock: clock.map(str::to_owned),
    }
}

/// A constraint that holds `value` on both bounds.
fn both<T: Clone>(value: T) -> MinMax<T> {
    MinMax {
        min: Some(value.clone()),
        max: Some(value),
    }
}

/// A transition of `value` picoseconds on both edges and both bounds.
fn transition(value: f64) -> RiseFall<MinMax<f64>> {
    RiseFall {
        rise: both(value),
        fall: both(value),
    }
}

/// A net bit, what `set_load` put on it, and the lumped load that gives.
type SetLoads = (&'static str, Loads, f64);

/// What a test checks of a clock: its name, period, waveform, sources and
/// whether it is propagated.
type ClockShape = (String, f64, [f64; 2], Vec<NetId>, bool);

/// The 1-based line and column of a byte offset.
fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset];
    let line = before.matches('\n').count() + 1;
    let last_line = before.rsplit_once('\n').map_or(before, |(_, last)| last);
    (line, last_line.chars().count() + 1)
}

fn pos_at(src: &str, offset: usize) -> Pos {
    let (line, col) = line_col(src, offset);
    Pos { line, col, offset }
}

/// The span that covers exactly the `n`th (0-based) occurrence of `text`.
fn span_of(src: &str, text: &str, n: usize) -> R<Span> {
    let start = src
        .match_indices(text)
        .map(|(offset, _)| offset)
        .nth(n)
        .ok_or_else(|| format!("no occurrence #{n} of {text:?}"))?;
    Ok(Span::new(
        pos_at(src, start),
        pos_at(src, start + text.len()),
    ))
}

/// The span of `len` bytes that starts `skip` bytes into the `n`th occurrence
/// of `text`.
fn within(src: &str, text: &str, n: usize, skip: usize, len: usize) -> R<Span> {
    let at = span_of(src, text, n)?;
    Ok(Span::new(
        pos_at(src, at.start.offset + skip),
        pos_at(src, at.start.offset + skip + len),
    ))
}

/// The empty span just past the last character of `src`.
fn end(src: &str) -> Span {
    Span::at(pos_at(src, src.len()))
}

/// The source a span covers, sliced by its offsets.
fn text_at(src: &str, span: Span) -> R<&str> {
    src.get(span.start.offset..span.end.offset)
        .ok_or_else(|| format!("span {span:?} is outside the source").into())
}

fn unexpected(expected: &str, found: &str) -> SdcErrorKind {
    SdcErrorKind::Unexpected {
        expected: expected.to_owned(),
        found: found.to_owned(),
    }
}

/// The error of reading `src`, which has to be refused.
fn refused(src: &str, netlist: &Netlist<'_>, library: &Library) -> R<chronos::sdc::SdcError> {
    parse_sdc(src, netlist, library)
        .err()
        .ok_or_else(|| format!("parsed without an error: {src:?}").into())
}

/// Asserts that `command`, once a virtual clock `vclk` is defined, is refused
/// with `kind` covering the `n`th occurrence of `needle` in the command. The
/// command ends with a line break, which `command` may supply itself.
fn refused_command(
    netlist: &Netlist<'_>,
    library: &Library,
    command: &str,
    kind: SdcErrorKind,
    needle: &str,
    n: usize,
) -> R<()> {
    const PREFIX: &str = "create_clock -name vclk -period 100\n";
    let line_break = if command.ends_with('\n') { "" } else { "\n" };
    let src = format!("{PREFIX}{command}{line_break}");
    let error = refused(&src, netlist, library)?;
    assert_eq!(error.kind, kind, "{command:?}: {error}");
    // The command starts one line and `PREFIX.len()` bytes into the source.
    let found = span_of(command, needle, n)?;
    let shift = |pos: Pos| Pos {
        line: pos.line + 1,
        col: pos.col,
        offset: pos.offset + PREFIX.len(),
    };
    let expected = Span::new(shift(found.start), shift(found.end));
    assert_eq!(error.span, expected, "{command:?}: {error}");
    assert_eq!(text_at(&src, error.span)?, needle, "{command:?}: {error}");
    assert_eq!(
        error.to_string(),
        format!("{}: {}", error.span.start, error.kind)
    );
    Ok(())
}

#[test]
fn fixture_clocks_have_their_periods_waveforms_and_sources() -> R<()> {
    let library = stdcells()?;
    for (name, clock, port, propagated) in [
        ("inv_chain", "vclk", None, false),
        ("comb_mux_adder", "vclk", None, false),
        ("reg_to_reg", "clk", Some("clk"), true),
    ] {
        let netlist = chain(name, &library)?;
        let sdc = parse_sdc(&fixture(name, "sdc")?, &netlist, &library)?;
        assert_eq!(sdc.clocks.len(), 1, "{name}");
        let found = sdc
            .clock(clock)
            .ok_or_else(|| format!("no clock {clock:?}"))?;
        assert_eq!(
            (found.name.as_str(), found.period, found.waveform),
            (clock, 100.0, [0.0, 50.0]),
            "{name}"
        );
        let sources = port.map_or_else(Vec::new, |port| vec![net_id(&netlist, port)]);
        assert_eq!(found.sources, sources, "{name}");
        assert_eq!(found.propagated, propagated, "{name}");
        assert!(std::ptr::eq(sdc.netlist(), &netlist));
    }
    assert_eq!(
        parse_sdc("", &chain("inv_chain", &library)?, &library)?
            .clocks
            .len(),
        0
    );
    Ok(())
}

#[test]
fn fixture_inputs_and_outputs_have_their_delays_and_transitions() -> R<()> {
    let library = stdcells()?;
    let none = (MinMax::default(), RiseFall::default());

    let netlist = chain("inv_chain", &library)?;
    let sdc = parse_sdc(&fixture("inv_chain", "sdc")?, &netlist, &library)?;
    // One command with neither `-min` nor `-max` fills both bounds.
    let in1 = sdc.port(net_id(&netlist, "in1")).ok_or("in1")?;
    assert_eq!(in1.input_delay, both(at(50.0, Some("vclk"))));
    assert_eq!(in1.input_transition, transition(20.0));
    assert_eq!(in1.output_delay, none.0);
    // The `-min` command of the file leaves the late bound to the `-max` one.
    let out1 = sdc.port(net_id(&netlist, "out1")).ok_or("out1")?;
    assert_eq!(out1.output_delay.min, Some(at(30.0, Some("vclk"))));
    assert_eq!(out1.output_delay.max, Some(at(50.0, Some("vclk"))));
    assert_eq!((out1.input_delay.clone(), out1.input_transition), none);

    let netlist = chain("comb_mux_adder", &library)?;
    let sdc = parse_sdc(&fixture("comb_mux_adder", "sdc")?, &netlist, &library)?;
    for (port, arrival) in [("a", 20.0), ("b", 30.0), ("sel", 40.0), ("ci", 10.0)] {
        let found = sdc.port(net_id(&netlist, port)).ok_or(port)?;
        assert_eq!(found.input_delay, both(at(arrival, Some("vclk"))), "{port}");
        assert_eq!(found.input_transition, transition(20.0), "{port}");
        assert_eq!(found.output_delay, none.0, "{port}");
    }
    for port in ["sum", "cout"] {
        let found = sdc.port(net_id(&netlist, port)).ok_or(port)?;
        assert_eq!(
            found.output_delay.min,
            Some(at(20.0, Some("vclk"))),
            "{port}"
        );
        assert_eq!(
            found.output_delay.max,
            Some(at(60.0, Some("vclk"))),
            "{port}"
        );
        assert_eq!(
            (found.input_delay.clone(), found.input_transition),
            none,
            "{port}"
        );
    }

    let netlist = chain("reg_to_reg", &library)?;
    let sdc = parse_sdc(&fixture("reg_to_reg", "sdc")?, &netlist, &library)?;
    for (port, arrival) in [("clk", None), ("din", Some(50.0))] {
        let found = sdc.port(net_id(&netlist, port)).ok_or(port)?;
        let expected = arrival.map_or_else(MinMax::default, |value| both(at(value, Some("clk"))));
        assert_eq!(found.input_delay, expected, "{port}");
        assert_eq!(found.input_transition, transition(20.0), "{port}");
    }
    let dout = sdc.port(net_id(&netlist, "dout")).ok_or("dout")?;
    assert_eq!(dout.output_delay.min, Some(at(20.0, Some("clk"))));
    assert_eq!(dout.output_delay.max, Some(at(10.0, Some("clk"))));
    assert_eq!(dout.input_transition, RiseFall::default());

    // A net bit that is not a port has no port constraints.
    assert_eq!(sdc.port(net_id(&netlist, "n1")), None);
    assert_eq!(sdc.port(NetId(netlist.nets.len())), None);
    Ok(())
}

#[test]
fn fixture_loads_sum_to_the_derived_totals() -> R<()> {
    let library = stdcells()?;
    let wire = |value| Loads {
        wire: Some(value),
        pin: None,
    };
    let pin = |value| Loads {
        wire: None,
        pin: Some(value),
    };
    let loads: [(&str, &[SetLoads]); 3] = [
        (
            "inv_chain",
            &[
                ("n1", wire(4.0), 6.0),
                ("n2", wire(4.0), 6.0),
                ("n3", wire(4.0), 6.0),
                (
                    "out1",
                    Loads {
                        wire: Some(4.0),
                        pin: Some(10.0),
                    },
                    14.0,
                ),
                ("in1", Loads::default(), 2.0),
            ],
        ),
        (
            "comb_mux_adder",
            &[
                ("m", Loads::default(), 2.0),
                ("n", Loads::default(), 4.0),
                ("n1", Loads::default(), 8.0),
                ("p", Loads::default(), 2.0),
                ("q", Loads::default(), 2.0),
                ("sum", pin(8.0), 8.0),
                ("cout", pin(6.0), 6.0),
                ("a", Loads::default(), 2.0),
                ("b", Loads::default(), 2.0),
                ("sel", Loads::default(), 2.5),
                ("ci", Loads::default(), 4.0),
            ],
        ),
        (
            "reg_to_reg",
            &[
                ("clk1", wire(3.0), 4.5),
                ("clk2", wire(9.0), 10.5),
                ("q1", wire(2.0), 4.0),
                ("n1", wire(2.0), 4.0),
                ("n2", wire(3.0), 5.0),
                (
                    "dout",
                    Loads {
                        wire: Some(2.0),
                        pin: Some(10.0),
                    },
                    12.0,
                ),
                ("clk", Loads::default(), 4.0),
                ("din", Loads::default(), 2.0),
            ],
        ),
    ];
    for (name, expected) in loads {
        let netlist = chain(name, &library)?;
        let sdc = parse_sdc(&fixture(name, "sdc")?, &netlist, &library)?;
        for (net, set, total) in expected {
            let id = net_id(&netlist, net);
            assert_eq!(sdc.loads(id), Some(*set), "{name}: {net}");
            assert_eq!(sdc.lumped_load(id), Some(*total), "{name}: {net}");
        }
        assert_eq!(sdc.loads(NetId(netlist.nets.len())), None);
        assert_eq!(sdc.lumped_load(NetId(netlist.nets.len())), None);
    }
    Ok(())
}

#[test]
fn the_units_of_the_library_scale_every_number_once() -> R<()> {
    // Two libraries whose numbers differ from the canonical units by other
    // factors; the SDC text is written to say the same thing in both.
    let mut written = Vec::new();
    for (time, cap, pin, time_factor, cap_factor) in [
        ("1ns", "1, pf", "0.002", 1000.0, 1000.0),
        ("10ps", "100, ff", "0.02", 10.0, 100.0),
    ] {
        let src = format!(
            "library (u) {{\n  time_unit : \"{time}\"; capacitive_load_unit ({cap}); voltage_unit : \"1V\";\n  current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n  cell (INV) {{ pin (A) {{ direction : input; capacitance : {pin}; }} pin (ZN) {{ direction : output; }} }}\n}}\n"
        );
        let library = library(&src)?;
        assert_eq!(library.units.time.factor(), time_factor);
        assert_eq!(library.units.capacitance.factor(), cap_factor);
        let netlist = linked(CHAIN, &library)?;
        let (a, b, n) = (
            net_id(&netlist, "a"),
            net_id(&netlist, "b"),
            net_id(&netlist, "n"),
        );
        // 100 ps of period, 25 ps to the falling edge, 50 ps of input delay,
        // 12.5 ps of transition, -10 ps of output delay, 2.5 fF of wire and
        // 0.5 fF of pin load, each written in the units of the library.
        let sdc_src = format!(
            "create_clock -name clk -period {} -waveform {{0 {}}} [get_ports a]\nset_input_delay {} -clock clk [get_ports a]\nset_input_transition -fall -min {} [get_ports a]\nset_output_delay -min {} -clock clk [get_ports b]\nset_load {} [get_nets n]\nset_load -pin_load {} [get_ports b]\n",
            100.0 / time_factor,
            25.0 / time_factor,
            50.0 / time_factor,
            12.5 / time_factor,
            -10.0 / time_factor,
            2.5 / cap_factor,
            0.5 / cap_factor,
        );
        written.push(sdc_src.clone());
        let sdc = parse_sdc(&sdc_src, &netlist, &library)?;
        let clock = sdc.clock("clk").ok_or("clk")?;
        assert_eq!((clock.period, clock.waveform), (100.0, [0.0, 25.0]));
        let input = sdc.port(a).ok_or("a")?;
        assert_eq!(input.input_delay, both(at(50.0, Some("clk"))));
        assert_eq!(input.input_transition.fall.min, Some(12.5));
        assert_eq!(input.input_transition.fall.max, None);
        assert_eq!(input.input_transition.rise, MinMax::default());
        let output = sdc.port(b).ok_or("b")?;
        assert_eq!(output.output_delay.min, Some(at(-10.0, Some("clk"))));
        assert_eq!(output.output_delay.max, None);
        assert_eq!(
            sdc.loads(n),
            Some(Loads {
                wire: Some(2.5),
                pin: None
            })
        );
        assert_eq!(
            sdc.loads(b),
            Some(Loads {
                wire: None,
                pin: Some(0.5)
            })
        );
        // The 2 fF of the inverter input is the library's own scaling.
        assert_eq!(sdc.lumped_load(n), Some(4.5));
        assert_eq!(sdc.lumped_load(b), Some(0.5));
    }
    assert_ne!(written[0], written[1]);
    Ok(())
}

#[test]
fn clock_names_and_waveforms_default_from_the_command() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (a, b) = (net_id(&netlist, "in1"), net_id(&netlist, "out1"));
    let src = "
create_clock -period 10 [get_ports in1]
create_clock -name fast -period 2.5 -waveform {1 2} [get_ports in1 out1]
create_clock -name virt -period 40
create_clock -period 0.5 [get_ports {out1}] -name quoted
";
    let sdc = parse_sdc(src, &netlist, &library)?;
    let clocks: Vec<ClockShape> = sdc
        .clocks
        .iter()
        .map(|clock| {
            (
                clock.name.clone(),
                clock.period,
                clock.waveform,
                clock.sources.clone(),
                clock.propagated,
            )
        })
        .collect();
    assert_eq!(
        clocks,
        [
            ("in1".to_owned(), 10.0, [0.0, 5.0], vec![a], false),
            ("fast".to_owned(), 2.5, [1.0, 2.0], vec![a, b], false),
            ("virt".to_owned(), 40.0, [0.0, 20.0], vec![], false),
            ("quoted".to_owned(), 0.5, [0.0, 0.25], vec![b], false),
        ]
    );
    assert_eq!(sdc.clock("none"), None);
    Ok(())
}

#[test]
fn a_bound_or_edge_a_command_names_is_set_on_its_own() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (in1, out1) = (net_id(&netlist, "in1"), net_id(&netlist, "out1"));
    let prefix = "create_clock -name clk -period 10\n";

    // A later command for one bound keeps what an earlier one set on the other.
    let src = format!(
        "{prefix}set_input_delay -max 1 -clock clk [get_ports in1]\nset_input_delay -min -2 [get_ports in1]\n"
    );
    let sdc = parse_sdc(&src, &netlist, &library)?;
    let found = sdc.port(in1).ok_or("in1")?;
    assert_eq!(found.input_delay.min, Some(at(-2.0, None)));
    assert_eq!(found.input_delay.max, Some(at(1.0, Some("clk"))));
    assert_eq!(found.output_delay, MinMax::default());

    // A delay of zero is a set bound, not an unset one.
    let src = format!("{prefix}set_output_delay -max 0 -clock clk [get_ports out1]\n");
    let sdc = parse_sdc(&src, &netlist, &library)?;
    let found = sdc.port(out1).ok_or("out1")?;
    assert_eq!(found.output_delay.max, Some(at(0.0, Some("clk"))));
    assert_eq!(found.output_delay.min, None);

    // An edge of the transition is set apart from the other edge and bound.
    let src = format!(
        "{prefix}set_input_transition -rise -min 3 [get_ports in1]\nset_input_transition -fall 4 [get_ports in1]\nset_input_transition -max 5 [get_ports in1]\n"
    );
    let sdc = parse_sdc(&src, &netlist, &library)?;
    assert_eq!(
        sdc.port(in1).ok_or("in1")?.input_transition,
        RiseFall {
            rise: MinMax {
                min: Some(3.0),
                max: Some(5.0),
            },
            fall: MinMax {
                min: Some(4.0),
                max: Some(5.0),
            },
        }
    );

    // Naming both bounds or both edges is the same as naming neither.
    let src = format!(
        "{prefix}set_input_transition -rise -fall -max -min 6 [get_ports in1]\nset_input_delay -min -max 7 [get_ports in1]\n"
    );
    let sdc = parse_sdc(&src, &netlist, &library)?;
    let found = sdc.port(in1).ok_or("in1")?;
    assert_eq!(found.input_transition, transition(6.0));
    assert_eq!(found.input_delay, both(at(7.0, None)));
    Ok(())
}

#[test]
fn the_reader_and_the_methods_say_the_same_thing() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let parsed = parse_sdc(&fixture("inv_chain", "sdc")?, &netlist, &library)?;

    let (in1, out1) = (net_id(&netlist, "in1"), net_id(&netlist, "out1"));
    let mut built = Constraints::new(&netlist);
    built.create_clock(Clock::new("vclk", 100.0))?;
    built.set_input_delay(in1, None, at(50.0, Some("vclk")))?;
    built.set_input_transition(in1, None, None, 20.0)?;
    for name in ["n1", "n2", "n3", "out1"] {
        built.set_load(net_id(&netlist, name), LoadKind::Wire, 4.0)?;
    }
    built.set_load(out1, LoadKind::Pin, 10.0)?;
    built.set_output_delay(out1, Some(Bound::Max), at(50.0, Some("vclk")))?;
    built.set_output_delay(out1, Some(Bound::Min), at(30.0, Some("vclk")))?;
    assert_eq!(built, parsed);

    // A change to a clone leaves the parsed constraints as they were.
    let mut propagated = parsed.clone();
    propagated.set_propagated_clock("vclk")?;
    assert_eq!(
        propagated.clock("vclk").map(|clock| clock.propagated),
        Some(true)
    );
    assert_eq!(
        parsed.clock("vclk").map(|clock| clock.propagated),
        Some(false)
    );
    Ok(())
}

#[test]
fn tcl_words_comments_and_separators_are_read() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let src = r#"
# A comment opens where a command may start: at the beginning, after a line
# break or a `;`, and just inside a bracket.
create_clock -name "vclk" -period 100; # after a separator
set_load 4 [get_nets {n1 n2 n3}]
set_load -pin_load 1.5 \
   [get_ports "out1"]
set_load -wire_load 2.5 [get_nets n1 n1]
set_load 4 \
    [
        # a comment inside brackets
        get_nets out1
    ]
set_input_delay {2.5} -clock {vclk} [ get_ports in1 ]
"#
    .trim_start()
    .to_owned();
    let sdc = parse_sdc(&src, &netlist, &library)?;
    assert_eq!(sdc.clock("vclk").map(|clock| clock.period), Some(100.0));
    let wire = Loads {
        wire: Some(4.0),
        pin: None,
    };
    for net in ["n2", "n3"] {
        assert_eq!(sdc.loads(net_id(&netlist, net)), Some(wire), "{net}");
    }
    assert_eq!(
        sdc.loads(net_id(&netlist, "n1")),
        Some(Loads {
            wire: Some(2.5),
            pin: None
        })
    );
    // 4 fF of wire, the last of the commands to set it.
    let out1 = Loads {
        wire: Some(4.0),
        pin: Some(1.5),
    };
    assert_eq!(sdc.loads(net_id(&netlist, "out1")), Some(out1));
    assert_eq!(sdc.lumped_load(net_id(&netlist, "out1")), Some(5.5));
    let in1 = sdc.port(net_id(&netlist, "in1")).ok_or("in1")?;
    assert_eq!(in1.input_delay, both(at(2.5, Some("vclk"))));

    // A `#` inside a command is a word, as in Tcl, not a comment.
    let src = "set_load 4 # not a comment\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(
        error.kind,
        unexpected("an object query, such as [get_ports ...]", "'#'")
    );
    assert_eq!(error.span, span_of(src, "#", 0)?);

    // Any white space separates the names of a query, a character that takes
    // several bytes included, and the first unknown one is reported.
    let src = "set_load 1 [get_nets {n1\u{a0}nothere n2}]\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(error.kind, unknown_net("nothere"));
    assert_eq!(error.span, span_of(src, "nothere", 0)?);
    let src = "set_load 1 [get_nets {\\x\u{a0}n1}]\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(error.kind, unknown_net("\\x"));
    assert_eq!(text_at(src, error.span)?, "\\x\u{a0}");
    Ok(())
}

#[test]
fn bus_bits_are_named_by_their_linked_spelling() -> R<()> {
    let library = stdcells()?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/netlist/bus_bits.v");
    let verilog = read(path)?;
    let design = parse_netlist(&verilog)?;
    let top = design.module("bus_bits").ok_or("bus_bits")?;
    let netlist = link(top, &library)?;
    let src = "
create_clock -period 10 [get_ports {d[2]}]
set_input_transition 1 [all_inputs]
set_load 2 [get_nets {w[0]}]
set_load -pin_load 3 [all_outputs]
set_load 5 [get_nets {\\odd+net }]
"
    .trim_start()
    .to_owned();
    let sdc = parse_sdc(&src, &netlist, &library)?;
    // Without `-name`, the clock takes the name of its first port.
    let sources = sdc.clock("d[2]").map(|clock| clock.sources.clone());
    assert_eq!(sources, Some(vec![net_id(&netlist, "d[2]")]));
    for name in ["d[2]", "d[0]", "s[1]"] {
        let found = sdc.port(net_id(&netlist, name)).ok_or(name)?;
        assert_eq!(found.input_transition, transition(1.0), "{name}");
    }
    let y = sdc.port(net_id(&netlist, "y")).ok_or("y")?;
    assert_eq!(y.input_transition, RiseFall::default());
    let pin = Loads {
        wire: None,
        pin: Some(3.0),
    };
    for name in ["y", "z[0]", "z[1]"] {
        assert_eq!(sdc.loads(net_id(&netlist, name)), Some(pin), "{name}");
    }
    let wire = Loads {
        wire: Some(2.0),
        pin: None,
    };
    assert_eq!(sdc.loads(net_id(&netlist, "w[0]")), Some(wire));
    // An escaped identifier is written with the space that ends it in
    // Verilog, or without it; either names the net bit.
    let wire = Loads {
        wire: Some(5.0),
        pin: None,
    };
    assert_eq!(sdc.loads(net_id(&netlist, r"\odd+net ")), Some(wire));
    let src = "set_load 6 [get_nets {\\odd+net}]\n";
    let sdc = parse_sdc(src, &netlist, &library)?;
    let wire = Loads {
        wire: Some(6.0),
        pin: None,
    };
    assert_eq!(sdc.loads(net_id(&netlist, r"\odd+net ")), Some(wire));
    // The names after an escaped one still start where they should.
    let src = "set_load 7 [get_nets {\\odd+net w[0]}]\n";
    let sdc = parse_sdc(src, &netlist, &library)?;
    assert_eq!(
        sdc.loads(net_id(&netlist, "w[0]")),
        Some(Loads {
            wire: Some(7.0),
            pin: None
        })
    );

    // A bit the linked design does not have is unknown, at the bit's name.
    let port = |name: &str| SdcErrorKind::UnknownPort {
        name: name.to_owned(),
    };
    for (command, kind, needle, n) in [
        ("set_load 1 [get_ports {d[9]}]", port("d[9]"), "d[9]", 0),
        ("set_load 1 [get_ports {w[0]}]", port("w[0]"), "w[0]", 0),
        ("set_load 1 [get_ports {d[1]}]", port("d[1]"), "d[1]", 0),
        (
            "set_load 1 [get_nets {w}]",
            SdcErrorKind::UnknownNet {
                name: "w".to_owned(),
            },
            "w",
            0,
        ),
        // A bit select outside braces is a nested query.
        (
            "set_load 1 [get_ports d[1]]",
            SdcErrorKind::Unsupported {
                what: "a nested query",
            },
            "[",
            1,
        ),
    ] {
        let error = refused(command, &netlist, &library)?;
        assert_eq!(error.kind, kind, "{command}: {error}");
        assert_eq!(
            error.span,
            span_of(command, needle, n)?,
            "{command}: {error}"
        );
        assert_eq!(text_at(command, error.span)?, needle, "{command}: {error}");
    }
    Ok(())
}

#[test]
fn constraints_can_be_built_in_rust_without_a_file() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (in1, n1, out1) = (
        net_id(&netlist, "in1"),
        net_id(&netlist, "n1"),
        net_id(&netlist, "out1"),
    );
    let mut sdc = Constraints::new(&netlist);
    assert!(sdc.clocks.is_empty());
    assert_eq!(sdc.port(in1), Some(&Default::default()));

    sdc.create_clock(Clock::new("vclk", 100.0))?;
    sdc.create_clock(Clock {
        name: "in1".to_owned(),
        period: 50.0,
        waveform: [0.0, 25.0],
        sources: vec![in1],
        propagated: true,
    })?;
    sdc.set_input_delay(in1, Some(Bound::Min), at(-1.5, Some("in1")))?;
    sdc.set_input_transition(in1, None, Some(Edge::Rise), 20.0)?;
    sdc.set_load(n1, LoadKind::Wire, 4.0)?;
    sdc.set_load(n1, LoadKind::Pin, 1.0)?;

    let clock = sdc.clock("vclk").ok_or("vclk")?;
    assert_eq!((clock.period, clock.waveform), (100.0, [0.0, 50.0]));
    let clock = sdc.clock("in1").ok_or("in1")?;
    assert_eq!(
        (clock.sources.as_slice(), clock.propagated),
        ([in1].as_slice(), true)
    );
    let found = sdc.port(in1).ok_or("in1")?;
    assert_eq!(found.input_delay.min, Some(at(-1.5, Some("in1"))));
    assert_eq!(found.input_delay.max, None);
    assert_eq!(found.input_transition.rise, both(20.0));
    assert_eq!(found.input_transition.fall, MinMax::default());
    assert_eq!(
        sdc.loads(n1),
        Some(Loads {
            wire: Some(4.0),
            pin: Some(1.0)
        })
    );
    // The inverter input of n1, the wire load and the pin load.
    assert_eq!(sdc.lumped_load(n1), Some(7.0));

    // What the text reader reports with a span is the error itself here.
    for (found, kind) in [
        (
            sdc.create_clock(Clock::new("vclk", 1.0)),
            SdcErrorKind::DuplicateClock {
                name: "vclk".to_owned(),
            },
        ),
        (
            sdc.create_clock(Clock::new("zero", 0.0)),
            SdcErrorKind::InvalidPeriod {
                text: "0".to_owned(),
            },
        ),
        (
            sdc.create_clock(Clock::new("negative", -5.0)),
            SdcErrorKind::InvalidPeriod {
                text: "-5".to_owned(),
            },
        ),
        (
            sdc.create_clock(Clock::new("nan", f64::NAN)),
            SdcErrorKind::InvalidPeriod {
                text: "NaN".to_owned(),
            },
        ),
        (
            sdc.create_clock(Clock {
                waveform: [0.0, f64::INFINITY],
                ..Clock::new("edge", 1.0)
            }),
            SdcErrorKind::InvalidWaveform {
                text: "inf".to_owned(),
            },
        ),
        (
            sdc.create_clock(Clock {
                sources: vec![n1],
                ..Clock::new("internal", 1.0)
            }),
            SdcErrorKind::NotAPort {
                name: "n1".to_owned(),
            },
        ),
        (
            sdc.create_clock(Clock {
                sources: vec![NetId(99)],
                ..Clock::new("stray", 1.0)
            }),
            SdcErrorKind::NotAPort {
                name: "net bit #99".to_owned(),
            },
        ),
        (
            sdc.set_propagated_clock("nope"),
            SdcErrorKind::UnknownClock {
                name: "nope".to_owned(),
            },
        ),
        (
            sdc.set_input_delay(out1, None, at(1.0, None)),
            SdcErrorKind::NotAnInput {
                port: "out1".to_owned(),
            },
        ),
        (
            sdc.set_input_transition(out1, None, None, 1.0),
            SdcErrorKind::NotAnInput {
                port: "out1".to_owned(),
            },
        ),
        (
            sdc.set_output_delay(in1, None, at(1.0, None)),
            SdcErrorKind::NotAnOutput {
                port: "in1".to_owned(),
            },
        ),
        (
            sdc.set_input_delay(n1, None, at(1.0, None)),
            SdcErrorKind::NotAnInput {
                port: "n1".to_owned(),
            },
        ),
        (
            sdc.set_input_delay(in1, None, at(1.0, Some("nope"))),
            SdcErrorKind::UnknownClock {
                name: "nope".to_owned(),
            },
        ),
        (
            sdc.set_load(NetId(99), LoadKind::Wire, 1.0),
            SdcErrorKind::UnknownNet {
                name: "net bit #99".to_owned(),
            },
        ),
        (
            sdc.set_load(n1, LoadKind::Wire, f64::INFINITY),
            SdcErrorKind::NotANumber {
                text: "inf".to_owned(),
            },
        ),
        (
            sdc.set_input_delay(in1, None, at(f64::NAN, None)),
            SdcErrorKind::NotANumber {
                text: "NaN".to_owned(),
            },
        ),
    ] {
        assert_eq!(found, Err(kind));
    }
    // A refused change leaves the constraints as they were.
    assert_eq!(sdc.clock("zero"), None);
    assert_eq!(sdc.clocks.len(), 2);
    assert_eq!(
        sdc.loads(n1),
        Some(Loads {
            wire: Some(4.0),
            pin: Some(1.0)
        })
    );
    Ok(())
}

#[test]
fn unknown_objects_are_errors_at_their_names() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (net, port, clock) = (unknown_net, unknown_port, unknown_clock);
    for (command, kind, needle) in [
        ("set_load 4 [get_nets nothere]", net("nothere"), "nothere"),
        // A net that is not a port is not a port.
        ("set_load 4 [get_ports n1]", port("n1"), "n1"),
        (
            "set_load 4 [get_nets {n1 nothere} n3]",
            net("nothere"),
            "nothere",
        ),
        (
            "set_load 4 [get_ports \"nothere\"]",
            port("nothere"),
            "nothere",
        ),
        (
            "set_input_delay 5 -clock nope [get_ports in1]",
            clock("nope"),
            "nope",
        ),
        (
            "set_propagated_clock [get_clocks nope]",
            clock("nope"),
            "nope",
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, 0)?;
    }

    // A clock is found only once it is defined, in file order.
    let src = "set_propagated_clock [get_clocks later]\ncreate_clock -name later -period 10\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(error.kind, clock("later"));
    assert_eq!(error.span, span_of(src, "later", 0)?);
    let src = "create_clock -name later -period 10\nset_propagated_clock [get_clocks later]\n";
    let sdc = parse_sdc(src, &netlist, &library)?;
    assert_eq!(sdc.clock("later").map(|clock| clock.propagated), Some(true));

    // A pattern is a name here: it matches nothing.
    let src = "set_load 4 [get_nets n*]\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(error.kind, net("n*"));
    assert_eq!(error.span, span_of(src, "n*", 0)?);
    Ok(())
}

fn unknown_net(name: &str) -> SdcErrorKind {
    SdcErrorKind::UnknownNet {
        name: name.to_owned(),
    }
}

fn unknown_port(name: &str) -> SdcErrorKind {
    SdcErrorKind::UnknownPort {
        name: name.to_owned(),
    }
}

fn unknown_clock(name: &str) -> SdcErrorKind {
    SdcErrorKind::UnknownClock {
        name: name.to_owned(),
    }
}

#[test]
fn clock_errors_carry_the_span_of_what_is_wrong() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (wave, number) = (
        |text: &str| invalid_waveform(text),
        |text: &str| not_a_number(text),
    );
    for (command, kind, needle) in [
        (
            "create_clock -name vclk -period 10 [get_ports in1]",
            SdcErrorKind::DuplicateClock {
                name: "vclk".to_owned(),
            },
            "vclk",
        ),
        (
            "create_clock -name c -period 0 [get_ports in1]",
            SdcErrorKind::InvalidPeriod {
                text: "0".to_owned(),
            },
            "0",
        ),
        (
            "create_clock -name c -period -5 [get_ports in1]",
            SdcErrorKind::InvalidPeriod {
                text: "-5".to_owned(),
            },
            "-5",
        ),
        (
            "create_clock -name c -period 1e999",
            number("1e999"),
            "1e999",
        ),
        ("create_clock -name c -period x", number("x"), "x"),
        // A Liberty multiplier is not a decimal.
        ("create_clock -name c -period 1k", number("1k"), "1k"),
        (
            "create_clock -name c -period 1 -waveform {0}",
            wave("0"),
            "{0}",
        ),
        (
            "create_clock -name c -period 1 -waveform {0 50 75}",
            wave("0 50 75"),
            "{0 50 75}",
        ),
        (
            "create_clock -name c -period 1 -waveform {}",
            wave(""),
            "{}",
        ),
        (
            "create_clock -name c -period 1 -waveform {0 x}",
            number("x"),
            "x",
        ),
        (
            "create_clock -name c -period 1 -waveform {0 1e999}",
            number("1e999"),
            "1e999",
        ),
        // A clock source has to be a port.
        (
            "create_clock -name c -period 1 [get_nets n1]",
            SdcErrorKind::NotAPort {
                name: "n1".to_owned(),
            },
            "[get_nets n1]",
        ),
        (
            "create_clock -period 1 [get_nets n1]",
            SdcErrorKind::NotAPort {
                name: "n1".to_owned(),
            },
            "[get_nets n1]",
        ),
        (
            "create_clock -name c -period 1 [get_clocks vclk]",
            unexpected(
                "a query for ports, such as [get_ports ...]",
                "a query for clocks",
            ),
            "[get_clocks vclk]",
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, 0)?;
    }

    // Without `-name` a clock takes its port's name, so a second clock on
    // the port is a duplicate of the first; the command is where it shows.
    let src = "create_clock -period 10 [get_ports in1]\ncreate_clock -period 5 [get_ports in1]\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(
        error.kind,
        SdcErrorKind::DuplicateClock {
            name: "in1".to_owned()
        }
    );
    assert_eq!(error.span, span_of(src, "create_clock", 1)?);
    Ok(())
}

fn invalid_waveform(text: &str) -> SdcErrorKind {
    SdcErrorKind::InvalidWaveform {
        text: text.to_owned(),
    }
}

fn not_a_number(text: &str) -> SdcErrorKind {
    SdcErrorKind::NotANumber {
        text: text.to_owned(),
    }
}

#[test]
fn missing_and_misplaced_arguments_are_errors_at_the_point_of_trouble() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (end_of_command, end_of_input) = ("end of command", "end of input");
    for (command, kind, needle) in [
        // What a command lacks is reported where it ended.
        (
            "set_load 4\n",
            unexpected("an object query, such as [get_ports ...]", end_of_command),
            "\n",
        ),
        (
            "set_propagated_clock\n",
            unexpected("a clock query, such as [get_clocks ...]", end_of_command),
            "\n",
        ),
        (
            "create_clock -name c [get_ports in1]\n",
            unexpected("-period <number>", end_of_command),
            "\n",
        ),
        (
            "create_clock -period 10\n",
            unexpected(
                "-name <name>, which a clock without a port needs",
                end_of_command,
            ),
            "\n",
        ),
        (
            "set_input_delay 5 -clock\n",
            unexpected("a clock name", end_of_command),
            "\n",
        ),
        (
            "create_clock -name c -period\n",
            unexpected("a period", end_of_command),
            "\n",
        ),
        (
            "create_clock -name c -period 1 -waveform\n",
            unexpected("a waveform", end_of_command),
            "\n",
        ),
        // A flag's value is a word, not a query or another flag.
        (
            "set_input_delay 5 -clock [get_clocks vclk] [get_ports in1]",
            unexpected("a clock name", "a query after -clock"),
            "-clock",
        ),
        (
            "set_input_delay 5 -clock -min [get_ports in1]",
            unexpected("a clock name", "'-min'"),
            "-min",
        ),
        // What stands where something else belongs is reported there.
        (
            "set_load 4 n1",
            unexpected("an object query, such as [get_ports ...]", "'n1'"),
            "n1",
        ),
        (
            "set_load 4 5 [get_nets n1]",
            unexpected("an object query, such as [get_ports ...]", "'5'"),
            "5",
        ),
        (
            "set_load 4 [get_nets n1] 5",
            unexpected(
                "the end of the command, which takes one number and one query",
                "'5'",
            ),
            "5",
        ),
        (
            "set_load 4 [get_nets n1] [get_nets n2]",
            unexpected(
                "the end of the command, which takes one number and one query",
                "a second query",
            ),
            "[get_nets n2]",
        ),
        (
            "set_load [get_nets n1] 4",
            unexpected("a number, before the query", "a query"),
            "[get_nets n1]",
        ),
        (
            "create_clock 10 -name c -period 1",
            unexpected("a flag, or a port query such as [get_ports ...]", "'10'"),
            "10",
        ),
        // A query names at least one object, and nothing but its names.
        (
            "set_load 4 [get_nets]",
            unexpected("a net name", "']'"),
            "]",
        ),
        (
            "set_load 4 [get_ports { }]",
            unexpected("a port name", "' '"),
            "{ }",
        ),
        (
            "set_propagated_clock [get_clocks]",
            unexpected("a clock name", "']'"),
            "]",
        ),
        (
            "set_input_transition 5 [all_inputs x]",
            unexpected(
                "']' closing the query of 'all_inputs', which names no object",
                "'x'",
            ),
            "x",
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, 0)?;
    }
    // A query whose command ended on the previous line closes before any
    // other command starts.
    let kind = unexpected(
        "']' closing the query of 'get_ports', whose command is complete",
        "'set_load'",
    );
    let command = "set_load 4 [get_ports a\nset_load 5 [get_nets n1]";
    refused_command(&netlist, &library, command, kind, "set_load", 1)?;

    // A second query where the command is complete is named as such.
    let kind = unexpected(
        "the end of the command, which takes one query",
        "a second query",
    );
    let command = "set_propagated_clock [get_clocks vclk] [get_clocks vclk]";
    refused_command(&netlist, &library, command, kind, "[get_clocks vclk]", 1)?;

    // At the end of the input, the message says so, and the span is empty.
    for (src, expected) in [
        ("set_load 4", "an object query, such as [get_ports ...]"),
        ("create_clock -name c [get_ports in1]", "-period <number>"),
        (
            "create_clock -period 10",
            "-name <name>, which a clock without a port needs",
        ),
        ("set_input_delay 5 -clock", "a clock name"),
        (
            "set_propagated_clock",
            "a clock query, such as [get_clocks ...]",
        ),
    ] {
        let error = refused(src, &netlist, &library)?;
        assert_eq!(
            error.kind,
            unexpected(expected, end_of_input),
            "{src:?}: {error}"
        );
        assert_eq!(error.span, end(src), "{src:?}: {error}");
    }

    // The same flag twice, and a load of both kinds.
    let src = "set_input_delay -min 1 -min 2 [get_ports in1]\n";
    let error = refused(src, &netlist, &library)?;
    let kind = SdcErrorKind::DuplicateFlag {
        command: "set_input_delay".to_owned(),
        flag: "-min".to_owned(),
    };
    assert_eq!(error.kind, kind);
    assert_eq!(error.span, span_of(src, "-min", 1)?);
    let src = "create_clock -name c -period 1 -period 5\n";
    let error = refused(src, &netlist, &library)?;
    let kind = SdcErrorKind::DuplicateFlag {
        command: "create_clock".to_owned(),
        flag: "-period".to_owned(),
    };
    assert_eq!(error.kind, kind);
    assert_eq!(error.span, span_of(src, "-period", 1)?);
    let src = "set_load -wire_load 1 -pin_load 2 [get_nets n1]\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(
        error.kind,
        unexpected("one of -pin_load and -wire_load, not both", "'-pin_load'")
    );
    assert_eq!(error.span, span_of(src, "-pin_load", 0)?);
    Ok(())
}

#[test]
fn unknown_commands_and_flags_are_errors_at_their_names() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let unknown = |command: &str| SdcErrorKind::UnknownCommand {
        command: command.to_owned(),
    };
    let flag = |command: &str, flag: &str| SdcErrorKind::UnknownFlag {
        command: command.to_owned(),
        flag: flag.to_owned(),
    };
    for (command, kind, needle) in [
        (
            "set_false_path -from in1",
            unknown("set_false_path"),
            "set_false_path",
        ),
        ("set_units -time ps", unknown("set_units"), "set_units"),
        (
            "set_load 4 [get_pins u1.A]",
            unknown("get_pins"),
            "get_pins",
        ),
        (
            "set_load 4 [get_ports -regexp n1]",
            flag("get_ports", "-regexp"),
            "-regexp",
        ),
        (
            "set_load -wire 4 [get_nets n1]",
            flag("set_load", "-wire"),
            "-wire",
        ),
        (
            "set_load -pin_load -add 4 [get_nets n1]",
            flag("set_load", "-add"),
            "-add",
        ),
        (
            "set_input_transition -clock vclk 5 [get_ports in1]",
            flag("set_input_transition", "-clock"),
            "-clock",
        ),
        (
            "set_input_delay -rise 5 [get_ports in1]",
            flag("set_input_delay", "-rise"),
            "-rise",
        ),
        (
            "set_output_delay -pin_load 5 [get_ports out1]",
            flag("set_output_delay", "-pin_load"),
            "-pin_load",
        ),
        (
            "create_clock -name c -period 1 -add [get_ports in1]",
            flag("create_clock", "-add"),
            "-add",
        ),
        (
            "set_propagated_clock -quiet [get_clocks vclk]",
            flag("set_propagated_clock", "-quiet"),
            "-quiet",
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, 0)?;
    }

    // A command name has to be a bare word, and a lone `-` is a flag.
    let src = "\"set_load\" 4\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(error.kind, unexpected("a command", "'set_load'"));
    assert_eq!(error.span, span_of(src, "\"set_load\"", 0)?);
    let src = "set_load - 4 [get_nets n1]\n";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(error.kind, flag("set_load", "-"));
    assert_eq!(error.span, within(src, "- ", 0, 0, 1)?);
    Ok(())
}

#[test]
fn a_port_needs_the_direction_its_constraint_is_for() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let not_input = |port: &str| SdcErrorKind::NotAnInput {
        port: port.to_owned(),
    };
    let not_output = |port: &str| SdcErrorKind::NotAnOutput {
        port: port.to_owned(),
    };
    let clocks_wanted = || {
        unexpected(
            "a query for clocks, such as [get_clocks ...]",
            "a query for ports or nets",
        )
    };
    let nets_wanted = || {
        unexpected(
            "a query for ports or nets, such as [get_ports ...]",
            "a query for clocks",
        )
    };
    for (command, kind, needle) in [
        (
            "set_input_delay 5 [get_ports out1]",
            not_input("out1"),
            "[get_ports out1]",
        ),
        (
            "set_input_transition 5 [all_outputs]",
            not_input("out1"),
            "[all_outputs]",
        ),
        (
            "set_input_delay 5 [get_nets out1]",
            not_input("out1"),
            "[get_nets out1]",
        ),
        (
            "set_output_delay 5 [get_ports in1]",
            not_output("in1"),
            "[get_ports in1]",
        ),
        (
            "set_output_delay 5 [all_inputs]",
            not_output("in1"),
            "[all_inputs]",
        ),
        // Clocks are not nets, and nets are not clocks.
        (
            "set_propagated_clock [get_ports in1]",
            clocks_wanted(),
            "[get_ports in1]",
        ),
        (
            "set_propagated_clock vclk",
            unexpected("a clock query, such as [get_clocks ...]", "'vclk'"),
            "vclk",
        ),
        (
            "set_load 4 [get_clocks vclk]",
            nets_wanted(),
            "[get_clocks vclk]",
        ),
        (
            "set_input_delay 5 [get_clocks vclk]",
            nets_wanted(),
            "[get_clocks vclk]",
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, 0)?;
    }

    // A load goes on any net bit, a port or not, in either direction.
    let src = "set_load 1 [get_nets {in1 n1 out1}]\nset_load -pin_load 2 [get_ports in1]\n";
    let sdc = parse_sdc(src, &netlist, &library)?;
    let both = Loads {
        wire: Some(1.0),
        pin: Some(2.0),
    };
    assert_eq!(sdc.loads(net_id(&netlist, "in1")), Some(both));
    let wire = Loads {
        wire: Some(1.0),
        pin: None,
    };
    for net in ["n1", "out1"] {
        assert_eq!(sdc.loads(net_id(&netlist, net)), Some(wire), "{net}");
    }
    assert_eq!(sdc.loads(net_id(&netlist, "n2")), Some(Loads::default()));
    Ok(())
}

#[test]
fn malformed_brackets_braces_and_quotes_are_errors_with_spans() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;

    // What never closes is an error from its opening to the end of the input.
    let (braced, quoted, query) = ("braced word", "quoted word", "bracketed query");
    for (src, what, opening, skip) in [
        ("set_load 4 [get_nets n1", query, "[", 0),
        ("set_load 4 [get_nets {n1", braced, "{", 0),
        ("set_load 4 [get_ports", query, "[", 0),
        ("set_load 4 [", query, "[", 0),
        (
            "create_clock -name c -period 1 -waveform {0 50",
            braced,
            "-waveform {",
            10,
        ),
        (
            "create_clock -name c -period 1 -waveform {0 {50}",
            braced,
            "-waveform {",
            10,
        ),
        ("set_input_transition 5 [get_ports \"in1", quoted, "\"", 0),
        ("set_load 4 \"comment", quoted, "\"", 0),
    ] {
        let error = refused(src, &netlist, &library)?;
        assert_eq!(
            error.kind,
            SdcErrorKind::Unterminated { what },
            "{src:?}: {error}"
        );
        let from = within(src, opening, 0, skip, 1)?.start;
        assert_eq!(
            error.span,
            Span::new(from, end(src).end),
            "{src:?}: {error}"
        );
    }

    // A closing character that nothing opened is not an argument.
    for (src, expected, found, needle, skip) in [
        ("set_load 4 [get_nets n1]]\n", "an argument", "']'", "]]", 1),
        (
            "set_load 4 [get_nets n1] ]\n",
            "an argument",
            "']'",
            "] ]",
            2,
        ),
        (
            "set_load 4 [get_nets n1]] [get_nets n2]\n",
            "an argument",
            "']'",
            "]]",
            1,
        ),
        (
            "create_clock -name c -period 1 -waveform 0 50}\n",
            "an argument",
            "'}'",
            "50}",
            2,
        ),
        (
            "set_load 4 [get_nets n1}]\n",
            "a name or ']'",
            "'}'",
            "n1}]",
            2,
        ),
        ("set_load 4 get_nets n1]\n", "an argument", "']'", "n1]", 2),
    ] {
        let error = refused(src, &netlist, &library)?;
        assert_eq!(error.kind, unexpected(expected, found), "{src:?}: {error}");
        assert_eq!(
            error.span,
            within(src, needle, 0, skip, found.len() - 2)?,
            "{src:?}: {error}"
        );
    }

    // A query is one command of names: no nested query, no quoted command,
    // no stray brace, and nothing after its command has ended.
    for (command, kind, needle, n) in [
        (
            "set_load 4 [get_nets [n1]]",
            SdcErrorKind::Unsupported {
                what: "a nested query",
            },
            "[",
            1,
        ),
        (
            "set_load 4 []",
            unexpected("a query, such as get_ports", "']'"),
            "]",
            0,
        ),
        (
            "set_load 4 [ ]",
            unexpected("a query, such as get_ports", "']'"),
            "]",
            0,
        ),
        (
            "set_load 4 [\"get_nets\" n1]",
            unexpected("a query, such as get_ports", "'get_nets'"),
            "\"get_nets\"",
            0,
        ),
        (
            "set_load 4 [get_nets }]",
            unexpected("a name or ']'", "'}'"),
            "}",
            0,
        ),
        (
            "set_load 4 [get_nets; n1]",
            unexpected(
                "']' closing the query of 'get_nets', whose command is complete",
                "'n1'",
            ),
            "n1",
            0,
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, n)?;
    }
    Ok(())
}

#[test]
fn what_tcl_would_substitute_is_refused_rather_than_guessed() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (dollar, escape, nested, in_quotes) = (
        "variable substitution with `$`",
        "a backslash escape",
        "a nested query",
        "a query inside a quoted word",
    );
    for (command, what, needle, n) in [
        ("set_load 4 [get_nets $n]", dollar, "$", 0),
        ("set_load $c [get_nets n1]", dollar, "$", 0),
        ("set_load 4 [get_ports d[2]]", nested, "[", 1),
        ("set_load 4 [get_ports \"d[2]\"]", in_quotes, "[", 1),
        ("set_load 4 [get_ports \"$n\"]", dollar, "$", 0),
        ("set_load 4 [get_ports \"n\\\"1\"]", escape, "\\", 0),
        ("set_load 4 [get_ports n\\ 1]", escape, "\\", 0),
    ] {
        refused_command(
            &netlist,
            &library,
            command,
            SdcErrorKind::Unsupported { what },
            needle,
            n,
        )?;
    }

    let src = "set_load 4 \u{1}[get_nets n1]\n";
    let error = refused(src, &netlist, &library)?;
    let kind = unexpected("printable text", "control character 0x01");
    assert_eq!(error.kind, kind);
    assert_eq!(error.span, span_of(src, "\u{1}", 0)?);
    assert_eq!(
        error.span.start,
        Pos {
            line: 1,
            col: 12,
            offset: 11
        }
    );
    assert_eq!(error.to_string(), format!("1:12: {kind}"));
    Ok(())
}

#[test]
fn every_truncation_parses_or_errors_without_panicking() -> R<()> {
    let library = stdcells()?;
    let mut files = Vec::new();
    for name in FIXTURES {
        let netlist = chain(name, &library)?;
        let src = fixture(name, "sdc")?;
        assert_eq!(
            parse_sdc(&src, &netlist, &library)?.clocks.len(),
            1,
            "{name}"
        );
        files.push((src, netlist));
    }
    let (mut read, mut cut) = (0, 0);
    for (src, netlist) in &files {
        for (offset, _) in src.char_indices() {
            match parse_sdc(&src[..offset], netlist, &library) {
                // A prefix defines no clock the whole file does not.
                Ok(sdc) => {
                    assert!(sdc.clocks.len() <= 1, "{} bytes", offset);
                    read += 1;
                }
                Err(error) => {
                    assert!(error.span.end.offset <= offset, "{error}");
                    assert!(!error.to_string().is_empty());
                    cut += 1;
                }
            }
        }
    }
    // The comment blocks open each file, and a cut command is refused.
    assert!(read >= FIXTURES.len());
    assert!(cut > 0);

    // Hostile input is refused or read, never panicked on.
    let (_, netlist) = &files[0];
    let nested = "set_load 4 [get_nets ".to_owned() + &"[".repeat(10_000);
    let braces = "create_clock -name ".to_owned() + &"{".repeat(100_000);
    let name =
        "set_load 4 [get_ports ".to_owned() + &"{".repeat(100_000) + &"]".repeat(100_000) + "]";
    let flags = "set_input_delay ".to_owned() + &"-".repeat(100_000);
    let comment = "# ".to_owned() + &"x".repeat(100_000);
    let empty = "set_load 4 [get_ports ".to_owned() + &"{ }".repeat(50_000) + "]";
    for hostile in [nested, braces, name, flags, empty] {
        let error = refused(&hostile, netlist, &library);
        assert!(error.is_ok(), "{}", &hostile[..24]);
    }
    let sdc = parse_sdc(&comment, netlist, &library)?;
    assert!(sdc.clocks.is_empty());
    Ok(())
}

#[test]
fn continuations_preserve_commands_words_and_physical_spans() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    for newline in ["\n", "\r\n"] {
        let src = r#"# disabled \
    set_load 9 [get_nets n1]
# A pair of backslashes leaves the following command active. \\
create_clock -name {slow\
    clock} -period 20 -waveform {0\
    10}\

create_clock -name fast -period 8 -waveform "1\
    5"
set_input_delay -clock "slow\
    clock" 2 [get_ports in1]
set_load 4 [get_nets {n2\
    n3}]
"#
        .replace('\n', newline);
        let sdc = parse_sdc(&src, &netlist, &library)?;
        assert_eq!(
            sdc.clock("slow clock").ok_or("slow clock")?.waveform,
            [0.0, 10.0]
        );
        assert_eq!(sdc.clock("fast").ok_or("fast")?.waveform, [1.0, 5.0]);
        assert_eq!(sdc.loads(net_id(&netlist, "n1")), Some(Loads::default()));
        for name in ["n2", "n3"] {
            assert_eq!(
                sdc.loads(net_id(&netlist, name)).and_then(|load| load.wire),
                Some(4.0)
            );
        }

        let src = format!("{src}set_load 1 [get_nets {{n1\\{newline}\tmissing}}]");
        let error = refused(&src, &netlist, &library)?;
        assert_eq!(error.kind, unknown_net("missing"));
        assert_eq!(error.span, span_of(&src, "missing", 0)?);
    }
    Ok(())
}

#[test]
fn adjacent_word_fragments_are_rejected_at_the_join() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    for (src, fragment, occurrence) in [
        ("set_load 9[get_nets n1]", "[", 0),
        ("create_clock -name \"c\"-period 10", "-period", 0),
        ("create_clock -name {c}-period 10", "-period", 0),
        ("create_clock -period 10 [get_ports in1]-name c", "-name", 0),
        (
            "create_clock -period 10 [get_ports in1][get_ports out1]",
            "[",
            1,
        ),
        ("set_load 1 [get_nets n1{n2}]", "{n2}", 0),
        ("set_load 1 [get_nets \"n1\"\"n2\"]", "\"n2\"", 0),
    ] {
        refused_command(
            &netlist,
            &library,
            src,
            SdcErrorKind::Unsupported {
                what: "word concatenation",
            },
            fragment,
            occurrence,
        )?;
    }
    Ok(())
}

#[test]
fn escaped_scalar_and_bus_bit_names_round_trip_through_queries() -> R<()> {
    let library = stdcells()?;
    let netlist = linked(
        r"module m(input \a[0] , input [1:0] a, input [1:0] \a[1] );
        INV u(.A(a[0])), v(.A(\a[0] )), w(.A(\a[1] [0])); endmodule",
        &library,
    )?;
    let src = r"create_clock -period 10 [get_ports {\a[0]}]
create_clock -period 12 [get_ports {\a[1] [0]}]
set_propagated_clock [get_clocks {\a[0]  \a[1] [0]}]
set_load 5 [get_nets {\a[1] [0] a[0]}]";
    let sdc = parse_sdc(src, &netlist, &library)?;
    for name in [r"\a[0] ", r"\a[1] [0]"] {
        let clock = sdc.clock(name).ok_or(name)?;
        assert!(clock.propagated);
        assert_eq!(clock.sources, [net_id(&netlist, name)]);
    }
    for name in [r"\a[1] [0]", "a[0]"] {
        assert_eq!(
            sdc.loads(net_id(&netlist, name)).and_then(|load| load.wire),
            Some(5.0)
        );
    }
    let missing = r"\a[1] [9]";
    let src = format!("set_load 1 [get_nets {{a[0] {missing}}}]");
    let error = refused(&src, &netlist, &library)?;
    assert_eq!(error.kind, unknown_net(missing));
    assert_eq!(error.span, span_of(&src, missing, 0)?);
    Ok(())
}

#[test]
fn delay_clock_is_checked_on_empty_port_collections() -> R<()> {
    let library = stdcells()?;
    for (module, command) in [
        (
            "module m(output y); endmodule",
            "set_input_delay -clock missing 1 [all_inputs]",
        ),
        (
            "module m(input a); endmodule",
            "set_output_delay -clock missing 1 [all_outputs]",
        ),
    ] {
        let netlist = linked(module, &library)?;
        refused_command(
            &netlist,
            &library,
            command,
            unknown_clock("missing"),
            "missing",
            0,
        )?;
        let src = format!("create_clock -name missing -period 10\n{command}");
        parse_sdc(&src, &netlist, &library)?;
    }
    Ok(())
}
