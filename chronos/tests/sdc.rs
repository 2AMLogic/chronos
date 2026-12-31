//! The `chronos::sdc` reader against the SDC files of `fixtures/`, the
//! library they share and the linked netlists they constrain.
//!
//! Every expected number comes from the derivation in the fixture's
//! `README.md`, which was made from the constraint files and not from the
//! reader, and every expected span is located by `span_of`, which counts
//! lines and characters from the start of the source on its own, so none of
//! these tests take the reader's word. The exceptions are read from text
//! written in the tests, on fixtures whose instances and connections are
//! counted from their Verilog source in the same way.

mod common;

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{parse as parse_library, Library, Pos, Span};
use chronos::netlist::{link, parse as parse_netlist, NetId, Netlist, Terminal};
use chronos::sdc::{
    parse as parse_sdc, Bound, Checks, Clock, ClockGroups, ClockLatency, Constraints, Delay,
    DelayDerate, DisabledTiming, DrivingCell, Edge, Exception, FalsePath, Latency, LoadKind, Loads,
    LocalDerate, MinMax, MulticyclePath, ObjectDerate, PathDelayBound, PathDerate, PathObjects,
    Reference, RiseFall, SdcErrorKind, Selector, TimingDerate,
};
use common::{end, pos_at, span_of, text_at, within};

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

/// An unqualified port constraint has at most one rising-clock reference
/// and identical bounds on both data transitions.
fn single(delays: &[chronos::sdc::IoDelay<Option<String>>]) -> MinMax<Delay> {
    if delays.is_empty() {
        return MinMax::default();
    }
    let [delay] = delays else {
        panic!("multiple delays: {delays:?}")
    };
    assert_eq!(delay.clock_edge, Edge::Rise);
    assert_eq!(delay.values.rise, delay.values.fall);
    let at_clock = |value| Delay {
        value,
        clock: delay.clock.clone(),
    };
    MinMax {
        min: delay.values.rise.min.map(at_clock),
        max: delay.values.rise.max.map(at_clock),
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

/// A selector naming `objects`, as a flag without an edge does.
fn selector(objects: PathObjects) -> Selector {
    Selector {
        objects,
        edge: None,
    }
}

/// The clocks called `names`.
fn clocks(names: &[&str]) -> PathObjects {
    PathObjects::Clocks(names.iter().map(|name| (*name).to_owned()).collect())
}

/// The net bits called `names`.
fn nets(netlist: &Netlist<'_>, names: &[&str]) -> PathObjects {
    PathObjects::Nets(names.iter().map(|name| net_id(netlist, name)).collect())
}

/// The port bits called `names`, as `get_ports` names them.
fn ports(netlist: &Netlist<'_>, names: &[&str]) -> PathObjects {
    PathObjects::Ports(names.iter().map(|name| net_id(netlist, name)).collect())
}

/// The instances at `cells`, by their index in `Netlist::instances`.
fn cells(cells: &[usize]) -> PathObjects {
    PathObjects::Cells(cells.to_vec())
}

/// The connections `pins`, each an instance and its connection.
fn pins(pins: &[(usize, usize)]) -> PathObjects {
    PathObjects::Pins(
        pins.iter()
            .map(|&(instance, pin)| Terminal::Pin { instance, pin })
            .collect(),
    )
}

/// A path from, through and to.
fn path(
    from: Option<Selector>,
    through: Vec<Selector>,
    to: Option<Selector>,
) -> chronos::sdc::Path {
    chronos::sdc::Path { from, through, to }
}

/// A net bit and what `set_load` put on it.
type SetLoads = (&'static str, Loads);

/// What a test checks of a clock: its name, period, waveform, sources and
/// whether it is propagated.
type ClockShape = (String, f64, [f64; 2], Vec<NetId>, bool);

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
    assert_eq!(single(&in1.input_delay), both(at(50.0, Some("vclk"))));
    assert_eq!(in1.input_transition, transition(20.0));
    assert_eq!(single(&in1.output_delay), none.0);
    // The `-min` command of the file leaves the late bound to the `-max` one.
    let out1 = sdc.port(net_id(&netlist, "out1")).ok_or("out1")?;
    assert_eq!(single(&out1.output_delay).min, Some(at(30.0, Some("vclk"))));
    assert_eq!(single(&out1.output_delay).max, Some(at(50.0, Some("vclk"))));
    assert_eq!((single(&out1.input_delay), out1.input_transition), none);

    let netlist = chain("comb_mux_adder", &library)?;
    let sdc = parse_sdc(&fixture("comb_mux_adder", "sdc")?, &netlist, &library)?;
    for (port, arrival) in [("a", 20.0), ("b", 30.0), ("sel", 40.0), ("ci", 10.0)] {
        let found = sdc.port(net_id(&netlist, port)).ok_or(port)?;
        assert_eq!(
            single(&found.input_delay),
            both(at(arrival, Some("vclk"))),
            "{port}"
        );
        assert_eq!(found.input_transition, transition(20.0), "{port}");
        assert_eq!(single(&found.output_delay), none.0, "{port}");
    }
    for port in ["sum", "cout"] {
        let found = sdc.port(net_id(&netlist, port)).ok_or(port)?;
        assert_eq!(
            single(&found.output_delay).min,
            Some(at(20.0, Some("vclk"))),
            "{port}"
        );
        assert_eq!(
            single(&found.output_delay).max,
            Some(at(60.0, Some("vclk"))),
            "{port}"
        );
        assert_eq!(
            (single(&found.input_delay), found.input_transition),
            none,
            "{port}"
        );
    }

    let netlist = chain("reg_to_reg", &library)?;
    let sdc = parse_sdc(&fixture("reg_to_reg", "sdc")?, &netlist, &library)?;
    for (port, arrival) in [("clk", None), ("din", Some(50.0))] {
        let found = sdc.port(net_id(&netlist, port)).ok_or(port)?;
        let expected = arrival.map_or_else(MinMax::default, |value| both(at(value, Some("clk"))));
        assert_eq!(single(&found.input_delay), expected, "{port}");
        assert_eq!(found.input_transition, transition(20.0), "{port}");
    }
    let dout = sdc.port(net_id(&netlist, "dout")).ok_or("dout")?;
    assert_eq!(single(&dout.output_delay).min, Some(at(20.0, Some("clk"))));
    assert_eq!(single(&dout.output_delay).max, Some(at(10.0, Some("clk"))));
    assert_eq!(dout.input_transition, RiseFall::default());

    // A net bit that is not a port has no port constraints.
    assert_eq!(sdc.port(net_id(&netlist, "n1")), None);
    assert_eq!(sdc.port(NetId(netlist.nets.len())), None);
    Ok(())
}

#[test]
fn fixture_nets_have_the_wire_and_pin_loads_their_commands_set() -> R<()> {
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
                ("n1", wire(4.0)),
                ("n2", wire(4.0)),
                ("n3", wire(4.0)),
                (
                    "out1",
                    Loads {
                        wire: Some(4.0),
                        pin: Some(10.0),
                    },
                ),
                ("in1", Loads::default()),
            ],
        ),
        (
            "comb_mux_adder",
            &[
                ("m", Loads::default()),
                ("n", Loads::default()),
                ("n1", Loads::default()),
                ("p", Loads::default()),
                ("q", Loads::default()),
                ("sum", pin(8.0)),
                ("cout", pin(6.0)),
                ("a", Loads::default()),
                ("b", Loads::default()),
                ("sel", Loads::default()),
                ("ci", Loads::default()),
            ],
        ),
        (
            "reg_to_reg",
            &[
                ("clk1", wire(3.0)),
                ("clk2", wire(9.0)),
                ("q1", wire(2.0)),
                ("n1", wire(2.0)),
                ("n2", wire(3.0)),
                (
                    "dout",
                    Loads {
                        wire: Some(2.0),
                        pin: Some(10.0),
                    },
                ),
                ("clk", Loads::default()),
                ("din", Loads::default()),
            ],
        ),
    ];
    for (name, expected) in loads {
        let netlist = chain(name, &library)?;
        let sdc = parse_sdc(&fixture(name, "sdc")?, &netlist, &library)?;
        for (net, set) in expected {
            let id = net_id(&netlist, net);
            assert_eq!(sdc.loads(id), Some(*set), "{name}: {net}");
        }
        assert_eq!(sdc.loads(NetId(netlist.nets.len())), None);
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
        let sdc_src = format!(
            "{sdc_src}set_max_transition 0.5 [current_design]\n\
             set_max_capacitance 0.125 [get_ports a]\n\
             set_max_fanout 1 [all_inputs]\nset_max_fanout 2.5 [get_ports a]"
        );
        written.push(sdc_src.clone());
        let sdc = parse_sdc(&sdc_src, &netlist, &library)?;
        use chronos::sdc::Limit;
        let limits = &sdc.drive_limits;
        assert_eq!(limits.design[&Limit::MaxTransition], 0.5 * time_factor);
        assert_eq!(limits.ports[&a][&Limit::MaxCapacitance], 0.125 * cap_factor);
        assert_eq!(limits.ports[&a][&Limit::MaxFanout], 2.5);
        let clock = sdc.clock("clk").ok_or("clk")?;
        assert_eq!((clock.period, clock.waveform), (100.0, [0.0, 25.0]));
        let input = sdc.port(a).ok_or("a")?;
        assert_eq!(single(&input.input_delay), both(at(50.0, Some("clk"))));
        assert_eq!(input.input_transition.fall.min, Some(12.5));
        assert_eq!(input.input_transition.fall.max, None);
        assert_eq!(input.input_transition.rise, MinMax::default());
        let output = sdc.port(b).ok_or("b")?;
        assert_eq!(
            single(&output.output_delay).min,
            Some(at(-10.0, Some("clk")))
        );
        assert_eq!(single(&output.output_delay).max, None);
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
    }
    assert_ne!(written[0], written[1]);
    Ok(())
}

