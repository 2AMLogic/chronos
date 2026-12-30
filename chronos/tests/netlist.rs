//! The `chronos::netlist` front end against the gate-level fixtures in
//! `fixtures/` and the Liberty library they share.
//!
//! Every expected span is located by `span_of`, which counts lines and
//! characters from the start of the source on its own, and every shape is
//! written out by hand from the fixture files, so none of these tests take the
//! reader's word.

mod common;

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{parse as parse_library, Direction, Library, Pos, Span};
use chronos::netlist::{
    link, parse, Assign, Constant, LinkError, Module, NetId, Netlist, Select, Terminal, Value,
};
use common::{end, pos_at, span_of, text_at, within};

type R<T> = Result<T, Box<dyn Error>>;

const FIXTURES: [&str; 3] = ["inv_chain", "comb_mux_adder", "reg_to_reg"];

type Connections = &'static [(&'static str, &'static str)];

/// A port's name, direction and range bounds.
type PortShape<'a> = (&'a str, Direction, Option<(i64, i64)>);

struct Shape {
    ports: &'static [(&'static str, Direction)],
    nets: &'static [&'static str],
    instances: &'static [(&'static str, &'static str, Connections)],
}

const SHAPES: [(&str, Shape); 3] = [
    (
        "inv_chain",
        Shape {
            ports: &[("in1", Direction::Input), ("out1", Direction::Output)],
            nets: &["n1", "n2", "n3"],
            instances: &[
                ("u1", "INV", &[("A", "in1"), ("ZN", "n1")]),
                ("u2", "INV", &[("A", "n1"), ("ZN", "n2")]),
                ("u3", "INV", &[("A", "n2"), ("ZN", "n3")]),
                ("u4", "INV", &[("A", "n3"), ("ZN", "out1")]),
            ],
        },
    ),
    (
        "comb_mux_adder",
        Shape {
            ports: &[
                ("a", Direction::Input),
                ("b", Direction::Input),
                ("sel", Direction::Input),
                ("ci", Direction::Input),
                ("sum", Direction::Output),
                ("cout", Direction::Output),
            ],
            nets: &["m", "n", "n1", "p", "q"],
            instances: &[
                (
                    "umux",
                    "MUX2",
                    &[("A", "a"), ("B", "b"), ("S", "sel"), ("Z", "m")],
                ),
                ("ubuf", "BUF", &[("A", "m"), ("Z", "n")]),
                ("un1", "NAND2", &[("A", "n"), ("B", "ci"), ("ZN", "n1")]),
                ("up", "NAND2", &[("A", "n"), ("B", "n1"), ("ZN", "p")]),
                ("uq", "NAND2", &[("A", "ci"), ("B", "n1"), ("ZN", "q")]),
                ("usum", "NAND2", &[("A", "p"), ("B", "q"), ("ZN", "sum")]),
                ("uc", "NAND2", &[("A", "n1"), ("B", "n1"), ("ZN", "cout")]),
            ],
        },
    ),
    (
        "reg_to_reg",
        Shape {
            ports: &[
                ("clk", Direction::Input),
                ("din", Direction::Input),
                ("dout", Direction::Output),
            ],
            nets: &["clk1", "clk2", "q1", "n1", "n2"],
            instances: &[
                ("ckbuf1", "BUF", &[("A", "clk"), ("Z", "clk1")]),
                ("ckbuf2", "BUF", &[("A", "clk"), ("Z", "clk2")]),
                ("ff1", "DFF", &[("CK", "clk1"), ("D", "din"), ("Q", "q1")]),
                ("u1", "INV", &[("A", "q1"), ("ZN", "n1")]),
                ("ubuf", "BUF", &[("A", "n1"), ("Z", "n2")]),
                ("ff2", "DFF", &[("CK", "clk2"), ("D", "n2"), ("Q", "dout")]),
            ],
        },
    ),
];

fn fixture(name: &str) -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(name)
        .join(format!("{name}.v"));
    Ok(fs::read_to_string(path)?)
}

fn stdcells() -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/chronos_test_stdcells.lib");
    Ok(fs::read_to_string(path)?)
}

fn bus_bits() -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/netlist/bus_bits.v");
    Ok(fs::read_to_string(path)?)
}

fn library(src: &str) -> R<Library> {
    Ok(Library::from_ast(&parse_library(src)?)?)
}

/// A library whose one cell has an internal pin.
fn internal_library() -> R<Library> {
    library(
        "library (inner) {\n  time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\n  current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n  cell (LATCH) { pin (G) { direction : internal; } pin (Q) { direction : output; } }\n}\n",
    )
}

/// The one module of a source written for the test.
fn one_module(src: &str) -> R<Module<'_>> {
    let design = parse(src)?;
    assert_eq!(design.modules.len(), 1, "{src}");
    Ok(design.modules[0].clone())
}

fn linked<'a>(src: &str, library: &'a Library) -> R<Netlist<'a>> {
    Ok(link(&one_module(src)?, library)?)
}

fn link_error(src: &str, library: &Library) -> R<LinkError> {
    match link(&one_module(src)?, library) {
        Err(error) => Ok(error),
        Ok(netlist) => Err(format!("linked without an error: {netlist:?}").into()),
    }
}

/// How `terminals` are named, each of which belongs to `netlist`.
fn names(netlist: &Netlist<'_>, terminals: &[Terminal]) -> Vec<String> {
    terminals.iter().map(|&t| netlist.name(t)).collect()
}

/// The names of the net bits of `netlist`, in its order.
fn net_names<'a>(netlist: &'a Netlist<'_>) -> Vec<&'a str> {
    netlist.nets.iter().map(|net| net.name.as_str()).collect()
}

/// The terminal that is pin `pin` of the instance called `instance`.
fn pin_of(netlist: &Netlist<'_>, instance: &str, pin: &str) -> Terminal {
    let (instance, pins) = netlist
        .instances
        .iter()
        .enumerate()
        .find(|(_, i)| i.name == instance)
        .expect("the instance");
    let pin = pins
        .pins
        .iter()
        .position(|p| p.pin.name == pin)
        .expect("the pin");
    Terminal::Pin { instance, pin }
}

/// The net bit called `name`, which `netlist` must have.
fn net<'a>(netlist: &'a Netlist<'_>, name: &str) -> R<&'a chronos::netlist::BitNet> {
    netlist
        .net(name)
        .ok_or_else(|| format!("no net bit {name:?} in {:?}", net_names(netlist)).into())
}

/// The net a connection is tied to, which must be one and not a constant.
fn net_of<'a>(
    connection: &'a chronos::netlist::Connection<'_>,
) -> &'a chronos::netlist::NetRef<'a> {
    match connection.value.as_ref().expect("connected") {
        Value::Net(reference) => reference,
        Value::Const(_) => panic!(".{}() is tied to a constant", connection.pin),
        Value::Concat(_) => panic!(".{}() is tied to a concatenation", connection.pin),
    }
}

/// The one net an assignment drives, which must not be a concatenation.
fn lhs_of<'a>(assign: &'a Assign<'a>) -> &'a chronos::netlist::NetRef<'a> {
    match assign.lhs.as_slice() {
        [reference] => reference,
        _ => panic!("the assignment drives a concatenation"),
    }
}

/// A module `m` with two inputs `aa` and `bb`, an output `cc` and `body`.
fn with_body(body: &str) -> String {
    format!("module m (aa, bb, cc);\n  input  aa, bb;\n  output cc;\n{body}endmodule\n")
}

#[test]
fn fixtures_parse_into_ports_nets_and_instances() -> R<()> {
    for (name, shape) in SHAPES {
        let src = fixture(name)?;
        let design = parse(&src)?;
        assert_eq!(design.span, Span::new(Pos::START, end(&src).end), "{name}");
        assert_eq!(design.modules.len(), 1, "{name}");
        let module = design.module(name).ok_or("no module")?;
        assert_eq!(module.name, name);
        assert_eq!(text_at(&src, module.name_span)?, name);
        let header = span_of(&src, &format!("module {name} ("), 0)?;
        assert_eq!(
            module.name_span.start,
            pos_at(&src, header.start.offset + 7)
        );
        assert_eq!(module.name_span.end, pos_at(&src, header.end.offset - 2));
        assert_eq!(
            module.span,
            Span::new(header.start, span_of(&src, "endmodule", 0)?.end)
        );

        let ports: Vec<(&str, Direction)> = module
            .ports
            .iter()
            .map(|port| (port.name, port.direction))
            .collect();
        assert_eq!(ports, shape.ports, "{name}");
        for port in &module.ports {
            assert_eq!(text_at(&src, port.name_span)?, port.name, "{name}");
            let declaration = text_at(&src, port.span)?;
            assert!(
                declaration.ends_with(';') && declaration.contains(port.name),
                "{name}: {declaration:?}"
            );
            assert!(port.range.is_none(), "{name}");
            assert_eq!(module.port(port.name).expect("found by name"), port);
        }
        assert!(module.port("no_such_port").is_none());

        let nets: Vec<&str> = module.nets.iter().map(|net| net.name).collect();
        assert_eq!(nets, shape.nets, "{name}");
        for net in &module.nets {
            assert_eq!(text_at(&src, net.name_span)?, net.name, "{name}");
            let declaration = text_at(&src, net.span)?;
            assert!(
                declaration.starts_with("wire ") && declaration.ends_with(';'),
                "{name}: {declaration:?}"
            );
            assert!(net.range.is_none(), "{name}");
        }
        assert_eq!(module.nets[0].span, module.nets[1].span, "{name}");
        assert_eq!(
            text_at(&src, module.nets[0].span)?,
            format!("wire {};", shape.nets.join(", "))
        );
        assert!(module.net("no_such_net").is_none());

        assert_eq!(module.instances.len(), shape.instances.len(), "{name}");
        for (instance, (name_, cell, connections)) in module.instances.iter().zip(shape.instances) {
            assert_eq!((instance.name, instance.cell), (*name_, *cell));
            assert_eq!(text_at(&src, instance.name_span)?, instance.name);
            assert_eq!(text_at(&src, instance.cell_span)?, instance.cell);
            let text = text_at(&src, instance.span)?;
            assert!(text.starts_with(cell), "{text}");
            assert!(text.ends_with(");"), "{text}");
            let pins: Vec<(&str, Option<&str>)> = instance
                .connections
                .iter()
                .map(|c| (c.pin, Some(net_of(c).name)))
                .collect();
            let expected: Vec<(&str, Option<&str>)> = connections
                .iter()
                .map(|(pin, net)| (*pin, Some(*net)))
                .collect();
            assert_eq!(pins, expected, "{name_}");
            for connection in &instance.connections {
                assert_eq!(text_at(&src, connection.pin_span)?, connection.pin);
                let reference = net_of(connection);
                assert_eq!(text_at(&src, reference.span)?, reference.name);
                assert_eq!(reference.select, Select::Whole);
                let text = text_at(&src, connection.span)?;
                assert!(text.starts_with(&format!(".{}(", connection.pin)), "{text}");
                assert_eq!(text.chars().last(), Some(')'));
            }
            assert_eq!(
                module.instance(instance.name).expect("found by name"),
                instance
            );
        }
        assert!(module.instance("no_such_instance").is_none());
        assert!(module.assigns.is_empty(), "{name}");
    }
    Ok(())
}

#[test]
fn fixtures_link_against_the_shared_library() -> R<()> {
    let library = library(&stdcells()?)?;
    for name in FIXTURES {
        let src = fixture(name)?;
        let module = one_module(&src)?;
        let netlist = link(&module, &library)?;
        assert_eq!(netlist.module, name);
        assert_eq!(netlist.instances.len(), module.instances.len(), "{name}");
        assert_eq!(
            netlist.nets.len(),
            module.ports.len() + module.nets.len(),
            "{name}"
        );
        assert!(netlist.nets.iter().all(|net| !net.implicit), "{name}");
        for net in &netlist.nets {
            let declared = module
                .net(&net.name)
                .map(|net| net.name_span)
                .or_else(|| module.port(&net.name).map(|port| port.name_span))
                .ok_or("declared")?;
            assert_eq!(net.span, declared, "{name}: {}", net.name);
            assert_eq!(netlist.net(&net.name).expect("found by name"), net);
        }
        for (linked, declared) in netlist.instances.iter().zip(&module.instances) {
            assert_eq!(
                (linked.name.as_str(), linked.name_span, linked.span),
                (declared.name, declared.name_span, declared.span)
            );
            assert!(library
                .cell(declared.cell)
                .is_some_and(|cell| std::ptr::eq(cell, linked.cell)));
            assert_eq!(linked.pins.len(), declared.connections.len());
            for (pin, connection) in linked.pins.iter().zip(&declared.connections) {
                assert!(linked
                    .cell
                    .pin(connection.pin)
                    .is_some_and(|p| std::ptr::eq(p, pin.pin)));
                assert_eq!(pin.span, connection.span);
                let tied = pin.net.expect("tied");
                assert_eq!(netlist.nets[tied.0].name, net_of(connection).name);
                assert!(pin.constant.is_none());
            }
        }
        for (index, net) in netlist.nets.iter().enumerate() {
            let id = NetId(index);
            assert_eq!(netlist.aliases(id), [id], "{name}: {}", net.name);
            assert!(net.constant.is_none(), "{name}: {}", net.name);
            match net.driver {
                Some(Terminal::Port(port)) => {
                    assert_eq!((port, net.port), (id, Some(Direction::Input)));
                }
                Some(Terminal::Pin { instance, pin }) => assert_eq!(
                    netlist.instances[instance].pins[pin].pin.direction,
                    Direction::Output,
                    "{}: {}",
                    name,
                    net.name
                ),
                None => panic!("{name}: {} is not driven", net.name),
            }
            for terminal in &net.loads {
                match *terminal {
                    Terminal::Port(port) => {
                        assert_eq!((port, net.port), (id, Some(Direction::Output)));
                    }
                    Terminal::Pin { instance, pin } => {
                        assert_eq!(
                            netlist.instances[instance].pins[pin].pin.direction,
                            Direction::Input
                        );
                        assert_eq!(netlist.instances[instance].pins[pin].net, Some(id));
                    }
                }
            }
            assert_eq!(netlist.name(Terminal::Port(id)), net.name);
        }
    }
    Ok(())
}

#[test]
fn multi_fanout_nets_have_one_driver_and_their_loads() -> R<()> {
    let library = library(&stdcells()?)?;

    let src = fixture("inv_chain")?;
    let netlist = linked(&src, &library)?;
    assert_eq!(net_names(&netlist), ["in1", "out1", "n1", "n2", "n3"]);
    let n1 = net(&netlist, "n1")?;
    assert_eq!(netlist.name(n1.driver.expect("driven")), "u1.ZN");
    assert_eq!(names(&netlist, &n1.loads), ["u2.A"]);
    assert_eq!(n1.driver, Some(pin_of(&netlist, "u1", "ZN")));
    assert_eq!(n1.loads, [pin_of(&netlist, "u2", "A")]);
    assert_eq!((n1.port, n1.implicit), (None, false));
    assert_eq!(n1.span, within(&src, "wire n1, n2, n3;", 0, 5, 2)?);
    assert_eq!(text_at(&src, n1.span)?, "n1");
    let in1 = net(&netlist, "in1")?;
    assert!(matches!(in1.driver, Some(Terminal::Port(_))));
    assert_eq!(names(&netlist, &in1.loads), ["u1.A"]);
    assert_eq!(in1.port, Some(Direction::Input));
    let out1 = net(&netlist, "out1")?;
    assert_eq!(netlist.name(out1.driver.expect("driven")), "u4.ZN");
    assert_eq!(names(&netlist, &out1.loads), ["out1"]);
    assert_eq!(out1.port, Some(Direction::Output));
    assert!(netlist.net("no_such_net").is_none());
    assert!(netlist.instance("no_such_instance").is_none());

    let src = fixture("comb_mux_adder")?;
    let netlist = linked(&src, &library)?;
    let n1 = net(&netlist, "n1")?;
    assert_eq!(netlist.name(n1.driver.expect("driven")), "un1.ZN");
    assert_eq!(names(&netlist, &n1.loads), ["up.B", "uq.B", "uc.A", "uc.B"]);
    assert_eq!(n1.loads.len(), 4);
    assert!(matches!(
        n1.driver,
        Some(Terminal::Pin {
            instance: 2,
            pin: 2
        })
    ));
    let uc = netlist.instance("uc").ok_or("uc")?;
    assert_eq!(uc.pins.len(), 3);
    assert_eq!(
        (uc.pins[0].pin.name.as_str(), uc.pins[1].pin.name.as_str()),
        ("A", "B")
    );
    assert_ne!(n1.loads[2], n1.loads[3]);
    assert_eq!(uc.pins[0].net, uc.pins[1].net);
    assert_eq!(n1.loads[2], pin_of(&netlist, "uc", "A"));
    assert_eq!(n1.loads[3], pin_of(&netlist, "uc", "B"));
    let umux = netlist.instance("umux").ok_or("umux")?;
    assert_eq!(umux.cell.name, "MUX2");
    let s = &umux.pins[2];
    assert_eq!(
        (s.pin.name.as_str(), s.pin.direction, s.pin.capacitance),
        ("S", Direction::Input, Some(2.5))
    );
    assert_eq!(umux.pins[3].pin.direction, Direction::Output);
    Ok(())
}

#[test]
fn the_clock_tree_of_the_pipeline_links() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = fixture("reg_to_reg")?;
    let netlist = linked(&src, &library)?;
    assert_eq!(
        net_names(&netlist),
        ["clk", "din", "dout", "clk1", "clk2", "q1", "n1", "n2"]
    );
    let clk = net(&netlist, "clk")?;
    assert!(matches!(clk.driver, Some(Terminal::Port(_))));
    assert_eq!(names(&netlist, &clk.loads), ["ckbuf1.A", "ckbuf2.A"]);
    assert_eq!(clk.span, within(&src, "(clk, din", 0, 1, 3)?);
    let clk1 = net(&netlist, "clk1")?;
    assert_eq!(netlist.name(clk1.driver.expect("driven")), "ckbuf1.Z");
    assert_eq!(names(&netlist, &clk1.loads), ["ff1.CK"]);
    let ff1 = netlist.instance("ff1").ok_or("ff1")?;
    assert_eq!(
        ff1.pins
            .iter()
            .map(|p| p.pin.name.as_str())
            .collect::<Vec<_>>(),
        ["CK", "D", "Q"]
    );
    assert_eq!(ff1.cell.name, "DFF");
    let dout = net(&netlist, "dout")?;
    assert_eq!(netlist.name(dout.driver.expect("driven")), "ff2.Q");
    assert_eq!(names(&netlist, &dout.loads), ["dout"]);
    assert_eq!(dout.port, Some(Direction::Output));
    assert!(matches!(dout.loads[..], [Terminal::Port(_)]));
    Ok(())
}