#[test]
fn drive_limit_errors_point_to_the_unsupported_argument() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    for (command, needle) in [
        ("set_max_transition -rise 2 [all_inputs]", "-rise"),
        (
            "set_max_transition 2 [all_outputs] -clock_path",
            "-clock_path",
        ),
        ("set_max_transition 2 [get_clocks ck]", "[get_clocks ck]"),
        ("set_max_capacitance 2 [get_nets n1]", "[get_nets n1]"),
        ("set_max_capacitance 2 [get_pins u1/A]", "[get_pins u1/A]"),
        ("set_max_fanout 2 [current_design extra]", "extra"),
        ("set_max_fanout 2 [all_outputs]", "[all_outputs]"),
        ("set_max_fanout 2 [get_ports unknown]", "unknown"),
        ("set_max_fanout -0.1 [current_design]", "-0.1"),
        ("set_max_transition inf [current_design]", "inf"),
        ("set_max_transition 2 [current_design] 3", "3"),
    ] {
        let src = format!("create_clock -name ck -period 100\n{command}");
        let error = parse_sdc(&src, &netlist, &library).unwrap_err();
        assert_eq!(error.span, span_of(&src, needle, 0)?, "{command}: {error}");
    }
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
        "{prefix}set_input_delay -max 1 -clock clk [get_ports in1]\nset_input_delay -min -2 -clock clk [get_ports in1]\n"
    );
    let sdc = parse_sdc(&src, &netlist, &library)?;
    let found = sdc.port(in1).ok_or("in1")?;
    assert_eq!(single(&found.input_delay).min, Some(at(-2.0, Some("clk"))));
    assert_eq!(single(&found.input_delay).max, Some(at(1.0, Some("clk"))));
    assert_eq!(single(&found.output_delay), MinMax::default());

    // A delay of zero is a set bound, not an unset one.
    let src = format!("{prefix}set_output_delay -max 0 -clock clk [get_ports out1]\n");
    let sdc = parse_sdc(&src, &netlist, &library)?;
    let found = sdc.port(out1).ok_or("out1")?;
    assert_eq!(single(&found.output_delay).max, Some(at(0.0, Some("clk"))));
    assert_eq!(single(&found.output_delay).min, None);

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
    assert_eq!(single(&found.input_delay), both(at(7.0, None)));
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
    let in1 = sdc.port(net_id(&netlist, "in1")).ok_or("in1")?;
    assert_eq!(single(&in1.input_delay), both(at(2.5, Some("vclk"))));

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
    // Every port bit is one, connected or not: the ones no connection
    // names are constrained with the others.
    for name in [
        "d[3]", "d[2]", "d[1]", "d[0]", "s[0]", "s[1]", "s[2]", "s[3]",
    ] {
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

    // A name the linked design does not have is unknown, at the name: a bit
    // outside the bus, a net that is no port, or a bus named whole.
    let port = |name: &str| SdcErrorKind::UnknownPort {
        name: name.to_owned(),
    };
    for (command, kind, needle, n) in [
        ("set_load 1 [get_ports {d[9]}]", port("d[9]"), "d[9]", 0),
        ("set_load 1 [get_ports {w[0]}]", port("w[0]"), "w[0]", 0),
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
    // A bus is no port bit of its own, whichever of its bits are linked.
    let command = "set_load 1 [get_ports {d}]";
    let error = refused(command, &netlist, &library)?;
    assert_eq!(error.kind, port("d"), "{error}");
    assert_eq!(error.span, within(command, "{d}", 0, 1, 1)?);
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
        generated: None,
        name: "in1".to_owned(),
        period: 50.0,
        waveform: [0.0, 25.0],
        sources: vec![in1],
        propagated: true,
        latency: ClockLatency::default(),
        transition: Default::default(),
        uncertainty: MinMax::default(),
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
    assert_eq!(single(&found.input_delay).min, Some(at(-1.5, Some("in1"))));
    assert_eq!(single(&found.input_delay).max, None);
    assert_eq!(found.input_transition.rise, both(20.0));
    assert_eq!(found.input_transition.fall, MinMax::default());
    assert_eq!(
        sdc.loads(n1),
        Some(Loads {
            wire: Some(4.0),
            pin: Some(1.0)
        })
    );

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

#[test]
fn generated_clock_option_errors_identify_the_flag_and_span() -> R<()> {
    let library = stdcells()?;
    let netlist = linked(CHAIN, &library)?;
    for (options, flag, offending, occurrence) in [
        (
            "-divide_by 2 -multiply_by 3",
            "-divide_by",
            "-multiply_by",
            0,
        ),
        ("-multiply_by 2 -edges {1 2 5}", "-multiply_by", "-edges", 0),
        ("-edges {1 2 5} -divide_by 2", "-edges", "-divide_by", 0),
        ("-invert -edges {1 2 5}", "-edges", "-invert", 0),
        (
            "-divide_by 2 -edge_shift {0 0 0}",
            "-edges",
            "-edge_shift",
            0,
        ),
        (
            "-edge_shift {0 0 0} -multiply_by 2",
            "-edges",
            "-edge_shift",
            0,
        ),
        ("-edge_shift {0 0 0}", "-edges", "-edge_shift", 0),
        (
            "-divide_by 2 -duty_cycle 25",
            "-multiply_by",
            "-duty_cycle",
            0,
        ),
        (
            "-duty_cycle 25 -edges {1 2 5}",
            "-multiply_by",
            "-duty_cycle",
            0,
        ),
        ("-duty_cycle 25", "-multiply_by", "-duty_cycle", 0),
        ("-edges {1 2}", "-edges", "{1 2}", 0),
        ("-edges {1 2 3 4}", "-edges", "{1 2 3 4}", 0),
        ("-edges {0 2 5}", "-edges", "0", 0),
        ("-edges {-1 2 5}", "-edges", "-1", 0),
        ("-edges {1 2.5 5}", "-edges", "2.5", 0),
        ("-edges {1 5 3}", "-edges", "3", 0),
        ("-edges {1 3 3}", "-edges", "3", 1),
        ("-edges {1 2 5} -edge_shift {}", "-edge_shift", "{}", 0),
        (
            "-edges {1 2 5} -edge_shift {1 2 3 4}",
            "-edge_shift",
            "{1 2 3 4}",
            0,
        ),
        (
            "-edges {1 2 5} -edge_shift {0 bad 4}",
            "-edge_shift",
            "bad",
            0,
        ),
        (
            "-edges {1 2 5} -edge_shift {0 1k 4}",
            "-edge_shift",
            "1k",
            0,
        ),
        (
            "-edges {1 2 5} -edge_shift {0 0 1e999}",
            "-edge_shift",
            "1e999",
            0,
        ),
        ("-multiply_by 2 -duty_cycle x", "-duty_cycle", "x", 0),
        ("-multiply_by 2 -duty_cycle NaN", "-duty_cycle", "NaN", 0),
        ("-multiply_by 2 -duty_cycle -1", "-duty_cycle", "-1", 0),
        (
            "-multiply_by 2 -duty_cycle 100.01",
            "-duty_cycle",
            "100.01",
            0,
        ),
    ] {
        let src = format!("create_generated_clock -source [get_ports a] {options} [get_ports b]");
        let error = refused(&src, &netlist, &library)?;
        assert!(
            matches!(error.kind, SdcErrorKind::Unexpected { .. }),
            "{src}: {error}"
        );
        assert!(error.to_string().contains(flag), "{src}: {error}");
        assert_eq!(error.span, span_of(&src, offending, occurrence)?, "{src}");
    }
    Ok(())
}

#[test]
fn shifted_edges_are_resolved_in_the_liberty_time_unit() -> R<()> {
    let lib = include_str!("../../fixtures/chronos_test_stdcells.lib").replace("1ps", "1ns");
    let library = library(&lib)?;
    assert_eq!(library.units.time.factor(), 1000.0);
    let netlist = linked(CHAIN, &library)?;
    let src = "create_clock -name clk -period 0.1 -waveform {0.01 0.04} [get_ports a]\n\
               set_input_transition 0 [get_ports a]\n\
               create_generated_clock -name g -source [get_ports a] -edge_shift {-0.002 0.005 0.004} \
                   -edges {1 2 5} [get_ports b]";
    let sdc = parse_sdc(src, &netlist, &library)?;
    let timing = chronos::sta::TimingConstraints::try_from(&sdc)?;
    assert_eq!(timing.clocks["g"].period, 206.0);
    assert_eq!(timing.clocks["g"].waveform, [8.0, 45.0]);
    Ok(())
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
            "set_input_delay 5 -clock [get_ports in1] [get_ports in1]",
            unexpected(
                "a clock name or [get_clocks ...]",
                "a query for ports or nets",
            ),
            "[get_ports in1]",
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
            "set_clock_sense -positive [get_clocks vclk]",
            unknown("set_clock_sense"),
            "set_clock_sense",
        ),
        (
            "set_load 4 [get_lib_pins INV/A]",
            unknown("get_lib_pins"),
            "get_lib_pins",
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
            "set_input_delay -rising 5 [get_ports in1]",
            flag("set_input_delay", "-rising"),
            "-rising",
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
        // An exception takes none of the flags of the others.
        (
            "set_false_path -comment x -from [get_clocks vclk]",
            flag("set_false_path", "-comment"),
            "-comment",
        ),
        (
            "set_false_path -start -from [get_clocks vclk]",
            flag("set_false_path", "-start"),
            "-start",
        ),
        (
            "set_multicycle_path -throughs [get_nets n1] 2",
            flag("set_multicycle_path", "-throughs"),
            "-throughs",
        ),
        (
            "set_multicycle_path -end -reset_path 2 -from [get_clocks vclk]",
            flag("set_multicycle_path", "-reset_path"),
            "-reset_path",
        ),
        (
            "set_max_delay -setup 5 -from [get_clocks vclk]",
            flag("set_max_delay", "-setup"),
            "-setup",
        ),
        (
            "set_min_delay -start 5 -from [get_clocks vclk]",
            flag("set_min_delay", "-start"),
            "-start",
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
    let clocks_wanted = |found| unexpected("a query for clocks, such as [get_clocks ...]", found);
    let nets_wanted =
        |found| unexpected("a query for ports or nets, such as [get_ports ...]", found);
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
        // Clocks, pins and cells are not net bits, and none of them is a clock.
        (
            "set_propagated_clock [get_ports in1]",
            clocks_wanted("a query for ports or nets"),
            "[get_ports in1]",
        ),
        (
            "set_propagated_clock vclk",
            unexpected("a clock query, such as [get_clocks ...]", "'vclk'"),
            "vclk",
        ),
        (
            "set_load 4 [get_clocks vclk]",
            nets_wanted("a query for clocks"),
            "[get_clocks vclk]",
        ),
        (
            "set_input_delay 5 [get_clocks vclk]",
            nets_wanted("a query for clocks"),
            "[get_clocks vclk]",
        ),
        (
            "set_load 4 [get_pins u1/A]",
            nets_wanted("a query for pins"),
            "[get_pins u1/A]",
        ),
        (
            "set_input_transition 5 [get_pins {u1/A u2/A}]",
            nets_wanted("a query for pins"),
            "[get_pins {u1/A u2/A}]",
        ),
        (
            "set_load 4 [get_cells u1]",
            nets_wanted("a query for cells"),
            "[get_cells u1]",
        ),
        (
            "set_propagated_clock [get_pins u1/A]",
            clocks_wanted("a query for pins"),
            "[get_pins u1/A]",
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

    // The same for a file of exceptions, on the fixture whose cells it names.
    let netlist = chain("reg_to_reg", &library)?;
    let src = "
create_clock -name clk -period 100 [get_ports clk]
set_multicycle_path -setup 2 -from [get_clocks clk] -through [get_pins {ff1/D ff2/D}] -to [get_cells ff2]
set_false_path -rise -fall_from [get_ports din] -fall_through [get_nets n1] -to [all_outputs]
set_max_delay -rise -from [get_clocks clk] 1.5
set_min_delay -fall -from [get_pins ff1/Q] 0.2
";
    assert_eq!(parse_sdc(src, &netlist, &library)?.exceptions.len(), 4);
    let mut cut = 0;
    for (offset, _) in src.char_indices() {
        if let Err(error) = parse_sdc(&src[..offset], &netlist, &library) {
            assert!(error.span.end.offset <= offset, "{error}");
            assert!(!error.to_string().is_empty());
            cut += 1;
        }
    }
    assert!(cut > 0);
    let (_, netlist) = &files[0];

    // Hostile input is refused or read, never panicked on.
    let nested = "set_load 4 [get_nets ".to_owned() + &"[".repeat(10_000);
    let braces = "create_clock -name ".to_owned() + &"{".repeat(100_000);
    let name =
        "set_load 4 [get_ports ".to_owned() + &"{".repeat(100_000) + &"]".repeat(100_000) + "]";
    let flags = "set_input_delay ".to_owned() + &"-".repeat(100_000);
    let comment = "# ".to_owned() + &"x".repeat(100_000);
    let empty = "set_load 4 [get_ports ".to_owned() + &"{ }".repeat(50_000) + "]";
    let selector = "set_false_path -from [get_nets ".to_owned() + &"[".repeat(10_000);
    let multiplier = "set_multicycle_path ".to_owned() + &"9".repeat(100_000);
    let pins = "set_false_path -through [get_pins ".to_owned() + &"{".repeat(100_000);
    for hostile in [
        nested, braces, name, flags, empty, selector, multiplier, pins,
    ] {
        let error = refused(&hostile, netlist, &library);
        assert!(error.is_ok(), "{}", &hostile[..24]);
    }
    let sdc = parse_sdc(&comment, netlist, &library)?;
    assert!(sdc.clocks.is_empty());

    // As many stages as a command writes are stages.
    let stages = "set_false_path ".to_owned() + &"-through [get_nets n1] ".repeat(10_000);
    let sdc = parse_sdc(&stages, netlist, &library)?;
    let [Exception::FalsePath(false_path)] = sdc.exceptions.as_slice() else {
        return Err("one false path".into());
    };
    assert_eq!(false_path.path.through.len(), 10_000);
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

/// A false path on `path`, on both checks and without an edge.
fn false_path(path: chronos::sdc::Path) -> Exception {
    Exception::FalsePath(FalsePath {
        path,
        checks: Checks::Both,
        edge: None,
    })
}

#[test]
fn pins_and_cells_name_instances_and_their_connections() -> R<()> {
    let library = stdcells()?;
    // reg_to_reg declares its instances as ckbuf1, ckbuf2, ff1, u1, ubuf and
    // ff2, and each instance its connections in the order it writes them:
    // ff1 is the instance 2, and ff1/CK, ff1/D and ff1/Q its connections 0,
    // 1 and 2; ff2 is the instance 5 and ubuf, with A and Z, the instance 4.
    let netlist = chain("reg_to_reg", &library)?;
    let src = "
set_false_path -from [get_cells {ckbuf1 ff1}] -through [get_pins {ff1/D ubuf/Z}] -to [get_pins ff2/D]
set_false_path -rise_from [get_cells ff2] -fall_to [get_pins {ff2/CK ff2/Q}]
set_false_path -from [get_cells {ff2 ff1 ff2}] -to [get_pins {ff1/D ff1/D}]
set_false_path -from [get_ports clk] -through [get_nets {n1 n2}] -to [all_outputs]
";
    let sdc = parse_sdc(src, &netlist, &library)?;
    assert_eq!(
        sdc.exceptions,
        [
            false_path(path(
                Some(selector(cells(&[0, 2]))),
                vec![selector(pins(&[(2, 1), (4, 1)]))],
                Some(selector(pins(&[(5, 1)]))),
            )),
            false_path(path(
                Some(Selector {
                    objects: cells(&[5]),
                    edge: Some(Edge::Rise),
                }),
                vec![],
                Some(Selector {
                    objects: pins(&[(5, 0), (5, 2)]),
                    edge: Some(Edge::Fall),
                }),
            )),
            // Each object once, in the order the query names it.
            false_path(path(
                Some(selector(cells(&[5, 2]))),
                vec![],
                Some(selector(pins(&[(2, 1)]))),
            )),
            // Ports, nets and the port collections are net bits.
            false_path(path(
                Some(selector(ports(&netlist, &["clk"]))),
                vec![selector(nets(&netlist, &["n1", "n2"]))],
                Some(selector(ports(&netlist, &["dout"]))),
            )),
        ]
    );

    // An instance named by an escaped identifier is kept without the
    // backslash and the space that end it; the query writes either.
    let netlist = linked(
        "module m(input a, output y);\n  INV \\u1 (.A(a), .ZN(y));\nendmodule\n",
        &library,
    )?;
    for src in [
        "set_false_path -from [get_cells {\\u1 }]",
        "set_false_path -from [get_cells {\\u1}]",
        "set_false_path -from [get_cells u1]",
    ] {
        let sdc = parse_sdc(src, &netlist, &library)?;
        assert_eq!(
            sdc.exceptions,
            [false_path(path(Some(selector(cells(&[0]))), vec![], None))],
            "{src:?}"
        );
    }
    Ok(())
}

#[test]
fn cells_and_pin_lists_preserve_a_linked_leading_backslash() -> R<()> {
    let library = stdcells()?;
    let netlist = linked(
        r"module m(input a, input b, output y, output z);
            INV u1 (.A(a), .ZN(y));
            INV \\u1 (.A(b), .ZN(z));
        endmodule",
        &library,
    )?;
    assert_eq!(netlist.instances[1].name, r"\u1");
    for (query, expected) in [
        (r"get_cells {\u1 u1}", cells(&[1, 0])),
        (r"get_pins {\u1/A \u1/ZN}", pins(&[(1, 0), (1, 1)])),
    ] {
        let src = format!("set_false_path -to [{query}]");
        let sdc = parse_sdc(&src, &netlist, &library)?;
        assert_eq!(
            sdc.exceptions,
            [false_path(path(None, vec![], Some(selector(expected))))],
            "{src}"
        );
    }
    Ok(())
}

#[test]
fn pin_queries_resolve_slashes_in_linked_names() -> R<()> {
    let library = library(
        r#"library (u) {
            time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
            current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
            cell (INV) {
                pin (A) { direction : input; }
                pin ("in/B") { direction : input; }
                pin ("u1/ZN") { direction : input; }
                pin (ZN) { direction : output; }
            }
        }"#,
    )?;
    let netlist = linked(
        r"module m(input a, output y);
            INV \blk/u1 (.A(a), .ZN(y));
            INV blk (.\in/B (a), .\u1/ZN (a));
        endmodule",
        &library,
    )?;
    let sdc = parse_sdc(
        "set_false_path -from [get_cells {blk/u1}] -to [get_pins {blk/u1/A blk/in/B}]",
        &netlist,
        &library,
    )?;
    assert_eq!(
        sdc.exceptions,
        [false_path(path(
            Some(selector(cells(&[0]))),
            vec![],
            Some(selector(pins(&[(0, 0), (1, 0)]))),
        ))]
    );
    // blk/u1's ZN and blk's u1/ZN are distinct connections with the same spelling.
    refused_command(
        &netlist,
        &library,
        "set_false_path -to [get_pins {blk/in/B blk/u1/ZN}]",
        SdcErrorKind::AmbiguousPin {
            name: "blk/u1/ZN".to_owned(),
        },
        "blk/u1/ZN",
        0,
    )?;
    refused_command(
        &netlist,
        &library,
        "set_false_path -to [get_pins {blk/u1/missing}]",
        SdcErrorKind::UnknownPin {
            name: "blk/u1/missing".to_owned(),
        },
        "blk/u1/missing",
        0,
    )?;
    refused_command(
        &netlist,
        &library,
        "set_false_path -to [get_pins {other/u1/A}]",
        SdcErrorKind::UnknownCell {
            name: "other/u1".to_owned(),
        },
        "other/u1",
        0,
    )?;
    Ok(())
}

#[test]
fn unknown_pins_and_cells_are_errors_at_their_names() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let unknown_cell = |name: &str| SdcErrorKind::UnknownCell {
        name: name.to_owned(),
    };
    let unknown_pin = |name: &str| SdcErrorKind::UnknownPin {
        name: name.to_owned(),
    };
    for (command, kind, needle, n) in [
        // The instance of a pin is reported at the instance.
        (
            "set_false_path -from [get_pins nope/A]",
            unknown_cell("nope"),
            "nope",
            0,
        ),
        // A connection the instance does not have, at the pin as written.
        (
            "set_false_path -to [get_pins u1/nope]",
            unknown_pin("u1/nope"),
            "u1/nope",
            0,
        ),
        (
            "set_false_path -through [get_pins {u1/A nope/ZN}]",
            unknown_cell("nope"),
            "nope",
            0,
        ),
        // A net bit is neither a pin nor an instance.
        (
            "set_false_path -through [get_pins n1]",
            unknown_pin("n1"),
            "n1",
            0,
        ),
        (
            "set_false_path -through [get_pins in1]",
            unknown_pin("in1"),
            "in1",
            0,
        ),
        (
            "set_false_path -from [get_cells n1]",
            unknown_cell("n1"),
            "n1",
            0,
        ),
        // A pin is written `instance/pin`.
        (
            "set_false_path -through [get_pins u1.A]",
            unknown_pin("u1.A"),
            "u1.A",
            0,
        ),
        (
            "set_false_path -through [get_pins u1/]",
            unknown_pin("u1/"),
            "u1/",
            0,
        ),
        ("set_load 4 [get_pins u1.A]", unknown_pin("u1.A"), "u1.A", 0),
        (
            "set_false_path -through [get_pins /A]",
            unknown_pin("/A"),
            "/A",
            0,
        ),
        (
            "set_false_path -from [get_cells nope]",
            unknown_cell("nope"),
            "nope",
            0,
        ),
        (
            "set_max_delay 5 -from [get_cells {u1 nope}]",
            unknown_cell("nope"),
            "nope",
            0,
        ),
        // A query names at least one object.
        (
            "set_false_path -from [get_pins]",
            unexpected("a pin name, such as u1/A", "']'"),
            "]",
            0,
        ),
        (
            "set_false_path -from [get_cells]",
            unexpected("a cell name", "']'"),
            "]",
            0,
        ),
        (
            "set_false_path -from [get_pins { }]",
            unexpected("a pin name, such as u1/A", "' '"),
            "{ }",
            0,
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, n)?;
    }
    Ok(())
}

#[test]
fn overlapping_exceptions_keep_their_order_paths_and_qualifiers() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    // The instances in source order are ckbuf1, ckbuf2, ff1, u1, ubuf and
    // ff2, and the connections of each in the order it writes them: ff1/Q is
    // the connection 2 of instance 2, ff2/D the connection 1 of instance 5,
    // and ubuf/Z the connection 1 of instance 4.
    let src = "
create_clock -name clk -period 100 [get_ports clk]
create_clock -name vclk -period 100
set_multicycle_path 2 -from [get_clocks clk] -through [get_pins ff1/D] -to [get_pins ff2/D]
set_false_path -setup -rise_from [get_ports din] -through [get_nets n1] -fall_through [get_pins {ff1/Q ubuf/Z}] -to [get_cells ff2]
set_max_delay -rise 1.5 -from [get_clocks vclk] -to [get_ports dout]
set_multicycle_path -hold 3 -end -fall_from [get_clocks clk] -to [get_clocks vclk]
set_false_path -from [get_clocks vclk] -to [get_clocks clk]
set_min_delay -fall -from [get_pins ff1/Q] -through [get_nets {n1 n2}] -to [get_pins ff2/D] 0.2
set_false_path -from [get_pins ff1/Q] -through [get_nets n1] -through [get_nets n2]
set_false_path -from [get_pins ff1/Q] -through [get_nets n2] -through [get_nets n1]
set_false_path -from [get_pins ff1/Q] -through [get_nets {n1 n2}]
";
    let parsed = parse_sdc(src, &netlist, &library)?;
    let from_q = Some(selector(pins(&[(2, 2)])));
    let expected = vec![
        Exception::MulticyclePath(MulticyclePath {
            path: path(
                Some(selector(clocks(&["clk"]))),
                vec![selector(pins(&[(2, 1)]))],
                Some(selector(pins(&[(5, 1)]))),
            ),
            checks: Checks::Both,
            edge: None,
            reference: None,
            multiplier: 2,
        }),
        Exception::FalsePath(FalsePath {
            path: path(
                Some(Selector {
                    objects: ports(&netlist, &["din"]),
                    edge: Some(Edge::Rise),
                }),
                vec![
                    selector(nets(&netlist, &["n1"])),
                    Selector {
                        objects: pins(&[(2, 2), (4, 1)]),
                        edge: Some(Edge::Fall),
                    },
                ],
                Some(selector(cells(&[5]))),
            ),
            checks: Checks::Setup,
            edge: None,
        }),
        Exception::MaxDelay(PathDelayBound {
            path: path(
                Some(selector(clocks(&["vclk"]))),
                vec![],
                Some(selector(ports(&netlist, &["dout"]))),
            ),
            edge: Some(Edge::Rise),
            value: 1.5,
        }),
        Exception::MulticyclePath(MulticyclePath {
            path: path(
                Some(Selector {
                    objects: clocks(&["clk"]),
                    edge: Some(Edge::Fall),
                }),
                vec![],
                Some(selector(clocks(&["vclk"]))),
            ),
            checks: Checks::Hold,
            edge: None,
            reference: Some(Reference::End),
            multiplier: 3,
        }),
        Exception::FalsePath(FalsePath {
            path: path(
                Some(selector(clocks(&["vclk"]))),
                vec![],
                Some(selector(clocks(&["clk"]))),
            ),
            checks: Checks::Both,
            edge: None,
        }),
        // The number goes after the flags as well as before them.
        Exception::MinDelay(PathDelayBound {
            path: path(
                from_q.clone(),
                vec![selector(nets(&netlist, &["n1", "n2"]))],
                Some(selector(pins(&[(5, 1)]))),
            ),
            edge: Some(Edge::Fall),
            value: 0.2,
        }),
        // Three exceptions on the same path, apart only in their stages, are
        // three exceptions: the stages are distinct and in the order written.
        false_path(path(
            from_q.clone(),
            vec![
                selector(nets(&netlist, &["n1"])),
                selector(nets(&netlist, &["n2"])),
            ],
            None,
        )),
        false_path(path(
            from_q.clone(),
            vec![
                selector(nets(&netlist, &["n2"])),
                selector(nets(&netlist, &["n1"])),
            ],
            None,
        )),
        false_path(path(
            from_q.clone(),
            vec![selector(nets(&netlist, &["n1", "n2"]))],
            None,
        )),
    ];
    assert_eq!(parsed.exceptions, expected);
    assert_eq!(parsed.clocks.len(), 2);

    // Naming both checks or both edges is the same as naming neither, and
    // a continued line is one command.
    let src = "
create_clock -name clk -period 100 [get_ports clk]
set_multicycle_path -setup -hold -rise -fall -rise_to [get_ports dout] \\
    4 -from [get_clocks clk]
set_false_path -hold -setup -rise -fall \\
    -from [get_clocks clk]
";
    let sdc = parse_sdc(src, &netlist, &library)?;
    assert_eq!(
        sdc.exceptions,
        [
            Exception::MulticyclePath(MulticyclePath {
                path: path(
                    Some(selector(clocks(&["clk"]))),
                    vec![],
                    Some(Selector {
                        objects: ports(&netlist, &["dout"]),
                        edge: Some(Edge::Rise),
                    }),
                ),
                checks: Checks::Both,
                edge: None,
                reference: None,
                multiplier: 4,
            }),
            false_path(path(Some(selector(clocks(&["clk"]))), vec![], None)),
        ]
    );

    // The same exceptions, built in Rust, are the same constraints.
    let mut built = Constraints::new(&netlist);
    built.create_clock(Clock {
        sources: vec![net_id(&netlist, "clk")],
        ..Clock::new("clk", 100.0)
    })?;
    built.create_clock(Clock::new("vclk", 100.0))?;
    for exception in expected {
        match exception {
            Exception::FalsePath(exception) => built.set_false_path(exception)?,
            Exception::MulticyclePath(exception) => built.set_multicycle_path(exception)?,
            Exception::MaxDelay(bound) => built.set_max_delay(bound)?,
            Exception::MinDelay(bound) => built.set_min_delay(bound)?,
        }
    }
    assert_eq!(built, parsed);
    Ok(())
}

#[test]
fn exception_delays_are_scaled_once_by_the_units_of_the_library() -> R<()> {
    let mut written = Vec::new();
    for (time, cap, pin, time_factor) in [
        ("1ns", "1, pf", "0.002", 1000.0),
        ("10ps", "100, ff", "0.02", 10.0),
    ] {
        let src = format!(
            "library (u) {{\n  time_unit : \"{time}\"; capacitive_load_unit ({cap}); voltage_unit : \"1V\";\n  current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n  cell (INV) {{ pin (A) {{ direction : input; capacitance : {pin}; }} pin (ZN) {{ direction : output; }} }}\n}}\n"
        );
        let library = library(&src)?;
        assert_eq!(library.units.time.factor(), time_factor);
        let netlist = linked(CHAIN, &library)?;
        // A maximum delay of 500 ps, a minimum delay of 50 ps and one of
        // 12.5 ps before the edge, each written in the units of the library;
        // a multiplier of 3, which is a count and not a time.
        let sdc_src = format!(
            "create_clock -name clk -period {}\nset_max_delay {} -from [get_clocks clk]\nset_min_delay {} -from [get_cells u1]\nset_min_delay {} -to [get_pins u2/A]\nset_multicycle_path 3 -from [get_clocks clk]\n",
            100.0 / time_factor,
            500.0 / time_factor,
            50.0 / time_factor,
            -12.5 / time_factor,
        );
        written.push(sdc_src.clone());
        let sdc = parse_sdc(&sdc_src, &netlist, &library)?;
        let mut bounds = sdc
            .exceptions
            .iter()
            .filter_map(|exception| match exception {
                Exception::MaxDelay(bound) | Exception::MinDelay(bound) => Some(bound.value),
                Exception::FalsePath(_) | Exception::MulticyclePath(_) => None,
            });
        assert_eq!(bounds.next(), Some(500.0), "{time}");
        assert_eq!(bounds.next(), Some(50.0), "{time}");
        assert_eq!(bounds.next(), Some(-12.5), "{time}");
        assert_eq!(bounds.next(), None);
        let [.., Exception::MulticyclePath(multicycle)] = sdc.exceptions.as_slice() else {
            return Err("no multicycle path".into());
        };
        assert_eq!(multicycle.multiplier, 3, "{time}");
    }
    assert_ne!(written[0], written[1]);
    Ok(())
}

#[test]
fn invalid_exceptions_are_errors_at_the_point_of_trouble() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let (end_of_command, end_of_input) = ("end of command", "end of input");
    let no_path = "a path selector, such as -from, -through or -to";
    let query = "an object query, such as [get_ports ...]";
    let flag_wanted = "a flag, such as -from, -through or -to";
    let multiplier = |text: &str| SdcErrorKind::InvalidMultiplier {
        text: text.to_owned(),
    };
    let duplicate = |command: &str, flag: &str| SdcErrorKind::DuplicateFlag {
        command: command.to_owned(),
        flag: flag.to_owned(),
    };
    let unknown_cell = |name: &str| SdcErrorKind::UnknownCell {
        name: name.to_owned(),
    };
    let unknown_pin = |name: &str| SdcErrorKind::UnknownPin {
        name: name.to_owned(),
    };
    for (command, kind, needle, n) in [
        // A command that names no path is refused where it ended.
        (
            "set_false_path\n",
            unexpected(no_path, end_of_command),
            "\n",
            0,
        ),
        (
            "set_false_path -setup\n",
            unexpected(no_path, end_of_command),
            "\n",
            0,
        ),
        (
            "set_multicycle_path 2\n",
            unexpected(no_path, end_of_command),
            "\n",
            0,
        ),
        (
            "set_max_delay 5\n",
            unexpected(no_path, end_of_command),
            "\n",
            0,
        ),
        (
            "set_min_delay -rise -fall 5\n",
            unexpected(no_path, end_of_command),
            "\n",
            0,
        ),
        // A command that names no number is refused there too.
        (
            "set_multicycle_path -from [get_clocks vclk]\n",
            unexpected("a path multiplier", end_of_command),
            "\n",
            0,
        ),
        (
            "set_max_delay -from [get_clocks vclk]\n",
            unexpected("a delay", end_of_command),
            "\n",
            0,
        ),
        // A multiplier is a positive integer.
        (
            "set_multicycle_path 2.5 -from [get_clocks vclk]",
            multiplier("2.5"),
            "2.5",
            0,
        ),
        (
            "set_multicycle_path 0 -from [get_clocks vclk]",
            multiplier("0"),
            "0",
            0,
        ),
        (
            "set_multicycle_path -2 -from [get_clocks vclk]",
            multiplier("-2"),
            "-2",
            0,
        ),
        (
            "set_multicycle_path 1e3 -from [get_clocks vclk]",
            multiplier("1e3"),
            "1e3",
            0,
        ),
        (
            "set_multicycle_path {2 3} -from [get_clocks vclk]",
            multiplier("2 3"),
            "{2 3}",
            0,
        ),
        (
            "set_multicycle_path abc -from [get_clocks vclk]",
            multiplier("abc"),
            "abc",
            0,
        ),
        // A delay is a finite decimal, in the units of the library.
        (
            "set_max_delay abc -from [get_clocks vclk]",
            not_a_number("abc"),
            "abc",
            0,
        ),
        (
            "set_max_delay 1e999 -from [get_clocks vclk]",
            not_a_number("1e999"),
            "1e999",
            0,
        ),
        (
            "set_min_delay 1k -from [get_clocks vclk]",
            not_a_number("1k"),
            "1k",
            0,
        ),
        // An object the netlist does not have, or a clock never defined.
        (
            "set_false_path -from [get_clocks nope]",
            unknown_clock("nope"),
            "nope",
            0,
        ),
        (
            "set_false_path -to [get_ports nothere]",
            unknown_port("nothere"),
            "nothere",
            0,
        ),
        (
            "set_false_path -through [get_nets nothere]",
            unknown_net("nothere"),
            "nothere",
            0,
        ),
        (
            "set_max_delay 5 -from [get_cells nope]",
            unknown_cell("nope"),
            "nope",
            0,
        ),
        (
            "set_min_delay 5 -to [get_pins nope/A]",
            unknown_cell("nope"),
            "nope",
            0,
        ),
        (
            "set_multicycle_path 2 -through [get_pins u1/nope]",
            unknown_pin("u1/nope"),
            "u1/nope",
            0,
        ),
        // The same selector twice is a duplicate.
        (
            "set_false_path -from [get_clocks vclk] -from [get_ports in1]",
            duplicate("set_false_path", "-from"),
            "-from",
            1,
        ),
        (
            "set_false_path -to [get_ports in1] -to [get_ports out1]",
            duplicate("set_false_path", "-to"),
            "-to",
            1,
        ),
        (
            "set_false_path -setup -setup -from [get_clocks vclk]",
            duplicate("set_false_path", "-setup"),
            "-setup",
            1,
        ),
        (
            "set_max_delay -rise -rise 5 -from [get_clocks vclk]",
            duplicate("set_max_delay", "-rise"),
            "-rise",
            1,
        ),
        (
            "set_multicycle_path -start -start 2 -from [get_clocks vclk]",
            duplicate("set_multicycle_path", "-start"),
            "-start",
            1,
        ),
        // Two flags of one family conflict; a path has one start and one end.
        (
            "set_false_path -from [get_clocks vclk] -rise_from [get_ports in1]",
            unexpected(
                "one of -from, -rise_from and -fall_from, not both",
                "'-rise_from'",
            ),
            "-rise_from",
            0,
        ),
        (
            "set_multicycle_path 2 -to [get_ports in1] -fall_to [get_ports out1]",
            unexpected("one of -to, -rise_to and -fall_to, not both", "'-fall_to'"),
            "-fall_to",
            0,
        ),
        (
            "set_multicycle_path -start -end 2 -from [get_clocks vclk]",
            unexpected("one of -start and -end, not both", "'-end'"),
            "-end",
            0,
        ),
        // A selector takes a query, which is all that follows a flag.
        (
            "set_false_path -from in1",
            unexpected(query, "'in1'"),
            "in1",
            0,
        ),
        (
            "set_false_path -from -to [get_clocks vclk]",
            unexpected(query, "'-to'"),
            "-to",
            0,
        ),
        (
            "set_false_path -from\n",
            unexpected(query, end_of_command),
            "\n",
            0,
        ),
        (
            "set_false_path [get_clocks vclk]",
            unexpected(flag_wanted, "a query"),
            "[get_clocks vclk]",
            0,
        ),
        (
            "set_false_path -from [get_clocks vclk] [get_clocks vclk]",
            unexpected(flag_wanted, "a query"),
            "[get_clocks vclk]",
            1,
        ),
        (
            "set_false_path 5",
            unexpected("a flag, or the end of the command", "'5'"),
            "5",
            0,
        ),
        (
            "set_max_delay 5 6 -from [get_clocks vclk]",
            unexpected("the end of the command, which takes one number", "'6'"),
            "6",
            0,
        ),
        (
            "set_multicycle_path -from [get_clocks vclk] 2 3",
            unexpected("the end of the command, which takes one number", "'3'"),
            "3",
            0,
        ),
    ] {
        refused_command(&netlist, &library, command, kind, needle, n)?;
    }

    // At the end of the input, the message says so, and the span is empty.
    for (src, expected) in [
        ("set_false_path", no_path),
        (
            "set_multicycle_path -from [get_clocks vclk]",
            "a path multiplier",
        ),
        ("set_max_delay -from [get_clocks vclk]", "a delay"),
        ("set_false_path -from", query),
    ] {
        let full = format!("create_clock -name vclk -period 100\n{src}");
        let error = refused(&full, &netlist, &library)?;
        assert_eq!(
            error.kind,
            unexpected(expected, end_of_input),
            "{src:?}: {error}"
        );
        assert_eq!(error.span, end(&full), "{src:?}: {error}");
    }
    Ok(())
}

#[test]
fn exception_builders_require_a_selector() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let mut sdc = Constraints::new(&netlist);
    // A selector can be present even when its collection is empty.
    sdc.set_false_path(FalsePath {
        path: path(None, vec![selector(cells(&[]))], None),
        checks: Checks::Hold,
        edge: None,
    })?;
    let original = sdc.exceptions.clone();
    let missing = path(None, vec![], None);
    let bound = PathDelayBound {
        path: missing.clone(),
        edge: None,
        value: 1.0,
    };
    for result in [
        sdc.set_false_path(FalsePath {
            path: missing.clone(),
            checks: Checks::Both,
            edge: None,
        }),
        sdc.set_multicycle_path(MulticyclePath {
            path: missing,
            checks: Checks::Both,
            edge: None,
            reference: None,
            multiplier: 2,
        }),
        sdc.set_max_delay(bound.clone()),
        sdc.set_min_delay(bound),
    ] {
        assert_eq!(result, Err(SdcErrorKind::MissingPathSelector));
    }
    assert_eq!(sdc.exceptions, original);
    Ok(())
}