#[test]
fn bus_declarations_and_bit_selects_link_to_bits() -> R<()> {
    let src = bus_bits()?;
    let library = library(&stdcells()?)?;
    let design = parse(&src)?;
    let modules: Vec<&str> = design.modules.iter().map(|m| m.name).collect();
    assert_eq!(modules, ["bus_bits", "ansi_ports"]);
    let module = design.module("bus_bits").ok_or("bus_bits")?;

    let ports: Vec<PortShape<'_>> = module
        .ports
        .iter()
        .map(|p| (p.name, p.direction, p.range.map(|r| (r.msb, r.lsb))))
        .collect();
    assert_eq!(
        ports,
        [
            ("d", Direction::Input, Some((3, 0))),
            ("s", Direction::Input, Some((0, 3))),
            ("y", Direction::Output, None),
            ("z", Direction::Output, Some((1, 0))),
        ]
    );
    assert_eq!(
        module.port("d").ok_or("d")?.range.ok_or("range")?.span,
        span_of(&src, "[3:0]", 0)?
    );
    assert_eq!(
        module.port("s").ok_or("s")?.range.ok_or("range")?.span,
        span_of(&src, "[0:3]", 0)?
    );
    let d = module.port("d").ok_or("port d")?;
    assert_eq!(text_at(&src, d.span)?, "input  [3:0] d;");

    let nets: Vec<(&str, Option<(i64, i64)>)> = module
        .nets
        .iter()
        .map(|n| (n.name, n.range.map(|r| (r.msb, r.lsb))))
        .collect();
    assert_eq!(nets, [("w", Some((3, 0))), ("odd+net", None)]);
    assert_eq!(
        module.net("w").ok_or("w")?.range.ok_or("range")?.span,
        span_of(&src, "[3:0]", 1)?
    );
    let odd = module.net("odd+net").ok_or("odd+net")?;
    assert_eq!(text_at(&src, odd.name_span)?, "\\odd+net");
    assert_eq!(text_at(&src, odd.span)?, "wire   \\odd+net ;");

    let u1 = module.instance("u1").ok_or("u1")?;
    let a = net_of(&u1.connections[0]);
    assert_eq!((a.name, a.select), ("d", Select::Bit(2)));
    assert_eq!(text_at(&src, a.span)?, "d[2]");
    assert_eq!(text_at(&src, a.name_span)?, "d");
    let zn = net_of(&u1.connections[1]);
    assert_eq!((zn.name, zn.select), ("w", Select::Bit(0)));
    assert_eq!(zn.span, span_of(&src, "w[0]", 0)?);
    let escaped = net_of(&module.instance("u2").ok_or("u2")?.connections[1]);
    assert_eq!((escaped.name, escaped.select), ("odd+net", Select::Whole));
    assert_eq!(text_at(&src, escaped.span)?, "\\odd+net");

    let netlist = link(module, &library)?;
    // Every bit of every port comes first, a bus from its left index to its
    // right one; then the scalar nets; then the bits a connection names.
    assert_eq!(
        net_names(&netlist),
        [
            "d[3]",
            "d[2]",
            "d[1]",
            "d[0]",
            "s[0]",
            "s[1]",
            "s[2]",
            "s[3]",
            "y",
            "z[1]",
            "z[0]",
            r"\odd+net ",
            "w[0]",
        ]
    );
    assert!(netlist.nets.iter().all(|net| !net.implicit));
    for absent in ["d", "w", "w[1]", "s", "z"] {
        assert!(netlist.net(absent).is_none(), "{absent}");
    }
    // A port bit nothing connects is a port bit all the same, with nothing
    // tied to it but the port.
    for spelling in ["d[3]", "s[2]", "s[3]"] {
        let bit = net(&netlist, spelling)?;
        assert_eq!(bit.port, Some(Direction::Input), "{spelling}");
        assert_eq!(
            bit.span,
            module.port(&spelling[..1]).ok_or("port")?.name_span
        );
        assert!(matches!(bit.driver, Some(Terminal::Port(_))), "{spelling}");
        assert!(bit.loads.is_empty(), "{spelling}");
    }
    for (spelling, loads) in [("y", ["y"]), ("z[1]", ["z[1]"]), ("z[0]", ["z[0]"])] {
        let bit = net(&netlist, spelling)?;
        assert_eq!(bit.port, Some(Direction::Output), "{spelling}");
        assert_eq!(names(&netlist, &bit.loads), loads, "{spelling}");
    }
    let d2 = net(&netlist, "d[2]")?;
    assert_eq!(d2.port, Some(Direction::Input));
    assert!(matches!(d2.driver, Some(Terminal::Port(_))));
    assert_eq!(names(&netlist, &d2.loads), ["u1.A"]);
    let w0 = net(&netlist, "w[0]")?;
    assert_eq!((w0.port, w0.span), (None, within(&src, " w;", 0, 1, 1)?));
    assert_eq!(netlist.name(w0.driver.expect("driven")), "u1.ZN");
    assert_eq!(names(&netlist, &w0.loads), ["u2.A"]);
    let odd = net(&netlist, r"\odd+net ")?;
    assert_eq!(netlist.name(odd.driver.expect("driven")), "u2.ZN");
    assert_eq!(names(&netlist, &odd.loads), ["u3.A"]);
    let y = net(&netlist, "y")?;
    assert_eq!(netlist.name(y.driver.expect("driven")), "u3.ZN");
    assert_eq!(y.port, Some(Direction::Output));
    assert_eq!(names(&netlist, &y.loads), ["y"]);
    let z0 = net(&netlist, "z[0]")?;
    assert_eq!(z0.port, Some(Direction::Output));
    assert_eq!(netlist.name(z0.driver.expect("driven")), "b0.Z");
    assert_eq!(names(&netlist, &z0.loads), ["z[0]"]);
    assert_eq!(names(&netlist, &net(&netlist, "z[1]")?.loads), ["z[1]"]);
    assert_eq!(names(&netlist, &net(&netlist, "d[0]")?.loads), ["b1.A"]);
    assert_eq!(names(&netlist, &net(&netlist, "s[1]")?.loads), ["b0.A"]);

    let ansi = design.module("ansi_ports").ok_or("ansi_ports")?;
    let ports: Vec<PortShape<'_>> = ansi
        .ports
        .iter()
        .map(|p| (p.name, p.direction, p.range.map(|r| (r.msb, r.lsb))))
        .collect();
    assert_eq!(
        ports,
        [
            ("a", Direction::Input, None),
            ("b", Direction::Input, None),
            ("q", Direction::Output, Some((1, 0))),
        ]
    );
    assert_eq!(text_at(&src, ansi.ports[0].span)?, "input a");
    assert_eq!(text_at(&src, ansi.ports[1].span)?, "input wire b");
    assert_eq!(text_at(&src, ansi.ports[2].span)?, "output [1:0] q");
    assert!(ansi.nets.is_empty());
    let netlist = link(ansi, &library)?;
    assert_eq!(net_names(&netlist), ["a", "b", "q[1]", "q[0]"]);
    let q0 = net(&netlist, "q[0]")?;
    assert_eq!(netlist.name(q0.driver.expect("driven")), "n0.ZN");
    assert_eq!(names(&netlist, &q0.loads), ["q[0]"]);
    assert_eq!(names(&netlist, &net(&netlist, "q[1]")?.loads), ["q[1]"]);

    let sticky = one_module("module s (input x, y, output z);\nendmodule\n")?;
    let ports: Vec<(&str, Direction)> =
        sticky.ports.iter().map(|p| (p.name, p.direction)).collect();
    assert_eq!(
        ports,
        [
            ("x", Direction::Input),
            ("y", Direction::Input),
            ("z", Direction::Output)
        ]
    );
    assert!(sticky.instances.is_empty() && sticky.nets.is_empty());
    let empty = one_module("module s;\n  wire a;\nendmodule\n")?;
    assert!(empty.ports.is_empty());
    Ok(())
}

#[test]
fn grouped_ports_and_instances_link_signed_bus_bits() -> R<()> {
    let src = "module m(input [1:-1] a, b, output y, z);
        INV left(.A(a[0]), .ZN(y)), right(.A(b[-1]), .ZN(z));
        endmodule";
    let module = one_module(src)?;
    let range = module.ports[0].range.ok_or("missing bus")?;
    assert_eq!((range.msb, range.lsb), (1, -1));
    assert_eq!(module.ports[1].range, Some(range));
    assert_eq!(module.ports[2].range, None);
    assert_eq!(module.ports[3].range, None);
    assert_eq!(text_at(src, module.ports[1].span)?, "input [1:-1] a, b");
    assert_eq!(module.instances.len(), 2);
    for instance in &module.instances {
        assert_eq!(
            text_at(src, instance.span)?,
            "INV left(.A(a[0]), .ZN(y)), right(.A(b[-1]), .ZN(z));"
        );
    }
    let library = library(&stdcells()?)?;
    let netlist = link(&module, &library)?;
    assert_eq!(names(&netlist, &net(&netlist, "b[-1]")?.loads), ["right.A"]);
    assert_eq!(
        netlist.name(net(&netlist, "y")?.driver.ok_or("driver")?),
        "left.ZN"
    );
    let outside = src.replace("b[-1]", "b[-2]");
    assert!(matches!(
        link_error(&outside, &library)?,
        LinkError::BitOutOfRange { index: -2, .. }
    ));
    Ok(())
}

#[test]
fn wire_and_port_ranges_match_in_either_declaration_order() -> R<()> {
    let library = library(&stdcells()?)?;
    for declarations in [
        "input [0:3] a; wire [0:3] a;",
        "wire [0:3] a; input [0:3] a;",
    ] {
        let src = format!("module m(a); {declarations} INV i(.A(a[2])); endmodule");
        let netlist = linked(&src, &library)?;
        assert_eq!(net_names(&netlist), ["a[0]", "a[1]", "a[2]", "a[3]"]);
        let bit = net(&netlist, "a[2]")?;
        assert_eq!(bit.port, Some(Direction::Input));
        assert_eq!(names(&netlist, &bit.loads), ["i.A"]);
    }
    for declarations in [
        "input [0:3] sig; wire [3:0] sig;",
        "wire [0:3] sig; input [3:0] sig;",
        "wire [0:0] sig; input sig;",
    ] {
        let src = format!("module m(sig); {declarations} endmodule");
        let error = parse(&src).expect_err("different ranges");
        assert_eq!(error.span, span_of(&src, "sig", 2)?);
    }
    Ok(())
}

#[test]
fn module_names_are_unique_including_escaped_spellings() -> R<()> {
    for (src, name, occurrence) in [
        (
            "module top(input a); endmodule module top(output z); endmodule",
            "top",
            1,
        ),
        (r"module top; endmodule module \top ; endmodule", r"\top", 0),
        (r"module \top ; endmodule module top; endmodule", "top", 1),
    ] {
        let error = parse(src).expect_err("duplicate module name");
        assert_eq!(error.span, span_of(src, name, occurrence)?, "{src}");
        assert_eq!(error.message, "module 'top' is declared twice");
    }

    let src = r"module top(input a); endmodule module \other (output z); endmodule";
    let design = parse(src)?;
    assert_eq!(design.modules.len(), 2);
    assert!(design
        .module("top")
        .ok_or("missing top")?
        .port("a")
        .is_some());
    assert!(design
        .module("other")
        .ok_or("missing other")?
        .port("z")
        .is_some());
    Ok(())
}

#[test]
fn only_split_port_declarations_allow_a_separate_wire() -> R<()> {
    for (src, occurrence) in [
        ("module m(input sig); wire sig; endmodule", 1),
        ("module m(output wire sig); wire sig; endmodule", 1),
        ("module m(input [3:0] a, sig); wire [3:0] sig; endmodule", 1),
        ("module m(sig); input wire sig; wire sig; endmodule", 2),
        ("module m(sig); wire sig; input wire sig; endmodule", 2),
        (
            "module m(a, sig); input wire [3:0] a, sig; wire [3:0] sig; endmodule",
            2,
        ),
    ] {
        let error = parse(src).expect_err("duplicate net declaration");
        assert_eq!(error.span, span_of(src, "sig", occurrence)?, "{src}");
        assert_eq!(error.message, "net 'sig' is declared twice");
    }

    for src in [
        "module m(a); input a; wire a; endmodule",
        "module m(a); wire a; input a; endmodule",
    ] {
        let module = one_module(src)?;
        assert_eq!(
            module.port("a").ok_or("missing port")?.direction,
            Direction::Input
        );
        assert!(module.net("a").is_some());
    }
    Ok(())
}

#[test]
fn escaped_identifiers_and_bit_selects_have_distinct_linked_names() -> R<()> {
    let src = r"module m(input \a[0] , input [1:0] a, input [1:0] \a[1] );
        INV u(.A(a[0])), v(.A(\a[0] )), w(.A(\a[1] [0])); endmodule";
    let library = library(&stdcells()?)?;
    let netlist = linked(src, &library)?;
    for (spelling, load) in [("a[0]", "u.A"), (r"\a[0] ", "v.A"), (r"\a[1] [0]", "w.A")] {
        let bit = net(&netlist, spelling)?;
        assert_eq!(names(&netlist, &bit.loads), [load]);
        assert_eq!(netlist.name(bit.driver.ok_or("port")?), spelling);
    }
    Ok(())
}

#[test]
fn preprocessing_that_can_change_connectivity_is_rejected_at_the_directive() -> R<()> {
    for (text, directive) in [
        ("`ifdef EXTRA\nINV u();\n`endif", "`ifdef"),
        ("`include \"more.v\"", "`include"),
        ("`default_nettype none", "`default_nettype"),
        ("INV u(.A(`SIGNAL));", "`SIGNAL"),
        ("`timescale 1ps/1ps `GATES", "`GATES"),
    ] {
        let src = format!("module m;\n{text}\nendmodule");
        let error = parse(&src).expect_err("requires preprocessing");
        assert_eq!(error.span, span_of(&src, directive, 0)?);
    }
    let src = "`timescale 10ns / 1ps module m; INV gate(); endmodule";
    assert!(one_module(src)?.instance("gate").is_some());
    Ok(())
}

#[test]
fn timescale_precision_cannot_be_coarser_than_the_time_unit() -> R<()> {
    for (scale, precision) in [("1ps/1ns", "1ns"), ("10ns / 100 ns", "100 ns")] {
        let src = format!("`timescale {scale}\nmodule m; endmodule");
        let error = parse(&src).expect_err("coarser precision");
        assert_eq!(error.span, span_of(&src, precision, 0)?);
        assert_eq!(
            error.message,
            "time-scale precision is coarser than the time unit"
        );
    }
    for scale in ["1ns/1ns", "100ns/10ns", "1ns/100ps", "1s/1fs"] {
        let src = format!("`timescale {scale}\nmodule m; endmodule");
        assert_eq!(one_module(&src)?.name, "m");
    }
    Ok(())
}

#[test]
fn named_connection_separators_and_declaration_names_are_checked() -> R<()> {
    for (body, token, occurrence) in [
        ("INV u(.A(a) .ZN(y));", ".", 1),
        ("INV u(,.A(a));", ",", 0),
        ("INV u(.A(a),,.ZN());", ",", 1),
        ("INV u(.ZN(),);", ")", 1),
        ("wire endcase;", "endcase", 0),
        ("wire uwire;", "uwire", 0),
        ("wire $monitor;", "$", 0),
        ("wire inst; INV inst();", "inst", 1),
        ("INV inst(); wire inst;", "inst", 1),
        ("INV inst(.A(inst));", "inst", 1),
        ("INV first(.A(inst)), inst();", "inst", 0),
        ("INV inst(); assign inst = p;", "inst", 1),
        ("assign inst = p; INV inst();", "inst", 0),
    ] {
        let src = format!("module m; {body} endmodule");
        let error = parse(&src).expect_err(body);
        assert_eq!(error.span, span_of(&src, token, occurrence)?, "{body}");
    }
    let src = "module m(input inst); INV inst(); endmodule";
    assert_eq!(
        parse(src).expect_err("port and instance").span,
        span_of(src, "inst", 1)?
    );
    let module = one_module(r"module m; wire \endcase ; INV inst(.ZN()); endmodule")?;
    assert!(module.instances[0].connections[0].value.is_none());
    Ok(())
}

#[test]
fn link_errors_are_distinct_and_carry_spans() -> R<()> {
    type Expected = fn(&str) -> R<LinkError>;

    let cases: Vec<(&str, String, Expected)> = vec![
        (
            "two output pins on one net",
            with_body("  INV u1 (.A(aa), .ZN(cc));\n  INV u2 (.A(bb), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "cc".to_owned(),
                    driver: "u2.ZN".to_owned(),
                    existing: "u1.ZN".to_owned(),
                    span: span_of(src, ".ZN(cc)", 1)?,
                })
            },
        ),
        (
            "an input port and an output pin on one net",
            "module m (aa, cc);\n  input aa, cc;\n  INV u1 (.A(aa), .ZN(cc));\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "cc".to_owned(),
                    driver: "u1.ZN".to_owned(),
                    existing: "cc".to_owned(),
                    span: span_of(src, ".ZN(cc)", 0)?,
                })
            },
        ),
        (
            "an unknown cell",
            with_body("  NOR3 u1 (.A(aa), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::UnknownCell {
                    cell: "NOR3".to_owned(),
                    span: span_of(src, "NOR3", 0)?,
                })
            },
        ),
        (
            "an unknown pin",
            with_body("  INV u1 (.A(aa), .Y(cc));\n"),
            |src| {
                Ok(LinkError::UnknownPin {
                    instance: "u1".to_owned(),
                    cell: "INV".to_owned(),
                    pin: "Y".to_owned(),
                    span: span_of(src, "Y", 0)?,
                })
            },
        ),
        (
            "an unknown pin left open",
            with_body("  INV u1 (.A(aa), .Q());\n"),
            |src| {
                Ok(LinkError::UnknownPin {
                    instance: "u1".to_owned(),
                    cell: "INV".to_owned(),
                    pin: "Q".to_owned(),
                    span: span_of(src, "Q", 0)?,
                })
            },
        ),
        (
            "a pin connected twice",
            with_body("  INV u1 (.A(aa), .A(cc), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::DuplicatePin {
                    instance: "u1".to_owned(),
                    pin: "A".to_owned(),
                    span: within(src, ".A(cc)", 0, 1, 1)?,
                })
            },
        ),
        (
            "a bus connected whole",
            with_body("  wire [3:0] wide;\n  INV u1 (.A(wide), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::WholeBus {
                    net: "wide".to_owned(),
                    span: span_of(src, "wide", 1)?,
                })
            },
        ),
        (
            "a bit selected from a scalar net",
            with_body("  wire n1;\n  INV u1 (.A(n1[0]), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::NotABus {
                    net: "n1".to_owned(),
                    index: 0,
                    span: span_of(src, "n1[0]", 0)?,
                })
            },
        ),
        (
            "a bit outside its bus",
            with_body("  wire [3:0] wide;\n  INV u1 (.A(wide[4]), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::BitOutOfRange {
                    net: "wide".to_owned(),
                    index: 4,
                    msb: 3,
                    lsb: 0,
                    span: span_of(src, "wide[4]", 0)?,
                })
            },
        ),
        (
            "a bit selected from an undeclared name",
            with_body("  INV u1 (.A(gone[1]), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::UndeclaredBus {
                    name: "gone".to_owned(),
                    index: 1,
                    span: span_of(src, "gone[1]", 0)?,
                })
            },
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, expected) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = link_error(src, &library(&stdcells()?)?)?;
        match expected(src) {
            Ok(expected) => assert_eq!(got, expected, "{name}:\n{src}"),
            Err(why) => panic!("{name}: its expected error is not well-formed ({why})"),
        }
        assert!(
            got.span().end.offset <= src.len() && !got.to_string().is_empty(),
            "{name}: {got}"
        );
    }
    assert_eq!(cases.len(), 10, "every case above ran");

    let internal = internal_library()?;
    let src = "module m (aa);\n  input aa;\n  LATCH u1 (.G(aa), .Q(cc));\nendmodule\n";
    assert_eq!(
        link_error(src, &internal)?,
        LinkError::InternalPin {
            instance: "u1".to_owned(),
            cell: "LATCH".to_owned(),
            pin: "G".to_owned(),
            span: span_of(src, "G", 0)?,
        }
    );

    let std = library(&stdcells()?)?;
    let src = with_body("  NOR3 u1 (.A(aa), .ZN(cc));\n");
    let error = link_error(&src, &std)?;
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            span_of(&src, "NOR3", 0)?.start,
            "no cell \"NOR3\" in the library"
        )
    );
    assert_eq!(error.span(), span_of(&src, "NOR3", 0)?);
    assert!(std::error::Error::source(&error).is_none());

    let src = with_body("  INV u1 (.A(aa), .ZN(cc));\n  INV u2 (.A(bb), .ZN(cc));\n");
    let error = link_error(&src, &std)?;
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            span_of(&src, ".ZN(cc)", 1)?.start,
            "net \"cc\" has a second driver u2.ZN; it is already driven by u1.ZN"
        )
    );
    let src = with_body("  wire [3:0] wide;\n  INV u1 (.A(wide[4]), .ZN(cc));\n");
    assert_eq!(
        link_error(&src, &std)?.to_string(),
        format!(
            "{}: {}",
            span_of(&src, "wide[4]", 0)?.start,
            "bit 4 of \"wide\" is outside its range [3, 0]"
        )
    );
    Ok(())
}

#[test]
fn malformed_input_is_a_span_annotated_error() -> R<()> {
    let at = [
        ("module m (; endmodule", ";", 0, "expected a port name, found ';'"),
        ("module m (p; input p; endmodule", ";", 0, "expected ')' after the port list, found ';'"),
        ("module m (p, q);\n  input p, q\nendmodule", "endmodule", 0, "expected ';' after the port declaration, found 'endmodule'"),
        ("module m ();\n  wire a\n  wire b;\nendmodule", "wire", 1, "expected ';' after the net declaration, found 'wire'"),
        ("module m (); endmodule endmodule", "endmodule", 1, "expected 'module', found 'endmodule'"),
        ("module m ();\n  assign 1'h0 = p;\nendmodule", "1'h0", 0, "expected a net name, found the number 1'h0"),
        ("module m ();\n  assign p = ;\nendmodule", ";", 1, "expected a net name or a constant, found ';'"),
        ("module m ();\n  assign p = { q, { r } };\nendmodule", "{", 1, "expected a net name or a constant, found '{'"),
        ("module m ();\n  assign { p, 1'h0 } = q;\nendmodule", "1'h0", 0, "expected a net name, found the number 1'h0"),
        ("module m ();\n  assign { p q } = r;\nendmodule", "q", 0, "expected '}' closing a concatenation, found 'q'"),
        ("module m ();\n  assign { p, q = r;\nendmodule", "=", 0, "expected '}' closing a concatenation, found '='"),
        ("module m ();\n  assign p = { q, r;\nendmodule", ";", 1, "expected '}' closing a concatenation, found ';'"),
        ("module m ();\n  assign p q;\nendmodule", "q", 0, "expected '=' in an assignment, found 'q'"),
        ("module m ();\n  assign p = 1'h;\nendmodule", "1'h", 0, "constant 1'h states no digit"),
        ("module m ();\n  assign p = 0'h1;\nendmodule", "0'h1", 0, "constant 0'h1 states 0 bits; between 1 and 128 are read"),
        ("module m ();\n  assign p = 129'h1;\nendmodule", "129'h1", 0, "constant 129'h1 states 129 bits; between 1 and 128 are read"),
        ("module m ();\n  assign p = 99999999999999999'h1;\nendmodule", "99999999999999999'h1", 0, "constant 99999999999999999'h1 states 99999999999999999 bits; between 1 and 128 are read"),
        ("module m ();\n  assign p = 2'b12;\nendmodule", "2'b12", 0, "the digit '2' of constant 2'b12 is not binary"),
        ("module m (p);\n  input p;\n  BUF u1 (.A(2'da), .Z(q));\nendmodule", "2'da", 0, "the digit 'a' of constant 2'da is not decimal"),
        ("module m ();\n  assign p = 9999999999999999999999999999999999999999;\nendmodule", "9999999999999999999999999999999999999999", 0, "constant 9999999999999999999999999999999999999999 is too large"),
        ("module m (p, p);\n  input p;\nendmodule", "p", 1, "port 'p' appears twice in the port list"),
        ("module m (p, q);\n  input p;\nendmodule", "q", 0, "port 'q' has no input, output or inout declaration"),
        ("module m (p);\n  input p, q;\nendmodule", "q", 0, "'q' is declared as input but is not in the port list"),
        ("module m ();\n  wire a;\n  wire a;\nendmodule", "a", 1, "net 'a' is declared twice"),
        ("module m ();\n  BUF u1 ();\n  BUF u1 ();\nendmodule", "u1", 1, "instance 'u1' is declared twice"),
        ("module m (p);\n  input p;\n  BUF u1 (xx, yy);\nendmodule", "xx", 0, "expected '.', starting a named port connection, found 'xx'"),
        ("module m ();\n  wire [x:0] b;\nendmodule", "x", 0, "expected a decimal bit index, found 'x'"),
        ("module m ();\n  wire [4'hF:0] b;\nendmodule", "4'hF", 0, "expected a decimal bit index, found the number 4'hF"),
        ("module m ();\n  wire [99999999999999999999:0] b;\nendmodule", "99999999999999999999", 0, "bit index 99999999999999999999 is too large"),
        ("module input ();\nendmodule", "input", 0, "expected a module name, found the reserved word 'input'"),
        ("module m ();\n  \"text\";\nendmodule", "\"text\"", 0, "expected a port or net declaration, an instance, an assignment or 'endmodule', found a string literal"),
        ("module m ();\n  x \"abc", "\"abc", 0, "unterminated string literal"),
        ("module m ();\n  \\ ;\nendmodule", "\\", 0, "malformed escaped identifier: a backslash must be followed by printable characters"),
        ("module m (p);\n  input p;\n  BUF ();\nendmodule", "(", 1, "expected an instance name, found '('"),
        ("module m (p);\n  input p;\n  BUF u1 (.A(p;\nendmodule", ";", 2, "expected ')' after the connection, found ';'"),
        ("module m (p);\n  input p;\n  BUF u1 (.A(p), .Z(q);\nendmodule", ";", 2, "expected ',' between named port connections, found ';'"),
        ("module m (input p,); endmodule", ")", 0, "expected a port name, found ')'"),
        ("module m ();\n  )\nendmodule", ")", 1, "expected a port or net declaration, an instance, an assignment or 'endmodule', found ')'"),
        ("module m (p);\n  input [3:0] p;\n  wire p;\nendmodule", "p", 3, "net 'p' does not match the range of its port"),
        ("module m ();\n  wire a,;\nendmodule", ";", 1, "expected a net name, found ';'"),
    ];
    for (src, needle, n, message) in at {
        let error = parse(src)
            .err()
            .unwrap_or_else(|| panic!("parsed fine: {src}"));
        assert_eq!(error.span, span_of(src, needle, n)?, "{src:?}");
        assert_eq!(error.message, message, "{src:?}");
    }

    // The second of two declarations of one port, located inside its keyword.
    let src = "module m (p);\n  input p;\n  input p;\nendmodule";
    let error = parse(src)
        .err()
        .unwrap_or_else(|| panic!("parsed fine: {src}"));
    assert_eq!(error.span, within(src, "put p;", 1, 4, 1)?);
    assert_eq!(error.message, "port 'p' has two port declarations");

    let unterminated = [
        (
            "module m ();\n  wire a",
            "expected ';' after the net declaration, found end of input",
        ),
        (
            "module m ();\n  wire a;\n",
            "unclosed module 'm' (opened at 1:8): expected 'endmodule', found end of input",
        ),
        (
            "module m ();\n  wire [3:",
            "expected a decimal bit index, found end of input",
        ),
        (
            "module m ();\n  INV u1 (.A",
            "expected '(' after the pin name, found end of input",
        ),
        ("", "expected 'module', found end of input"),
        ("module", "expected a module name, found end of input"),
        (
            "module m",
            "expected ';' after the module header, found end of input",
        ),
        (
            "module m (p, q",
            "expected ')' after the port list, found end of input",
        ),
        (
            "module m (input p",
            "expected ')' after the port list, found end of input",
        ),
    ];
    for (src, message) in unterminated {
        let error = parse(src)
            .err()
            .unwrap_or_else(|| panic!("parsed fine: {src}"));
        assert_eq!(error.span, end(src), "{src:?}");
        assert_eq!(error.message, message, "{src:?}");
        assert_eq!(
            error.to_string(),
            format!("{}: {}", end(src).start, message),
            "{src:?}"
        );
    }
    assert_eq!(parse("").expect_err("parsed fine").span.start, Pos::START);

    let src = "module m ();\n  /* open";
    let error = parse(src).expect_err("parsed fine");
    assert_eq!(
        error.span,
        Span::new(span_of(src, "/*", 0)?.start, end(src).end)
    );
    assert_eq!(error.message, "unterminated block comment");
    Ok(())
}