#[test]
fn an_exception_names_objects_the_netlist_has() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    // inv_chain has four instances, u1 to u4, each with the connections A
    // and ZN, the 0 and the 1.
    let mut sdc = Constraints::new(&netlist);
    sdc.create_clock(Clock::new("vclk", 100.0))?;
    let in1 = net_id(&netlist, "in1");
    let (from, through, to) = (
        |objects| path(Some(selector(objects)), vec![], None),
        |objects| path(None, vec![selector(objects)], None),
        |objects| path(None, vec![], Some(selector(objects))),
    );
    for (found, kind) in [
        (
            sdc.set_false_path(FalsePath {
                path: from(PathObjects::Nets(vec![NetId(99)])),
                checks: Checks::Both,
                edge: None,
            }),
            unknown_net("net bit #99"),
        ),
        (
            sdc.set_multicycle_path(MulticyclePath {
                path: through(clocks(&["nope"])),
                checks: Checks::Both,
                edge: None,
                reference: None,
                multiplier: 2,
            }),
            unknown_clock("nope"),
        ),
        (
            sdc.set_max_delay(PathDelayBound {
                path: to(cells(&[4])),
                edge: None,
                value: 1.0,
            }),
            SdcErrorKind::UnknownCell {
                name: "instance #4".to_owned(),
            },
        ),
        (
            sdc.set_min_delay(PathDelayBound {
                path: from(pins(&[(0, 2)])),
                edge: None,
                value: 1.0,
            }),
            SdcErrorKind::UnknownPin {
                name: "pin #2 of instance #0".to_owned(),
            },
        ),
        (
            sdc.set_min_delay(PathDelayBound {
                path: from(pins(&[(4, 0)])),
                edge: None,
                value: 1.0,
            }),
            SdcErrorKind::UnknownPin {
                name: "pin #0 of instance #4".to_owned(),
            },
        ),
        // A port is not a pin of an instance.
        (
            sdc.set_false_path(FalsePath {
                path: from(PathObjects::Pins(vec![Terminal::Port(in1)])),
                checks: Checks::Both,
                edge: None,
            }),
            SdcErrorKind::UnknownPin {
                name: "in1".to_owned(),
            },
        ),
        (
            sdc.set_false_path(FalsePath {
                path: from(PathObjects::Pins(vec![Terminal::Port(NetId(99))])),
                checks: Checks::Both,
                edge: None,
            }),
            SdcErrorKind::UnknownPin {
                name: "port bit #99".to_owned(),
            },
        ),
        // The multiplier and the bound.
        (
            sdc.set_multicycle_path(MulticyclePath {
                path: from(clocks(&["vclk"])),
                checks: Checks::Both,
                edge: None,
                reference: None,
                multiplier: 0,
            }),
            SdcErrorKind::InvalidMultiplier {
                text: "0".to_owned(),
            },
        ),
        (
            sdc.set_max_delay(PathDelayBound {
                path: from(cells(&[0])),
                edge: None,
                value: f64::INFINITY,
            }),
            not_a_number("inf"),
        ),
        (
            sdc.set_min_delay(PathDelayBound {
                path: from(nets(&netlist, &["in1"])),
                edge: None,
                value: f64::NAN,
            }),
            not_a_number("NaN"),
        ),
    ] {
        assert_eq!(found, Err(kind));
    }
    // A refused exception leaves the constraints as they were.
    assert!(sdc.exceptions.is_empty());

    // What the netlist has is kept, in the order it was added.
    let on_clk = from(clocks(&["vclk"]));
    sdc.set_false_path(FalsePath {
        path: on_clk.clone(),
        checks: Checks::Hold,
        edge: Some(Edge::Fall),
    })?;
    sdc.set_multicycle_path(MulticyclePath {
        path: through(pins(&[(3, 1)])),
        checks: Checks::Setup,
        edge: None,
        reference: Some(Reference::Start),
        multiplier: 5,
    })?;
    sdc.set_max_delay(PathDelayBound {
        path: to(nets(&netlist, &["out1"])),
        edge: None,
        value: -1.0,
    })?;
    sdc.set_min_delay(PathDelayBound {
        path: on_clk,
        edge: Some(Edge::Rise),
        value: 0.0,
    })?;
    assert_eq!(sdc.exceptions.len(), 4);
    assert!(matches!(
        &sdc.exceptions[..],
        [
            Exception::FalsePath(_),
            Exception::MulticyclePath(MulticyclePath {
                multiplier: 5,
                reference: Some(Reference::Start),
                ..
            }),
            Exception::MaxDelay(PathDelayBound { value: -1.0, .. }),
            Exception::MinDelay(PathDelayBound { value: 0.0, .. }),
        ]
    ));
    Ok(())
}

/// A latency with the early and the late values `[rise, fall]` of the
/// clock's source, each `None` where no command set it.
fn latency(min: Option<[Option<f64>; 2]>, max: Option<[Option<f64>; 2]>) -> Latency {
    let bound =
        |values: Option<[Option<f64>; 2]>| values.map(|[rise, fall]| RiseFall { rise, fall });
    Latency(MinMax {
        min: bound(min),
        max: bound(max),
    })
}

/// A latency set to `value` on both edges, or not set.
fn set(values: Option<(f64, f64)>) -> Option<[Option<f64>; 2]> {
    values.map(|(rise, fall)| [Some(rise), Some(fall)])
}

#[test]
fn a_latency_command_sets_the_analyses_and_edges_it_names() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let prefix = "create_clock -name clk -period 100 [get_ports clk]\n";
    let clock = |commands: &str| {
        parse_sdc(&format!("{prefix}{commands}\n"), &netlist, &library)
            .map(|sdc| sdc.clock("clk").ok_or("clk").map(|clock| clock.latency))
    };
    let unset = latency(None, None);
    let both = |value| set(Some((value, value)));

    // The analyses and the edges a command names, and no others, until a
    // command names them.
    assert_eq!(
        clock("set_clock_latency -source -min -rise 6 [get_clocks clk]")??,
        ClockLatency {
            source: latency(Some([Some(6.0), None]), None),
            network: unset,
        }
    );
    assert_eq!(
        clock("set_clock_latency [get_clocks clk] -source -late -fall 10")??,
        ClockLatency {
            source: latency(None, Some([None, Some(10.0)])),
            network: unset,
        }
    );
    // Naming both edges is naming neither: both are set.
    assert_eq!(
        clock("set_clock_latency -source -rise -fall 7 [get_clocks clk]")??,
        ClockLatency {
            source: latency(both(7.0), both(7.0)),
            network: unset,
        }
    );

    // A later command replaces what an earlier one set where they overlap
    // and leaves the rest: the analyses and the edges are kept apart.
    assert_eq!(
        clock(
            "set_clock_latency -source -min -rise 6 [get_clocks clk]\n\n\
             set_clock_latency -source -max -fall 10 [get_clocks clk]\n\n\
             set_clock_latency -source -rise -max 8 [get_clocks clk]\n\n\
             set_clock_latency -source -min -fall 5 [get_clocks clk]"
        )??,
        ClockLatency {
            source: latency(Some([Some(6.0), Some(5.0)]), Some([Some(8.0), Some(10.0)])),
            network: unset,
        }
    );
    // Without -source the latency is the network's. A network latency can
    // select an operating condition and an edge.
    assert_eq!(
        clock(
            "set_clock_latency -source 1 [get_clocks clk]\n\n\
             set_clock_latency 3 [get_clocks clk]\n\n\
             set_clock_latency -rise -fall 4 [get_clocks clk]\n\n\
             set_clock_latency -min -fall 5 [get_clocks clk]"
        )??,
        ClockLatency {
            source: latency(both(1.0), both(1.0)),
            network: latency(Some([Some(4.0), Some(5.0)]), both(4.0)),
        }
    );

    // A latency of zero is a set value.
    assert_eq!(
        clock("set_clock_latency -source 0 [get_clocks clk]")??,
        ClockLatency {
            source: latency(both(0.0), both(0.0)),
            network: unset,
        }
    );
    Ok(())
}

#[test]
fn an_uncertainty_command_sets_the_checks_it_names() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let prefix = "create_clock -name clk -period 100 [get_ports clk]\n";
    let clock = |commands: &str| {
        parse_sdc(&format!("{prefix}{commands}\n"), &netlist, &library)
            .map(|sdc| sdc.clock("clk").ok_or("clk").map(|clock| clock.uncertainty))
    };

    // The setup uncertainty is the late bound and the hold uncertainty the
    // early one; a command that names neither sets both.
    assert_eq!(
        clock("set_clock_uncertainty -setup 5 [get_clocks clk]")??,
        MinMax {
            min: None,
            max: Some(5.0)
        }
    );
    assert_eq!(
        clock("set_clock_uncertainty -hold 7 [get_clocks clk]")??,
        MinMax {
            min: Some(7.0),
            max: None
        }
    );
    assert_eq!(
        clock("set_clock_uncertainty 9 [get_clocks clk]")??,
        both(9.0)
    );
    assert_eq!(
        clock("set_clock_uncertainty -setup [get_clocks clk] 9 -hold")??,
        both(9.0)
    );
    // A later command replaces what an earlier one set on the checks it
    // names and leaves the other.
    assert_eq!(
        clock(
            "set_clock_uncertainty 5 [get_clocks clk]\n\n\
             set_clock_uncertainty -setup 7 [get_clocks clk]\n\n\
             set_clock_uncertainty -hold 3 [get_clocks clk]"
        )??,
        MinMax {
            min: Some(3.0),
            max: Some(7.0)
        }
    );
    Ok(())
}