#[test]
fn implicit_nets_open_connections_and_wide_buses() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = "module m (p);\n  input p;\n  wire n;\n  INV u1 (.A(p), .ZN(ghost));\n  INV u2 (.A(n), .ZN());\nendmodule\n";
    let netlist = linked(src, &library)?;
    assert_eq!(net_names(&netlist), ["p", "n", "ghost"]);
    let ghost = net(&netlist, "ghost")?;
    assert!(ghost.implicit);
    assert_eq!(ghost.span, span_of(src, "ghost", 0)?);
    assert_eq!(netlist.name(ghost.driver.expect("driven")), "u1.ZN");
    assert!(ghost.loads.is_empty());
    let u2 = netlist.instance("u2").ok_or("u2")?;
    assert_eq!((u2.pins[1].pin.name.as_str(), u2.pins[1].net), ("ZN", None));
    assert!(net(&netlist, "n")?.driver.is_none());
    assert_eq!(names(&netlist, &net(&netlist, "n")?.loads), ["u2.A"]);

    let src = "module m (p, q);\n  input p;\n  output q;\n  wire [4294967295:0] wide;\n  INV u1 (.A(p), .ZN(wide[4294967295]));\n  INV u2 (.A(wide[4294967295]), .ZN(q));\nendmodule\n";
    let netlist = linked(src, &library)?;
    assert_eq!(net_names(&netlist), ["p", "q", "wide[4294967295]"]);
    let top = net(&netlist, "wide[4294967295]")?;
    assert_eq!(netlist.name(top.driver.expect("driven")), "u1.ZN");
    assert_eq!(names(&netlist, &top.loads), ["u2.A"]);

    let inout = "module m (p, q);\n  inout p;\n  output q;\n  INV u1 (.A(p), .ZN(q));\nendmodule\n";
    let netlist = linked(inout, &library)?;
    let p = net(&netlist, "p")?;
    assert_eq!(p.port, Some(Direction::Inout));
    assert!(matches!(p.driver, Some(Terminal::Port(_))));
    assert_eq!(names(&netlist, &p.loads), ["p", "u1.A"]);
    Ok(())
}