#[test]
fn a_port_target_is_the_clock_defined_on_the_port() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let clk = net_id(&netlist, "clk");
    let src = "
        create_clock -name clk -period 100 [get_ports clk]
        set_clock_latency -source 8 [get_ports clk]
        set_clock_latency -min -rise 3 [get_ports clk]
        set_clock_uncertainty -setup 5 [get_ports clk]
        set_clock_uncertainty -hold 7 [get_clocks clk]
    ";
    let sdc = parse_sdc(src, &netlist, &library)?;
    let clock = sdc.clock("clk").ok_or("clk")?;
    // The latency stated on the port is the clock's own.
    assert_eq!(
        clock.latency,
        ClockLatency {
            source: latency(set(Some((8.0, 8.0))), set(Some((8.0, 8.0)))),
            network: latency(Some([Some(3.0), None]), None),
        }
    );
    // The uncertainty stated on the port is kept apart from the clock's.
    assert_eq!(
        clock.uncertainty,
        MinMax {
            min: Some(7.0),
            max: None
        }
    );
    assert_eq!(
        sdc.port(clk).ok_or("clk")?.clock_uncertainty,
        MinMax {
            min: None,
            max: Some(5.0)
        }
    );
    assert_eq!(
        sdc.clocks_from(clk)
            .map(|clock| clock.name.as_str())
            .collect::<Vec<_>>(),
        ["clk"]
    );
    assert!(sdc.clocks_from(net_id(&netlist, "din")).next().is_none());
    // The methods the reader uses build the same constraints in Rust.
    let mut built = Constraints::new(&netlist);
    built.create_clock(Clock {
        sources: vec![clk],
        ..Clock::new("clk", 100.0)
    })?;
    built.set_clock_latency("clk", true, None, None, 8.0)?;
    built.set_clock_latency("clk", false, Some(Bound::Min), Some(Edge::Rise), 3.0)?;
    built.set_port_clock_uncertainty(clk, Some(Bound::Max), 5.0)?;
    built.set_clock_uncertainty("clk", Some(Bound::Min), 7.0)?;
    assert_eq!(built.clock("clk"), sdc.clock("clk"));
    assert_eq!(built.port(clk), sdc.port(clk));
    assert_eq!(
        built.set_port_clock_uncertainty(net_id(&netlist, "din"), None, 1.0),
        Err(SdcErrorKind::NotAClockSource {
            port: "din".to_owned()
        })
    );
    Ok(())
}

#[test]
fn a_latency_or_uncertainty_needs_a_clock_on_a_port_and_a_number() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let prefix = "create_clock -name clk -period 100 [get_ports clk]\n";
    // A port no clock is defined on, an output port, and a net bit.
    for query in [
        "[get_ports din]",
        "[get_ports dout]",
        "[all_inputs]",
        "[get_nets clk]",
    ] {
        for command in [
            "set_clock_latency -source 1",
            "set_clock_latency 1",
            "set_clock_uncertainty 1",
        ] {
            let src = format!("{prefix}{command} {query}\n");
            let error = refused(&src, &netlist, &library)?;
            let port = if query == "[all_inputs]" {
                "clk"
            } else {
                query
                    .trim_matches(|c| c == '[' || c == ']')
                    .strip_prefix("get_ports ")
                    .unwrap_or("")
            };
            let kind = if query == "[get_nets clk]" {
                unexpected(
                    "a query for clocks or ports, such as [get_clocks ...]",
                    "a query for ports or nets",
                )
            } else if port == "clk" {
                SdcErrorKind::NotAClockSource {
                    port: "din".to_owned(),
                }
            } else {
                SdcErrorKind::NotAClockSource {
                    port: port.to_owned(),
                }
            };
            let span = span_of(&src, query, 0)?;
            let chronos::sdc::SdcError {
                kind: found,
                span: at,
            } = &error;
            assert_eq!((found, *at), (&kind, span), "{command} {query}: {error}");
        }
    }
    // A clock that is not defined.
    let error = refused(
        &format!("{prefix}set_clock_latency 1 [get_clocks nope]\n"),
        &netlist,
        &library,
    )?;
    assert_eq!(
        error.kind,
        SdcErrorKind::UnknownClock {
            name: "nope".to_owned()
        }
    );
    // A number that is not one.
    let src = format!("{prefix}set_clock_latency -source x [get_clocks clk]\n");
    let error = refused(&src, &netlist, &library)?;
    assert_eq!(
        error.kind,
        SdcErrorKind::NotANumber {
            text: "x".to_owned()
        }
    );
    assert_eq!(error.span, span_of(&src, "x", 0)?);
    Ok(())
}

#[test]
fn clock_command_errors_point_at_the_token_at_fault() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let prefix = "create_clock -name clk -period 100 [get_ports clk]\n";
    let flag = |command: &str, flag: &str| SdcErrorKind::UnknownFlag {
        command: command.to_owned(),
        flag: flag.to_owned(),
    };
    let duplicate = |command: &str, flag: &str| SdcErrorKind::DuplicateFlag {
        command: command.to_owned(),
        flag: flag.to_owned(),
    };
    let query_for = |found: &str| {
        unexpected(
            "a query for clocks or ports, such as [get_clocks ...]",
            found,
        )
    };
    // The command, the error, the text at fault and which occurrence of it.
    for (command, kind, needle, nth) in [
        (
            "set_clock_latency -source -bogus 1 [get_clocks clk]",
            flag("set_clock_latency", "-bogus"),
            "-bogus",
            0,
        ),
        (
            "set_clock_latency -setup 1 [get_clocks clk]",
            flag("set_clock_latency", "-setup"),
            "-setup",
            0,
        ),
        (
            "set_clock_uncertainty -source 1 [get_clocks clk]",
            flag("set_clock_uncertainty", "-source"),
            "-source",
            0,
        ),
        (
            "set_clock_uncertainty -min 1 [get_clocks clk]",
            flag("set_clock_uncertainty", "-min"),
            "-min",
            0,
        ),
        // A latency is not stated between two clocks, and an uncertainty
        // between them names one selector of each side.
        (
            "set_clock_latency -from clk 5",
            flag("set_clock_latency", "-from"),
            "-from",
            0,
        ),
        (
            "set_clock_uncertainty -from clk 5",
            unexpected("-to with -from", "'-from'"),
            "-from",
            0,
        ),
        (
            "set_clock_uncertainty -to clk 5",
            unexpected("-from with -to", "'-to'"),
            "-to",
            0,
        ),
        (
            "set_clock_uncertainty -from nope -to clk 5",
            SdcErrorKind::UnknownClock {
                name: "nope".to_owned(),
            },
            "nope",
            0,
        ),
        (
            "set_clock_uncertainty -from clk -to [get_clocks nope] 5",
            SdcErrorKind::UnknownClock {
                name: "nope".to_owned(),
            },
            "nope",
            0,
        ),
        (
            "set_clock_uncertainty -rise_from clk 5",
            unexpected("-to with -from", "'-rise_from'"),
            "-rise_from",
            0,
        ),
        (
            "set_clock_uncertainty -fall_to clk 5",
            unexpected("-from with -to", "'-fall_to'"),
            "-fall_to",
            0,
        ),
        (
            "set_clock_uncertainty -rise_from clk -rise_from clk -to clk 5",
            duplicate("set_clock_uncertainty", "-rise_from"),
            "-rise_from",
            1,
        ),
        (
            "set_clock_uncertainty -from clk -to clk -to clk 5",
            duplicate("set_clock_uncertainty", "-to"),
            "-to",
            1,
        ),
        (
            "set_clock_uncertainty -from clk -fall_from clk -to clk 5",
            unexpected(
                "one of -from, -rise_from and -fall_from, not both",
                "'-fall_from'",
            ),
            "-fall_from",
            0,
        ),
        (
            "set_clock_uncertainty -from clk -rise_to clk -fall_to clk 5",
            unexpected("one of -to, -rise_to and -fall_to, not both", "'-fall_to'"),
            "-fall_to",
            0,
        ),
        (
            "set_clock_uncertainty -rise_from nope -to clk 5",
            SdcErrorKind::UnknownClock {
                name: "nope".to_owned(),
            },
            "nope",
            0,
        ),
        (
            "set_clock_uncertainty -from clk -fall_to [get_clocks nope] 5",
            SdcErrorKind::UnknownClock {
                name: "nope".to_owned(),
            },
            "nope",
            0,
        ),
        (
            "set_clock_latency -rise_from clk 5",
            flag("set_clock_latency", "-rise_from"),
            "-rise_from",
            0,
        ),
        // Two analyses of one latency conflict, and a flag twice.
        (
            "set_clock_latency -source -min -max 6 [get_clocks clk]",
            unexpected("one of -min and -max, not both", "'-max'"),
            "-max",
            0,
        ),
        (
            "set_clock_latency -early 10 [get_clocks clk]",
            unexpected("-source with -early or -late", "'-early'"),
            "-early",
            0,
        ),
        (
            "set_clock_latency 10 [get_clocks clk] -late",
            unexpected("-source with -early or -late", "'-late'"),
            "-late",
            0,
        ),
        (
            "set_clock_latency -early -source -late 6 [get_clocks clk]",
            unexpected("one of -early and -late, not both", "'-late'"),
            "-late",
            0,
        ),
        (
            "set_clock_latency -early -early -source 6 [get_clocks clk]",
            duplicate("set_clock_latency", "-early"),
            "-early",
            1,
        ),
        (
            "set_clock_latency -source -min -late 6 [get_clocks clk]",
            unexpected("a source latency for -min -early or -max -late", "'-late'"),
            "-late",
            0,
        ),
        (
            "set_clock_latency -early -max -source 6 [get_clocks clk]",
            unexpected("a source latency for -min -early or -max -late", "'-max'"),
            "-max",
            0,
        ),
        (
            "set_clock_latency -source -source 6 [get_clocks clk]",
            duplicate("set_clock_latency", "-source"),
            "-source",
            1,
        ),
        (
            "set_clock_latency -rise -rise 6 [get_clocks clk]",
            duplicate("set_clock_latency", "-rise"),
            "-rise",
            1,
        ),
        (
            "set_clock_uncertainty -setup -setup 6 [get_clocks clk]",
            duplicate("set_clock_uncertainty", "-setup"),
            "-setup",
            1,
        ),
        // One number and one query, and no more.
        (
            "set_clock_latency 6 7 [get_clocks clk]",
            unexpected("an object query, such as [get_ports ...]", "'7'"),
            "7",
            0,
        ),
        (
            "set_clock_latency 6",
            unexpected(
                "a query for clocks or ports, such as [get_clocks ...]",
                "end of command",
            ),
            "",
            0,
        ),
        (
            "set_clock_latency [get_clocks clk]",
            unexpected("a number", "end of command"),
            "",
            0,
        ),
        (
            "set_clock_latency -source",
            unexpected("a number", "end of command"),
            "",
            0,
        ),
        (
            "set_clock_uncertainty 6 [get_clocks clk] [get_ports clk]",
            unexpected(
                "the end of the command, which takes one number and one query",
                "a second query",
            ),
            "[get_ports clk]",
            0,
        ),
        (
            "set_clock_latency 6 [get_cells u1]",
            query_for("a query for cells"),
            "[get_cells u1]",
            0,
        ),
        (
            "set_clock_latency 6 [get_pins u1/A]",
            query_for("a query for pins"),
            "[get_pins u1/A]",
            0,
        ),
        (
            "set_clock_transition 6 [get_ports clk]",
            unexpected(
                "a query for clocks, such as [get_clocks ...]",
                "a query for ports or nets",
            ),
            "[get_ports clk]",
            0,
        ),
    ] {
        let line_break = if command.ends_with('\n') { "" } else { "\n" };
        let src = format!("{prefix}{command}{line_break}");
        let error = match parse_sdc(&src, &netlist, &library) {
            Err(error) => error,
            Ok(_) => panic!("parsed without an error: {command:?}"),
        };
        assert_eq!(error.kind, kind, "{command:?}: {error}");
        // The command starts one line and `prefix.len()` bytes into the
        // source; an empty needle is the line break that ends the command.
        let shift = |pos: Pos| Pos {
            line: pos.line + 1,
            col: pos.col,
            offset: pos.offset + prefix.len(),
        };
        let expected = if needle.is_empty() {
            let at = shift(pos_at(command, command.len()));
            Span::new(
                at,
                Pos {
                    line: at.line + 1,
                    col: 1,
                    offset: at.offset + 1,
                },
            )
        } else {
            let found = span_of(command, needle, nth)?;
            Span::new(shift(found.start), shift(found.end))
        };
        assert_eq!(error.span, expected, "{command:?}: {error}");
        if !needle.is_empty() {
            assert_eq!(text_at(&src, error.span)?, needle, "{command:?}: {error}");
        }
    }
    Ok(())
}

/// The factors of both paths and both kinds of delay: `factor` everywhere.
fn everywhere(factor: f64) -> PathDerate {
    PathDerate {
        clock: DelayDerate {
            cell: factor,
            net: factor,
        },
        data: DelayDerate {
            cell: factor,
            net: factor,
        },
        check: 1.0,
    }
}

#[test]
fn a_timing_derate_sets_what_it_names_and_leaves_the_rest() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    // A command that names neither path sets both, and one that names
    // neither kind of delay sets both, as OpenSTA 3.1.0 does.
    let sdc = parse_sdc("set_timing_derate -late 1.1", &netlist, &library)?;
    assert_eq!(
        sdc.derate,
        TimingDerate {
            early: PathDerate::default(),
            late: everywhere(1.1),
            ..TimingDerate::default()
        }
    );
    let sdc = parse_sdc(
        "set_timing_derate -early -clock -net_delay 0.9",
        &netlist,
        &library,
    )?;
    assert_eq!(
        sdc.derate,
        TimingDerate {
            early: PathDerate {
                clock: DelayDerate {
                    cell: 1.0,
                    net: 0.9
                },
                data: DelayDerate::default(),
                check: 1.0,
            },
            late: PathDerate::default(),
            ..TimingDerate::default()
        }
    );
    // The factor is dimensionless and read in any decimal form.
    for text in ["1.1", "1.10", "1.1e0", "11e-1"] {
        let sdc = parse_sdc(
            &format!("set_timing_derate -late -data {text}"),
            &netlist,
            &library,
        )?;
        assert_eq!(
            sdc.derate.late.data,
            DelayDerate {
                cell: 1.1,
                net: 1.1
            },
            "{text}"
        );
    }

    // Repeated settings coexist: a later command replaces what an earlier
    // one set on the paths and kinds of delay it names, and leaves the rest.
    let sdc = parse_sdc(
        "set_timing_derate -late -cell_delay 1.1\nset_timing_derate -late -clock -cell_delay 1.2\nset_timing_derate -late -net_delay 1.3\nset_timing_derate -early -cell_delay 0.9\nset_timing_derate -early -data -cell_delay 0.95",
        &netlist,
        &library,
    )?;
    assert_eq!(
        sdc.derate,
        TimingDerate {
            early: PathDerate {
                clock: DelayDerate {
                    cell: 0.9,
                    net: 1.0
                },
                data: DelayDerate {
                    cell: 0.95,
                    net: 1.0
                },
                check: 1.0,
            },
            late: PathDerate {
                clock: DelayDerate {
                    cell: 1.2,
                    net: 1.3
                },
                data: DelayDerate {
                    cell: 1.1,
                    net: 1.3
                },
                check: 1.0,
            },
            ..TimingDerate::default()
        }
    );

    // Built in Rust, a setting for both analyses at once.
    let mut sdc = Constraints::new(&netlist);
    sdc.set_timing_derate(None, false, true, true, false, 1.05)?;
    assert_eq!(
        sdc.derate,
        TimingDerate {
            early: PathDerate {
                clock: DelayDerate::default(),
                data: DelayDerate {
                    cell: 1.05,
                    net: 1.0
                },
                check: 1.0,
            },
            late: PathDerate {
                clock: DelayDerate::default(),
                data: DelayDerate {
                    cell: 1.05,
                    net: 1.0
                },
                check: 1.0,
            },
            ..TimingDerate::default()
        }
    );
    assert_eq!(
        sdc.set_timing_derate(Some(Bound::Max), true, false, false, true, f64::NAN),
        Err(SdcErrorKind::InvalidDerate {
            text: "NaN".to_owned()
        })
    );
    assert_eq!(
        sdc.set_timing_derate(Some(Bound::Max), true, false, false, true, f64::INFINITY),
        Err(SdcErrorKind::InvalidDerate {
            text: "inf".to_owned()
        })
    );
    Ok(())
}