#[test]
fn every_truncation_parses_or_errors_without_panicking() -> R<()> {
    let library = library(&stdcells()?)?;
    let assigned =
        "module m (input wire a, input wire [3:0] b, output wire [5:0] y, output wire z);
  wire [3:0] w, v;
  assign { w[1:0], v } = { a, b[2:1], 2'b1x };
  assign y = b;
  assign z = 1'h0, v[3] = w[0];
  INV u (.A(1'bx), .ZN(y[5]));
  DFFRN ff (.CK(a), .D(0), .Q(z), .RN(4'hF));
endmodule
"
        .to_owned();
    for src in [
        fixture("inv_chain")?,
        fixture("comb_mux_adder")?,
        fixture("reg_to_reg")?,
        bus_bits()?,
        assigned,
    ] {
        assert!(parse(&src).is_ok(), "{} bytes", src.len());
        let (mut whole, mut cut) = (0, 0);
        for (offset, _) in src.char_indices() {
            let prefix = &src[..offset];
            match parse(prefix) {
                Ok(design) => {
                    assert!(design.span.end.offset <= offset);
                    let mut broken = false;
                    for module in &design.modules {
                        if let Err(error) = link(module, &library) {
                            assert!(error.span().end.offset <= offset, "{error}");
                            broken = true;
                        }
                    }
                    if broken {
                        cut += 1;
                    } else {
                        whole += 1;
                    }
                }
                Err(error) => {
                    assert!(error.span.end.offset <= offset, "{error}");
                    assert!(!error.to_string().is_empty());
                    cut += 1;
                }
            }
        }
        assert_eq!(whole + cut, src.char_indices().count());
    }
    let wires = (0..5000)
        .map(|i| format!("wire a{i}; "))
        .collect::<String>();
    let cells = (0..5000)
        .map(|i| format!("INV u{i} (); "))
        .collect::<String>();
    let okay = [
        (format!("module m (); {wires}endmodule"), 5000, 0),
        (format!("module m (); {cells}endmodule"), 0, 5000),
        (
            "module m (a); input a; wire [4294967295:0] w; INV u1 (.A(a), .ZN(w[0])); endmodule"
                .to_owned(),
            1,
            1,
        ),
        ("module m (); INV \\u1 (); endmodule".to_owned(), 0, 1),
    ];
    for (src, nets, instances) in okay {
        let design = parse(&src)?;
        let module = &design.modules[0];
        assert_eq!(
            (module.nets.len(), module.instances.len()),
            (nets, instances),
            "{}",
            &src[..40]
        );
        link(module, &library)?;
    }
    let hostile = [
        "module m (); INV u1 (".to_owned() + &",,".repeat(10_000) + "); endmodule",
        "module m (); ".to_owned() + &"wire a;".repeat(5000),
        "\\".repeat(1000),
        "/*".repeat(100_000),
        "module m (); INV u1 (".to_owned() + &"(".repeat(10_000),
        "\u{FEFF}module m;".to_owned(),
        "module m (); wire [99999999999999999999:0] w; endmodule".to_owned(),
        "module m (); assign a = ".to_owned() + &"{".repeat(10_000),
        "module m (); assign { a, b } = ".to_owned() + &"1'h0,".repeat(10_000) + "1'h1; endmodule",
    ];
    for src in hostile {
        let error = parse(&src).map_err(|e| e.to_string()).and_then(|design| {
            design
                .modules
                .iter()
                .try_for_each(|m| link(m, &library).map(|_| ()).map_err(|e| e.to_string()))
        });
        assert!(error.is_err(), "neither parsed nor errored");
    }
    Ok(())
}

/// The [`NetId`] of the net bit called `name`, which `netlist` must have.
fn net_id(netlist: &Netlist<'_>, name: &str) -> NetId {
    netlist
        .nets
        .iter()
        .position(|net| net.name == name)
        .map(NetId)
        .unwrap_or_else(|| panic!("no net bit {name:?}"))
}

/// The bits of a constant, without its span: its width, its value and the
/// mask of the bits that state none.
fn bits(constant: &Constant) -> (u32, u128, u128) {
    (constant.width, constant.value, constant.unknown)
}

#[test]
fn constant_connections_tie_pins_to_no_net() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = "module tie (input wire clk, input wire rst_n, output wire q);\n  DFFRN ff (.CK(clk), .D(1'h1), .Q(q), .RN(rst_n));\n  INV u (.A(4'b10xz), .ZN()), v (.A(0), .ZN());\n  DFFRN ff2 (.CK(clk), .D(1'h1), .Q(), .RN(1'bz));\nendmodule\n";
    let module = one_module(src)?;

    // The parse tree keeps the literal: its bits, its value and its span.
    let connection = |instance: &str, pin: &str| -> R<&chronos::netlist::Connection<'_>> {
        module
            .instance(instance)
            .ok_or(instance)?
            .connections
            .iter()
            .find(|connection| connection.pin == pin)
            .ok_or(pin.into())
    };
    let constant = |instance: &str, pin: &str| -> R<Constant> {
        match connection(instance, pin)?.value.as_ref() {
            Some(Value::Const(constant)) => Ok(*constant),
            _ => Err(format!(".{pin}() of {instance} is not tied to a constant").into()),
        }
    };
    let d = constant("ff", "D")?;
    assert_eq!(bits(&d), (1, 1, 0));
    assert!(!d.is_unknown());
    assert_eq!(d.span, span_of(src, "1'h1", 0)?);
    assert_eq!(d.to_string(), "1'h1");
    assert_eq!(connection("ff", "D")?.span, span_of(src, ".D(1'h1)", 0)?);
    assert_eq!(net_of(connection("ff", "CK")?).name, "clk");
    let x = constant("u", "A")?;
    assert_eq!(
        bits(&x),
        (4, 0b1000, 0b0011),
        "the x and the z state no value"
    );
    assert!(x.is_unknown());
    assert_eq!(x.span, span_of(src, "4'b10xz", 0)?);
    assert_eq!(x.to_string(), "4'b10xx");
    assert_eq!(
        (
            bits(&x.bit(3).ok_or("bit 3")?),
            bits(&x.bit(0).ok_or("bit 0")?)
        ),
        ((1, 1, 0), (1, 0, 1))
    );
    assert!(x.bit(4).is_none());
    assert_eq!(
        bits(&constant("v", "A")?),
        (32, 0, 0),
        "a plain number states 32 bits"
    );
    assert_eq!(bits(&constant("ff2", "RN")?), (1, 0, 1));
    assert_eq!(constant("ff2", "RN")?.to_string(), "1'bx");
    assert!(connection("ff2", "Q")?.value.is_none(), "left open");
    assert!(module.assigns.is_empty());

    // Linking ties each pin to the constant and to no net bit: no net is
    // made for one, and the same value on many pins is no second driver.
    let netlist = link(&module, &library)?;
    assert_eq!(net_names(&netlist), ["clk", "rst_n", "q"]);
    let pin = |instance: &str, pin: &str| -> R<&chronos::netlist::InstancePin<'_>> {
        netlist
            .instance(instance)
            .ok_or(instance)?
            .pins
            .iter()
            .find(|connected| connected.pin.name == pin)
            .ok_or(pin.into())
    };
    assert_eq!(
        (pin("ff", "D")?.net, pin("ff", "D")?.constant),
        (None, Some(d))
    );
    assert_eq!(pin("ff", "CK")?.net, Some(net_id(&netlist, "clk")));
    assert_eq!(
        bits(pin("ff2", "D")?.constant.as_ref().ok_or("D")?),
        (1, 1, 0)
    );
    assert!(pin("ff2", "Q")?.net.is_none() && pin("ff2", "Q")?.constant.is_none());
    assert_eq!(
        bits(pin("ff2", "RN")?.constant.as_ref().ok_or("RN")?),
        (1, 0, 1)
    );
    assert!(pin("u", "ZN")?.net.is_none() && pin("u", "ZN")?.constant.is_none());
    assert!(netlist.net("1'h1").is_none());
    assert!(netlist.nets.iter().all(|net| net.constant.is_none()));
    assert_eq!(names(&netlist, &net(&netlist, "q")?.loads), ["q"]);
    assert_eq!(names(&netlist, &net(&netlist, "rst_n")?.loads), ["ff.RN"]);
    Ok(())
}

#[test]
fn continuous_assignments_join_bits_one_by_one() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = "module m (input wire a, input wire [1:0] sel, output wire b, output wire [1:0] c,\n  output wire [15:0] sum_ext, output wire [7:0] y1, output wire [7:0] y2, output wire z);\n  wire [15:0] sum;\n  wire [7:0] half;\n  wire n1, n2;\n  INV u1 (.A(a), .ZN(n1));\n  INV u2 (.A(n2), .ZN(z));\n  BUF b7 (.A(a), .Z(sum[7]));\n  assign n2 = n1;\n  assign b = a;\n  assign c = sel;\n  assign sum_ext[15:0] = sum;\n  assign half = sum[7:0];\n  assign y1 = half, y2 = y1;\nendmodule\n";
    let module = one_module(src)?;

    // The parse tree keeps each side as written.
    assert_eq!(module.assigns.len(), 7);
    fn reference<'a>(value: &Value<'a>) -> R<chronos::netlist::NetRef<'a>> {
        match value {
            Value::Net(reference) => Ok(reference.clone()),
            Value::Const(_) => Err("tied to a constant".into()),
            Value::Concat(_) => Err("tied to a concatenation".into()),
        }
    }
    let first = &module.assigns[0];
    assert_eq!(
        (lhs_of(first).name, lhs_of(first).select),
        ("n2", Select::Whole)
    );
    let rhs = reference(&first.rhs)?;
    assert_eq!(
        (rhs.name, rhs.select, rhs.span),
        ("n1", Select::Whole, span_of(src, "n1", 2)?)
    );
    assert_eq!(first.span, span_of(src, "assign n2 = n1;", 0)?);
    let whole = &module.assigns[3];
    assert_eq!(text_at(src, whole.span)?, "assign sum_ext[15:0] = sum;");
    assert_eq!(
        *lhs_of(whole),
        chronos::netlist::NetRef {
            name: "sum_ext",
            name_span: span_of(src, "sum_ext", 1)?,
            select: Select::Part(chronos::netlist::Range {
                msb: 15,
                lsb: 0,
                span: span_of(src, "[15:0]", 2)?,
            }),
            span: span_of(src, "sum_ext[15:0]", 0)?,
        }
    );
    let rhs = reference(&whole.rhs)?;
    assert_eq!((rhs.name, rhs.select), ("sum", Select::Whole));
    assert_eq!(text_at(src, rhs.span)?, "sum");
    let part = &module.assigns[4];
    assert_eq!(text_at(src, part.span)?, "assign half = sum[7:0];");
    assert_eq!(
        (lhs_of(part).name, lhs_of(part).select),
        ("half", Select::Whole)
    );
    let rhs = reference(&part.rhs)?;
    assert_eq!(
        (rhs.name, rhs.select, rhs.span),
        (
            "sum",
            Select::Part(chronos::netlist::Range {
                msb: 7,
                lsb: 0,
                span: span_of(src, "[7:0]", 3)?,
            }),
            span_of(src, "sum[7:0]", 0)?
        )
    );
    let (y1, y2) = (&module.assigns[5], &module.assigns[6]);
    for assign in [y1, y2] {
        assert_eq!(assign.span, span_of(src, "assign y1 = half, y2 = y1;", 0)?);
    }
    assert_eq!((lhs_of(y1).name, lhs_of(y2).name), ("y1", "y2"));
    assert_eq!(reference(&y1.rhs)?.name, "half");
    assert_eq!(reference(&y2.rhs)?.name, "y1");

    // Linking joins the bits from the left index of each side: a scalar to a
    // scalar, a bus to a bus, a part of one to a whole one, and each bit of
    // a chain of names. Every name stays, with the port it is; the driver of
    // one bit of a group is the driver of all of them, and the loads stay
    // with the name they are tied to.
    let netlist = link(&module, &library)?;
    assert_eq!(netlist.nets.len(), 65);
    assert_eq!(
        net_names(&netlist)[..8],
        [
            "a",
            "sel[1]",
            "sel[0]",
            "b",
            "c[1]",
            "c[0]",
            "sum_ext[15]",
            "sum_ext[14]"
        ]
    );
    assert_eq!(
        net_names(&netlist)[21..],
        [
            "sum_ext[0]",
            "y1[7]",
            "y1[6]",
            "y1[5]",
            "y1[4]",
            "y1[3]",
            "y1[2]",
            "y1[1]",
            "y1[0]",
            "y2[7]",
            "y2[6]",
            "y2[5]",
            "y2[4]",
            "y2[3]",
            "y2[2]",
            "y2[1]",
            "y2[0]",
            "z",
            "n1",
            "n2",
            "sum[7]",
            "sum[15]",
            "sum[14]",
            "sum[13]",
            "sum[12]",
            "sum[11]",
            "sum[10]",
            "sum[9]",
            "sum[8]",
            "sum[6]",
            "sum[5]",
            "sum[4]",
            "sum[3]",
            "sum[2]",
            "sum[1]",
            "sum[0]",
            "half[7]",
            "half[6]",
            "half[5]",
            "half[4]",
            "half[3]",
            "half[2]",
            "half[1]",
            "half[0]",
        ]
    );
    let id = |name: &str| net_id(&netlist, name);
    let a = net(&netlist, "a")?;
    assert!(matches!(a.driver, Some(Terminal::Port(_))));
    assert_eq!(
        names(&netlist, &a.loads),
        ["u1.A", "b7.A"],
        "the loads stay with the name they are tied to"
    );
    let b = net(&netlist, "b")?;
    assert_eq!(b.port, Some(Direction::Output));
    assert_eq!(b.driver, Some(Terminal::Port(id("a"))));
    assert_eq!(names(&netlist, &b.loads), ["b"]);
    assert_eq!(netlist.aliases(id("a")), [id("a"), id("b")]);
    assert_eq!(netlist.aliases(id("b")), [id("a"), id("b")]);
    for bit in [1, 0] {
        let c = net(&netlist, &format!("c[{bit}]"))?;
        let sel = format!("sel[{bit}]");
        assert_eq!(c.driver, Some(Terminal::Port(id(&sel))));
        assert_eq!(names(&netlist, &c.loads), [c.name.as_str()]);
        assert_eq!(netlist.aliases(id(&c.name)), [id(&sel), id(&c.name)]);
    }
    // sum_ext[15:0] takes sum bit by bit: bit 7 of each is b7's, with half,
    // y1 and y2 behind the same wire; bit 15 is driven by nothing.
    let group = ["sum_ext[7]", "y1[7]", "y2[7]", "sum[7]", "half[7]"];
    for name in group {
        let bit = net(&netlist, name)?;
        assert_eq!(bit.driver, Some(pin_of(&netlist, "b7", "Z")), "{name}");
        assert_eq!(netlist.aliases(id(name)), group.map(id), "{name}");
    }
    assert_eq!(names(&netlist, &net(&netlist, "y1[7]")?.loads), ["y1[7]"]);
    assert!(net(&netlist, "half[7]")?.loads.is_empty());
    assert!(net(&netlist, "sum_ext[15]")?.driver.is_none());
    assert_eq!(
        netlist.aliases(id("sum_ext[15]")),
        [id("sum_ext[15]"), id("sum[15]")]
    );
    assert_eq!(
        names(&netlist, &net(&netlist, "sum_ext[15]")?.loads),
        ["sum_ext[15]"]
    );
    // The internal aliases: n2 is driven where n1 is, and loads what is tied
    // to n2, so the inverter behind it sees the driver of n1.
    for name in ["n1", "n2"] {
        let bit = net(&netlist, name)?;
        assert_eq!(bit.driver, Some(pin_of(&netlist, "u1", "ZN")), "{name}");
        assert_eq!(netlist.aliases(id(name)), [id("n1"), id("n2")]);
        assert!(bit.constant.is_none());
    }
    assert!(net(&netlist, "n1")?.loads.is_empty());
    assert_eq!(names(&netlist, &net(&netlist, "n2")?.loads), ["u2.A"]);
    assert_eq!(
        netlist.name(net(&netlist, "z")?.driver.ok_or("z")?),
        "u2.ZN"
    );
    Ok(())
}

#[test]
fn assignment_errors_carry_spans_and_name_the_bits() -> R<()> {
    let library = library(&stdcells()?)?;
    type Expected = fn(&str) -> R<LinkError>;

    let cases: Vec<(&str, String, Expected)> = vec![
        (
            "an assignment that joins an output port to its own driver",
            "module m (input wire a, output wire q);\n  INV u (.A(a), .ZN(q));\n  assign q = a;\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "q".to_owned(),
                    driver: "a".to_owned(),
                    existing: "u.ZN".to_owned(),
                    span: span_of(src, "assign q = a;", 0)?,
                })
            },
        ),
        (
            "a driver connected after the assignment that already gave its net one",
            "module m (input wire a, output wire q);\n  assign q = a;\n  INV u (.A(a), .ZN(q));\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "q".to_owned(),
                    driver: "u.ZN".to_owned(),
                    existing: "a".to_owned(),
                    span: span_of(src, ".ZN(q)", 0)?,
                })
            },
        ),
        (
            "two output pins joined by an assignment",
            "module m (input wire a);\n  wire x, y;\n  INV u1 (.A(a), .ZN(x)), u2 (.A(a), .ZN(y));\n  assign y = x;\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "y".to_owned(),
                    driver: "u1.ZN".to_owned(),
                    existing: "u2.ZN".to_owned(),
                    span: span_of(src, "assign y = x;", 0)?,
                })
            },
        ),
        (
            "a bus assigned to a scalar",
            "module m (input wire [1:0] sel, output wire b);\n  assign b = sel;\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::WidthMismatch {
                    lhs: "b".to_owned(),
                    rhs: "sel".to_owned(),
                    lhs_width: 1,
                    rhs_width: 2,
                    span: span_of(src, "assign b = sel;", 0)?,
                })
            },
        ),
        (
            "a whole bus assigned to a part of one",
            "module m (output wire [15:0] sum_ext);\n  wire [7:0] half;\n  assign sum_ext[3:0] = half;\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::WidthMismatch {
                    lhs: "sum_ext[3:0]".to_owned(),
                    rhs: "half".to_owned(),
                    lhs_width: 4,
                    rhs_width: 8,
                    span: span_of(src, "assign sum_ext[3:0] = half;", 0)?,
                })
            },
        ),
        (
            "a part selected from a scalar",
            with_body("  assign aa[0:0] = bb;\n"),
            |src| {
                Ok(LinkError::NotABus {
                    net: "aa".to_owned(),
                    index: 0,
                    span: span_of(src, "aa[0:0]", 0)?,
                })
            },
        ),
        (
            "a part selected outside its bus",
            with_body("  wire [3:0] wide, other;\n  assign wide[4:1] = other;\n"),
            |src| {
                Ok(LinkError::BitOutOfRange {
                    net: "wide".to_owned(),
                    index: 4,
                    msb: 3,
                    lsb: 0,
                    span: span_of(src, "wide[4:1]", 0)?,
                })
            },
        ),
        (
            "a bit selected from an undeclared name on the left",
            with_body("  assign gone[0] = aa;\n"),
            |src| {
                Ok(LinkError::UndeclaredBus {
                    name: "gone".to_owned(),
                    index: 0,
                    span: span_of(src, "gone[0]", 0)?,
                })
            },
        ),
        (
            "a part of a bus on one pin",
            with_body("  wire [3:0] wide;\n  INV u1 (.A(wide[1:0]), .ZN(cc));\n"),
            |src| {
                Ok(LinkError::PartSelect {
                    net: "wide".to_owned(),
                    span: span_of(src, "wide[1:0]", 0)?,
                })
            },
        ),
        (
            "two different constants on one net",
            with_body("  assign cc = 1'h0;\n  assign cc = 1'h1;\n"),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "cc".to_owned(),
                    driver: "1'h1".to_owned(),
                    existing: "1'h0".to_owned(),
                    span: span_of(src, "assign cc = 1'h1;", 0)?,
                })
            },
        ),
        (
            "a constant, then a pin, on one net",
            with_body("  wire n;\n  assign n = 1'h0;\n  INV u1 (.A(aa), .ZN(n));\n"),
            |src| {
                Ok(LinkError::MultipleDrivers {
                    net: "n".to_owned(),
                    driver: "u1.ZN".to_owned(),
                    existing: "1'h0".to_owned(),
                    span: span_of(src, ".ZN(n)", 0)?,
                })
            },
        ),
        (
            "a port wider than the link reads",
            "module m (input wire [65536:0] a);\nendmodule\n".to_owned(),
            |src| {
                Ok(LinkError::TooWide {
                    net: "a".to_owned(),
                    bits: 65537,
                    span: span_of(src, "[65536:0]", 0)?,
                })
            },
        ),
        (
            "an assignment wider than the link reads",
            "module m (output wire y);\n  wire [65536:0] w;\n  assign y[65536:0] = w[65536:0];\nendmodule\n"
                .to_owned(),
            |src| {
                Ok(LinkError::TooWide {
                    net: "y".to_owned(),
                    bits: 65537,
                    span: span_of(src, "y[65536:0]", 0)?,
                })
            },
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, expected) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = link_error(src, &library)?;
        match expected(src) {
            Ok(expected) => assert_eq!(got, expected, "{name}:\n{src}"),
            Err(why) => panic!("{name}: its expected error is not well-formed ({why})"),
        }
        assert!(
            got.span().end.offset <= src.len() && !got.to_string().is_empty(),
            "{name}: {got}"
        );
    }
    assert_eq!(cases.len(), 13, "every case above ran");

    let two = "module m (input wire a);\n  wire x, y;\n  INV u1 (.A(a), .ZN(x)), u2 (.A(a), .ZN(y));\n  assign y = x;\nendmodule\n";
    assert_eq!(
        link_error(two, &library)?.to_string(),
        format!(
            "{}: {}",
            span_of(two, "assign y = x;", 0)?.start,
            "net \"y\" has a second driver u1.ZN; it is already driven by u2.ZN"
        )
    );
    let wide = "module m (input wire [1:0] sel, output wire b);\n  assign b = sel;\nendmodule\n";
    assert_eq!(
        link_error(wide, &library)?.to_string(),
        format!(
            "{}: {}",
            span_of(wide, "assign b = sel;", 0)?.start,
            "an assignment joins bits one by one: \"sel\" has 2 bits but \"b\" has 1 bit"
        )
    );
    let huge = "module m (input wire [65536:0] a);\nendmodule\n";
    assert_eq!(
        link_error(huge, &library)?.to_string(),
        format!(
            "{}: {}",
            span_of(huge, "[65536:0]", 0)?.start,
            "\"a\" has 65537 bits; at most 65536 are read"
        )
    );
    let part = with_body("  wire [3:0] wide;\n  INV u1 (.A(wide[1:0]), .ZN(cc));\n");
    assert_eq!(
        link_error(&part, &library)?.to_string(),
        format!(
            "{}: {}",
            span_of(&part, "wide[1:0]", 0)?.start,
            "a part of bus \"wide\" is connected; select one bit"
        )
    );

    // The construct at fault in source order is the one reported.
    let assign_first = "module m (input wire [1:0] sel, output wire b);\n  assign b = sel;\n  NOR3 u ();\nendmodule\n";
    assert!(matches!(
        link_error(assign_first, &library)?,
        LinkError::WidthMismatch { .. }
    ));
    let cell_first = "module m (input wire [1:0] sel, output wire b);\n  NOR3 u ();\n  assign b = sel;\nendmodule\n";
    assert!(matches!(
        link_error(cell_first, &library)?,
        LinkError::UnknownCell { .. }
    ));

    // 65536 bits are read: the widest port the link takes is one net bit each.
    let wide = "module m (input wire [65535:0] a);\nendmodule\n";
    let netlist = linked(wide, &library)?;
    assert_eq!(netlist.nets.len(), 65536);
    assert!(netlist.net("a[65535]").is_some() && netlist.net("a[0]").is_some());
    Ok(())
}

#[test]
fn constants_on_the_right_and_cycles_of_assignments_link() -> R<()> {
    let library = library(&stdcells()?)?;

    // A constant on the right of an assignment stands for a driver: the bits
    // of the left side have none, and say which constant they are tied to.
    let src = with_body("  assign cc = 1'h0;\n");
    let netlist = linked(&src, &library)?;
    let cc = net(&netlist, "cc")?;
    assert!(cc.driver.is_none());
    let constant = cc.constant.as_ref().ok_or("the constant")?;
    assert_eq!(bits(constant), (1, 0, 0));
    assert_eq!(constant.span, span_of(&src, "1'h0", 0)?);
    assert_eq!(names(&netlist, &cc.loads), ["cc"]);
    assert_eq!(
        netlist.aliases(net_id(&netlist, "cc")),
        [net_id(&netlist, "cc")]
    );

    // The same constant twice is one driver; an x digit is accepted like 0.
    let src = with_body("  assign cc = 1'h0, cc = 1'h0;\n  wire k;\n  assign k = 1'bx;\n");
    let netlist = linked(&src, &library)?;
    assert_eq!(
        bits(net(&netlist, "cc")?.constant.as_ref().ok_or("cc")?),
        (1, 0, 0)
    );
    assert_eq!(
        bits(net(&netlist, "k")?.constant.as_ref().ok_or("k")?),
        (1, 0, 1)
    );

    // The constant travels along an assignment chain, truncated or extended
    // to the width of the left side.
    let src = with_body("  wire n;\n  wire [3:0] bus;\n  assign n = 2'h3, cc = n, bus = 4'h0;\n");
    let netlist = linked(&src, &library)?;
    for name in ["n", "cc"] {
        let bit = net(&netlist, name)?;
        assert!(bit.driver.is_none());
        assert_eq!(
            bits(bit.constant.as_ref().ok_or(name)?),
            (1, 1, 0),
            "{name}"
        );
    }
    assert_eq!(
        netlist.aliases(net_id(&netlist, "cc")),
        [net_id(&netlist, "cc"), net_id(&netlist, "n")]
    );
    for bit in 0..4 {
        let name = format!("bus[{bit}]");
        let bit = net(&netlist, &name)?;
        assert_eq!(bits(bit.constant.as_ref().ok_or(name.as_str())?), (1, 0, 0));
    }

    // A cycle of assignments is one wire without a driver, or with the one
    // driver any of its names has; it neither loops nor reports a second
    // driver.
    let src = with_body("  wire p, q;\n  assign p = q;\n  assign q = p;\n");
    let netlist = linked(&src, &library)?;
    for name in ["p", "q"] {
        let bit = net(&netlist, name)?;
        assert!(bit.driver.is_none() && bit.constant.is_none());
        assert_eq!(
            netlist.aliases(net_id(&netlist, name)),
            [net_id(&netlist, "p"), net_id(&netlist, "q")]
        );
    }
    let src = with_body("  wire p, q;\n  INV u1 (.A(aa), .ZN(p));\n  assign p = q, q = p;\n");
    let netlist = linked(&src, &library)?;
    for name in ["p", "q"] {
        assert_eq!(
            net(&netlist, name)?.driver,
            Some(pin_of(&netlist, "u1", "ZN"))
        );
    }
    let src = with_body("  wire [1:0] p, q;\n  assign p = q;\n  assign q = p;\n  assign p[0] = q[1], p[1] = q[0];\n");
    let netlist = linked(&src, &library)?;
    let joined = ["p[1]", "p[0]", "q[1]", "q[0]"].map(|name| net_id(&netlist, name));
    for name in ["p[0]", "p[1]", "q[0]", "q[1]"] {
        assert_eq!(
            netlist.aliases(net_id(&netlist, name)),
            joined,
            "{name}: p = q, q = p and the crossed assigns join all four bits"
        );
    }

    // A bus assigned to a bus declared the other way round joins bit for bit,
    // from the left index of each side.
    let src =
        "module m (input wire [0:3] up, output wire [3:0] down);\n  assign down = up;\nendmodule\n";
    let netlist = linked(src, &library)?;
    for (down, up) in [(3, 0), (2, 1), (1, 2), (0, 3)] {
        let bit = net(&netlist, &format!("down[{down}]"))?;
        assert_eq!(
            bit.driver,
            Some(Terminal::Port(net_id(&netlist, &format!("up[{up}]"))))
        );
    }
    Ok(())
}