#[test]
fn a_timing_derate_on_objects_or_checks_sets_them_alone() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let cell = |name: &str| {
        netlist
            .instances
            .iter()
            .position(|instance| instance.name == name)
            .ok_or_else(|| format!("no instance {name}"))
    };
    let net = |name: &str| {
        netlist
            .nets
            .iter()
            .position(|bit| bit.name == name)
            .map(NetId)
            .ok_or_else(|| format!("no net {name}"))
    };
    let both = |factor| LocalDerate {
        clock: Some(factor),
        data: Some(factor),
        check: None,
    };

    let sdc = parse_sdc(
        "set_timing_derate -late 1.2 [get_cells {u1 ubuf}]\nset_timing_derate -early -net_delay 0.8 [get_nets {n1 n2}]\nset_timing_derate -late -data 1.3 [get_cells u1]",
        &netlist,
        &library,
    )?;
    // Nothing design-wide is set.
    assert_eq!(sdc.derate.early, PathDerate::default());
    assert_eq!(sdc.derate.late, PathDerate::default());
    let late = |local| ObjectDerate {
        late: local,
        ..ObjectDerate::default()
    };
    let u1 = LocalDerate {
        data: Some(1.3),
        ..both(1.2)
    };
    assert_eq!(
        sdc.derate.instances,
        [(cell("u1")?, late(u1)), (cell("ubuf")?, late(both(1.2)))]
            .into_iter()
            .collect()
    );
    let early = ObjectDerate {
        early: both(0.8),
        ..ObjectDerate::default()
    };
    assert_eq!(
        sdc.derate.nets,
        [(net("n1")?, early), (net("n2")?, early)]
            .into_iter()
            .collect()
    );

    // -cell_check alone leaves every delay as it was; with -clock beside a
    // delay it sets no check, which belongs to the data paths.
    let sdc = parse_sdc(
        "set_timing_derate -early -cell_check 0.9\nset_timing_derate -late -data -cell_check 1.1\nset_timing_derate -late -cell_check 1.4 [get_cells ff2]\nset_timing_derate -early -clock -cell_check -cell_delay 0.7 [get_cells ff1]",
        &netlist,
        &library,
    )?;
    assert_eq!((sdc.derate.early.check, sdc.derate.late.check), (0.9, 1.1));
    assert_eq!(sdc.derate.early.data, DelayDerate::default());
    assert_eq!(sdc.derate.late.data, DelayDerate::default());
    let ff2 = LocalDerate {
        check: Some(1.4),
        ..LocalDerate::default()
    };
    assert_eq!(sdc.derate.instances[&cell("ff2")?], late(ff2));
    let ff1 = LocalDerate {
        clock: Some(0.7),
        ..LocalDerate::default()
    };
    assert_eq!(sdc.derate.instances[&cell("ff1")?].early, ff1);

    // A list that fails to resolve sets nothing, design-wide or local.
    let mut sdc = Constraints::new(&netlist);
    assert!(sdc
        .set_cell_derate(&[0, 999], None, false, false, true, false, 1.1)
        .is_err());
    assert!(sdc
        .set_net_derate(&[NetId(999)], None, false, false, 1.1)
        .is_err());
    assert_eq!(sdc.derate, TimingDerate::default());
    for command in [
        "set_timing_derate -late 1.1 [get_cells {u1 nothing}]",
        "set_timing_derate -late 1.1 [get_nets nothing]",
        "set_timing_derate -late 1.1 [get_cells {}]",
    ] {
        assert!(parse_sdc(command, &netlist, &library).is_err(), "{command}");
    }
    // A query can name a library cell with no instance in this netlist.
    let sdc = parse_sdc(
        "set_timing_derate -late 1.2 [get_lib_cells chronos_test_stdcells/BUF chronos_test_stdcells/NAND2]",
        &netlist,
        &library,
    )?;
    let cells = &sdc.derate.lib_cells[&library.name];
    assert_eq!(cells.len(), 2);
    assert_eq!(cells["BUF"], late(both(1.2)));
    assert_eq!(cells["NAND2"], late(both(1.2)));
    assert!(sdc.derate.instances.is_empty());
    Ok(())
}

#[test]
fn a_timing_derate_refuses_what_it_does_not_read_at_the_argument() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let unsupported = |what| SdcErrorKind::UnsupportedDerate {
        command: "set_timing_derate".to_owned(),
        what,
    };
    let unknown = |flag: &str| SdcErrorKind::UnknownFlag {
        command: "set_timing_derate".to_owned(),
        flag: flag.to_owned(),
    };
    for (command, kind, needle, nth) in [
        // Exactly one of -early and -late, as OpenSTA 3.1.0 requires.
        (
            "set_timing_derate -late -early -cell_delay 1.1",
            SdcErrorKind::Unexpected {
                expected: "one of -early and -late, not both".to_owned(),
                found: "'-early'".to_owned(),
            },
            "-early",
            0,
        ),
        (
            "set_timing_derate -late -cell_delay",
            SdcErrorKind::Unexpected {
                expected: "a derate factor".to_owned(),
                found: "end of input".to_owned(),
            },
            "",
            0,
        ),
        // What an object list cannot be, and what its kind of object has not.
        (
            "set_timing_derate -late -net_delay 1.1 [get_cells u1]",
            unsupported("-net_delay on cells"),
            "-net_delay",
            0,
        ),
        (
            "set_timing_derate -late -net_delay 1.1 [get_lib_cells chronos_test_stdcells/BUF]",
            unsupported("-net_delay on cells"),
            "-net_delay",
            0,
        ),
        (
            "set_timing_derate -late -cell_delay 1.1 [get_nets n1]",
            unsupported("-cell_delay on nets"),
            "-cell_delay",
            0,
        ),
        (
            "set_timing_derate -late -cell_check 1.1 [get_nets n1]",
            unsupported("-cell_check on nets"),
            "-cell_check",
            0,
        ),
        (
            "set_timing_derate -late -clock -cell_check 1.1",
            unsupported("-cell_check on the clock paths alone"),
            "-cell_check",
            0,
        ),
        (
            "set_timing_derate -late 1.1 [get_ports din]",
            unsupported("a list of ports"),
            "[get_ports din]",
            0,
        ),
        (
            "set_timing_derate -late 1.1 [get_pins u1/A]",
            unsupported("a list of pins"),
            "[get_pins u1/A]",
            0,
        ),
        (
            "set_timing_derate -late 1.1 [all_clocks]",
            unsupported("a list of clocks"),
            "[all_clocks]",
            0,
        ),
        (
            "set_timing_derate -late 1.1 [get_cells u1] [get_cells ubuf]",
            unsupported("a second object list"),
            "[get_cells ubuf]",
            0,
        ),
        (
            "set_timing_derate -late -cell_delay 1.1 1.2",
            unsupported("an object named outside a derate query"),
            "1.2",
            0,
        ),
        // A flag the command has no -min or -max, and no -static.
        (
            "set_timing_derate -max -cell_delay 1.1",
            unknown("-max"),
            "-max",
            0,
        ),
        (
            "set_timing_derate -late -static -cell_delay 1.1",
            unknown("-static"),
            "-static",
            0,
        ),
        (
            "set_timing_derate -late -cell_delay -cell_delay 1.1",
            SdcErrorKind::DuplicateFlag {
                command: "set_timing_derate".to_owned(),
                flag: "-cell_delay".to_owned(),
            },
            "-cell_delay",
            1,
        ),
        (
            "set_timing_derate -late -cell_delay abc",
            SdcErrorKind::NotANumber {
                text: "abc".to_owned(),
            },
            "abc",
            0,
        ),
        // A factor is positive: OpenSTA 3.1.0 takes a negative or a zero
        // one, and a delay cannot change sign or vanish under a margin.
        (
            "set_timing_derate -late -cell_delay -0.5",
            SdcErrorKind::InvalidDerate {
                text: "-0.5".to_owned(),
            },
            "-0.5",
            0,
        ),
        (
            "set_timing_derate -late 0 [get_lib_cells chronos_test_stdcells/BUF]",
            SdcErrorKind::InvalidDerate {
                text: "0".to_owned(),
            },
            "0",
            0,
        ),
        (
            "set_timing_derate -early 0",
            SdcErrorKind::InvalidDerate {
                text: "0".to_owned(),
            },
            "0",
            0,
        ),
    ] {
        let error = refused(command, &netlist, &library)?;
        assert_eq!(error.kind, kind, "{command:?}: {error}");
        let expected = if needle.is_empty() {
            end(command)
        } else {
            span_of(command, needle, nth)?
        };
        assert_eq!(error.span, expected, "{command:?}: {error}");
        if !needle.is_empty() {
            assert_eq!(
                text_at(command, error.span)?,
                needle,
                "{command:?}: {error}"
            );
        }
        assert_eq!(
            error.to_string(),
            format!("{}: {}", error.span.start, error.kind)
        );
    }

    for invalid in ["BUF", "chronos_test_stdcells/UNKNOWN", "other/BUF"] {
        let command = format!(
            "set_timing_derate -late 1.1 [get_lib_cells {{chronos_test_stdcells/INV {invalid}}}]"
        );
        let error = refused(&command, &netlist, &library)?;
        assert_eq!(
            error.kind,
            SdcErrorKind::UnknownLibCell {
                name: invalid.to_owned()
            }
        );
        assert_eq!(text_at(&command, error.span)?, invalid);
    }

    // Neither -early nor -late is refused at the end of the command, and a
    // later command is checked like an earlier one.
    for command in ["set_timing_derate -cell_delay 1.1", "set_timing_derate 1.1"] {
        let error = refused(command, &netlist, &library)?;
        assert!(
            matches!(
                &error.kind,
                SdcErrorKind::Unexpected { expected, found }
                    if expected == "-early or -late" && found == "end of input"
            ),
            "{command:?}: {error}"
        );
        assert_eq!(error.span, end(command), "{command:?}: {error}");
    }
    let src = "set_timing_derate -late -cell_delay 1.1\nset_timing_derate -early 0";
    let error = refused(src, &netlist, &library)?;
    assert_eq!(
        error.kind,
        SdcErrorKind::InvalidDerate {
            text: "0".to_owned()
        }
    );
    assert_eq!(text_at(src, error.span)?, "0");
    Ok(())
}

#[test]
fn set_disable_timing_selects_instances_arcs_pins_and_ports() -> R<()> {
    let library = stdcells()?;
    let netlist = linked(
        "module top(input a, input b, output y);
         NAND2 u1(.A(a), .B(b), .ZN(y)); endmodule",
        &library,
    )?;
    let sdc = parse_sdc(
        "set_disable_timing [get_cells u1]
         set_disable_timing -to ZN -from A [get_cells u1]
         set_disable_timing [get_pins {u1/B u1/ZN}]
         set_disable_timing [get_ports a]
         set_disable_timing [get_ports a]",
        &netlist,
        &library,
    )?;
    let pin = |pin| DisabledTiming::Terminal(Terminal::Pin { instance: 0, pin });
    assert_eq!(
        sdc.disabled,
        [
            DisabledTiming::Instance(0),
            DisabledTiming::Arc {
                instance: 0,
                from: "A".to_owned(),
                to: "ZN".to_owned()
            },
            pin(1),
            pin(2),
            DisabledTiming::Terminal(Terminal::Port(net_id(&netlist, "a"))),
        ]
    );
    Ok(())
}

#[test]
fn set_disable_timing_names_what_it_cannot_select() -> R<()> {
    let library = stdcells()?;
    let netlist = linked(
        "module top(input a, input b, output y);
         NAND2 u1(.A(a), .B(b), .ZN(y)); endmodule",
        &library,
    )?;
    let no_arc = |from: &str, to: &str| SdcErrorKind::NoTimingArc {
        instance: "u1".to_owned(),
        from: from.to_owned(),
        to: to.to_owned(),
    };
    let unknown_pin = |name: &str| SdcErrorKind::UnknownPin {
        name: name.to_owned(),
    };
    for (command, kind) in [
        (
            "set_disable_timing [get_cells u9]",
            SdcErrorKind::UnknownCell { name: "u9".into() },
        ),
        ("set_disable_timing [get_pins u1/C]", unknown_pin("u1/C")),
        ("set_disable_timing [get_ports p]", unknown_port("p")),
        (
            "set_disable_timing -from C -to ZN [get_cells u1]",
            unknown_pin("u1/C"),
        ),
        (
            "set_disable_timing -from A -to Q [get_cells u1]",
            unknown_pin("u1/Q"),
        ),
        (
            "set_disable_timing -from ZN -to A [get_cells u1]",
            no_arc("ZN", "A"),
        ),
        (
            "set_disable_timing -from A -to B [get_cells u1]",
            no_arc("A", "B"),
        ),
        (
            "set_disable_timing -from A [get_cells u1]",
            unexpected("-to with -from", "'-from'"),
        ),
        (
            "set_disable_timing -to ZN [get_cells u1]",
            unexpected("-from with -to", "'-to'"),
        ),
        (
            "set_disable_timing -from A -to ZN [get_pins u1/A]",
            unexpected("a query for cells with -from and -to", "a query for pins"),
        ),
        (
            "set_disable_timing [get_nets a]",
            unexpected(
                "a query for cells, pins or ports, such as [get_cells ...]",
                "a query for ports or nets",
            ),
        ),
    ] {
        assert_eq!(
            refused(command, &netlist, &library)?.kind,
            kind,
            "{command}"
        );
    }
    Ok(())
}