#[test]
fn every_port_bit_is_linked_connected_or_not() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = "module unused (input wire [1:0] a, output wire y);\n  INV u (.A(a[0]), .ZN(y));\nendmodule\n";
    let netlist = linked(src, &library)?;
    assert_eq!(net_names(&netlist), ["a[1]", "a[0]", "y"]);
    let a1 = net(&netlist, "a[1]")?;
    assert_eq!(a1.port, Some(Direction::Input));
    assert!(!a1.implicit);
    assert_eq!(a1.span, within(src, "[1:0] a", 0, 6, 1)?);
    assert!(matches!(a1.driver, Some(Terminal::Port(_))));
    assert!(a1.loads.is_empty());
    assert_eq!(names(&netlist, &net(&netlist, "a[0]")?.loads), ["u.A"]);

    // A constraint on the bit nothing connects is read like any other.
    let sdc = "create_clock -name clk -period 10\nset_input_delay 1 -clock clk [get_ports {a[1]}]\nset_input_transition 0 [get_ports {a[1]}]\nset_output_delay 2 -clock clk [all_outputs]\nset_input_delay 3 -clock clk [all_inputs]\nset_input_transition 0 [all_inputs]\n";
    let constraints = chronos::sdc::parse(sdc, &netlist, &library)?;
    let timing = chronos::sta::TimingConstraints::try_from(&constraints)?;
    assert_eq!(
        timing.inputs["a[1]"].reference,
        chronos::sta::InputReference::clock("clk", 3.0, 3.0)
    );
    assert_eq!(
        timing.inputs["a[0]"].reference,
        chronos::sta::InputReference::clock("clk", 3.0, 3.0)
    );
    assert!(timing.outputs.contains_key("y"));
    let error = chronos::sdc::parse(
        "set_input_delay 1 -clock clk [get_ports a]",
        &netlist,
        &library,
    )
    .expect_err("the whole bus is not a port bit");
    assert!(error.to_string().contains("a"), "{error}");
    Ok(())
}

#[test]
fn concatenations_join_bit_by_bit_from_left_to_right() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = "module m (input wire a, input wire [1:0] b, output wire [3:0] y, output wire [2:0] z, output wire w);\n  wire [3:0] wide, other;\n  wire hi, lo;\n  INV u (.A(a), .ZN(wide[3]));\n  assign { hi, lo } = wide[3:2];\n  assign y = { a, b, 1'b0 };\n  assign { other[2:0], other[3] } = { b, a, 1'b1 };\n  assign z[2:1] = { lo, a }, z[0] = 1'bx;\n  assign w = { hi };\nendmodule\n";
    let module = one_module(src)?;

    // Each side is read as written: a concatenation of nets on the left, and
    // a concatenation of nets and constants on the right.
    assert_eq!(
        module.assigns.len(),
        6,
        "the fourth statement assigns twice"
    );
    fn parts<'a>(value: &Value<'a>) -> R<Vec<Value<'a>>> {
        match value {
            Value::Concat(parts) => Ok(parts.clone()),
            _ => Err("not a concatenation".into()),
        }
    }
    let lhs = &module.assigns[0].lhs;
    assert_eq!(
        lhs.iter()
            .map(|reference| (reference.name, reference.select))
            .collect::<Vec<_>>(),
        [("hi", Select::Whole), ("lo", Select::Whole)]
    );
    assert_eq!(
        text_at(src, Span::new(lhs[0].span.start, lhs[1].span.end))?,
        "hi, lo"
    );
    assert_eq!(
        text_at(src, module.assigns[0].span)?,
        "assign { hi, lo } = wide[3:2];"
    );
    fn reference<'a>(value: &Value<'a>) -> R<chronos::netlist::NetRef<'a>> {
        match value {
            Value::Net(reference) => Ok(reference.clone()),
            _ => Err("not a net".into()),
        }
    }
    assert_eq!(
        reference(&module.assigns[0].rhs)?.select,
        Select::Part(chronos::netlist::Range {
            msb: 3,
            lsb: 2,
            span: span_of(src, "[3:2]", 0)?
        })
    );
    let rhs = parts(&module.assigns[1].rhs)?;
    assert_eq!(rhs.len(), 3);
    assert_eq!(reference(&rhs[0])?.name, "a");
    assert_eq!(reference(&rhs[1])?.name, "b");
    assert_eq!(
        match rhs[2] {
            Value::Const(constant) => (bits(&constant), constant.span),
            _ => panic!("the third part is a constant"),
        },
        ((1, 0, 0), span_of(src, "1'b0", 0)?)
    );
    assert_eq!(module.assigns[1].lhs.len(), 1);
    let rhs = parts(&module.assigns[2].rhs)?;
    assert_eq!(
        rhs.iter()
            .map(|part| match part {
                Value::Net(reference) => reference.name.to_owned(),
                Value::Const(constant) => constant.to_string(),
                Value::Concat(_) => "concatenation".to_owned(),
            })
            .collect::<Vec<_>>(),
        ["b", "a", "1'h1"]
    );
    assert_eq!(
        module.assigns[2]
            .lhs
            .iter()
            .map(|reference| reference.name)
            .collect::<Vec<_>>(),
        ["other", "other"]
    );

    // Linking joins the bits from the first part to the last: a bit of a
    // constant is one bit wide, and a constant alone on the right is kept.
    let netlist = link(&module, &library)?;
    let id = |name: &str| net_id(&netlist, name);
    let u_zn = pin_of(&netlist, "u", "ZN");
    // A group is listed by rising index, and is the same from each of its bits.
    let spelled = |net: NetId| {
        let mut names: Vec<&str> = netlist
            .aliases(net)
            .iter()
            .map(|&net| netlist.nets[net.0].name.as_str())
            .collect();
        names.sort();
        names
    };
    for (name, driver, group) in [
        ("hi", Some(u_zn), vec!["hi", "w", "wide[3]"]),
        ("w", Some(u_zn), vec!["hi", "w", "wide[3]"]),
        ("lo", None, vec!["lo", "wide[2]", "z[2]"]),
    ] {
        let bit = net(&netlist, name)?;
        assert_eq!(bit.driver, driver, "{name}");
        assert_eq!(spelled(id(name)), group, "{name}");
        for other in netlist.aliases(id(name)) {
            assert_eq!(netlist.aliases(*other), netlist.aliases(id(name)), "{name}");
            assert_eq!(net(&netlist, &netlist.nets[other.0].name)?.driver, driver);
        }
    }
    for (name, driver) in [
        ("y[3]", "a"),
        ("y[2]", "b[1]"),
        ("y[1]", "b[0]"),
        ("other[2]", "b[1]"),
        ("other[1]", "b[0]"),
        ("other[0]", "a"),
        ("z[1]", "a"),
    ] {
        assert_eq!(
            net(&netlist, name)?.driver,
            Some(Terminal::Port(id(driver))),
            "{name}"
        );
    }
    assert_eq!(
        (
            bits(net(&netlist, "y[0]")?.constant.as_ref().ok_or("y[0]")?),
            net(&netlist, "y[0]")?.driver
        ),
        ((1, 0, 0), None)
    );
    assert_eq!(
        bits(
            net(&netlist, "other[3]")?
                .constant
                .as_ref()
                .ok_or("other[3]")?
        ),
        (1, 1, 0)
    );
    assert_eq!(
        bits(net(&netlist, "z[0]")?.constant.as_ref().ok_or("z[0]")?),
        (1, 0, 1)
    );
    assert_eq!(
        net(&netlist, "y[0]")?.constant.as_ref().map(|c| c.span),
        Some(span_of(src, "1'b0", 0)?)
    );

    // What does not fit is refused at the assignment.
    let wide = with_body("  wire p, q;\n  assign { p, q } = aa;\n");
    assert_eq!(
        link_error(&wide, &library)?,
        LinkError::WidthMismatch {
            lhs: "{p, q}".to_owned(),
            rhs: "aa".to_owned(),
            lhs_width: 2,
            rhs_width: 1,
            span: span_of(&wide, "assign { p, q } = aa;", 0)?,
        }
    );
    let narrow = with_body("  assign cc = { aa, 1'b0 };\n");
    assert_eq!(
        link_error(&narrow, &library)?.to_string(),
        format!(
            "{}: {}",
            span_of(&narrow, "assign cc = { aa, 1'b0 };", 0)?.start,
            "an assignment joins bits one by one: \"{aa, 1'h0}\" has 2 bits but \"cc\" has 1 bit"
        )
    );
    let pin = with_body("  wire p, q;\n  INV u1 (.A({ p, q }), .ZN(cc));\n");
    assert_eq!(
        link_error(&pin, &library)?,
        LinkError::Concatenation {
            span: span_of(&pin, ".A({ p, q })", 0)?
        }
    );
    assert_eq!(
        link_error(&pin, &library)?.to_string(),
        format!(
            "{}: {}",
            span_of(&pin, ".A({ p, q })", 0)?.start,
            "a concatenation is connected; tie the pin to one bit"
        )
    );
    // A concatenation names nets like a connection does, so none of them may
    // be an instance.
    let both = "module m;\n  assign ghost = aa;\n  INV ghost();\nendmodule\n";
    assert_eq!(
        parse(both).expect_err("an instance and a net").span,
        span_of(both, "ghost", 0)?,
        "the reference in the assignment is at fault"
    );
    Ok(())
}

#[test]
fn constants_are_sized_to_the_bits_they_tie() -> R<()> {
    let library = library(&stdcells()?)?;
    // The bits of a four-bit bus, from bit 3 to bit 0: `0`, `1` or `x`.
    for (literal, expected) in [
        ("2'b10", "0010"),
        ("6'b110101", "0101"),
        ("2'sb10", "1110"),
        ("1'bx", "000x"),
        ("2'bz", "00xx"),
        ("2'bx1", "00x1"),
        ("2'sbx1", "xxx1"),
        ("{2'bx, 2'b1}", "xx01"),
        ("{4'hx}", "xxxx"),
        ("{4'dz}", "xxxx"),
        ("{3'bx1, 1'b0}", "xx10"),
        ("{4'b1}", "0001"),
    ] {
        let src = format!("module m (output [3:0] y);\n  assign y = {literal};\n  assign y[0] = y[0];\nendmodule\n");
        let netlist = linked(&src, &library)?;
        let mut found = String::new();
        for index in (0..4).rev() {
            let bit = net(&netlist, &format!("y[{index}]"))?;
            found.push_str(match bits(bit.constant.as_ref().ok_or(literal)?) {
                (1, 0, 0) => "0",
                (1, 1, 0) => "1",
                (1, 0, 1) => "x",
                other => return Err(format!("{literal}: {other:?}").into()),
            });
        }
        assert_eq!(found, expected, "{literal}");
    }
    // A second assignment that agrees with a bit is no second driver.
    for literal in ["2'b10", "2'bx1"] {
        let src = format!(
            "module m (output [3:0] y);
            assign y = {literal};
            assign y[3] = 1'b0;
            endmodule"
        );
        linked(&src, &library)?;
    }
    linked(
        "module m (output [1:0] y); assign y = 2'b10; assign y[0] = 1'b0; endmodule",
        &library,
    )?;
    assert!(parse("module m ();\n  assign p = 4'd1x;\nendmodule\n").is_err());
    Ok(())
}

#[test]
fn a_driving_pin_on_a_constant_and_a_reversed_part_are_refused() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = with_body("  INV u (.A(aa), .ZN(1'b1));\n");
    assert_eq!(
        link_error(&src, &library)?,
        LinkError::ConstantOutput {
            instance: "u".to_owned(),
            pin: "ZN".to_owned(),
            span: span_of(&src, ".ZN(1'b1)", 0)?,
        }
    );
    for (body, reference) in [
        ("assign y = a[0:1];", "a[0:1]"),
        ("assign a[0:1] = y;", "a[0:1]"),
    ] {
        let src = format!("module m ();\n  wire [1:0] a, y;\n  {body}\nendmodule\n");
        assert_eq!(
            link_error(&src, &library)?,
            LinkError::ReversedPartSelect {
                net: reference.to_owned(),
                span: span_of(&src, reference, 0)?,
            }
        );
    }
    Ok(())
}