#[test]
fn clock_groups_and_uncertainty_between_clocks_are_read() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let src = "create_clock -name a -period 100 [get_ports clk]
create_clock -name b -period 100
create_clock -name c -period 100
set_clock_groups -asynchronous -name g -group [get_clocks a] -group {b c}
set_clock_groups -physically_exclusive -group a
set_clock_groups -logically_exclusive -name g -group [get_clocks {b b}] -group c
set_clock_uncertainty -setup -from a -to [get_clocks {b c}] 5
set_clock_uncertainty 2 -from [get_clocks a] -to b -hold
set_clock_uncertainty -from b -to a 0
";
    let parsed = parse_sdc(src, &netlist, &library)?;
    let group = |name: Option<&str>, groups: &[&[&str]]| ClockGroups {
        name: name.map(str::to_owned),
        groups: groups
            .iter()
            .map(|group| group.iter().map(|&clock| clock.to_owned()).collect())
            .collect(),
    };
    // The second `-name g` takes the place of the first.
    assert_eq!(
        parsed.clock_groups,
        [group(None, &[&["a"]]), group(Some("g"), &[&["b"], &["c"]])]
    );
    let margin = |from: &str, to: &str| {
        let stated = parsed.interclock_uncertainty[&(from.to_owned(), to.to_owned())];
        // A plain selector covers both edges on its side.
        let margin = stated.get(Edge::Rise, Edge::Rise);
        for (launch, capture) in EDGE_PAIRS {
            assert_eq!(stated.get(launch, capture), margin);
        }
        (margin.max, margin.min)
    };
    assert_eq!(margin("a", "b"), (Some(5.0), Some(2.0)));
    assert_eq!(margin("a", "c"), (Some(5.0), None));
    assert_eq!(margin("b", "a"), (Some(0.0), Some(0.0)));
    assert_eq!(parsed.interclock_uncertainty.len(), 3);
    Ok(())
}

/// The launch and capture edges of an uncertainty between two clocks.
const EDGE_PAIRS: [(Edge, Edge); 4] = [
    (Edge::Rise, Edge::Rise),
    (Edge::Rise, Edge::Fall),
    (Edge::Fall, Edge::Rise),
    (Edge::Fall, Edge::Fall),
];

#[test]
fn an_edge_qualified_uncertainty_replaces_only_what_it_covers() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let clocks = "create_clock -name a -period 100\n\
                  create_clock -name b -period 100\n\
                  create_clock -name c -period 100\n";
    // The margins from `from` to `b` under `commands`, as (setup, hold) for
    // each of `EDGE_PAIRS`.
    let margins = |commands: &str, from: &str| -> R<[(Option<f64>, Option<f64>); 4]> {
        let parsed = parse_sdc(&format!("{clocks}{commands}"), &netlist, &library)?;
        let stated = parsed.interclock_uncertainty[&(from.to_owned(), "b".to_owned())];
        Ok(EDGE_PAIRS.map(|(launch, capture)| {
            let margin = stated.get(launch, capture);
            (margin.max, margin.min)
        }))
    };
    // Each flag covers one edge of its side, and a plain one both.
    let n = None;
    for (selectors, covered) in [
        ("-rise_from a -to b", [true, true, false, false]),
        ("-fall_from a -to b", [false, false, true, true]),
        ("-from a -rise_to b", [true, false, true, false]),
        ("-from a -fall_to b", [false, true, false, true]),
        ("-rise_from a -rise_to b", [true, false, false, false]),
        ("-rise_from a -fall_to b", [false, true, false, false]),
        ("-fall_from a -rise_to b", [false, false, true, false]),
        ("-fall_to b -fall_from a", [false, false, false, true]),
    ] {
        // Without an analysis flag both bounds are set.
        assert_eq!(
            margins(&format!("set_clock_uncertainty {selectors} 7\n"), "a")?,
            covered.map(|on| if on { (Some(7.0), Some(7.0)) } else { (n, n) }),
            "{selectors}"
        );
    }
    // Lists of clocks, in queries and words, and the form `write_sdc` uses.
    let listed = "set_clock_uncertainty -rise_from [get_clocks {a c}] \
                  -fall_to [get_clocks {b}] -setup 3.0000\n";
    for from in ["a", "c"] {
        assert_eq!(
            margins(listed, from)?,
            [(n, n), (Some(3.0), n), (n, n), (n, n)]
        );
    }
    // A later command replaces the edge pairs and analyses it covers, a broad
    // one after a narrow one included, and an explicit zero is kept.
    assert_eq!(
        margins(
            "set_clock_uncertainty -fall_from a -fall_to b 33\n\
             set_clock_uncertainty -setup -from a -to b 11\n\
             set_clock_uncertainty -hold -rise_from a -to b 0\n\
             set_clock_uncertainty -setup -from a -rise_to b 21\n",
            "a"
        )?,
        [
            (Some(21.0), Some(0.0)),
            (Some(11.0), Some(0.0)),
            (Some(21.0), n),
            (Some(11.0), Some(33.0)),
        ]
    );
    Ok(())
}

#[test]
fn clock_groups_separate_in_both_directions() {
    let groups = |groups: Vec<Vec<&str>>| ClockGroups {
        name: None,
        groups: groups
            .iter()
            .map(|group| group.iter().map(|&clock| clock.to_owned()).collect())
            .collect(),
    };
    let one = groups(vec![vec!["a", "b"]]);
    assert!(one.separates("a", "c") && one.separates("c", "b"));
    assert!(!one.separates("a", "b") && !one.separates("c", "d"));
    let two = groups(vec![vec!["a", "b"], vec!["c"]]);
    assert!(two.separates("a", "c") && two.separates("c", "b"));
    assert!(!two.separates("a", "b") && !two.separates("a", "d"));
    assert!(!two.separates("d", "c"));
}

#[test]
fn clock_group_errors_point_at_the_token_at_fault() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let prefix = "create_clock -name clk -period 100 [get_ports clk]\n";
    for (command, message, needle, nth) in [
        (
            "set_clock_groups -asynchronous -group clk -group nope",
            "no clock \"nope\"",
            "nope",
            0,
        ),
        (
            "set_clock_groups -asynchronous -group [get_clocks clk] -group [get_clocks clk]",
            "clock \"clk\" is in two groups of one command",
            "[get_clocks clk]",
            1,
        ),
        ("set_clock_groups -group clk", "-asynchronous", "", 0),
        (
            "set_clock_groups -asynchronous -logically_exclusive -group clk",
            "not both",
            "-logically_exclusive",
            0,
        ),
        ("set_clock_groups -asynchronous", "-group", "", 0),
        (
            "set_clock_groups -asynchronous -allow_paths -group clk",
            "-allow_paths",
            "-allow_paths",
            0,
        ),
    ] {
        let src = format!("{prefix}{command}");
        let error = refused(&src, &netlist, &library)?;
        assert!(
            error.kind.to_string().contains(message),
            "{command}: {}",
            error.kind
        );
        if !needle.is_empty() {
            assert_eq!(error.span, span_of(&src, needle, nth)?, "{command}");
        }
    }
    Ok(())
}

#[test]
fn set_driving_cell_is_read_for_each_edge_and_analysis_apart() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let src = "
        create_clock -name clk -period 100 [get_ports clk]
        set_driving_cell -lib_cell BUF -pin Z [get_ports din]
        set_driving_cell -lib_cell INV -pin ZN -rise -input_transition_rise 0.015 [get_ports din]
        set_driving_cell -lib_cell NAND2 -from_pin B -min -fall [get_ports din]
        set_driving_cell -lib_cell MUX2 -pin Z -max [get_ports clk]
        set_propagated_clock [all_clocks]
        set_clock_latency 5 [all_clocks]
        set_clock_transition -fall [all_clocks] 0.5
    ";
    let sdc = parse_sdc(src, &netlist, &library)?;
    let din = sdc.port(net_id(&netlist, "din")).expect("din is a port");
    let cell = |edge, bound| {
        sdc.port(net_id(&netlist, "din"))
            .and_then(|port| port.driving_cell.get(edge, bound).cloned())
    };
    // The library states its numbers in ps and fF, which are the canonical ones.
    let buf = DrivingCell {
        lib_cell: "BUF".to_owned(),
        pin: "Z".to_owned(),
        from_pin: "A".to_owned(),
        input_transition: RiseFall {
            rise: 0.0,
            fall: 0.0,
        },
    };
    let inv = DrivingCell {
        lib_cell: "INV".to_owned(),
        pin: "ZN".to_owned(),
        from_pin: "A".to_owned(),
        input_transition: RiseFall {
            rise: 0.015,
            fall: 0.0,
        },
    };
    let nand = DrivingCell {
        lib_cell: "NAND2".to_owned(),
        pin: "ZN".to_owned(),
        from_pin: "B".to_owned(),
        input_transition: RiseFall {
            rise: 0.0,
            fall: 0.0,
        },
    };
    assert_eq!(cell(Edge::Rise, Bound::Min).as_ref(), Some(&inv));
    assert_eq!(cell(Edge::Rise, Bound::Max).as_ref(), Some(&inv));
    assert_eq!(cell(Edge::Fall, Bound::Min).as_ref(), Some(&nand));
    assert_eq!(cell(Edge::Fall, Bound::Max).as_ref(), Some(&buf));
    assert!(din.driving_cell.is_set());
    assert_eq!(
        din.input_transition,
        RiseFall::<MinMax<f64>>::default(),
        "no transition is stated"
    );

    // [all_clocks] names every clock defined so far.
    let clk = sdc.clock("clk").expect("the clock");
    assert!(clk.propagated);
    assert_eq!(
        clk.latency.network.0.max.map(|edges| edges.rise),
        Some(Some(5.0))
    );
    assert_eq!(
        clk.transition.0.max.map(|edges| edges.fall),
        Some(Some(0.5))
    );
    assert_eq!(clk.transition.0.max.map(|edges| edges.rise), Some(None));

    // -pin is the one output pin of the cell where the command names none;
    // -from_pin is the first input pin of the cell that has an arc to it.
    let src = "
        create_clock -name clk -period 100 [get_ports clk]
        set_driving_cell -lib_cell MUX2 [get_ports din]
        set_driving_cell -lib_cell MUX2 -pin Z -from_pin S [get_ports clk]
    ";
    let sdc = parse_sdc(src, &netlist, &library)?;
    for (port, from_pin) in [
        (net_id(&netlist, "din"), "A"),
        (net_id(&netlist, "clk"), "S"),
    ] {
        let found = sdc
            .port(port)
            .and_then(|port| port.driving_cell.get(Edge::Fall, Bound::Min))
            .expect("a driving cell");
        assert_eq!(
            (found.pin.as_str(), found.from_pin.as_str()),
            ("Z", from_pin)
        );
    }
    Ok(())
}

#[test]
fn set_driving_cell_names_what_the_library_and_the_netlist_have() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let (flag, pin, no_arc, not_port) = (
        |flag: &str| SdcErrorKind::UnknownFlag {
            command: "set_driving_cell".to_owned(),
            flag: flag.to_owned(),
        },
        |cell: &str, pin: &str| SdcErrorKind::UnknownLibPin {
            cell: cell.to_owned(),
            pin: pin.to_owned(),
        },
        |cell: &str, pin: &str, from_pin: Option<&str>| SdcErrorKind::NoDrivingArc {
            cell: cell.into(),
            pin: pin.into(),
            from_pin: from_pin.map(Into::into),
        },
        |name: &str| SdcErrorKind::NotAPort {
            name: name.to_owned(),
        },
    );
    let command = "set_driving_cell";
    for (written, kind, needle, nth) in [
        (
            "set_driving_cell -lib_cell NOPE -pin Z [get_ports din]",
            SdcErrorKind::UnknownLibCell {
                name: "NOPE".to_owned(),
            },
            "NOPE",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Q [get_ports din]",
            pin("BUF", "Q"),
            "Q",
            0,
        ),
        (
            "set_driving_cell -lib_cell NAND2 -pin ZN -from_pin Q [get_ports din]",
            pin("NAND2", "Q"),
            "Q",
            0,
        ),
        (
            // The data pin of a flip-flop states checks, no delay arc.
            "set_driving_cell -lib_cell DFF -pin D [get_ports din]",
            no_arc("DFF", "D", None),
            command,
            0,
        ),
        (
            "set_driving_cell -lib_cell DFF -pin Q -from_pin D [get_ports din]",
            no_arc("DFF", "Q", Some("D")),
            command,
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z [get_ports dout]",
            SdcErrorKind::NotAnInput {
                port: "dout".to_owned(),
            },
            "[get_ports dout]",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z [get_pins u1/A]",
            not_port("u1/A"),
            "[get_pins u1/A]",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z [get_nets n1]",
            unexpected(
                "a query for input ports, such as [get_ports ...]",
                "a query for ports or nets",
            ),
            "[get_nets n1]",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z [get_cells u1]",
            unexpected(
                "a query for input ports, such as [get_ports ...]",
                "a query for cells",
            ),
            "[get_cells u1]",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -lib_cell INV -pin Z [get_ports din]",
            SdcErrorKind::DuplicateFlag {
                command: command.to_owned(),
                flag: "-lib_cell".to_owned(),
            },
            "-lib_cell",
            1,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z -input_transition_rise fast [get_ports din]",
            not_a_number("fast"),
            "fast",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z -input_transition_fall 1e [get_ports din]",
            not_a_number("1e"),
            "1e",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin [get_ports din]",
            unexpected("an output pin of the cell", "a query after -pin"),
            "-pin",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z BUF [get_ports din]",
            unexpected("a flag, or a port query such as [get_ports ...]", "'BUF'"),
            "BUF",
            1,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z [get_ports din] [get_ports clk]",
            unexpected("the ports the cell drives once", "a second query"),
            "[get_ports clk]",
            0,
        ),
        (
            "set_driving_cell -lib_cell BUF -pin Z [get_ports din] 5",
            unexpected("a flag, or a port query such as [get_ports ...]", "'5'"),
            "5",
            0,
        ),
    ] {
        refused_command(&netlist, &library, written, kind, needle, nth)?;
    }
    // The options of the command that are not read are errors at themselves.
    for name in ["-library", "-multiply_by", "-dont_scale", "-no_design_rule"] {
        let written = format!("set_driving_cell -lib_cell BUF -pin Z {name} x [get_ports din]");
        refused_command(&netlist, &library, &written, flag(name), name, 0)?;
    }
    // What is missing is at the end of the command.
    for (written, expected) in [
        (
            "set_driving_cell -pin Z [get_ports din]",
            "-lib_cell <cell>",
        ),
        (
            "set_driving_cell -lib_cell BUF",
            "a query for input ports, such as [get_ports ...]",
        ),
        (
            "set_driving_cell -lib_cell BUF -from_pin",
            "an input pin of the cell",
        ),
    ] {
        let error = refused(
            &format!("create_clock -name vclk -period 100\n{written}\n"),
            &netlist,
            &library,
        )?;
        assert_eq!(
            error.kind,
            unexpected(expected, "end of command"),
            "{written}"
        );
    }
    // [all_clocks] names no argument.
    let error = refused(
        "set_propagated_clock [all_clocks clk]\n",
        &netlist,
        &library,
    )?;
    assert_eq!(
        error.kind,
        unexpected(
            "']' closing the query of 'all_clocks', which names no object",
            "'clk'"
        )
    );
    Ok(())
}

#[test]
fn a_driving_cell_is_refused_without_the_pin_of_a_cell_of_several_outputs() -> R<()> {
    let library = library(
        "library (demo) { time_unit : \"1ns\"; capacitive_load_unit (1, pf); voltage_unit : \"1V\"; \
         current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\"; \
         lu_table_template (t) { variable_1 : input_net_transition; index_1 ( \"5, 50\" ); } \
         cell (TWO) { pin (A) { direction : input; capacitance : 0.002; } \
           pin (Z) { direction : output; function : \"A\"; timing () { related_pin : \"A\"; \
             timing_sense : positive_unate; cell_rise (t) { values ( \"10, 20\" ); } \
             cell_fall (t) { values ( \"10, 20\" ); } rise_transition (t) { values ( \"5, 9\" ); } \
             fall_transition (t) { values ( \"5, 9\" ); } } } \
           pin (ZN) { direction : output; function : \"A'\"; timing () { related_pin : \"A\"; \
             timing_sense : negative_unate; cell_rise (t) { values ( \"12, 22\" ); } \
             cell_fall (t) { values ( \"11, 21\" ); } rise_transition (t) { values ( \"5, 9\" ); } \
             fall_transition (t) { values ( \"5, 9\" ); } } } } }",
    )?;
    let netlist = linked(
        "module top (a, b);\n  input a;\n  output b;\n  TWO u1 (.A(a), .Z(b));\nendmodule\n",
        &library,
    )?;
    let din = net_id(&netlist, "a");
    let mut sdc = Constraints::new(&netlist);
    let needed = SdcErrorKind::DrivingPinNeeded {
        cell: "TWO".to_owned(),
    };
    assert_eq!(
        sdc.set_driving_cell(
            din,
            None,
            None,
            "TWO",
            None,
            None,
            RiseFall {
                rise: 0.0,
                fall: 0.0
            }
        ),
        Err(needed.clone())
    );
    // The methods refuse what the reader refuses, and name the pin themselves.
    assert_eq!(
        sdc.set_driving_cell(
            din,
            None,
            None,
            "TWO",
            Some("ZN"),
            None,
            RiseFall {
                rise: 0.0,
                fall: 0.0
            }
        ),
        Ok(())
    );
    let found = sdc
        .port(din)
        .and_then(|port| port.driving_cell.get(Edge::Rise, Bound::Min).cloned());
    assert_eq!(
        found.map(|cell| (cell.pin, cell.from_pin)),
        Some(("ZN".to_owned(), "A".to_owned()))
    );
    // An output port is no input.
    let b = net_id(&netlist, "b");
    assert_eq!(
        sdc.set_driving_cell(
            b,
            None,
            None,
            "TWO",
            Some("ZN"),
            None,
            RiseFall {
                rise: 0.0,
                fall: 0.0
            }
        ),
        Err(SdcErrorKind::NotAnInput {
            port: "b".to_owned()
        })
    );
    // A transition that is not a number is refused, and sets nothing.
    assert_eq!(
        sdc.set_driving_cell(
            din,
            None,
            None,
            "TWO",
            Some("Z"),
            None,
            RiseFall {
                rise: f64::NAN,
                fall: 0.0
            }
        ),
        Err(not_a_number("NaN"))
    );
    assert_eq!(
        sdc.port(din).and_then(|port| port
            .driving_cell
            .get(Edge::Rise, Bound::Max)
            .map(|cell| cell.pin.as_str())),
        Some("ZN")
    );
    Ok(())
}

// The forms `write_sdc` writes (fixtures/write_sdc/). The captures themselves
// are compared with the committed files in `write_sdc.rs`.

#[test]
fn current_design_names_the_linked_design() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let empty = parse_sdc("", &netlist, &library)?;
    for src in ["current_design inv_chain\n", "current_design {inv_chain}\n"] {
        assert_eq!(parse_sdc(src, &netlist, &library)?, empty, "{src}");
    }
    let expected = "the name of the linked design, 'inv_chain'";
    for (command, kind, needle) in [
        (
            "current_design reg_to_reg",
            unexpected(expected, "'reg_to_reg'"),
            "reg_to_reg",
        ),
        (
            "current_design [get_ports in1]",
            unexpected(expected, "a query"),
            "[get_ports in1]",
        ),
        (
            "current_design inv_chain inv_chain",
            unexpected("the end of the command", "'inv_chain'"),
            " inv_chain",
        ),
    ] {
        let needle = needle.trim_start();
        let n = usize::from(command.ends_with("inv_chain inv_chain"));
        refused_command(&netlist, &library, command, kind, needle, n)?;
    }
    refused("current_design\n", &netlist, &library)?;
    Ok(())
}

#[test]
fn a_delay_takes_its_clock_as_a_name_or_a_query_for_one_clock() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let clocks = "create_clock -name a -period 100\ncreate_clock -name b -period 50\n";
    let read = |rest: &str| parse_sdc(&format!("{clocks}{rest}\n"), &netlist, &library);
    for command in ["set_input_delay", "set_output_delay"] {
        let port = if command == "set_input_delay" {
            "din"
        } else {
            "dout"
        };
        let named = read(&format!("{command} 5 -clock a [get_ports {port}]"))?;
        for query in ["[get_clocks a]", "[get_clocks {a}]"] {
            let queried = read(&format!("{command} 5 -clock {query} [get_ports {port}]"))?;
            assert_eq!(queried, named, "{command} {query}");
        }
        for (query, at_clock) in [
            ("[get_clocks {a b}]", "[get_clocks {a b}]"),
            ("[get_clocks {}]", "{}"),
            ("[get_clocks missing]", "missing"),
            ("missing", "missing"),
        ] {
            let src = format!("{clocks}{command} 5 -clock {query} [get_ports {port}]\n");
            let error = refused(&src, &netlist, &library)?;
            assert_eq!(text_at(&src, error.span)?, at_clock, "{src}: {error}");
        }
    }
    Ok(())
}

#[test]
fn an_uncertainty_takes_a_clock_name_in_place_of_its_query() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let clock = "create_clock -name clk -period 100 [get_ports clk]\n";
    let read = |rest: &str| parse_sdc(&format!("{clock}{rest}\n"), &netlist, &library);
    for check in ["-setup", "-hold"] {
        let queried = read(&format!(
            "set_clock_uncertainty {check} 0.1 [get_clocks clk]"
        ))?;
        assert_eq!(
            read(&format!("set_clock_uncertainty {check} 0.1 clk"))?,
            queried
        );
        assert_ne!(queried, read("")?);
    }
    for (rest, at_fault) in [
        ("set_clock_uncertainty 0.1 missing", "missing"),
        ("set_clock_uncertainty 0.1 clk clk2", "clk2"),
        (
            "set_clock_uncertainty 0.1 clk [get_clocks clk]",
            "[get_clocks clk]",
        ),
        ("set_clock_latency 0.1 clk", "clk"),
    ] {
        let src = format!("{clock}{rest}\n");
        let error = refused(&src, &netlist, &library)?;
        assert_eq!(text_at(&src, error.span)?, at_fault, "{src}: {error}");
    }
    Ok(())
}

#[test]
fn add_delay_widens_the_bounds_of_one_clock() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let clocks = "create_clock -name clk -period 100\ncreate_clock -name v -period 100\n";
    for (command, port) in [("set_input_delay", "din"), ("set_output_delay", "dout")] {
        let read = |delays: &[&str]| -> R<MinMax<Delay>> {
            let mut src = clocks.to_owned();
            for delay in delays {
                src.push_str(&format!("{command} {delay} [get_ports {port}]\n"));
            }
            let sdc = parse_sdc(&src, &netlist, &library)?;
            let port = sdc.port(net_id(&netlist, port)).ok_or("no port")?;
            Ok(if command == "set_input_delay" {
                single(&port.input_delay)
            } else {
                single(&port.output_delay)
            })
        };
        let expected = |min: f64, max: f64| MinMax {
            min: Some(at(min, Some("clk"))),
            max: Some(at(max, Some("clk"))),
        };
        let set = ["50 -max -clock clk", "5 -min -clock clk"];
        // As the oracle does: the larger maximum and the smaller minimum.
        for (added, min, max) in [
            ("60 -max", 5.0, 60.0),
            ("30 -max", 5.0, 50.0),
            ("9 -min", 5.0, 50.0),
            ("2 -min", 2.0, 50.0),
            ("70", 5.0, 70.0),
        ] {
            let added = format!("{added} -clock clk -add_delay");
            assert_eq!(
                read(&[set[0], set[1], &added])?,
                expected(min, max),
                "{command} {added}"
            );
        }
        assert_eq!(read(&["7 -clock clk -add_delay"])?, expected(7.0, 7.0));

        let src =
            format!("{clocks}{command} 1 -clock clk -clock_fall -clock_fall [get_ports {port}]");
        let error = refused(&src, &netlist, &library)?;
        assert!(matches!(error.kind, SdcErrorKind::DuplicateFlag { .. }));
        assert_eq!(text_at(&src, error.span)?, "-clock_fall");
        assert_eq!(error.span.start.offset, src.rfind("-clock_fall").unwrap());
    }
    Ok(())
}

#[test]
fn set_units_has_to_state_the_units_of_the_library() -> R<()> {
    for (time, cap, matching, other_time, other_cap) in [
        ("1ps", "1, ff", "-time ps -capacitance fF", "ns", "pF"),
        ("1ns", "1, pf", "-time ns -capacitance pF", "ps", "fF"),
    ] {
        let library = library(&format!(
            "library (u) {{\n  time_unit : \"{time}\"; capacitive_load_unit ({cap}); voltage_unit : \"1V\";\n  current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n  cell (INV) {{ pin (A) {{ direction : input; }} pin (ZN) {{ direction : output; }} }}\n}}\n"
        ))?;
        let netlist = linked(CHAIN, &library)?;
        let numbers = "create_clock -name c -period 7\nset_load 3 [get_nets n]\n";
        let declared = format!("set_units {matching}\n{numbers}");
        assert_eq!(
            parse_sdc(&declared, &netlist, &library)?,
            parse_sdc(numbers, &netlist, &library)?,
            "{declared}"
        );
        for (flag, unit) in [("-time", other_time), ("-capacitance", other_cap)] {
            let src = format!("set_units {flag} {unit}\n");
            let error = refused(&src, &netlist, &library)?;
            assert_eq!(
                error.kind,
                SdcErrorKind::UnitMismatch {
                    flag: flag.to_owned(),
                    unit: unit.to_owned(),
                },
                "{src}"
            );
            assert_eq!(text_at(&src, error.span)?, unit, "{src}");
        }
        for src in [
            "set_units\n",
            "set_units -time\n",
            "set_units -time parsec\n",
            "set_units -voltage V\n",
            "set_units -time ps -time ps\n",
            "set_units ps\n",
        ] {
            refused(src, &netlist, &library)?;
        }
    }
    Ok(())
}

#[test]
fn a_list_in_a_selector_names_what_its_queries_name() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("reg_to_reg", &library)?;
    let read = |selectors: &str| {
        let src = format!(
            "create_clock -name clk -period 100 [get_ports clk]\nset_false_path {selectors}\n"
        );
        parse_sdc(&src, &netlist, &library)
    };
    // One kind is that kind, each object once.
    assert_eq!(
        read("-from [list [get_ports din] [get_ports {din clk}]]")?,
        read("-from [get_ports {din clk}]")?
    );
    let mixed = read("-from [list [get_ports {din}] \\\n    [get_cells {ff1}]]")?;
    let [Exception::FalsePath(FalsePath { path, .. })] = mixed.exceptions.as_slice() else {
        return Err("one false path".into());
    };
    let Some(Selector {
        objects: PathObjects::Any(members),
        ..
    }) = &path.from
    else {
        return Err("a selector of two kinds".into());
    };
    assert!(matches!(
        members.as_slice(),
        [PathObjects::Ports(_), PathObjects::Cells(_)]
    ));
    for selectors in [
        "-from [list [get_ports din] [get_clocks clk]]",
        "-from [list]",
        "-from [list din]",
        "-from [list [list [get_ports din]]]",
        "-from [list [get_ports din]",
        "-from [list [get_ports *]]",
        "-from [list $port]",
        "-from [list [expr 1]]",
    ] {
        assert!(read(selectors).is_err(), "{selectors}");
    }
    // A list names the objects of a selector, and nothing else.
    for command in [
        "set_load 1 [list [get_ports dout]]",
        "set_input_delay 1 [list [get_ports din]]",
        "set_propagated_clock [list [get_clocks clk]]",
    ] {
        let src = format!("create_clock -name clk -period 100\n{command}\n");
        refused(&src, &netlist, &library)?;
    }
    Ok(())
}

#[test]
fn a_delay_against_a_generated_clock_on_the_same_port_changes_nothing() -> R<()> {
    let library = stdcells()?;
    let netlist = chain("inv_chain", &library)?;
    let base = "create_clock -name m -period 50 [get_ports in1]
        create_clock -name b -period 100
        create_generated_clock -name g -divide_by 2 -source [get_ports in1] \
            -master_clock m [get_ports out1]
        set_output_delay 20 -clock b [get_ports out1]
        set_input_delay 20 -clock b [get_ports in1]
";
    let before = parse_sdc(base, &netlist, &library)?;
    for add in ["", "-add_delay"] {
        let after = parse_sdc(
            &format!(
                "{base}set_output_delay 33 -clock g {add} [get_ports out1]
                 set_input_delay 33 -clock m {add} [get_ports in1]"
            ),
            &netlist,
            &library,
        )?;
        for port in ["in1", "out1"] {
            let port = net_id(&netlist, port);
            assert_eq!(after.port(port), before.port(port));
        }
    }
    Ok(())
}
